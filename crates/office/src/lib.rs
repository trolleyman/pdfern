//! Turns Word and PowerPoint files into PDFs.
mod chart;
mod docx;
mod drawing;
mod lines;
mod numbering;
mod package;
mod pptx;
mod table;
mod text;
mod theme;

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

/// Whether it is an office file that is locked with a password. Those are files of another kind, with the real one inside.
pub fn is_locked(data: &[u8]) -> bool {
    let name: Vec<u8> = "EncryptedPackage".encode_utf16().flat_map(u16::to_le_bytes).collect();
    data.starts_with(b"\xD0\xCF\x11\xE0") && data.windows(name.len()).any(|w| w == name)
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
