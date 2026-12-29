//! Making a document of a file, which can also be a picture, or a Word or PowerPoint file.
use pdfrond_pdf::{Document, Error, Picture};
use std::sync::OnceLock;

/// Fonts that came with the app, for office files. Only the web version has any, as it can not use those of the system.
static FONTS: OnceLock<Vec<Vec<u8>>> = OnceLock::new();

/// Gets what a file needs before it can become a document: the fonts for an office file, once, as they are large.
pub async fn prepare(_data: &[u8]) {
    #[cfg(target_family = "wasm")]
    if FONTS.get().is_none() && (pdfrond_office::is_locked(_data) || pdfrond_office::kind(_data).is_some()) {
        let mut fonts = vec![];
        for family in ["LiberationSans", "LiberationSerif", "LiberationMono", "Carlito", "Caladea"] {
            for style in ["Regular", "Bold", "Italic", "BoldItalic"] {
                fonts.extend(crate::fetch(&format!("fonts/{family}-{style}.ttf")).await);
            }
        }
        // The one of the app is better than none.
        fonts.extend(crate::fetch("font.ttf").await);
        let _ = FONTS.set(fonts);
    }
}

/// The document, and whether it was made from another kind of file, which is then not where it is saved.
pub fn document(data: Vec<u8>, password: &str, picture: impl FnOnce(&[u8]) -> Option<Picture>) -> Result<(Document, bool), Error> {
    let is_pdf = data[..data.len().min(1024)].windows(5).any(|w| w == b"%PDF-");
    if !is_pdf {
        if let Some(picture) = picture(&data) {
            return Ok((Document::from_picture(&picture)?, true));
        }
        let mut data = data;
        if pdfrond_office::is_locked(&data) {
            data = pdfrond_office::unlock(&data, password).map_err(|e| Error(e.0))?.ok_or_else(Error::password)?;
        }
        if pdfrond_office::kind(&data).is_none() {
            // It may still be a damaged PDF.
            let other = |e: Error| if e.needs_password() { e } else { Error("it is not a PDF, picture, Word or PowerPoint file".into()) };
            return Ok((Document::open_with_password(data, password).map_err(other)?, false));
        }
        let pdf = pdfrond_office::to_pdf(&data, FONTS.get().map_or(&[], Vec::as_slice)).map_err(|e| Error(e.0))?;
        return Ok((Document::open(pdf)?, true));
    }
    Ok((Document::open_with_password(data, password)?, false))
}
