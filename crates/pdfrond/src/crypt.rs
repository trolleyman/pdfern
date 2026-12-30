//! Opens files given the user or owner password, or somebody's certificate, and locks them with a new password.
use crate::object::{Dict, Object};
use aes::cipher::{BlockDecryptMut, BlockEncryptMut, KeyIvInit, block_padding::NoPadding};
use md5::{Digest, Md5};
use sha1::Sha1;
use sha2::{Sha256, Sha384, Sha512};
use std::sync::Arc;

const PAD: [u8; 32] = [
    0x28, 0xBF, 0x4E, 0x5E, 0x4E, 0x75, 0x8A, 0x41, 0x64, 0x00, 0x4E, 0x56, 0xFF, 0xFA, 0x01, 0x08, 0x2E, 0x2E, 0x00,
    0xB6, 0xD0, 0x68, 0x3E, 0x80, 0x2F, 0x0C, 0xA9, 0xFE, 0x64, 0x53, 0x69, 0x7A,
];

/// The error for a missing or wrong password.
pub const PASSWORD: &str = "password required";

/// The error for a file that is locked for certificates, without the right one.
pub const CERTIFICATE: &str = "certificate required";

/// Opens an envelope, in the format CMS, with the private key of a certificate. None if it is not for that one.
pub type Opener = Arc<dyn Fn(&[u8]) -> Option<Vec<u8>> + Send + Sync>;

/// What opens a locked file.
#[derive(Clone)]
pub enum Secret {
    Password(Arc<str>),
    Certificate(Opener),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Method {
    None,
    Rc4,
    Aes128,
    Aes256,
}

pub struct Crypt {
    key: Vec<u8>,
    strings: Method,
    streams: Method,
    /// For attached files.
    files: Method,
    /// Those that streams can choose by name.
    named: Vec<(String, Method)>,
    encrypt_metadata: bool,
}

fn rc4(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut s: Vec<u8> = (0..=255).collect();
    let mut j = 0usize;
    for i in 0..256 {
        j = (j + s[i] as usize + key[i % key.len()] as usize) & 255;
        s.swap(i, j);
    }
    let (mut i, mut j) = (0usize, 0usize);
    data.iter()
        .map(|b| {
            i = (i + 1) & 255;
            j = (j + s[i] as usize) & 255;
            s.swap(i, j);
            b ^ s[(s[i] as usize + s[j] as usize) & 255]
        })
        .collect()
}

fn aes_decrypt(key: &[u8], iv: &[u8], data: &[u8]) -> Vec<u8> {
    let mut buf = data[..data.len() / 16 * 16].to_vec();
    let ok = if key.len() == 32 {
        cbc::Decryptor::<aes::Aes256>::new_from_slices(key, iv)
            .is_ok_and(|c| c.decrypt_padded_mut::<NoPadding>(&mut buf).is_ok())
    } else {
        cbc::Decryptor::<aes::Aes128>::new_from_slices(key, iv)
            .is_ok_and(|c| c.decrypt_padded_mut::<NoPadding>(&mut buf).is_ok())
    };
    if ok { buf } else { Vec::new() }
}

/// Encrypts with a new initialisation vector, which goes first.
fn aes_encrypt(key: &[u8], num: u32, data: &[u8]) -> Vec<u8> {
    let mut iv = [0; 16];
    if getrandom::fill(&mut iv).is_err() {
        // Made from the key and the data, it can not be predicted from outside either.
        iv.copy_from_slice(&Sha256::digest([key, &num.to_le_bytes(), data].concat())[..16]);
    }
    let pad = 16 - data.len() % 16;
    let mut out = [&iv, data, &vec![pad as u8; pad]].concat();
    aes_encrypt_blocks(key, &iv, &mut out[16..]);
    out
}

/// Encrypts whole blocks in place.
fn aes_encrypt_blocks(key: &[u8], iv: &[u8], buf: &mut [u8]) {
    let len = buf.len();
    if key.len() == 32 {
        let cipher = cbc::Encryptor::<aes::Aes256>::new_from_slices(key, iv).expect("fixed sizes");
        cipher.encrypt_padded_mut::<NoPadding>(buf, len).expect("whole blocks");
    } else {
        let cipher = cbc::Encryptor::<aes::Aes128>::new_from_slices(key, iv).expect("fixed sizes");
        cipher.encrypt_padded_mut::<NoPadding>(buf, len).expect("whole blocks");
    }
}

/// The longest password in bytes that revision 6 knows.
const LONGEST: usize = 127;

/// A password in the form that is encrypted, so that it is the same however it was typed (SASLprep, RFC 4013).
fn prepared(password: &str) -> String {
    let nothing = |c: &char| {
        matches!(*c, '\u{AD}' | '\u{34F}' | '\u{1806}' | '\u{180B}'..='\u{180D}' | '\u{200B}'..='\u{200D}' | '\u{2060}' | '\u{FE00}'..='\u{FE0F}' | '\u{FEFF}')
    };
    let spaces = |c: char| match c {
        '\u{A0}' | '\u{1680}' | '\u{2000}'..='\u{200A}' | '\u{202F}' | '\u{205F}' | '\u{3000}' => ' ',
        c => c,
    };
    let mapped: String = password.chars().filter(|c| !nothing(c)).map(spaces).collect();
    icu_normalizer::ComposingNormalizerBorrowed::new_nfkc().normalize(&mapped).into_owned()
}

/// The revision 6 hash (ISO 32000-2, algorithm 2.B). `user` is the /U string for owner passwords.
fn hash_r6(password: &[u8], salt: &[u8], user: &[u8]) -> Vec<u8> {
    let mut k = Sha256::digest([password, salt, user].concat()).to_vec();
    let mut round = 0;
    loop {
        let mut block = [password, &k, user].concat().repeat(64);
        let len = block.len();
        let cipher = cbc::Encryptor::<aes::Aes128>::new_from_slices(&k[..16], &k[16..32]).expect("fixed sizes");
        cipher.encrypt_padded_mut::<NoPadding>(&mut block, len).expect("whole blocks");
        k = match block[..16].iter().map(|b| *b as u32).sum::<u32>() % 3 {
            0 => Sha256::digest(&block).to_vec(),
            1 => Sha384::digest(&block).to_vec(),
            _ => Sha512::digest(&block).to_vec(),
        };
        round += 1;
        if round >= 64 && *block.last().unwrap_or(&0) as u32 <= round - 32 {
            k.truncate(32);
            return k;
        }
    }
}

impl Crypt {
    /// A lock with a new password and key, and the dictionary that describes it: AES-256, revision 6 (ISO 32000-2).
    pub fn lock(password: &str) -> Result<(Crypt, Dict), &'static str> {
        let password = prepared(password);
        let password = password.as_bytes();
        if password.is_empty() {
            return Err("the password is empty");
        }
        if password.len() > LONGEST {
            return Err("the password is too long");
        }
        // The key, two salts each for the user and the owner, and the end of /Perms.
        let mut random = [0; 32 + 32 + 4];
        getrandom::fill(&mut random).map_err(|_| "the system gave no random numbers")?;
        let (key, rest) = random.split_at(32);
        let (salts, noise) = rest.split_at(32);
        let wrapped = |salt: &[u8], user: &[u8]| {
            let mut wrapped = key.to_vec();
            aes_encrypt_blocks(&hash_r6(password, salt, user), &[0; 16], &mut wrapped);
            wrapped
        };
        let u = [&hash_r6(password, &salts[..8], &[]), &salts[..16]].concat();
        let ue = wrapped(&salts[8..16], &[]);
        // The same password is the one of the owner, so that whoever can open the file can also change or remove it.
        let o = [&hash_r6(password, &salts[16..24], &u), &salts[16..]].concat();
        let oe = wrapped(&salts[24..], &u);
        // Everything is allowed. The two lowest bits have to be 0.
        let allowed = -4i32;
        let mut perms = [&allowed.to_le_bytes()[..], &[255; 4], b"Tadb", noise].concat();
        aes_encrypt_blocks(key, &[0; 16], &mut perms);

        let name = |n: &str| Object::Name(n.into());
        let dict = |entries: Vec<(&str, Object)>| Dict(entries.into_iter().map(|(k, v)| (k.into(), v)).collect());
        let text = |bytes: Vec<u8>| Object::Str(bytes.into());
        let filter = dict(vec![("CFM", name("AESV3")), ("AuthEvent", name("DocOpen")), ("Length", Object::Int(32))]);
        let locks = dict(vec![
            ("Filter", name("Standard")),
            ("V", Object::Int(5)),
            ("R", Object::Int(6)),
            ("Length", Object::Int(256)),
            ("CF", Object::Dict(dict(vec![("StdCF", Object::Dict(filter.into()))]).into())),
            ("StmF", name("StdCF")),
            ("StrF", name("StdCF")),
            ("U", text(u)),
            ("UE", text(ue)),
            ("O", text(o)),
            ("OE", text(oe)),
            ("P", Object::Int(allowed as i64)),
            ("Perms", text(perms)),
            ("EncryptMetadata", Object::Bool(true)),
        ]);
        let all = Method::Aes256;
        let crypt = Crypt { key: key.to_vec(), strings: all, streams: all, files: all, named: vec![], encrypt_metadata: true };
        Ok((crypt, locks))
    }

    /// `dict` must have its values resolved.
    pub fn new(dict: &Dict, id: &[u8], secret: &Secret) -> Result<Crypt, &'static str> {
        let int = |k: &str, d| dict.raw(k).int().unwrap_or(d);
        let (v, r) = (int("V", 0), int("R", 2));
        let bytes = |k: &str| dict.raw(k).str().unwrap_or_default().to_vec();
        let (o, u) = (bytes("O"), bytes("U"));
        let encrypt_metadata = dict.raw("EncryptMetadata").bool().unwrap_or(true);
        // Several programs lock for certificates, all in the same way, which has a name of its own.
        let for_certificates = dict.raw("SubFilter").name().is_some_and(|f| f.starts_with("adbe.pkcs7."));
        if !for_certificates && dict.raw("Filter").name().is_some_and(|f| f != "Standard") {
            return Err("it is locked in a way that PDFrond can't open");
        }
        let by_name = |name: &str| {
            let filter = dict.raw("CF").dict().map(|d| d.raw(name).clone()).unwrap_or_default();
            match filter.dict().and_then(|d| d.raw("CFM").name().map(str::to_string)).as_deref() {
                Some("V2") => Method::Rc4,
                Some("AESV2") => Method::Aes128,
                Some("AESV3") => Method::Aes256,
                _ => Method::None,
            }
        };
        let method = |which: &str| by_name(dict.raw(which).name().unwrap_or("Identity"));
        let (strings, streams) = if v >= 4 { (method("StrF"), method("StmF")) } else { (Method::Rc4, Method::Rc4) };
        let files = if v >= 4 && dict.has("EFF") { method("EFF") } else { streams };
        let names = dict.raw("CF").dict().map(|d| d.0.keys().map(|k| k.to_string()).collect()).unwrap_or_else(Vec::new);
        let named = names.into_iter().map(|n| (by_name(&n), n)).map(|(m, n)| (n, m)).collect();

        if for_certificates {
            let Secret::Certificate(open) = secret else { return Err(CERTIFICATE) };
            // Newer files have them with the filter for the streams.
            let filter = dict.raw("StmF").name().filter(|_| v >= 4).and_then(|n| dict.raw("CF").dict()?.raw(n).dict().cloned());
            let about = filter.as_ref().filter(|f| f.has("Recipients")).unwrap_or(dict);
            let encrypt_metadata = about.raw("EncryptMetadata").bool().unwrap_or(encrypt_metadata);
            let envelopes: Vec<&[u8]> = match about.raw("Recipients") {
                Object::Array(all) => all.iter().filter_map(Object::str).collect(),
                one => one.str().into_iter().collect(),
            };
            // A seed of 20 bytes, and what its owner may do.
            let seed = envelopes.iter().find_map(|e| open(e)).filter(|s| s.len() >= 20).ok_or(CERTIFICATE)?;
            let mut all = seed[..20].to_vec();
            envelopes.iter().for_each(|e| all.extend(*e));
            if v >= 4 && !encrypt_metadata {
                all.extend([255; 4]);
            }
            let is_long = streams == Method::Aes256 || strings == Method::Aes256;
            let mut key = if is_long { Sha256::digest(&all).to_vec() } else { Sha1::digest(&all).to_vec() };
            if !is_long {
                key.truncate(if v >= 4 { 16 } else { (int("Length", 40) / 8).clamp(5, 16) as usize });
            }
            return Ok(Crypt { key, strings, streams, files, named, encrypt_metadata });
        }
        let Secret::Password(password) = secret else { return Err(PASSWORD) };
        let password: &str = password;

        let key = if r >= 5 {
            let ue = bytes("UE");
            if u.len() < 48 || ue.len() < 32 {
                return Err("the file is damaged");
            }
            let oe = bytes("OE");
            let key = |password: &str| {
                let password = &password.as_bytes()[..password.len().min(LONGEST)];
                let hash = |salt: &[u8], user: &[u8]| {
                    if r == 5 { Sha256::digest([password, salt, user].concat()).to_vec() } else { hash_r6(password, salt, user) }
                };
                if hash(&u[32..40], &[]) == u[..32] {
                    Some(aes_decrypt(&hash(&u[40..48], &[]), &[0; 16], &ue[..32]))
                } else if o.len() >= 48 && oe.len() >= 32 && hash(&o[32..40], &u[..48]) == o[..32] {
                    Some(aes_decrypt(&hash(&o[40..48], &u[..48]), &[0; 16], &oe[..32]))
                } else {
                    None
                }
            };
            // Not every program prepares it.
            let other = || Some(prepared(password)).filter(|p| p != password).and_then(|p| key(&p));
            key(password).or_else(other).ok_or(PASSWORD)?
        } else {
            let len = if r == 2 { 5 } else { (int("Length", 40) / 8).clamp(5, 16) as usize };
            // Version 4 files always use 128 bit keys, whatever /Length says.
            let len = if v == 4 { 16 } else { len };
            let password: Vec<u8> = password.chars().map(|c| u8::try_from(c).unwrap_or(b'?')).collect();
            let pad = |password: &[u8]| -> Vec<u8> { password.iter().chain(&PAD).copied().take(32).collect() };
            let rehash = |mut key: Vec<u8>, len: usize| {
                if r >= 3 {
                    for _ in 0..50 {
                        key = Md5::digest(&key[..len]).to_vec();
                    }
                }
                key.truncate(len);
                key
            };
            // The file key for a padded user password, if that is the right one.
            let user_key = |padded: &[u8]| {
                let mut h = Md5::new();
                h.update(padded);
                h.update(&o[..o.len().min(32)]);
                h.update((int("P", 0) as i32).to_le_bytes());
                h.update(id);
                if r >= 4 && !encrypt_metadata {
                    h.update([255; 4]);
                }
                let key = rehash(h.finalize().to_vec(), len);
                let ok = if r == 2 {
                    rc4(&key, &PAD) == u
                } else {
                    let x = rc4(&key, &Md5::digest([&PAD[..], id].concat()));
                    let x = (1..20u8).fold(x, |x, i| rc4(&key.iter().map(|b| b ^ i).collect::<Vec<_>>(), &x));
                    u.len() >= 16 && x[..16] == u[..16]
                };
                ok.then_some(key)
            };
            // The owner password decrypts /O to the user password.
            let owner = || {
                let key = rehash(Md5::digest(pad(&password)).to_vec(), len);
                let rounds = if r == 2 { 1 } else { 20u8 };
                let stored = o.get(..32)?.to_vec();
                let user = (0..rounds).rev().fold(stored, |x, i| rc4(&key.iter().map(|b| b ^ i).collect::<Vec<_>>(), &x));
                user_key(&user)
            };
            user_key(&pad(&password)).or_else(owner).ok_or(PASSWORD)?
        };
        Ok(Crypt { key, strings, streams, files, named, encrypt_metadata })
    }

    /// How a stream is encrypted.
    fn method_of(&self, dict: &Dict) -> Method {
        let first = |key: &str| match dict.raw(key) {
            Object::Array(a) => a.first().cloned().unwrap_or_default(),
            o => o.clone(),
        };
        match dict.raw("Type").name() {
            Some("XRef") => Method::None,
            _ if first("Filter").name() == Some("Crypt") => {
                let params = first("DecodeParms");
                let name = params.dict().and_then(|d| d.raw("Name").name()).unwrap_or("Identity");
                self.named.iter().find(|(n, _)| n == name).map_or(Method::None, |(_, method)| *method)
            }
            Some("Metadata") if !self.encrypt_metadata => Method::None,
            Some("EmbeddedFile") => self.files,
            _ => self.streams,
        }
    }

    /// The key for one object.
    fn key_for(&self, method: Method, num: u32, generation: u16) -> Vec<u8> {
        if method == Method::Aes256 {
            self.key.clone()
        } else {
            let mut h = Md5::new();
            h.update(&self.key);
            h.update(&num.to_le_bytes()[..3]);
            h.update(generation.to_le_bytes());
            if method == Method::Aes128 {
                h.update(b"sAlT");
            }
            h.finalize()[..(self.key.len() + 5).min(16)].to_vec()
        }
    }

    fn encrypt(&self, method: Method, num: u32, generation: u16, data: &[u8]) -> Vec<u8> {
        let key = self.key_for(method, num, generation);
        match method {
            Method::None => data.to_vec(),
            Method::Rc4 => rc4(&key, data),
            Method::Aes128 | Method::Aes256 => aes_encrypt(&key, num, data),
        }
    }

    /// `None` if the stream stays as it is.
    pub fn encrypt_stream(&self, num: u32, generation: u16, dict: &Dict, data: &[u8]) -> Option<Vec<u8>> {
        let method = self.method_of(dict);
        (method != Method::None).then(|| self.encrypt(method, num, generation, data))
    }

    pub fn encrypt_string(&self, num: u32, generation: u16, data: &[u8]) -> Vec<u8> {
        self.encrypt(self.strings, num, generation, data)
    }

    fn apply(&self, method: Method, num: u32, generation: u16, data: &[u8]) -> Vec<u8> {
        if method == Method::None {
            return data.to_vec();
        }
        let key = self.key_for(method, num, generation);
        if method == Method::Rc4 {
            return rc4(&key, data);
        }
        if data.len() < 32 {
            return Vec::new();
        }
        let mut out = aes_decrypt(&key, &data[..16], &data[16..]);
        if let Some(&pad @ 1..=16) = out.last() {
            out.truncate(out.len() - pad as usize);
        }
        out
    }

    /// `None` if the stream is not encrypted.
    pub fn stream(&self, num: u32, generation: u16, dict: &Dict, data: &[u8]) -> Option<Vec<u8>> {
        let method = self.method_of(dict);
        (method != Method::None).then(|| self.apply(method, num, generation, data))
    }

    /// Decrypts every string inside `object`.
    pub fn strings(&self, num: u32, generation: u16, object: Object) -> Object {
        let dict = |d: &Dict| Dict(d.0.iter().map(|(k, v)| (k.clone(), self.strings(num, generation, v.clone()))).collect());
        match object {
            Object::Str(s) => Object::Str(self.apply(self.strings, num, generation, &s).into()),
            Object::Array(a) => {
                Object::Array(a.iter().map(|o| self.strings(num, generation, o.clone())).collect::<Vec<_>>().into())
            }
            Object::Dict(d) => Object::Dict(dict(&d).into()),
            Object::Stream(s) => {
                Object::Stream(crate::object::Stream { dict: dict(&s.dict), data: s.data.clone() }.into())
            }
            other => other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords_are_prepared() {
        // The examples of RFC 4013, a decomposed letter, and a space that does not break.
        for (typed, meant) in [("I\u{AD}X", "IX"), ("user", "user"), ("\u{AA}", "a"), ("\u{2168}", "IX"), ("e\u{301}", "\u{E9}"), ("a\u{A0}b", "a b")] {
            assert_eq!(prepared(typed), meant);
        }
    }

    #[test]
    fn locks_open_with_their_password() {
        for password in ["a", "Gr\u{FC}n \u{1F331}(\\)", "\u{FB01}ne", &"x".repeat(127)] {
            let (crypt, dict) = Crypt::lock(password).unwrap();
            let opened = Crypt::new(&dict, &[], &Secret::Password(password.into())).ok().unwrap();
            assert_eq!(opened.key, crypt.key);
            assert_eq!(Crypt::new(&dict, &[], &Secret::Password("wrong".into())).err(), Some(PASSWORD));
            assert_eq!(Crypt::new(&dict, &[], &Secret::Password("".into())).err(), Some(PASSWORD));
            // What is allowed is there a second time, encrypted.
            let perms = aes_decrypt(&crypt.key, &[0; 16], dict.raw("Perms").str().unwrap());
            assert_eq!(perms[..12], *b"\xFC\xFF\xFF\xFF\xFF\xFF\xFF\xFFTadb");
        }
        // Nothing is the same twice.
        let [a, b] = [(); 2].map(|_| Crypt::lock("a").ok().unwrap());
        assert!(a.0.key != b.0.key && ["U", "UE", "O", "OE", "Perms"].iter().all(|k| a.1.raw(k).str() != b.1.raw(k).str()));
        let secret = a.0.encrypt_string(1, 0, b"secret");
        assert!(secret != a.0.encrypt_string(1, 0, b"secret") && a.0.apply(a.0.strings, 1, 0, &secret) == b"secret");
        assert!(Crypt::lock("").is_err() && Crypt::lock("\u{200B}").is_err() && Crypt::lock(&"x".repeat(128)).is_err());
    }
}
