//! Standard security handler: opens files whose user password is empty.
use crate::object::{Dict, Object};
use aes::cipher::{BlockDecryptMut, BlockEncryptMut, KeyIvInit, block_padding::NoPadding};
use md5::{Digest, Md5};
use sha2::{Sha256, Sha384, Sha512};

const PAD: [u8; 32] = [
    0x28, 0xBF, 0x4E, 0x5E, 0x4E, 0x75, 0x8A, 0x41, 0x64, 0x00, 0x4E, 0x56, 0xFF, 0xFA, 0x01, 0x08, 0x2E, 0x2E, 0x00,
    0xB6, 0xD0, 0x68, 0x3E, 0x80, 0x2F, 0x0C, 0xA9, 0xFE, 0x64, 0x53, 0x69, 0x7A,
];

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
    pub encrypt_metadata: bool,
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

/// The revision 6 hash (ISO 32000-2, algorithm 2.B) for an empty password.
fn hash_r6(salt: &[u8]) -> Vec<u8> {
    let mut k = Sha256::digest(salt).to_vec();
    let mut round = 0;
    loop {
        let mut block = k.repeat(64);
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
    /// `dict` must have its values resolved. Returns `None` if a password is needed.
    pub fn new(dict: &Dict, id: &[u8]) -> Result<Crypt, &'static str> {
        let int = |k: &str, d| dict.raw(k).int().unwrap_or(d);
        let (v, r) = (int("V", 0), int("R", 2));
        let bytes = |k: &str| dict.raw(k).str().unwrap_or_default().to_vec();
        let (o, u) = (bytes("O"), bytes("U"));
        let encrypt_metadata = dict.raw("EncryptMetadata").bool().unwrap_or(true);
        if dict.raw("Filter").name().is_some_and(|f| f != "Standard") {
            return Err("unsupported security handler");
        }
        let method = |which: &str| {
            let name = dict.raw(which).name().unwrap_or("Identity");
            let filter = dict.raw("CF").dict().map(|d| d.raw(name).clone()).unwrap_or_default();
            match filter.dict().and_then(|d| d.raw("CFM").name().map(str::to_string)).as_deref() {
                Some("V2") => Method::Rc4,
                Some("AESV2") => Method::Aes128,
                Some("AESV3") => Method::Aes256,
                _ => Method::None,
            }
        };
        let (strings, streams) = if v >= 4 { (method("StrF"), method("StmF")) } else { (Method::Rc4, Method::Rc4) };

        let key = if r >= 5 {
            let ue = bytes("UE");
            if u.len() < 48 || ue.len() < 32 {
                return Err("damaged encryption dictionary");
            }
            let hash = |salt: &[u8]| if r == 5 { Sha256::digest(salt).to_vec() } else { hash_r6(salt) };
            if hash(&u[32..40]) != u[..32] {
                return Err("password required");
            }
            aes_decrypt(&hash(&u[40..48]), &[0; 16], &ue[..32])
        } else {
            let len = if r == 2 { 5 } else { (int("Length", 40) / 8).clamp(5, 16) as usize };
            // Version 4 files always use 128 bit keys, whatever /Length says.
            let len = if v == 4 { 16 } else { len };
            let mut h = Md5::new();
            h.update(PAD);
            h.update(&o[..o.len().min(32)]);
            h.update((int("P", 0) as i32).to_le_bytes());
            h.update(id);
            if r >= 4 && !encrypt_metadata {
                h.update([255; 4]);
            }
            let mut key = h.finalize().to_vec();
            if r >= 3 {
                for _ in 0..50 {
                    key = Md5::digest(&key[..len]).to_vec();
                }
            }
            key.truncate(len);
            let ok = if r == 2 {
                rc4(&key, &PAD) == u
            } else {
                let mut h = Md5::new();
                h.update(PAD);
                h.update(id);
                let mut x = rc4(&key, &h.finalize());
                for i in 1..20u8 {
                    x = rc4(&key.iter().map(|b| b ^ i).collect::<Vec<_>>(), &x);
                }
                u.len() >= 16 && x[..16] == u[..16]
            };
            if !ok {
                return Err("password required");
            }
            key
        };
        Ok(Crypt { key, strings, streams, encrypt_metadata })
    }

    fn apply(&self, method: Method, num: u32, generation: u16, data: &[u8]) -> Vec<u8> {
        if method == Method::None {
            return data.to_vec();
        }
        let key = if method == Method::Aes256 {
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
        };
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

    pub fn stream(&self, num: u32, generation: u16, data: &[u8]) -> Vec<u8> {
        self.apply(self.streams, num, generation, data)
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
