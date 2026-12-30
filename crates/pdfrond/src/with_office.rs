//! What the feature `office` adds: opening Word, PowerPoint and Markdown files, which become PDFs, and exporting to Word.
use crate::layout::Layout;
use crate::{Document, Error, Picture, write_docx};
use pdfrond_office as office;

impl From<office::Error> for Error {
    fn from(e: office::Error) -> Error {
        Error(e.0)
    }
}

impl Document {
    /// Opens a PDF, a Word or PowerPoint file, or a JPEG picture, by what is in it. The password is for locked files, and can be empty.
    pub fn open_any(data: Vec<u8>, password: &str) -> Result<Document, Error> {
        if office::is_locked(&data) || office::kind(&data).is_some() {
            return Document::from_office(data, password, &[]);
        }
        if data.starts_with(&[0xFF, 0xD8, 0xFF]) {
            let picture = Picture::from_jpeg(data).ok_or_else(|| Error("the picture is damaged".into()))?;
            return Document::from_picture(&picture);
        }
        Document::open_with_password(data, password)
    }

    /// Makes a document of a Word or PowerPoint file. `fonts` are font files to use besides those of the system, which the web has none of.
    pub fn from_office(data: Vec<u8>, password: &str, fonts: &[Vec<u8>]) -> Result<Document, Error> {
        let data = if office::is_locked(&data) { office::unlock(&data, password)?.ok_or_else(Error::password)? } else { data };
        Document::open(office::to_pdf(&data, fonts)?)
    }

    /// Makes a document of a Markdown file. `pictures` gives those that it names, as they are not in the file.
    pub fn from_markdown(data: &[u8], fonts: &[Vec<u8>], pictures: &dyn Fn(&str) -> Option<Vec<u8>>) -> Result<Document, Error> {
        Document::open(office::markdown_to_pdf(data, fonts, pictures)?)
    }

    /// A Word file with the text and pictures of this document.
    pub fn to_docx(&self) -> Result<Vec<u8>, Error> {
        self.layout().to_docx()
    }
}

impl Layout {
    /// A Word file of it.
    pub fn to_docx(&self) -> Result<Vec<u8>, Error> {
        write_docx::write_docx(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_whatever_it_is() {
        let words = |d: &Document| d.text(0).unwrap().iter().map(|c| c.text.as_str()).collect::<String>();
        let made = Document::from_markdown(b"# Plan\n\nWater the roses", &[], &|_| None).unwrap();
        assert!(words(&made).contains("roses"));
        let word = made.to_docx().unwrap();
        assert!(words(&Document::open_any(word, "").unwrap()).contains("roses"));
        assert!(words(&Document::open_any(made.save(), "").unwrap()).contains("roses"));
        let locked = made.with_password("secret").unwrap().save();
        assert!(Document::open_any(locked.clone(), "").is_err_and(|e| e.needs_password()));
        assert!(Document::open_any(locked, "secret").is_ok());
        assert!(Document::open_any(b"nothing".to_vec(), "").is_err());
    }
}
