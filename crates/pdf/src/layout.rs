//! What a document says and how it looks, as paragraphs that flow instead of letters at places: headings, lists, tables and pictures
//! in the order of reading. It is made from where things are on the pages, for files that Word and others can edit.
mod columns;
mod finish;
mod fonts;
mod frame;
mod grid;
mod lines;
mod notes;
mod page;
mod paragraphs;
mod picture;
mod rules;
mod running;
mod tags;
#[cfg(test)]
mod tests;
mod words;

pub use fonts::{FontName, Generic};
pub use lines::{MarkerKind, Numbers};
pub use page::Comment;
pub use picture::Picture;
pub use words::Style;

use crate::{Document, NewBookmark, Target};
use paragraphs::Origin;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

/// Where a picture is that text flows around, or that lies behind the text.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Float {
    /// From the left of the page.
    pub x: f32,
    /// From the top of its paragraph, or of the page if it is behind the text.
    pub y: f32,
    pub behind: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Inline {
    Text(String, Style),
    Tab,
    /// The line ends here, but not the paragraph.
    Break,
    Picture { picture: Picture, size: (f32, f32), float: Option<Float> },
    /// The number of the page, for headers and footers.
    PageNumber(Style),
    /// The number of a note at the foot of the page, by its place in the list of notes.
    Note(usize, Style),
}

/// What fills the gap before a tab.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Leader {
    None,
    Dots,
    Line,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Tab {
    /// From the left of the column.
    pub at: f32,
    /// The text before the next tab ends there, rather than starting there.
    pub right: bool,
    pub leader: Leader,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum Kind {
    #[default]
    Text,
    Title,
    /// With its level, from 1.
    Heading(u8),
}

/// All measures are in points.
#[derive(Clone, Debug, Default)]
pub struct Paragraph {
    pub kind: Kind,
    pub content: Vec<Inline>,
    pub align: Align,
    /// How far its lines are from the start and end of the column, and how much further the first one is.
    pub left: f32,
    pub right: f32,
    pub first: f32,
    /// The space above it, besides that between lines.
    pub before: f32,
    /// The space below it, if what follows has other columns.
    pub after: f32,
    /// From line to line.
    pub leading: f32,
    pub tabs: Vec<Tab>,
    /// The list it is in, and how deep.
    pub list: Option<(usize, usize)>,
    pub page_break: bool,
    pub column_break: bool,
    /// Written from right to left.
    pub backward: bool,
    /// The colour behind it.
    pub shade: Option<[u8; 3]>,
    /// Lines above and below it, as wide as the column.
    pub rules: [Option<Border>; 2],
    /// The places that links lead to.
    pub anchors: Vec<usize>,
    pub(crate) origin: Origin,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Border {
    pub width: f32,
    pub color: [u8; 3],
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Merge {
    #[default]
    None,
    /// The first of several cells below each other that are one.
    Start,
    /// It is a part of the cell above it.
    Below,
}

#[derive(Clone, Debug, Default)]
pub struct Cell {
    pub column: usize,
    /// How many columns it covers.
    pub span: usize,
    pub merge: Merge,
    /// Left, top, right and bottom.
    pub borders: [Option<Border>; 4],
    pub fill: Option<[u8; 3]>,
    pub blocks: Vec<Block>,
    /// The text is halfway between top and bottom.
    pub middle: bool,
    /// Which way the text runs, in quarter turns clockwise.
    pub turn: u8,
}

#[derive(Clone, Debug, Default)]
pub struct Row {
    /// At least this high, or 0 if its text decides.
    pub height: f32,
    /// It is repeated on every page.
    pub header: bool,
    pub cells: Vec<Cell>,
}

#[derive(Clone, Debug, Default)]
pub struct Table {
    /// Their widths.
    pub columns: Vec<f32>,
    pub rows: Vec<Row>,
    /// From the start of the column.
    pub left: f32,
    pub before: f32,
    /// Between the lines and the text.
    pub padding: f32,
    pub(crate) rect: [f32; 4],
    pub(crate) page: usize,
}

#[derive(Clone, Debug)]
pub enum Block {
    Paragraph(Paragraph),
    Table(Table),
}

/// Paragraphs above or below the text on every page.
#[derive(Clone, Debug, Default)]
pub struct Running {
    pub all: Vec<Paragraph>,
    /// For pages with an even number, if they have others.
    pub even: Option<Vec<Paragraph>>,
    /// How far it is from the edge of the page.
    pub distance: f32,
}

/// A part of the document whose pages are of one size with the same number of columns.
#[derive(Clone, Debug, Default)]
pub struct Section {
    pub size: (f32, f32),
    /// Left, top, right and bottom.
    pub margins: [f32; 4],
    /// The widths of the columns and the gaps after them. Empty for a single one.
    pub columns: Vec<(f32, f32)>,
    /// Whether it starts on a new page.
    pub new_page: bool,
    /// The number of its first page, if they are counted anew from there.
    pub first_number: Option<u32>,
    pub blocks: Vec<Block>,
}

/// A note at the foot of a page.
#[derive(Clone, Debug)]
pub struct Note {
    /// Its number or sign, if they are not just counted from 1.
    pub mark: Option<String>,
    pub paragraphs: Vec<Paragraph>,
}

/// A level of a list.
#[derive(Clone, PartialEq, Debug)]
pub struct Level {
    /// With the number that it starts with.
    pub marker: MarkerKind,
    pub style: Style,
    /// Where its text starts, and how far before that the marker is.
    pub left: f32,
    pub hang: f32,
}

/// The height of a line for letters of size 1.
pub(crate) const LINE: f32 = 1.15;

/// Text across every page, such as "Draft".
#[derive(Clone, PartialEq, Debug)]
pub struct Across {
    pub text: String,
    /// The middle of its box on the page, from the top left, and the size of the box before it is turned.
    pub middle: (f32, f32),
    pub size: (f32, f32),
    /// In degrees, counterclockwise.
    pub angle: f32,
    pub color: [u8; 3],
    pub opacity: f32,
}

#[derive(Clone, Debug, Default)]
pub struct Layout {
    pub title: Option<String>,
    pub sections: Vec<Section>,
    pub header: Running,
    pub footer: Running,
    /// The first page has neither header nor footer.
    pub plain_first: bool,
    pub watermarks: Vec<Across>,
    /// The margins of left and right pages mirror each other.
    pub mirrored: bool,
    pub fonts: Vec<FontName>,
    /// Addresses, or numbers of anchors.
    pub links: Vec<Destination>,
    pub lists: Vec<Vec<Level>>,
    pub comments: Vec<Comment>,
    pub notes: Vec<Note>,
    /// How most of the text looks.
    pub body: Option<Style>,
    pub body_leading: f32,
    /// How headings look, by their level.
    pub headings: Vec<(Kind, Style)>,
    /// How many pages have pictures but no text.
    pub only_pictures: usize,
    /// How many pages are pictures because the file does not say what their letters are.
    pub unreadable: usize,
    pub pages: usize,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Destination {
    Address(String),
    Anchor(usize),
    /// Leads nowhere.
    None,
}

impl Layout {
    /// The headings as bookmarks. None is more than one level below the one before.
    pub fn bookmarks(&self) -> Vec<NewBookmark> {
        let mut found: Vec<NewBookmark> = vec![];
        let mut last = None;
        for (at, block) in self.sections.iter().flat_map(|s| &s.blocks).enumerate() {
            let Block::Paragraph(p) = block else { continue };
            let depth = match p.kind {
                Kind::Text => continue,
                Kind::Title => 0,
                Kind::Heading(level) => level.max(1) as usize - 1,
            };
            let text = finish::text(p);
            let title = text.split_whitespace().collect::<Vec<_>>().join(" ");
            if title.is_empty() {
                continue;
            }
            match found.last_mut() {
                // A title can have several lines that look different.
                Some(one) if p.kind == Kind::Title && last.is_some_and(|l| l + 1 == at) => one.title += &format!(" {title}"),
                before => {
                    let depth = depth.min(before.map_or(0, |b| b.depth + 1));
                    found.push(NewBookmark { title, depth, page: p.origin.page, height: p.origin.rect[1].max(0.0) });
                }
            }
            last = (p.kind == Kind::Title).then_some(at);
        }
        found
    }
}

/// Reads a document page by page, so that others can do something in between.
pub struct Reader<'a> {
    document: &'a Document,
    /// The same without the watermark, if PDFrond added it.
    plain: Option<Document>,
    watermark: Option<Across>,
    shared: page::Shared,
    pages: Vec<page::Page>,
}

impl<'a> Reader<'a> {
    pub fn new(document: &'a Document) -> Reader<'a> {
        let (plain, watermark) = document.own_watermark().unzip();
        let shared = page::Shared { tags: tags::Tags::new(plain.as_ref().unwrap_or(document)), ..Default::default() };
        Reader { document, plain, watermark, shared, pages: vec![] }
    }

    /// Reads the next page. Returns whether there are more.
    pub fn next_page(&mut self) -> bool {
        let index = self.pages.len();
        if index < self.document.page_count() {
            self.pages.push(page::read(self.plain.as_ref().unwrap_or(self.document), index, &mut self.shared));
        }
        self.pages.len() < self.document.page_count()
    }

    pub fn finish(self) -> Layout {
        finish::finish(self.plain.as_ref().unwrap_or(self.document), self.pages, self.shared, self.watermark)
    }
}

impl Document {
    /// The whole document as text that flows.
    pub fn layout(&self) -> Layout {
        let mut reader = Reader::new(self);
        while reader.next_page() {}
        reader.finish()
    }
}

/// Turns a target of the PDF into one of the text, if it leads out of the document.
fn address(target: &Target) -> Option<Destination> {
    if let Target::Address(address) = target { Some(Destination::Address(address.clone())) } else { None }
}
