//! What the feature `sign` adds: signing with a certificate in one step, checking such signatures, and opening files that are locked for one.
use crate::{Document, Error, NewSignature, Signature};
use pdfrond_sign::{Checked, Identity, Verdict, check};
use std::sync::Arc;

impl From<pdfrond_sign::Error> for Error {
    fn from(e: pdfrond_sign::Error) -> Error {
        Error(e.to_string())
    }
}

impl Document {
    /// The contents of a file with this document and a new signature by a certificate.
    pub fn sign(&self, new: &NewSignature, identity: &Identity) -> Result<Vec<u8>, Error> {
        self.sign_with(new, |parts| {
            let signature = identity.sign(parts).map_err(|e| e.to_string())?;
            // Better not signed than signed wrongly.
            match check(&signature, parts) {
                Some(checked) if checked.verdict == Verdict::Intact => Ok(signature),
                _ => Err("the certificate and its private key do not match".into()),
            }
        })
    }

    /// Whose a signature is, and whether the file is as it was then. None if it can not be checked, or if it does not say what it is about,
    /// as somebody could sign nothing and seem to have signed everything.
    pub fn check_signature(&self, signature: &Signature) -> Option<Checked> {
        if signature.is_sound { check(&signature.contents, &self.signed_parts(signature)) } else { None }
    }

    /// Opens a file that is locked for the owner of a certificate. The error says `needs_certificate` if it is for others.
    pub fn open_as(data: Vec<u8>, identity: Arc<Identity>) -> Result<Document, Error> {
        Document::open_with_certificate(data, move |envelope| identity.open_envelope(envelope).ok().flatten())
    }
}
