//! Making a document of a file, which can also be a picture, or a Word, PowerPoint or Markdown file.
use crate::platform::{Chosen, MARKDOWN};
use pdfrond_pdf::{Document, Error, Picture};
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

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
pub fn document(data: Vec<u8>, origin: &Origin, password: &str, picture: impl FnOnce(&[u8]) -> Option<Picture>) -> Result<(Document, bool), Error> {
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
            data = pdfrond_office::unlock(&data, password).map_err(|e| Error(e.0))?.ok_or_else(Error::password)?;
        }
        if pdfrond_office::kind(&data).is_none() {
            // It may still be a damaged PDF.
            let other = |e: Error| if e.needs_password() { e } else { Error("it is not a PDF, picture, Word, PowerPoint or Markdown file".into()) };
            return Ok((Document::open_with_password(data, password).map_err(other)?, false));
        }
        let pdf = pdfrond_office::to_pdf(&data, fonts).map_err(|e| Error(e.0))?;
        return Ok((Document::open(pdf)?, true));
    }
    Ok((Document::open_with_password(data, password)?, false))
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
            document(text.clone(), &origin, "", |_| None)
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
}
