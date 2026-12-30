//! Envelopes: data that only the owners of some certificates can read, in the format CMS (RFC 5652).
use crate::der::{INTEGER, OCTETS, OID, Reader, SEQUENCE, SET, Value};
use crate::{DATA, Error, Identity, Key, SHA1, SHA256, SHA384, SHA512, other};
use cbc::cipher::block_padding::Pkcs7;
use cbc::cipher::{BlockModeDecrypt, InnerIvInit, KeyIvInit};
use rsa::{Oaep, Pkcs1v15Encrypt};
use sha1::Sha1;
use sha2::{Sha256, Sha384, Sha512};
use x509_cert::Certificate;
use x509_cert::der::{Decode, Encode};

const ENVELOPED_DATA: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x07, 0x03];
const RSA: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x01];
const RSA_OAEP: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x07];
const AES128: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, 0x02];
const AES192: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, 0x16];
const AES256: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, 0x2A];
const DES3: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x03, 0x07];
const RC2: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x03, 0x02];

/// What an envelope is made of, as far as it matters here.
struct Envelope<'a> {
    recipients: Vec<Value<'a>>,
    cipher: &'a [u8],
    /// The initialisation vector and what else the cipher needs.
    about: Value<'a>,
    content: Vec<u8>,
}

fn read(envelope: &[u8]) -> Option<Envelope<'_>> {
    let mut outer = Reader(envelope).take(SEQUENCE)?.inside();
    if outer.take(OID)?.content != ENVELOPED_DATA {
        return None;
    }
    let mut inner = outer.take(0xA0)?.inside().take(SEQUENCE)?.inside();
    inner.take(INTEGER)?;
    inner.take(0xA0);
    let (mut all, mut recipients) = (inner.take(SET)?.inside(), vec![]);
    while let Some(one) = all.next() {
        recipients.push(one);
    }
    let mut locked = inner.take(SEQUENCE)?.inside();
    if locked.take(OID)?.content != DATA {
        return None;
    }
    let mut algorithm = locked.take(SEQUENCE)?.inside();
    let cipher = algorithm.take(OID)?.content;
    let about = algorithm.next()?;
    let content = locked.next().filter(|c| c.tag & 0xDF == 0x80)?.octets();
    Some(Envelope { recipients, cipher, about, content })
}

/// The content without its lock and padding.
fn unlock(envelope: &Envelope, key: &[u8]) -> Option<Vec<u8>> {
    fn of<C: KeyIvInit + BlockModeDecrypt>(key: &[u8], iv: &[u8], content: &[u8]) -> Option<Vec<u8>> {
        C::new_from_slices(key, iv).ok()?.decrypt_padded_vec::<Pkcs7>(content).ok()
    }
    let (iv, content) = (envelope.about.content, &envelope.content[..]);
    match envelope.cipher {
        AES128 => of::<cbc::Decryptor<aes::Aes128>>(key, iv, content),
        AES192 => of::<cbc::Decryptor<aes::Aes192>>(key, iv, content),
        AES256 => of::<cbc::Decryptor<aes::Aes256>>(key, iv, content),
        DES3 => of::<cbc::Decryptor<des::TdesEde3>>(key, iv, content),
        RC2 => {
            let mut about = envelope.about.inside();
            let version = about.take(INTEGER)?.content.iter().fold(0usize, |n, b| n << 8 | *b as usize);
            let bits = match version {
                160 => 40,
                120 => 64,
                58 => 128,
                n if (256..=1024).contains(&n) => n,
                _ => return None,
            };
            if key.is_empty() || key.len() > 128 {
                return None;
            }
            let cipher = rc2::Rc2::new_with_eff_key_len(key, bits);
            cbc::Decryptor::inner_iv_slice_init(cipher, about.take(OCTETS)?.content).ok()?.decrypt_padded_vec::<Pkcs7>(content).ok()
        }
        _ => None,
    }
}

impl Identity {
    /// What is in an envelope for this certificate. None if it is for others.
    pub fn open_envelope(&self, envelope: &[u8]) -> Result<Option<Vec<u8>>, Error> {
        let Key::Rsa(private) = &self.key else { return Err(other("only certificates with an RSA key can open files so far")) };
        let envelope = read(envelope).ok_or_else(|| other("the lock is damaged"))?;
        let own = Certificate::from_der(&self.certificates[0]).map_err(other)?;
        let (issuer, serial) = (own.tbs_certificate().issuer().to_der().map_err(other)?, own.tbs_certificate().serial_number().as_bytes());
        for recipient in envelope.recipients.iter().filter(|r| r.tag == SEQUENCE) {
            let mut parts = recipient.inside();
            let (Some(_), Some(whose)) = (parts.take(INTEGER), parts.next()) else { continue };
            if whose.tag == SEQUENCE {
                let mut whose = whose.inside();
                let same = whose.next().is_some_and(|i| i.all == issuer) && whose.take(INTEGER).is_some_and(|s| s.content == serial);
                if !same {
                    continue;
                }
            }
            let (Some(algorithm), Some(locked)) = (parts.take(SEQUENCE), parts.take(OCTETS)) else { continue };
            let mut algorithm = algorithm.inside();
            let key = match algorithm.take(OID).map(|o| o.content) {
                Some(RSA) => private.decrypt(Pkcs1v15Encrypt, locked.content),
                Some(RSA_OAEP) => {
                    // The digest, which is SHA-1 if none is named. The rest says the same once more in all that is in use.
                    let named = algorithm.take(SEQUENCE).and_then(|a| a.inside().take(0xA0)).and_then(|a| a.inside().take(SEQUENCE));
                    match named.and_then(|a| a.inside().take(OID)).map_or(SHA1, |o| o.content) {
                        SHA1 => private.decrypt(Oaep::<Sha1>::new(), locked.content),
                        SHA256 => private.decrypt(Oaep::<Sha256>::new(), locked.content),
                        SHA384 => private.decrypt(Oaep::<Sha384>::new(), locked.content),
                        SHA512 => private.decrypt(Oaep::<Sha512>::new(), locked.content),
                        _ => continue,
                    }
                }
                _ => continue,
            };
            // Without a name it was only worth a try.
            if let Some(content) = key.ok().and_then(|key| unlock(&envelope, &key)) {
                return Ok(Some(content));
            }
        }
        Ok(None)
    }
}
