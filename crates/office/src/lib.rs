//! Turns Word, PowerPoint and Markdown files into PDFs, and PDFs into Word files.
mod chart;
mod docx;
mod drawing;
mod lines;
mod locked;
mod markdown;
mod metafile;
mod numbering;
mod package;
mod pptx;
mod table;
mod text;
mod theme;
mod write_docx;

pub use locked::{is_locked, unlock};
pub use package::Zip;
pub use write_docx::write_docx;
use package::Package;

/// Why a file could not be turned into a PDF, for the user.
#[derive(Debug, PartialEq)]
pub struct Error(pub String);

pub(crate) type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Word,
    PowerPoint,
}

/// What a file is, if it is one of these. Quick for all others.
pub fn kind(data: &[u8]) -> Option<Kind> {
    if !data.starts_with(b"PK\x03\x04") {
        return None;
    }
    kind_of(&Package::open(data).ok()?)
}

fn kind_of(package: &Package) -> Option<Kind> {
    let main = package.main()?;
    if main.starts_with("word/") {
        Some(Kind::Word)
    } else if main.starts_with("ppt/") {
        Some(Kind::PowerPoint)
    } else {
        None
    }
}

/// Makes a PDF of a Markdown file. `pictures` gives those that it names, as they are not in the file.
pub fn markdown_to_pdf(data: &[u8], fonts: &[Vec<u8>], pictures: &dyn Fn(&str) -> Option<Vec<u8>>) -> Result<Vec<u8>> {
    let mut writer = text::Writer::new(fonts);
    markdown::write(&package::decode(data), &mut writer, pictures)?;
    writer.finish()
}

/// Makes a PDF of a file. `fonts` are font files to use besides those of the system, which the web has none of.
pub fn to_pdf(data: &[u8], fonts: &[Vec<u8>]) -> Result<Vec<u8>> {
    let package = Package::open(data)?;
    let mut writer = text::Writer::new(fonts);
    match kind_of(&package) {
        Some(Kind::Word) => docx::write(&package, &mut writer)?,
        Some(Kind::PowerPoint) => pptx::write(&package, &mut writer)?,
        None => return Err(Error("it is not a Word or PowerPoint file".into())),
    }
    writer.finish()
}
