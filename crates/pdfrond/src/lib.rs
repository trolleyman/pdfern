//! PDFrond's own PDF library: reading, drawing, text, changing, forms and saving.
//!
//! Every change makes a new version of a [`Document`], and the old one stays as it is.
//!
//! These features are on unless switched off with `default-features = false`:
//!
//! - `office` opens Word, PowerPoint and Markdown files, and exports to Word. See [`office`].
//! - `sign` signs with a certificate, checks such signatures, and opens files that are locked for one. See [`certificate`].

mod annotate;
mod cff;
mod attachments;
mod clip;
mod collect;
mod color;
mod content;
mod crop;
mod crypt;
mod details;
mod document;
mod fields;
mod fill_sign;
mod edit_text;
mod erase;
mod filter;
mod find_fields;
mod flatten;
mod font;
mod forms;
mod image;
mod interpret;
mod jpx;
mod layer;
pub mod layout;
mod links;
mod optional;
mod outline;
mod page_size;
mod pages;
pub mod object;
mod parser;
mod password;
mod redact;
mod replace;
mod running;
mod save;
mod scripts;
mod shading;
mod shrink;
mod sign;
mod stand_in;
mod tables;
mod traces;
#[cfg(feature = "office")]
mod with_office;
#[cfg(feature = "sign")]
mod with_sign;
mod words;
#[cfg(feature = "office")]
mod write_docx;

pub use annotate::{Annotation, Change, Dash, End, Face, Family, Figure, Kind, LINE, Mark, New, PADDING, Picture, Rgb, RubberStamp, Shape, Stack, TextRow};
pub use annotate::{Answer, Byline, Comment, State, Status, read_date};
pub use crop::Margins;
pub use content::{Item, ItemKind, Items, Rework};
pub use details::{Details, Origin};
pub use fields::{FieldChange, FieldKind, FieldSetup};
pub use edit_text::{Looks, Passage, PassageRow, PassageState, Restyle};
pub use replace::{Replaced, count_of};
pub use attachments::{Attachment, AttachmentId};
pub use clip::Part;
pub use flatten::Flattened;
pub use forms::{Fill, FormField, Input, Typed, TypedRow};
pub use font::{Script, SystemFont, Wanted, plain_name, set_named_fonts, set_system_fonts};
pub use layer::Word;
pub use links::{Bookmark, Link, Target, typed_address};
pub use optional::Layer;
pub use outline::{BookmarkPlace, NewBookmark};
pub use redact::Redacted;
pub use running::{Extra, Facts, HeaderFooter, Running, Stamp, Watermark};
pub use shrink::{Level, Shrinker};
pub use sign::{NewSignature, Signature, SignatureMark};
pub use words::PageText;

/// Certificates, and making and checking signatures of any data with them.
#[cfg(feature = "sign")]
pub use pdfrond_sign as certificate;
/// Making PDFs of Word, PowerPoint and Markdown files.
#[cfg(feature = "office")]
pub use pdfrond_office as office;

use tiny_skia::{Pixmap, Transform};

#[derive(Debug)]
pub struct Error(pub String);

impl Error {
    /// That a password is missing or wrong, for files of other kinds that become a document.
    pub fn password() -> Error {
        Error(crypt::PASSWORD.into())
    }

    /// Whether opening failed only because the password is missing or wrong.
    pub fn needs_password(&self) -> bool {
        self.0 == crypt::PASSWORD
    }

    /// Whether it is locked for certificates, and none was given or not one of those.
    pub fn needs_certificate(&self) -> bool {
        self.0 == crypt::CERTIFICATE
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

/// A rendered page: opaque RGBA8, row-major, no padding.
pub struct Rendered {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    /// Features the page used that we do not support yet.
    pub warnings: Vec<String>,
}

/// One positioned piece of text (usually a single character).
/// Coordinates are in points from the top-left of the displayed page.
#[derive(Clone, Debug)]
pub struct TextChar {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// Which way it runs, in quarter turns clockwise from left to right.
    pub turn: u8,
    /// For any other angle: its rectangle when the page is turned back by that around its corner, and the angle in degrees clockwise.
    pub slant: Option<([f32; 4], f32)>,
}

/// What to render of a page. The numbers are the ids of annotations.
#[derive(Clone, PartialEq, Debug)]
pub enum Show {
    All,
    Without(Vec<usize>),
    /// Nothing else, not even paper.
    Only(Vec<usize>),
    /// Only what lies above the first of these and is none of them, and no paper either.
    Above(Vec<usize>),
}

/// One version of a document. Changing it makes a new version, which shares most of its memory with this one.
pub struct Document {
    file: document::File,
    cache: std::sync::Arc<interpret::Cache>,
    /// Pages whose form fields had no appearance, with one.
    completed: std::sync::RwLock<std::collections::HashMap<usize, Option<std::sync::Arc<Document>>>>,
    targets: std::sync::OnceLock<links::Targets>,
}

/// No side of a rendered page may be longer than this many pixels.
const MAX_SIDE: f32 = 16384.0;

/// Maps page space to top-left based device pixels.
fn page_transform(page: &document::Page, scale: f32) -> Transform {
    let [x0, y0, x1, y1] = page.crop.map(|v| v as f32);
    let t = match page.rotate {
        90 => Transform::from_row(0.0, 1.0, 1.0, 0.0, -y0, -x0),
        180 => Transform::from_row(-1.0, 0.0, 0.0, 1.0, x1, -y0),
        270 => Transform::from_row(0.0, -1.0, -1.0, 0.0, y1, x1),
        _ => Transform::from_row(1.0, 0.0, 0.0, -1.0, -x0, y1),
    };
    t.post_scale(scale, scale)
}

impl Document {
    pub fn open(data: Vec<u8>) -> Result<Document, Error> {
        Self::open_with_password(data, "")
    }

    pub fn open_with_password(data: Vec<u8>, password: &str) -> Result<Document, Error> {
        Self::open_with(data, crypt::Secret::Password(password.into()))
    }

    /// Opens a file that is locked for certificates. `open` gets envelopes in the format CMS, and returns what is in one if it has the
    /// private key for it. With the feature `sign`, `open_as` does all of that.
    pub fn open_with_certificate(data: Vec<u8>, open: impl Fn(&[u8]) -> Option<Vec<u8>> + Send + Sync + 'static) -> Result<Document, Error> {
        Self::open_with(data, crypt::Secret::Certificate(std::sync::Arc::new(open)))
    }

    fn open_with(data: Vec<u8>, secret: crypt::Secret) -> Result<Document, Error> {
        Ok(Document { file: document::File::open(data, secret)?, cache: Default::default(), targets: Default::default(), completed: Default::default() })
    }

    /// Opens what was made from this document, which has the same password if there is one.
    pub fn reopen(&self, data: Vec<u8>) -> Result<Document, Error> {
        Self::open_with(data, self.file.secret.clone())
    }

    /// The contents of a file with this document and its changes, locked with the same password if there was one.
    pub fn save(&self) -> Vec<u8> {
        self.file.save()
    }

    /// The same without anything that is no longer in use, such as pages that were deleted.
    pub fn save_anew(&self) -> Vec<u8> {
        self.file.save_anew()
    }

    /// The same without a password, for programs that can not ask for it.
    pub fn save_unlocked(&self) -> Vec<u8> {
        self.file.unlocked()
    }

    /// A version with a page turned by a number of quarter turns, clockwise. This version stays as it is.
    pub fn rotate_page(&self, index: usize, turns: i32) -> Result<Document, Error> {
        self.rotate_pages(&[index], turns)
    }

    pub fn rotate_pages(&self, pages: &[usize], turns: i32) -> Result<Document, Error> {
        let mut changes = vec![];
        for index in pages {
            let page = self.page(*index)?;
            let num = page.num.ok_or_else(|| Error("this page is stored in a way that can't be edited".into()))?;
            let mut dict = (*page.dict).clone();
            let angle = (page.rotate as i32 + turns.rem_euclid(4) * 90) % 360;
            dict.0.insert("Rotate".into(), object::Object::Int(angle as i64));
            changes.push((num, object::Object::Dict(dict.into())));
        }
        Ok(self.with(changes))
    }

    fn with(&self, changes: impl IntoIterator<Item = (u32, object::Object)>) -> Document {
        Document { file: self.file.with(changes), cache: self.cache.clone(), targets: Default::default(), completed: Default::default() }
    }

    /// The title that the document gives itself.
    /// Whether a page is the same in another version of this document.
    pub fn same_page(&self, other: &Document, index: usize) -> bool {
        match (self.file.pages.get(index), other.file.pages.get(index)) {
            (Some(a), Some(b)) => std::sync::Arc::ptr_eq(&a.dict, &b.dict),
            _ => false,
        }
    }

    /// The same for a page that may have moved.
    pub fn same_page_at(&self, index: usize, other: &Document, was: usize) -> bool {
        match (self.file.pages.get(index), other.file.pages.get(was)) {
            (Some(a), Some(b)) => std::sync::Arc::ptr_eq(&a.dict, &b.dict) && a.rotate == b.rotate && a.crop == b.crop,
            _ => false,
        }
    }

    pub fn page_count(&self) -> usize {
        self.file.pages.len()
    }

    /// Displayed size in points, after cropping and rotation.
    pub fn page_size(&self, index: usize) -> (f32, f32) {
        let Some(page) = self.file.pages.get(index) else { return (0.0, 0.0) };
        let [x0, y0, x1, y1] = page.crop;
        let (w, h) = ((x1 - x0) as f32, (y1 - y0) as f32);
        if page.rotate % 180 == 0 { (w, h) } else { (h, w) }
    }

    /// How far a page is turned, in degrees clockwise.
    pub fn page_turn(&self, index: usize) -> u16 {
        self.file.pages.get(index).map_or(0, |p| p.rotate)
    }

    fn page(&self, index: usize) -> Result<&document::Page, Error> {
        self.file.pages.get(index).ok_or_else(|| Error("no such page".into()))
    }

    /// `scale` is output pixels per point.
    pub fn render(&self, index: usize, scale: f32) -> Result<Rendered, Error> {
        let (w, h) = self.page_size(index);
        let scale = scale.min(MAX_SIDE / w.max(h));
        self.render_area(index, scale, [0, 0, (w * scale).round().max(1.0) as u32, (h * scale).round().max(1.0) as u32])
    }

    /// Renders part of a page: `area` is x, y, width and height in output pixels.
    pub fn render_area(&self, index: usize, scale: f32, area: [u32; 4]) -> Result<Rendered, Error> {
        self.render_some(index, scale, area, Show::All)
    }

    /// The same with only some of what is on the page.
    pub fn render_some(&self, index: usize, scale: f32, area: [u32; 4], show: Show) -> Result<Rendered, Error> {
        if let Some(complete) = self.completed(index) {
            return complete.render_some(index, scale, area, show);
        }
        let page = self.page(index)?;
        let size = (area[2], area[3]);
        let canvas = Pixmap::new(size.0, size.1).ok_or_else(|| Error("page too large".into()))?;
        let transform = page_transform(page, scale).post_translate(-(area[0] as f32), -(area[1] as f32));
        let mut run = interpret::Interpreter::new(&self.file, &self.cache, size, transform);
        run.canvas = Some(canvas);
        let paper = !matches!(show, Show::Only(_) | Show::Above(_));
        run.show = show;
        run.page(page);
        let warnings = run.warnings.into_iter().collect();
        let mut rgba = run.canvas.map(Pixmap::take).unwrap_or_default();
        if !paper {
            for p in rgba.chunks_exact_mut(4).filter(|p| !matches!(p[3], 0 | 255)) {
                let alpha = p[3] as u32;
                p[..3].iter_mut().for_each(|v| *v = (*v as u32 * 255 / alpha).min(255) as u8);
            }
            return Ok(Rendered { width: size.0, height: size.1, rgba, warnings });
        }
        // Blend modes need to see a transparent page, so the paper goes underneath afterwards.
        for p in rgba.chunks_exact_mut(4).filter(|p| p[3] != 255) {
            let paper = 255 - p[3];
            p.iter_mut().for_each(|v| *v = v.saturating_add(paper));
        }
        Ok(Rendered { width: size.0, height: size.1, rgba, warnings })
    }

    /// Any object with its decoded stream, for debugging. Object 0 is the trailer.
    #[doc(hidden)]
    pub fn dump(&self, num: u32) -> (String, Vec<u8>) {
        let object = if num == 0 { object::Object::Dict(self.file.trailer.clone().into()) } else { self.file.object(num) };
        let data = object.stream().map(|s| self.file.decode(s)).unwrap_or_default();
        (format!("{object:?}").replace("Name(\"", "/(\""), data)
    }

    /// The page dictionary, for debugging.
    #[doc(hidden)]
    pub fn dump_page(&self, index: usize) -> String {
        format!("{:?} {:?}", self.file.pages[index].dict, self.file.pages[index].resources)
    }

    /// The text of a page arranged for selecting and searching.
    pub fn page_text(&self, index: usize) -> PageText {
        PageText::new(self.text(index).unwrap_or_default())
    }

    /// The text within some areas of the displayed page, with the spaces and lines that it has there.
    pub fn text_within(&self, index: usize, areas: &[[f32; 4]]) -> String {
        let mut all = self.text(index).unwrap_or_default();
        all.retain(|c| {
            let (x, y) = (c.x + c.width / 2.0, c.y + c.height / 2.0);
            areas.iter().any(|a| (a[0]..=a[2]).contains(&x) && (a[1]..=a[3]).contains(&y))
        });
        let text = PageText::new(all);
        text.slice(0..text.len()).trim().to_string()
    }

    pub fn text(&self, index: usize) -> Result<Vec<TextChar>, Error> {
        if let Some(complete) = self.completed(index) {
            return complete.text(index);
        }
        let page = self.page(index)?;
        let (w, h) = self.page_size(index);
        let size = (w.ceil() as u32, h.ceil() as u32);
        let mut run = interpret::Interpreter::new(&self.file, &self.cache, size, page_transform(page, 1.0));
        run.text = Some(Vec::new());
        run.page(page);
        Ok(run.text.unwrap_or_default())
    }
}
