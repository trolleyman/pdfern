//! Making a document of a file, which can also be a picture, or a Word or PowerPoint file.
use pdfrond_pdf::{Document, Error, Picture};
use std::sync::OnceLock;

/// Fonts that came with the app, for office files. Only the web version has any, as it can not use those of the system.
static FONTS: OnceLock<Vec<Vec<u8>>> = OnceLock::new();

#[cfg(target_family = "wasm")]
pub fn use_font(font: Vec<u8>) {
    let _ = FONTS.set(vec![font]);
}

/// The document, and whether it was made from another kind of file, which is then not where it is saved.
pub fn document(data: Vec<u8>, password: &str, picture: impl FnOnce(&[u8]) -> Option<Picture>) -> Result<(Document, bool), Error> {
    let is_pdf = data[..data.len().min(1024)].windows(5).any(|w| w == b"%PDF-");
    if !is_pdf {
        if let Some(picture) = picture(&data) {
            return Ok((Document::from_picture(&picture)?, true));
        }
        if pdfrond_office::is_locked(&data) {
            return Err(Error("it has a password. Remove that in Word or PowerPoint first".into()));
        }
        if pdfrond_office::kind(&data).is_some() {
            let pdf = pdfrond_office::to_pdf(&data, FONTS.get().map_or(&[], Vec::as_slice)).map_err(|e| Error(e.0))?;
            return Ok((Document::open(pdf)?, true));
        }
    }
    Ok((Document::open_with_password(data, password)?, false))
}
