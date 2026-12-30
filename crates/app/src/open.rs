//! Making a document of a file, which can also be a picture, or a Word, PowerPoint or Markdown file.
use crate::platform::{Chosen, MARKDOWN};
use pdfrond_pdf::{Document, Error, Picture};
use pdfrond_sign::Identity;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, OnceLock};

/// Pictures beside a Markdown file that are larger than this are left out.
#[cfg(not(target_family = "wasm"))]
const LARGEST: u64 = 64 << 20;

/// What a file is called and where it is, as its contents do not always say what it is.
#[derive(Clone)]
pub struct Origin {
    name: String,
    path: Option<PathBuf>,
}

impl Origin {
    pub fn of(file: &Chosen) -> Origin {
        Origin { name: file.name.clone(), path: file.path.clone() }
    }

    fn is_markdown(&self) -> bool {
        let end = self.name.rsplit_once('.').map(|(_, end)| end.to_ascii_lowercase()).unwrap_or_default();
        MARKDOWN.contains(&end.as_str())
    }

    /// A picture that the file names, going from its folder. Others are not looked for: an address on the network would tell somebody
    /// that the file was opened.
    fn picture(&self, name: &str) -> Option<Vec<u8>> {
        let path = beside(self.path.as_deref()?, name)?;
        #[cfg(not(target_family = "wasm"))]
        if std::fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() <= LARGEST) {
            return std::fs::read(path).ok();
        }
        let _ = path;
        None
    }
}

/// Where something is that a file names as seen from its own folder.
fn beside(file: &Path, name: &str) -> Option<PathBuf> {
    // On Windows, names with these can lead to other computers or to devices.
    if name.contains([':', '\\']) {
        return None;
    }
    let name = Path::new(name);
    let near = name.components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir | Component::ParentDir));
    (near && name.file_name().is_some()).then(|| file.parent().map(|folder| folder.join(name)))?
}

/// What opens a locked file: a password, or a certificate with its name and own password.
#[derive(Clone, Default)]
pub struct Key {
    pub password: String,
    pub certificate: Option<(String, Arc<Vec<u8>>)>,
}

/// What to ask for if a file does not open without it.
pub enum Asks {
    Password,
    /// With the file that was chosen already.
    Certificate(Option<(String, Arc<Vec<u8>>)>),
}

/// The error for a certificate that needs another password itself.
const WRONG: &str = "the password of the certificate is wrong";

impl Key {
    /// What a file still needs after this was tried, and what was wrong with that.
    pub fn missing(&self, e: &Error) -> Option<(Asks, Option<&'static str>)> {
        if e.needs_password() {
            return Some((Asks::Password, (!self.password.is_empty()).then_some("Incorrect password. Try again.")));
        }
        let certificate = Asks::Certificate(self.certificate.clone());
        if e.0 == WRONG {
            return Some((certificate, Some("Incorrect certificate password. Try again.")));
        }
        e.needs_certificate().then(|| (certificate, self.certificate.is_some().then_some("The file is not locked for this certificate. Choose another.")))
    }

    fn open(&self, data: Vec<u8>) -> Result<Document, Error> {
        let Some((_, file)) = &self.certificate else { return Document::open_with_password(data, &self.password) };
        let identity = Identity::open(file, &self.password).map_err(|e| Error(if e == pdfrond_sign::Error::Password { WRONG.into() } else { e.to_string() }))?;
        Document::open_with_certificate(data, move |envelope| identity.open_envelope(envelope).ok().flatten())
    }
}

/// Fonts that came with the app, for office files. Only the web version has any, as it can not use those of the system.
static FONTS: OnceLock<Vec<Vec<u8>>> = OnceLock::new();

/// Gets what a file needs before it can become a document: the fonts for an office or Markdown file, once, as they are large.
pub async fn prepare(_data: &[u8], _origin: &Origin) {
    #[cfg(target_family = "wasm")]
    if FONTS.get().is_none() && (_origin.is_markdown() || pdfrond_office::is_locked(_data) || pdfrond_office::kind(_data).is_some()) {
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
pub fn document(data: Vec<u8>, origin: &Origin, key: &Key, picture: impl FnOnce(&[u8]) -> Option<Picture>) -> Result<(Document, bool), Error> {
    let is_pdf = data[..data.len().min(1024)].windows(5).any(|w| w == b"%PDF-");
    // One about such files can say this too.
    let is_pdf = is_pdf && !(origin.is_markdown() && !data.starts_with(b"%PDF-"));
    if !is_pdf {
        if let Some(picture) = picture(&data) {
            return Ok((Document::from_picture(&picture)?, true));
        }
        let fonts = FONTS.get().map_or(&[][..], Vec::as_slice);
        if origin.is_markdown() {
            let pdf = pdfrond_office::markdown_to_pdf(&data, fonts, &|name| origin.picture(name)).map_err(|e| Error(e.0))?;
            return Ok((Document::open(pdf)?, true));
        }
        let mut data = data;
        if pdfrond_office::is_locked(&data) {
            data = pdfrond_office::unlock(&data, &key.password).map_err(|e| Error(e.0))?.ok_or_else(Error::password)?;
        }
        if pdfrond_office::kind(&data).is_none() {
            // It may still be a damaged PDF.
            let other = |e: Error| if key.missing(&e).is_some() { e } else { Error("it is not a PDF, picture, Word, PowerPoint or Markdown file".into()) };
            return Ok((key.open(data).map_err(other)?, false));
        }
        let pdf = pdfrond_office::to_pdf(&data, fonts).map_err(|e| Error(e.0))?;
        return Ok((Document::open(pdf)?, true));
    }
    Ok((key.open(data)?, false))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_goes_by_its_name() {
        let folder = std::env::temp_dir().join(format!("pdfrond-markdown-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("text")).unwrap();
        let picture = image::RgbImage::from_pixel(80, 80, image::Rgb([255, 0, 0]));
        picture.save(folder.join("red one.png")).unwrap();
        let text = b"# Plan\n\n![red](../red%20one.png)".to_vec();
        let open = |name: &str| {
            let origin = Origin { name: name.into(), path: Some(folder.join("text").join(name)) };
            document(text.clone(), &origin, &Key::default(), |_| None)
        };
        let (plan, made) = open("Plan.MD").unwrap();
        assert!(made && plan.page_count() == 1);
        let r = plan.render(0, 1.0).unwrap();
        assert!(r.rgba.chunks_exact(4).filter(|p| p[0] > 200 && p[1] < 60).count() > 3000);
        assert!(open("Plan.txt").is_err());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn pictures_are_only_looked_for_nearby() {
        let from = |name: &str| beside(Path::new("/home/me/notes/a.md"), name);
        assert_eq!(from("images/b.png"), Some("/home/me/notes/images/b.png".into()));
        assert_eq!(from("../b.png"), Some("/home/me/notes/../b.png".into()));
        for far in ["https://example.org/a.png", "//server/share/a.png", "/etc/a.png", "C:/a.png", "\\\\server\\a.png", "", ".."] {
            assert_eq!(from(far), None, "{far}");
        }
    }

    #[test]
    fn asks_for_what_is_missing() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/pdfbox/pdfbox/src/test/resources/org/apache/pdfbox/encryption");
        let read = |name: &str| std::fs::read(folder.join(name)).inspect_err(|_| eprintln!("skipped: no {name}")).ok();
        let (Some(data), Some(own), Some(other)) = (read("AESkeylength256.pdf"), read("PDFBOX-4421-keystore.pfx"), read("test1.pfx")) else { return };
        let origin = Origin { name: "a.pdf".into(), path: None };
        let open = |password: &str, file: Option<&Vec<u8>>| {
            let key = Key { password: password.into(), certificate: file.map(|f| ("own.pfx".into(), Arc::new(f.clone()))) };
            document(data.clone(), &origin, &key, |_| None).map(|d| d.0.page_count()).map_err(|e| key.missing(&e))
        };
        assert!(matches!(open("", None), Err(Some((Asks::Certificate(None), None)))));
        let wrong = |r: Result<usize, Option<(Asks, Option<&'static str>)>>, says: &str| matches!(r, Err(Some((Asks::Certificate(Some(_)), Some(text)))) if text.contains(says));
        assert!(wrong(open("nope", Some(&own)), "Incorrect"));
        assert!(wrong(open("test1", Some(&other)), "not locked for this"));
        assert!(open("w!z%C*F-JaNdRgUk", Some(&own)).is_ok_and(|pages| pages > 0));
    }
}
