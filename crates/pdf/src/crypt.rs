//! Standard security handler: opens files given the user or owner password.
use crate::object::{Dict, Object};
use aes::cipher::{BlockDecryptMut, BlockEncryptMut, KeyIvInit, block_padding::NoPadding};
use md5::{Digest, Md5};
use sha2::{Sha256, Sha384, Sha512};

const PAD: [u8; 32] = [
    0x28, 0xBF, 0x4E, 0x5E, 0x4E, 0x75, 0x8A, 0x41, 0x64, 0x00, 0x4E, 0x56, 0xFF, 0xFA, 0x01, 0x08, 0x2E, 0x2E, 0x00,
    0xB6, 0xD0, 0x68, 0x3E, 0x80, 0x2F, 0x0C, 0xA9, 0xFE, 0x64, 0x53, 0x69, 0x7A,
];

/// The error for a missing or wrong password.
pub const PASSWORD: &str = "password required";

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
    // Made from the key and the data, so it needs no random numbers yet can not be predicted from outside.
    let iv = &Sha256::digest([key, &num.to_le_bytes(), data].concat())[..16];
    let pad = 16 - data.len() % 16;
    let mut out = [iv, data, &vec![pad as u8; pad]].concat();
    let len = out.len() - 16;
    let buf = &mut out[16..];
    if key.len() == 32 {
        let cipher = cbc::Encryptor::<aes::Aes256>::new_from_slices(key, iv).expect("fixed sizes");
        cipher.encrypt_padded_mut::<NoPadding>(buf, len).expect("whole blocks");
    } else {
        let cipher = cbc::Encryptor::<aes::Aes128>::new_from_slices(key, iv).expect("fixed sizes");
        cipher.encrypt_padded_mut::<NoPadding>(buf, len).expect("whole blocks");
    }
    out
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
    /// `dict` must have its values resolved.
    pub fn new(dict: &Dict, id: &[u8], password: &str) -> Result<Crypt, &'static str> {
        let int = |k: &str, d| dict.raw(k).int().unwrap_or(d);
        let (v, r) = (int("V", 0), int("R", 2));
        let bytes = |k: &str| dict.raw(k).str().unwrap_or_default().to_vec();
        let (o, u) = (bytes("O"), bytes("U"));
        let encrypt_metadata = dict.raw("EncryptMetadata").bool().unwrap_or(true);
        if dict.raw("Filter").name().is_some_and(|f| f != "Standard") {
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

        let key = if r >= 5 {
            let ue = bytes("UE");
            if u.len() < 48 || ue.len() < 32 {
                return Err("the file is damaged");
            }
            let password = &password.as_bytes()[..password.len().min(127)];
            let hash = |salt: &[u8], user: &[u8]| {
                if r == 5 { Sha256::digest([password, salt, user].concat()).to_vec() } else { hash_r6(password, salt, user) }
            };
            let oe = bytes("OE");
            if hash(&u[32..40], &[]) == u[..32] {
                aes_decrypt(&hash(&u[40..48], &[]), &[0; 16], &ue[..32])
            } else if o.len() >= 48 && oe.len() >= 32 && hash(&o[32..40], &u[..48]) == o[..32] {
                aes_decrypt(&hash(&o[40..48], &u[..48]), &[0; 16], &oe[..32])
            } else {
                return Err(PASSWORD);
            }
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
