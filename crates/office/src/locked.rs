//! Office files with a password. These are files of an older kind, with a small file system, that hold the real file encrypted.
use crate::package::{Xml, parse};
use crate::{Error, Result};
use aes::cipher::{BlockDecrypt, BlockDecryptMut, KeyInit, KeyIvInit, block_padding::NoPadding, generic_array::GenericArray};
use sha1::{Digest, Sha1};
use sha2::{Sha256, Sha384, Sha512};

const MAGIC: &[u8] = b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1";
/// Marks the end of a chain of sectors.
const END: u32 = 0xFFFF_FFFA;
/// Hashing more often than this would only be there to keep someone busy.
const MOST_SPINS: u32 = 10_000_000;

pub fn is_locked(data: &[u8]) -> bool {
    let name: Vec<u8> = "EncryptedPackage".encode_utf16().flat_map(u16::to_le_bytes).collect();
    data.starts_with(MAGIC) && data.windows(name.len()).any(|w| w == name)
}

fn number(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

/// The file system of old office files.
struct Files<'a> {
    data: &'a [u8],
    sector: usize,
    /// Which sector comes after each.
    next: Vec<u32>,
    /// The same for the small ones, which are inside of a file of their own.
    small_next: Vec<u32>,
    small: Vec<u8>,
    directory: Vec<u8>,
}

impl<'a> Files<'a> {
    fn open(data: &'a [u8]) -> Option<Files<'a>> {
        let sector = match data.get(30)? {
            9 => 512,
            12 => 4096,
            _ => return None,
        };
        let mut files = Files { data, sector, next: vec![], small_next: vec![], small: vec![], directory: vec![] };
        // The list of the sectors with the table starts in the header, and can go on elsewhere.
        let mut tables: Vec<u32> = (0..109).filter_map(|i| number(data, 76 + i * 4)).collect();
        let mut more = number(data, 68)?;
        for _ in 0..data.len() / sector {
            let Some(list) = files.at(more).filter(|_| more < END) else { break };
            tables.extend(list[..sector - 4].chunks_exact(4).filter_map(|c| number(c, 0)));
            more = number(list, sector - 4)?;
        }
        // Each sector has a place of its own, so there can not be more of them than fit.
        for table in tables.into_iter().filter(|t| *t < END).take(data.len() / sector) {
            let entries: Vec<u32> = files.at(table)?.chunks_exact(4).filter_map(|c| number(c, 0)).collect();
            files.next.extend(entries);
        }
        files.directory = files.chain(number(data, 48)?);
        files.small_next = files.chain(number(data, 60)?).chunks_exact(4).filter_map(|c| number(c, 0)).collect();
        // The first entry is for the file with the small sectors.
        files.small = files.chain(number(&files.directory, 116)?);
        Some(files)
    }

    fn at(&self, sector: u32) -> Option<&'a [u8]> {
        let start = (sector as usize).checked_add(1)?.checked_mul(self.sector)?;
        self.data.get(start..start.checked_add(self.sector)?)
    }

    fn chain(&self, mut sector: u32) -> Vec<u8> {
        let mut out = vec![];
        // A damaged one can go around in a circle.
        for _ in 0..=self.next.len().min(self.data.len() / self.sector) {
            let Some(part) = self.at(sector).filter(|_| sector < END) else { break };
            out.extend(part);
            sector = self.next.get(sector as usize).copied().unwrap_or(END);
        }
        out
    }

    fn read(&self, name: &str) -> Option<Vec<u8>> {
        let name: Vec<u8> = name.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        let entry = self.directory.chunks_exact(128).find(|e| e.starts_with(&name))?;
        let (mut sector, size) = (number(entry, 116)?, number(entry, 120)? as usize);
        let mut out = vec![];
        if size >= number(self.data, 56)? as usize {
            out = self.chain(sector);
        } else {
            for _ in 0..=self.small_next.len() {
                let start = sector as usize * 64;
                let Some(part) = self.small.get(start..start + 64).filter(|_| sector < END) else { break };
                out.extend(part);
                sector = self.small_next.get(sector as usize).copied().unwrap_or(END);
            }
        }
        out.truncate(size);
        Some(out)
    }
}

#[derive(Clone, Copy)]
enum Hash {
    Sha1,
    Sha256,
    Sha384,
    Sha512,
}

impl Hash {
    fn named(name: &str) -> Option<Hash> {
        Some(match name {
            "SHA1" | "SHA-1" => Hash::Sha1,
            "SHA256" | "SHA-256" => Hash::Sha256,
            "SHA384" | "SHA-384" => Hash::Sha384,
            "SHA512" | "SHA-512" => Hash::Sha512,
            _ => return None,
        })
    }

    fn of(self, parts: &[&[u8]]) -> Vec<u8> {
        fn run<D: Digest>(parts: &[&[u8]]) -> Vec<u8> {
            let mut digest = D::new();
            parts.iter().for_each(|p| digest.update(p));
            digest.finalize().to_vec()
        }
        match self {
            Hash::Sha1 => run::<Sha1>(parts),
            Hash::Sha256 => run::<Sha256>(parts),
            Hash::Sha384 => run::<Sha384>(parts),
            Hash::Sha512 => run::<Sha512>(parts),
        }
    }

    /// Slow on purpose, against trying many passwords.
    fn of_password(self, salt: &[u8], password: &str, spins: u32) -> Vec<u8> {
        let password: Vec<u8> = password.encode_utf16().flat_map(u16::to_le_bytes).collect();
        (0..spins).fold(self.of(&[salt, &password]), |hash, i| self.of(&[&i.to_le_bytes(), &hash]))
    }
}

/// Decrypts whole blocks, and leaves out what is left at the end.
fn decrypt(key: &[u8], iv: &[u8], data: &[u8]) -> Option<Vec<u8>> {
    let mut out = data[..data.len() / 16 * 16].to_vec();
    let whole = match key.len() {
        16 => cbc::Decryptor::<aes::Aes128>::new_from_slices(key, iv).ok()?.decrypt_padded_mut::<NoPadding>(&mut out).is_ok(),
        24 => cbc::Decryptor::<aes::Aes192>::new_from_slices(key, iv).ok()?.decrypt_padded_mut::<NoPadding>(&mut out).is_ok(),
        32 => cbc::Decryptor::<aes::Aes256>::new_from_slices(key, iv).ok()?.decrypt_padded_mut::<NoPadding>(&mut out).is_ok(),
        _ => false,
    };
    whole.then_some(out)
}

/// The same with each block by itself, as the older way does it.
fn decrypt_plain(key: &[u8], data: &[u8]) -> Option<Vec<u8>> {
    let mut out = data[..data.len() / 16 * 16].to_vec();
    let blocks = out.chunks_exact_mut(16).map(GenericArray::from_mut_slice);
    match key.len() {
        16 => aes::Aes128::new_from_slice(key).ok().map(|c| blocks.for_each(|b| c.decrypt_block(b)))?,
        24 => aes::Aes192::new_from_slice(key).ok().map(|c| blocks.for_each(|b| c.decrypt_block(b)))?,
        32 => aes::Aes256::new_from_slice(key).ok().map(|c| blocks.for_each(|b| c.decrypt_block(b)))?,
        _ => return None,
    }
    Some(out)
}

fn base64(text: &str) -> Vec<u8> {
    let digit = |b: u8| match b {
        b'A'..=b'Z' => Some(b - b'A'),
        b'a'..=b'z' => Some(b - b'a' + 26),
        b'0'..=b'9' => Some(b - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    };
    let digits: Vec<u8> = text.bytes().filter_map(digit).collect();
    let group = |c: &[u8]| {
        let v = c.iter().fold(0u32, |v, d| v << 6 | *d as u32) << (6 * (4 - c.len()));
        v.to_be_bytes()[1..c.len().max(1)].to_vec()
    };
    digits.chunks(4).flat_map(group).collect()
}

/// As long as wanted: cut off, or filled up.
fn fit(mut data: Vec<u8>, size: usize) -> Vec<u8> {
    data.resize(size, 0x36);
    data
}

/// The file inside of a locked one, or none if the password is wrong.
pub fn unlock(data: &[u8], password: &str) -> Result<Option<Vec<u8>>> {
    let damaged = || Error("the file is damaged".into());
    let files = Files::open(data).ok_or_else(damaged)?;
    let (info, package) = (files.read("EncryptionInfo").ok_or_else(damaged)?, files.read("EncryptedPackage").ok_or_else(damaged)?);
    let size = number(&package, 0).ok_or_else(damaged)? as usize;
    let content = package.get(8..).ok_or_else(damaged)?;
    let version = number(&info, 0).ok_or_else(damaged)?;
    let mut out = match (version & 0xFFFF, version >> 16) {
        (4, 4) => unlock_agile(info.get(8..).ok_or_else(damaged)?, content, password)?,
        (2..=4, 2) => unlock_standard(&info, content, password)?,
        _ => return Err(Error("it is locked in a way that PDFrond can't open".into())),
    };
    if let Some(out) = &mut out {
        out.truncate(size);
    }
    Ok(out)
}

/// The way of Office 2010 and later.
fn unlock_agile(info: &[u8], content: &[u8], password: &str) -> Result<Option<Vec<u8>>> {
    let text = String::from_utf8_lossy(info);
    let xml = parse(text.trim_end_matches('\0'))?;
    let unknown = || Error("it is locked in a way that PDFrond can't open".into());
    let read = || {
        let root = xml.root_element();
        let about = root.child("keyData")?;
        let lock = root.descendants().find(|n| n.is("encryptedKey"))?;
        let known = [about, lock].iter().all(|n| n.attr("cipherAlgorithm") == Some("AES") && n.attr("cipherChaining") == Some("ChainingModeCBC"));
        let hashes = (Hash::named(about.attr("hashAlgorithm")?)?, Hash::named(lock.attr("hashAlgorithm")?)?);
        known.then_some((about, lock, hashes))
    };
    let (about, lock, (hash, lock_hash)) = read().ok_or_else(unknown)?;
    let bytes = |name: &str| lock.attr(name).map(base64).ok_or_else(unknown);
    let spins = lock.attr("spinCount").and_then(|v| v.parse().ok()).filter(|v| *v <= MOST_SPINS).ok_or_else(unknown)?;
    let key_size = lock.attr("keyBits").and_then(|v| v.parse::<usize>().ok()).filter(|v| *v <= 256).ok_or_else(unknown)? / 8;
    let salt = bytes("saltValue")?;
    let base = lock_hash.of_password(&salt, password, spins);
    let iv = fit(salt, 16);
    let open = |block: [u8; 8], data: Vec<u8>| decrypt(&fit(lock_hash.of(&[&base, &block]), key_size), &iv, &data).ok_or_else(unknown);
    let input = open([0xFE, 0xA7, 0xD2, 0x76, 0x3B, 0x4B, 0x9E, 0x79], bytes("encryptedVerifierHashInput")?)?;
    let value = open([0xD7, 0xAA, 0x0F, 0x6D, 0x30, 0x61, 0x34, 0x4E], bytes("encryptedVerifierHashValue")?)?;
    let right = lock_hash.of(&[&input]);
    if !value.starts_with(&right) {
        return Ok(None);
    }
    let mut key = open([0x14, 0x6E, 0x0B, 0xE7, 0xAB, 0xAC, 0xD0, 0xD6], bytes("encryptedKeyValue")?)?;
    key.truncate(about.attr("keyBits").and_then(|v| v.parse::<usize>().ok()).unwrap_or(256) / 8);
    let salt = about.attr("saltValue").map(base64).ok_or_else(unknown)?;
    let mut out = Vec::with_capacity(content.len());
    for (i, part) in content.chunks(4096).enumerate() {
        let iv = fit(hash.of(&[&salt, &(i as u32).to_le_bytes()]), 16);
        out.extend(decrypt(&key, &iv, part).ok_or_else(unknown)?);
    }
    Ok(Some(out))
}

/// The way of Office 2007.
fn unlock_standard(info: &[u8], content: &[u8], password: &str) -> Result<Option<Vec<u8>>> {
    let read = || {
        let bits = number(info, 12 + 16)? as usize;
        let check = info.get(12 + number(info, 8)? as usize..)?;
        Some((bits / 8, check.get(4..20)?, check.get(20..36)?, check.get(40..72)?))
    };
    let (key_size, salt, input, value) = read().ok_or(Error("the file is damaged".into()))?;
    let hash = Hash::Sha1.of(&[&Hash::Sha1.of_password(salt, password, 50_000), &[0; 4]]);
    let half = |with: u8| {
        let mut block = [with; 64];
        block.iter_mut().zip(&hash).for_each(|(b, h)| *b ^= h);
        Hash::Sha1.of(&[&block])
    };
    let key = [half(0x36), half(0x5C)].concat();
    let unknown = || Error("it is locked in a way that PDFrond can't open".into());
    let key = key.get(..key_size).ok_or_else(unknown)?;
    let (input, value) = (decrypt_plain(key, input).ok_or_else(unknown)?, decrypt_plain(key, value).ok_or_else(unknown)?);
    if !value.starts_with(&Hash::Sha1.of(&[&input])) {
        return Ok(None);
    }
    decrypt_plain(key, content).map(Some).ok_or_else(unknown)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_reads() {
        assert_eq!((base64("TWFu"), base64("TWE="), base64("TQ==")), (b"Man".to_vec(), b"Ma".to_vec(), b"M".to_vec()));
    }

    /// One is locked in the old way and one in the new. Does nothing without the corpus.
    #[test]
    fn opens_real_files() {
        for word in ["pass", "solrcell"] {
            let path = format!("{}/../../corpus/docx/bug53475-password-is-{word}.docx", env!("CARGO_MANIFEST_DIR"));
            let Ok(data) = std::fs::read(path) else { return };
            assert!(is_locked(&data));
            assert_eq!(unlock(&data, "wrong"), Ok(None));
            let file = unlock(&data, word).unwrap().unwrap();
            assert_eq!(crate::kind(&file), Some(crate::Kind::Word), "{word}");
            assert!(crate::to_pdf(&file, &[]).is_ok());
            // Cut off or changed anywhere, it must not panic.
            for at in (0..data.len()).step_by(997) {
                let _ = Files::open(&data[..at]).map(|f| f.read("EncryptedPackage"));
                let mut changed = data.clone();
                changed[at] ^= 0x55;
                let _ = Files::open(&changed).map(|f| (f.read("EncryptionInfo"), f.read("EncryptedPackage")));
            }
        }
    }
}
