//! Signing with a certificate, and checking such signatures. The signatures are in the format CMS, as PDF files have them.
mod der;

use der::{INTEGER, OCTETS, OID, Reader, SEQUENCE, SET, group, set, value};
use p12_keystore::{KeyStore, Pkcs12ImportPolicy};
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

fn other(e: impl std::fmt::Display) -> Error {
    Error::Other(e.to_string())
}

enum Key {
    Rsa(rsa::PrivateKey),
    P256(p256::ecdsa::SigningKey),
    P384(p384::ecdsa::SigningKey),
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
    let text = name.to_string();
    // Parts look like `CN=Some One`, with a backslash before special characters.
    let mut parts = vec![String::new()];
    let mut escaped = false;
    for c in text.chars() {
        match c {
            _ if escaped => {
                parts.last_mut().unwrap().push(c);
                escaped = false;
            }
            '\\' => escaped = true,
            ',' | '+' => parts.push(String::new()),
            _ => parts.last_mut().unwrap().push(c),
        }
    }
    let find = |key: &str| parts.iter().find_map(|p| p.trim().strip_prefix(key).map(str::to_string));
    find("CN=").or_else(|| find("O=")).or_else(|| find("emailAddress=")).unwrap_or(text)
}

impl Identity {
    /// From a file ending in `.p12` or `.pfx`.
    pub fn open(file: &[u8], password: &str) -> Result<Identity, Error> {
        let store = KeyStore::from_pkcs12(file, password, Pkcs12ImportPolicy::Relaxed).map_err(|e| {
            let text = e.to_string();
            let lower = text.to_lowercase();
            // A wrong password shows in different ways.
            if ["password", "mac", "decrypt", "padding"].iter().any(|w| lower.contains(w)) { Error::Password } else { Error::Other(text) }
        })?;
        let (_, chain) = store.private_key_chain().ok_or_else(|| other("there is no private key in this file"))?;
        let key = chain.key().as_der();
        let key = if let Ok(key) = rsa::PrivateKey::from_pkcs8_der(key) {
            Key::Rsa(key)
        } else if let Ok(key) = p256::ecdsa::SigningKey::from_pkcs8_der(key) {
            Key::P256(key)
        } else if let Ok(key) = p384::ecdsa::SigningKey::from_pkcs8_der(key) {
            Key::P384(key)
        } else {
            return Err(other("this kind of key is not supported"));
        };
        let certificates: Vec<Vec<u8>> = chain.certs().iter().map(|c| c.as_der().to_vec()).collect();
        let own = certificates.first().ok_or_else(|| other("there is no certificate in this file"))?;
        let own = Certificate::from_der(own).map_err(other)?;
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

/// What a signature says.
#[derive(Clone, Debug, PartialEq)]
pub struct Checked {
    /// The name in the certificate. Whether to trust it is another question.
    pub name: String,
    pub issuer: String,
    /// The person vouches for themself.
    pub self_signed: bool,
    /// Whether the data is still what was signed, or `None` if this kind of signature is not known.
    pub intact: Option<bool>,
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

/// Checks a signature of some data. `None` if it can not be read at all.
pub fn check(signature: &[u8], data: &[&[u8]]) -> Option<Checked> {
    let mut content = Reader(signature).take(SEQUENCE)?.inside();
    if content.take(OID)?.content != SIGNED_DATA {
        return None;
    }
    let mut signed = content.take(0xA0)?.inside().take(SEQUENCE)?.inside();
    signed.take(INTEGER)?;
    signed.take(SET)?;
    let mut encapsulated = signed.take(SEQUENCE)?.inside();
    encapsulated.take(OID)?;
    // An older kind signs the digest of the data, which is inside.
    let inner = encapsulated.take(0xA0).and_then(|c| c.inside().next()).map(|o| o.octets());
    let mut certificates = vec![];
    if let Some(all) = signed.take(0xA0) {
        let mut all = all.inside();
        while let Some(one) = all.next() {
            certificates.extend(Certificate::from_der(one.all).ok());
        }
    }
    signed.take(0xA1);
    let mut signer = signed.take(SET)?.inside().take(SEQUENCE)?.inside();
    signer.take(INTEGER)?;
    // By issuer and number, or by an identifier of the key.
    let whose = signer.next()?;
    let own = certificates.iter().find(|c| {
        let about = c.tbs_certificate();
        let mut parts = whose.inside();
        let issuer = parts.next().map(|i| i.all.to_vec());
        whose.tag == SEQUENCE
            && issuer == about.issuer().to_der().ok()
            && parts.take(INTEGER).is_some_and(|n| n.content == about.serial_number().as_bytes())
    });
    let own = own.or(certificates.first())?;
    let digest_kind = signer.take(SEQUENCE)?.inside().take(OID)?.content;
    let attributes = signer.take(0xA0);
    let mut algorithm = signer.take(SEQUENCE)?.inside();
    let algorithm_kind = algorithm.take(OID)?.content;
    let value_of = signer.next()?.octets();

    let intact = (|| {
        let mut hash = digest(digest_kind, data)?;
        if let Some(inner) = &inner {
            if *inner != digest(SHA1, data)? {
                return Some(false);
            }
            hash = digest(digest_kind, &[inner])?;
        }
        let signed_part = match attributes {
            Some(attributes) => {
                let mut list = attributes.inside();
                let mut found = false;
                while let Some(attribute) = list.take(SEQUENCE) {
                    let mut parts = attribute.inside();
                    if parts.take(OID)?.content == MESSAGE_DIGEST {
                        found = parts.take(SET)?.inside().take(OCTETS)?.content == hash;
                    }
                }
                if !found {
                    return Some(false);
                }
                digest(digest_kind, &[&value(SET, attributes.content)])?
            }
            None => hash,
        };
        verify(own, algorithm_kind, digest_kind, &signed_part, &value_of)
    })();
    let about = own.tbs_certificate();
    Some(Checked {
        name: common_name(about.subject()),
        issuer: common_name(about.issuer()),
        self_signed: about.subject() == about.issuer(),
        intact,
    })
}

/// Whether a signature of a digest is by the owner of a certificate, or `None` for unknown kinds.
fn verify(certificate: &Certificate, algorithm: &[u8], digest: &[u8], hash: &[u8], signature: &[u8]) -> Option<bool> {
    let key = certificate.tbs_certificate().subject_public_key_info().to_der().ok()?;
    if let Ok(key) = rsa::PublicKey::from_public_key_der(&key) {
        if algorithm == RSA_PSS {
            let signature = rsa::pss::Signature::try_from(signature).ok()?;
            return Some(match digest {
                SHA256 => rsa::pss::VerifyingKey::<Sha256>::new(key).verify_prehash(hash, &signature),
                SHA384 => rsa::pss::VerifyingKey::<Sha384>::new(key).verify_prehash(hash, &signature),
                SHA512 => rsa::pss::VerifyingKey::<Sha512>::new(key).verify_prehash(hash, &signature),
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
