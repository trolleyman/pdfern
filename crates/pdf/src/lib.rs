//! PDFrond's own PDF library: parsing, rendering and text extraction.

mod annotate;
mod cff;
mod collect;
mod color;
mod content;
mod crop;
mod crypt;
mod document;
mod fields;
mod edit_text;
mod filter;
mod find_fields;
mod font;
mod forms;
mod image;
mod interpret;
mod layer;
pub mod layout;
mod links;
mod outline;
mod page_size;
mod pages;
pub mod object;
mod parser;
mod password;
mod redact;
mod running;
mod save;
mod scripts;
mod shading;
mod shrink;
mod sign;
mod stand_in;
mod tables;
mod traces;
mod words;

pub use annotate::{Annotation, Change, Face, Family, Figure, Kind, LINE, Mark, New, PADDING, Picture, Rgb, Shape, Stack, TextRow};
pub use annotate::{Answer, Byline, Comment, State, Status, read_date};
pub use crop::Margins;
pub use content::{Item, ItemKind, Items, Rework};
pub use fields::{FieldChange, FieldKind, FieldSetup};
pub use edit_text::{Looks, Passage, PassageRow, Restyle};
pub use forms::{Fill, FormField, Input, Typed, TypedRow};
pub use font::{Script, SystemFont, Wanted, plain_name, set_named_fonts, set_system_fonts};
pub use layer::Word;
pub use links::{Bookmark, Link, Target, typed_address};
pub use outline::{BookmarkPlace, NewBookmark};
pub use redact::Redacted;
pub use running::{Facts, HeaderFooter, Running, Stamp, Watermark};
pub use shrink::{Level, Shrinker};
pub use sign::{NewSignature, Signature, SignatureMark};
pub use words::PageText;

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
}

/// What to render of a page. The numbers are the ids of annotations.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Show {
    All,
    Without(usize),
    /// Nothing else, not even paper.
    Only(usize),
    /// Only what lies above this one, and no paper either.
    Above(usize),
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

/// Metadata in XML with another title, if it has one.
fn retitled(data: &[u8], title: &str) -> Option<Vec<u8>> {
    let text = std::str::from_utf8(data).ok()?;
    let start = text.find("<dc:title")?;
    let end = start + text[start..].find("</dc:title>")?;
    let item = start + text[start..end].find("<rdf:li")?;
    let from = item + text[item..end].find('>')? + 1;
    let to = from + text[from..end].find("</rdf:li>")?;
    let title = title.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    Some([&text[..from], &title, &text[to..]].concat().into_bytes())
}

impl Document {
    pub fn open(data: Vec<u8>) -> Result<Document, Error> {
        Self::open_with_password(data, "")
    }

    pub fn open_with_password(data: Vec<u8>, password: &str) -> Result<Document, Error> {
        Ok(Document { file: document::File::open(data, password)?, cache: Default::default(), targets: Default::default(), completed: Default::default() })
    }

    /// Opens what was made from this document, which has the same password if there is one.
    pub fn reopen(&self, data: Vec<u8>) -> Result<Document, Error> {
        Self::open_with_password(data, &self.file.password)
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
    pub fn title(&self) -> Option<String> {
        let about = self.file.get(&self.file.trailer, "Info");
        let title = self.file.get(about.dict()?, "Title");
        let title = links::decode_text(title.str()?).trim().to_string();
        (!title.is_empty()).then_some(title)
    }

    /// A version with another title, or none if it is empty.
    pub fn with_title(&self, title: &str) -> Result<Document, Error> {
        use object::Object;
        let old = self.file.trailer.raw("Info");
        let mut about = self.file.resolve(old).dict().cloned().unwrap_or_default();
        if title.is_empty() {
            about.0.remove("Title");
        } else {
            about.0.insert("Title".into(), annotate::string(title));
        }
        let num = if let Object::Ref(num, _) = old { *num } else { self.file.fresh_number() };
        let mut changes = vec![(num, Object::Dict(about.into()))];
        // Newer programs look for it here first.
        let root = self.file.get(&self.file.trailer, "Root");
        if let Some(Object::Ref(num, _)) = root.dict().map(|r| r.raw("Metadata").clone())
            && let Some(stream) = self.file.object(num).stream()
            && let Some(new) = retitled(&self.file.decode(stream), title)
        {
            let mut dict = stream.dict.clone();
            dict.0.remove("Filter");
            dict.0.remove("DecodeParms");
            changes.push((num, Object::Stream(object::Stream { dict, data: object::Data::Owned(new.into()) }.into())));
        }
        let mut new = self.with(changes);
        new.file.trailer.0.insert("Info".into(), Object::Ref(num, self.file.generation(num)));
        Ok(new)
    }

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
        run.show = show;
        run.page(page);
        let warnings = run.warnings.into_iter().collect();
        let mut rgba = run.canvas.map(Pixmap::take).unwrap_or_default();
        if let Show::Only(_) | Show::Above(_) = show {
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
