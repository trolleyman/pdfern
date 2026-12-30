//! Signing with a certificate, checking such signatures, and opening what is locked for one. The signatures are in the format CMS, as PDF files have them.
mod der;
mod envelope;

use der::{INTEGER, OCTETS, OID, Reader, SEQUENCE, SET, group, set, value};
use p12_keystore::Pkcs12Archive;
use rsa::pkcs8::{DecodePrivateKey, DecodePublicKey};
use rsa::signature::hazmat::{PrehashSigner, PrehashVerifier};
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha384, Sha512};
use x509_cert::Certificate;
use x509_cert::der::{Decode, Encode};

const DATA: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x07, 0x01];
const SIGNED_DATA: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x07, 0x02];
const CONTENT_TYPE: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x03];
const MESSAGE_DIGEST: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x04];
const SIGNING_CERTIFICATE: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x02, 0x2F];
const SIGNING_CERTIFICATE_1: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x02, 0x0C];
const SHA1: &[u8] = &[0x2B, 0x0E, 0x03, 0x02, 0x1A];
const SHA256: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01];
const SHA384: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x02];
const SHA512: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x03];
const RSA_SHA256: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x0B];
const RSA_PSS: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x0A];
const ECDSA_SHA256: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x02];
const ECDSA_SHA384: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x03];

#[derive(Debug, PartialEq)]
pub enum Error {
    /// The password of the file is wrong or missing.
    Password,
    Other(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Error::Password => write!(f, "the password is wrong"),
            Error::Other(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for Error {}

fn other(e: impl std::fmt::Display) -> Error {
    Error::Other(e.to_string())
}

enum Key {
    Rsa(rsa::PrivateKey),
    P256(p256::ecdsa::SigningKey),
    P384(p384::ecdsa::SigningKey),
}

impl Key {
    fn read(key: &[u8]) -> Option<Key> {
        if let Ok(key) = rsa::PrivateKey::from_pkcs8_der(key) {
            return Some(Key::Rsa(key));
        }
        if let Ok(key) = p256::ecdsa::SigningKey::from_pkcs8_der(key) {
            return Some(Key::P256(key));
        }
        p384::ecdsa::SigningKey::from_pkcs8_der(key).ok().map(Key::P384)
    }

    /// The public part, as certificates have it.
    fn public(&self) -> Option<Vec<u8>> {
        use rsa::pkcs8::EncodePublicKey;
        Some(match self {
            Key::Rsa(key) => key.to_public_key().to_public_key_der().ok()?.into_vec(),
            Key::P256(key) => key.verifying_key().to_public_key_der().ok()?.into_vec(),
            Key::P384(key) => key.verifying_key().to_public_key_der().ok()?.into_vec(),
        })
    }
}

/// A certificate with its private key, from a file.
pub struct Identity {
    key: Key,
    /// Its own first, then those that vouch for it.
    certificates: Vec<Vec<u8>>,
    pub name: String,
    pub issuer: String,
    /// As seconds since 1970.
    pub valid: (u64, u64),
}

/// The name in a certificate that people know: of the person, or else of the organisation.
fn common_name(name: &x509_cert::name::Name) -> String {
    let find = |kind: &[u8]| {
        let all = name.to_der().ok()?;
        let mut parts = Reader(&all).take(SEQUENCE)?.inside();
        while let Some(part) = parts.next() {
            let mut pairs = part.inside();
            while let Some(pair) = pairs.take(SEQUENCE) {
                let mut pair = pair.inside();
                if pair.take(OID)?.content == kind {
                    return Some(plain(&text_of(&pair.next()?))).filter(|t| !t.is_empty());
                }
            }
        }
        None
    };
    const COMMON: &[u8] = &[0x55, 0x04, 0x03];
    const ORGANISATION: &[u8] = &[0x55, 0x04, 0x0A];
    const EMAIL: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x01];
    find(COMMON).or_else(|| find(ORGANISATION)).or_else(|| find(EMAIL)).unwrap_or_else(|| "someone without a name".into())
}

/// Text in one of the ways that certificates have it.
fn text_of(value: &der::Value) -> String {
    match value.tag {
        // Two bytes for each letter.
        0x1E => {
            let units: Vec<u16> = value.content.chunks_exact(2).map(|b| u16::from_be_bytes([b[0], b[1]])).collect();
            String::from_utf16_lossy(&units)
        }
        0x14 if std::str::from_utf8(value.content).is_err() => value.content.iter().map(|b| *b as char).collect(),
        _ => String::from_utf8_lossy(value.content).into_owned(),
    }
}

/// Without what could make a name look like something else: line breaks, unseen letters, and changes of direction.
fn plain(text: &str) -> String {
    let unseen = |c: &char| {
        c.is_control() || matches!(*c as u32, 0xAD | 0x61C | 0x180E | 0x200B..=0x200F | 0x2028..=0x202E | 0x2060..=0x206F | 0xFEFF | 0xFFF9..=0xFFFB | 0xE0000..=0xE0FFF)
    };
    let text: String = text.chars().filter(|c| !unseen(c)).collect();
    let text = text.trim();
    if text.chars().count() > 64 { text.chars().take(61).collect::<String>() + "..." } else { text.to_string() }
}

impl Identity {
    /// From a file ending in `.p12` or `.pfx`.
    pub fn open(file: &[u8], password: &str) -> Result<Identity, Error> {
        let store = Pkcs12Archive::from_pkcs12(file, password).map_err(|e| {
            let text = e.to_string();
            let lower = text.to_lowercase();
            // A wrong password shows in different ways.
            if ["password", "mac", "decrypt", "padding"].iter().any(|w| lower.contains(w)) { Error::Password } else { Error::Other(text) }
        })?;
        if store.keys.is_empty() {
            return Err(other("there is no private key in this file"));
        }
        let all: Vec<&[u8]> = store.certs.iter().map(|c| c.cert.as_der()).collect();
        // What the file says about which belong together can be missing or wrong, so the keys themselves decide.
        let mut problem = "there is no certificate for the private key in this file";
        let mut found = None;
        for bag in &store.keys {
            let Some(key) = Key::read(bag.key.as_der()) else {
                problem = "this kind of key is not supported";
                continue;
            };
            let public = key.public();
            let fits = |c: &&&[u8]| {
                Certificate::from_der(c).ok().and_then(|c| c.tbs_certificate().subject_public_key_info().to_der().ok()).as_ref() == public.as_ref()
            };
            if let Some(own) = all.iter().find(fits) {
                found = Some((key, own.to_vec()));
                break;
            }
        }
        let (key, own) = found.ok_or_else(|| other(problem))?;
        // Then each that vouches for the one before.
        let mut certificates = vec![own.clone()];
        while certificates.len() < 16 {
            let last = Certificate::from_der(&certificates[certificates.len() - 1]).map_err(other)?;
            let issuer = last.tbs_certificate().issuer().clone();
            let next = all.iter().find(|c| {
                Certificate::from_der(c).is_ok_and(|c| *c.tbs_certificate().subject() == issuer) && !certificates.iter().any(|o| o == *c)
            });
            let Some(next) = next else { break };
            certificates.push(next.to_vec());
        }
        let own = Certificate::from_der(&own).map_err(other)?;
        let about = own.tbs_certificate();
        let time = |t: &x509_cert::time::Time| t.to_unix_duration().as_secs();
        Ok(Identity {
            key,
            name: common_name(about.subject()),
            issuer: common_name(about.issuer()),
            valid: (time(&about.validity().not_before), time(&about.validity().not_after)),
            certificates,
        })
    }

    /// The signature of some data.
    pub fn sign(&self, data: &[&[u8]]) -> Result<Vec<u8>, Error> {
        let own = Certificate::from_der(&self.certificates[0]).map_err(other)?;
        let about = own.tbs_certificate();
        let oid = |bytes: &[u8]| value(OID, bytes);
        let kind = if matches!(self.key, Key::P384(_)) { SHA384 } else { SHA256 };
        let hash = |data: &[&[u8]]| digest(kind, data).ok_or_else(|| other("unknown digest"));
        let attribute = |kind: &[u8], content: &[u8]| group(SEQUENCE, &[&oid(kind), &value(SET, content)]);
        // Says which certificate is meant, so that no other one with the same key can take its place.
        let meant = value(OCTETS, &Sha256::digest(&self.certificates[0]));
        let meant = group(SEQUENCE, &[&group(SEQUENCE, &[&group(SEQUENCE, &[&meant])])]);
        let attributes = vec![
            attribute(CONTENT_TYPE, &oid(DATA)),
            attribute(MESSAGE_DIGEST, &value(OCTETS, &hash(data)?)),
            attribute(SIGNING_CERTIFICATE, &meant),
        ];
        // They are signed as a set, but written with another tag.
        let signed = hash(&[&set(SET, attributes.clone())])?;
        let (algorithm, signature) = match &self.key {
            Key::Rsa(key) => {
                let null = [0x05, 0x00];
                let signature = key.sign(rsa::Pkcs1v15Sign::new::<Sha256>(), &signed).map_err(other)?;
                (group(SEQUENCE, &[&oid(RSA_SHA256), &null]), signature)
            }
            Key::P256(key) => {
                let signature: p256::ecdsa::Signature = key.sign_prehash(&signed).map_err(other)?;
                (group(SEQUENCE, &[&oid(ECDSA_SHA256)]), signature.to_der().as_bytes().to_vec())
            }
            Key::P384(key) => {
                let signature: p384::ecdsa::Signature = key.sign_prehash(&signed).map_err(other)?;
                (group(SEQUENCE, &[&oid(ECDSA_SHA384)]), signature.to_der().as_bytes().to_vec())
            }
        };
        let digest_kind = group(SEQUENCE, &[&oid(kind)]);
        let one = value(INTEGER, &[1]);
        let serial = value(INTEGER, about.serial_number().as_bytes());
        let whose = group(SEQUENCE, &[&about.issuer().to_der().map_err(other)?, &serial]);
        let signer = group(SEQUENCE, &[&one, &whose, &digest_kind, &set(0xA0, attributes), &algorithm, &value(OCTETS, &signature)]);
        let content = group(SEQUENCE, &[&value(OID, DATA)]);
        let certificates = set(0xA0, self.certificates.clone());
        let signed = group(SEQUENCE, &[&one, &value(SET, &digest_kind), &content, &certificates, &value(SET, &signer)]);
        Ok(group(SEQUENCE, &[&value(OID, SIGNED_DATA), &value(0xA0, &signed)]))
    }
}

/// Whether signed data is as it was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Intact,
    /// It is not the data that was signed.
    Changed,
    /// The signature itself was not made with the key of the certificate.
    Forged,
    /// This kind of signature is not known.
    Unknown,
}

/// What a signature says.
#[derive(Clone, Debug, PartialEq)]
pub struct Checked {
    /// The name in the certificate. Whether to trust it is another question.
    pub name: String,
    pub issuer: String,
    /// The person vouches for themself.
    pub self_signed: bool,
    pub verdict: Verdict,
}

fn digest(kind: &[u8], data: &[&[u8]]) -> Option<Vec<u8>> {
    fn of<D: Digest>(data: &[&[u8]]) -> Vec<u8> {
        let mut digest = D::new();
        data.iter().for_each(|d| digest.update(d));
        digest.finalize().to_vec()
    }
    Some(match kind {
        SHA1 => of::<Sha1>(data),
        SHA256 => of::<Sha256>(data),
        SHA384 => of::<Sha384>(data),
        SHA512 => of::<Sha512>(data),
        _ => return None,
    })
}

/// The attributes that count, of which there can only be one each.
#[derive(Default)]
struct Attributes<'a> {
    content_type: Option<&'a [u8]>,
    digest: Option<&'a [u8]>,
    /// The digest of the certificate that is meant, and its kind.
    certificate: Option<(&'a [u8], &'a [u8])>,
}

impl<'a> Attributes<'a> {
    fn read(content: &'a [u8]) -> Option<Attributes<'a>> {
        let mut found = Attributes::default();
        let mut list = Reader(content);
        while !list.0.is_empty() {
            let mut parts = list.take(SEQUENCE)?.inside();
            let kind = parts.take(OID)?.content;
            let mut values = parts.take(SET)?.inside();
            let twice = match kind {
                CONTENT_TYPE => found.content_type.replace(values.take(OID)?.content).is_some(),
                MESSAGE_DIGEST => found.digest.replace(values.take(OCTETS)?.content).is_some(),
                SIGNING_CERTIFICATE | SIGNING_CERTIFICATE_1 => {
                    let mut meant = values.take(SEQUENCE)?.inside().take(SEQUENCE)?.inside().take(SEQUENCE)?.inside();
                    let usual = if kind == SIGNING_CERTIFICATE { SHA256 } else { SHA1 };
                    let named = meant.take(SEQUENCE).and_then(|a| a.inside().take(OID)).map(|o| o.content);
                    // Both kinds can be there.
                    found.certificate = Some((named.unwrap_or(usual), meant.take(OCTETS)?.content));
                    false
                }
                _ => false,
            };
            if twice {
                return None;
            }
        }
        Some(found)
    }
}

/// Checks a signature of some data. `None` if it can not be read, or does not say whose it is.
pub fn check(signature: &[u8], data: &[&[u8]]) -> Option<Checked> {
    let mut content = Reader(signature).take(SEQUENCE)?.inside();
    if content.take(OID)?.content != SIGNED_DATA {
        return None;
    }
    let mut signed = content.take(0xA0)?.inside().take(SEQUENCE)?.inside();
    signed.take(INTEGER)?;
    signed.take(SET)?;
    let mut encapsulated = signed.take(SEQUENCE)?.inside();
    let content_type = encapsulated.take(OID)?.content;
    // An older kind signs the digest of the data, which is inside.
    let inner = encapsulated.take(0xA0).and_then(|c| c.inside().next()).map(|o| o.octets());
    let mut certificates = vec![];
    if let Some(all) = signed.take(0xA0) {
        let mut all = all.inside();
        while let Some(one) = all.next() {
            certificates.extend(Certificate::from_der(one.all).ok().map(|c| (c, one.all)));
        }
    }
    signed.take(0xA1);
    let mut signers = signed.take(SET)?.inside();
    let mut signer = signers.take(SEQUENCE)?.inside();
    let is_only = signers.0.is_empty();
    signer.take(INTEGER)?;
    // By issuer and number, or by an identifier of the key. Anyone can add certificates, so no other one will do.
    let whose = signer.next()?;
    let (own, own_bytes) = certificates.iter().find(|(c, _)| {
        let about = c.tbs_certificate();
        if whose.tag == 0x80 {
            return key_identifier(c).is_some_and(|id| id == whose.content);
        }
        let mut parts = whose.inside();
        let issuer = parts.next().map(|i| i.all.to_vec());
        whose.tag == SEQUENCE
            && issuer == about.issuer().to_der().ok()
            && parts.take(INTEGER).is_some_and(|n| n.content == about.serial_number().as_bytes())
    })?;
    let digest_kind = signer.take(SEQUENCE)?.inside().take(OID)?.content;
    let attributes = signer.take(0xA0);
    let mut algorithm = signer.take(SEQUENCE)?.inside();
    let algorithm_kind = algorithm.take(OID)?.content;
    let parameters = algorithm.next();
    let value_of = signer.next()?.octets();

    let verdict = (|| {
        // Time stamps, for one, sign something else than the data.
        if content_type != DATA || !is_only {
            return Some(Verdict::Unknown);
        }
        let mut hash = digest(digest_kind, data)?;
        if let Some(inner) = &inner {
            if *inner != digest(SHA1, data)? {
                return Some(Verdict::Changed);
            }
            hash = digest(digest_kind, &[inner])?;
        }
        let signed_part = match attributes {
            Some(all) => {
                let Some(found) = Attributes::read(all.content) else { return Some(Verdict::Unknown) };
                if found.content_type != Some(content_type) {
                    return Some(Verdict::Unknown);
                }
                if let Some((kind, meant)) = found.certificate
                    && digest(kind, &[own_bytes])? != meant
                {
                    return Some(Verdict::Forged);
                }
                if found.digest? != hash {
                    return Some(Verdict::Changed);
                }
                digest(digest_kind, &[&value(SET, all.content)])?
            }
            None => hash,
        };
        let genuine = verify(own, algorithm_kind, parameters.map(|p| p.content), digest_kind, &signed_part, &value_of)?;
        // Without attributes, there is no telling whether the data or the signature is another one.
        Some(if genuine { Verdict::Intact } else if attributes.is_none() { Verdict::Changed } else { Verdict::Forged })
    })();
    let about = own.tbs_certificate();
    Some(Checked {
        name: common_name(about.subject()),
        issuer: common_name(about.issuer()),
        self_signed: about.subject() == about.issuer(),
        verdict: verdict.unwrap_or(Verdict::Unknown),
    })
}

fn key_identifier(certificate: &Certificate) -> Option<Vec<u8>> {
    let all = certificate.tbs_certificate().extensions()?;
    let one = all.iter().find(|e| e.extn_id.as_bytes() == [0x55, 0x1D, 0x0E])?;
    Some(Reader(one.extn_value.as_bytes()).take(OCTETS)?.content.to_vec())
}

/// How long the random part of a signature is, from the parameters of its kind.
fn salt_length(parameters: &[u8]) -> Option<usize> {
    let mut parts = Reader(parameters);
    while let Some(part) = parts.next() {
        if part.tag == 0xA2 {
            let number = part.inside().take(INTEGER)?.content;
            return (number.len() <= 4).then(|| number.iter().fold(0, |n, b| n << 8 | *b as usize));
        }
    }
    // The usual length, as the standard has it.
    Some(20)
}

/// Whether a signature of a digest is by the owner of a certificate, or `None` for unknown kinds.
fn verify(
    certificate: &Certificate,
    algorithm: &[u8],
    parameters: Option<&[u8]>,
    digest: &[u8],
    hash: &[u8],
    signature: &[u8],
) -> Option<bool> {
    let key = certificate.tbs_certificate().subject_public_key_info().to_der().ok()?;
    if let Ok(key) = rsa::PublicKey::from_public_key_der(&key) {
        if algorithm == RSA_PSS {
            use rsa::pss::VerifyingKey;
            let salt = salt_length(parameters.unwrap_or_default())?;
            let signature = rsa::pss::Signature::try_from(signature).ok()?;
            return Some(match digest {
                SHA256 => VerifyingKey::<Sha256>::new_with_salt_len(key, salt).verify_prehash(hash, &signature),
                SHA384 => VerifyingKey::<Sha384>::new_with_salt_len(key, salt).verify_prehash(hash, &signature),
                SHA512 => VerifyingKey::<Sha512>::new_with_salt_len(key, salt).verify_prehash(hash, &signature),
                _ => return None,
            }.is_ok());
        }
        let scheme = match digest {
            SHA1 => rsa::Pkcs1v15Sign::new::<Sha1>(),
            SHA256 => rsa::Pkcs1v15Sign::new::<Sha256>(),
            SHA384 => rsa::Pkcs1v15Sign::new::<Sha384>(),
            SHA512 => rsa::Pkcs1v15Sign::new::<Sha512>(),
            _ => return None,
        };
        return Some(key.verify(scheme, hash, signature).is_ok());
    }
    if let Ok(key) = p256::ecdsa::VerifyingKey::from_public_key_der(&key) {
        return Some(p256::ecdsa::Signature::from_der(signature).is_ok_and(|s| key.verify_prehash(hash, &s).is_ok()));
    }
    if let Ok(key) = p384::ecdsa::VerifyingKey::from_public_key_der(&key) {
        return Some(p384::ecdsa::Signature::from_der(signature).is_ok_and(|s| key.verify_prehash(hash, &s).is_ok()));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_can_not_pretend() {
        assert_eq!(plain("Ada\n\u{202e}Love\u{200b}lace "), "AdaLovelace");
        assert_eq!(plain(&"x".repeat(100)).chars().count(), 64);
    }
}
