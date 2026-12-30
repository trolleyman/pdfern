//! What a page draws and how it looks: letters with their font and colour, pictures, and lines. For turning pages into other files.
use crate::document::File;
use crate::object::{Dict, Object};
use crate::{Document, Error, page_transform};
use std::sync::Arc;
use tiny_skia::{Path, Transform};

/// What a font looks like, by what the file says about it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Look {
    /// Without the tag of a font that is only there in part.
    pub name: String,
    /// The family, if the file names it.
    pub family: Option<String>,
    pub bold: bool,
    pub italic: bool,
    pub serif: bool,
    pub mono: bool,
}

impl Look {
    pub fn new(file: &File, font: &Dict) -> Look {
        let inner = file.get(font, "DescendantFonts");
        let inner = inner.array().and_then(|a| a.first()).map(|o| file.resolve(o)).unwrap_or_default();
        let descriptor = file.get(inner.dict().unwrap_or(font), "FontDescriptor");
        let empty = Dict::default();
        let descriptor = descriptor.dict().unwrap_or(&empty);
        let full = file.get(font, "BaseFont").name().or(file.get(descriptor, "FontName").name()).unwrap_or_default().to_string();
        // Names hold each byte as the char with the same value.
        let bytes: Vec<u8> = full.chars().map(|c| c as u8).collect();
        let full = String::from_utf8(bytes).unwrap_or(full);
        let name = full.split_once('+').map_or(full.as_str(), |(tag, rest)| if tag.len() == 6 { rest } else { &full }).to_string();
        let lower = name.to_ascii_lowercase();
        let has = |words: &[&str]| words.iter().any(|w| lower.contains(w));
        let starts = |words: &[&str]| words.iter().any(|w| lower.starts_with(w));
        let number = |k: &str| file.get(descriptor, k).num().unwrap_or(0.0);
        let flags = number("Flags") as i64;
        let tex_bold = starts(&["cmbx", "cmssbx", "cmb1", "sfbx", "ecbx", "cmbsy", "cmmib"]);
        let tex_italic = starts(&["cmti", "cmsl", "cmmi", "cmbxti", "cmssi", "sfti", "ecti", "cmitt"]);
        let family = file.get(descriptor, "FontFamily").str().map(crate::links::decode_text).filter(|f| !f.trim().is_empty());
        let medium = lower.ends_with("-medi") || lower.contains("-mediital") || lower.ends_with("medi");
        let mono = flags & 1 != 0 || has(&["courier", "mono", "consol", "typewriter", "menlo", "monaco"]) || starts(&["cmtt", "sftt", "ectt"]);
        let sans = has(&["helvet", "arial", "sans", "calibri", "verdana", "tahoma", "gothic", "segoe"]) || starts(&["cmss", "sfss", "ecss"]);
        Look {
            bold: number("FontWeight") >= 600.0
                || flags & 1 << 18 != 0
                || has(&["bold", "demi", "black", "heavy"])
                || medium
                || tex_bold,
            italic: number("ItalicAngle").abs() > 1.0 && number("ItalicAngle").abs() < 45.0
                || flags & 1 << 6 != 0
                || has(&["italic", "oblique", "-ital", "-it", "slanted", "kursiv"])
                || tex_italic,
            serif: !mono && !sans && (flags & 2 != 0 || has(&["times", "serif", "roman", "georgia", "garamond", "cambria"]) || starts(&["cm", "sfrm", "ecrm"])),
            mono,
            name,
            family,
        }
    }
}

/// A letter, or what a font draws as one, such as "fi".
#[derive(Clone, Debug)]
pub(crate) struct Letter {
    pub text: String,
    /// Its box, from below the line to above most letters.
    pub rect: [f32; 4],
    /// Where it starts and ends on the line it stands on.
    pub from: (f32, f32),
    pub to: (f32, f32),
    pub size: f32,
    /// Its place in the list of fonts.
    pub font: usize,
    pub color: [u8; 3],
    pub opacity: f32,
    /// Which way it runs, in quarter turns clockwise.
    pub turn: u8,
    /// It runs in none of these directions.
    pub askew: bool,
    /// For text that is written from top to bottom.
    pub vertical: bool,
    /// Made bold by an outline, or italic by slanting it.
    pub heavy: bool,
    pub leaning: bool,
    pub seen: bool,
    /// What the file says it belongs to, as a number that the structure of the document uses.
    pub tag: Option<i64>,
    /// Marked as not being part of the text, such as page numbers.
    pub artifact: bool,
    /// The annotation that draws it.
    pub annotation: Option<usize>,
}

pub(crate) struct Image {
    pub object: Object,
    pub id: Option<u32>,
    pub resources: Dict,
    pub ctm: Transform,
    pub clip: [f32; 4],
    pub color: [f32; 3],
    pub annotation: Option<usize>,
}

/// Lines or an area.
pub(crate) struct Drawn {
    /// As short straight lines.
    pub lines: Vec<Vec<(f32, f32)>>,
    pub bounds: [f32; 4],
    pub fill: Option<[u8; 3]>,
    pub stroke: Option<[u8; 3]>,
    pub width: f32,
    pub annotation: Option<usize>,
}

/// A page with thousands of pictures or a map is not worth more than this.
const MOST: usize = 60_000;

#[derive(Default)]
pub(crate) struct Record {
    pub letters: Vec<Letter>,
    pub images: Vec<Image>,
    pub drawn: Vec<Drawn>,
    pub fonts: Vec<Arc<crate::font::Font>>,
    /// Areas filled with a gradient.
    pub shaded: Vec<[f32; 4]>,
    /// Drawings that were taken from another PDF, as TeX does with figures.
    pub figures: Vec<[f32; 4]>,
    /// Areas that hide what was drawn before, with how many letters there were by then.
    pub covers: Vec<(usize, [f32; 4])>,
    /// The annotation being drawn.
    pub annotation: Option<usize>,
    /// The marks around what is being drawn: their number, and whether they say that it is not part of the text.
    pub marks: Vec<(Option<i64>, bool)>,
    points: usize,
}

pub(crate) fn bytes(color: [f32; 3]) -> [u8; 3] {
    color.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8)
}

impl Record {
    pub fn font(&mut self, font: &Arc<crate::font::Font>) -> usize {
        self.fonts.iter().rposition(|f| Arc::ptr_eq(f, font)).unwrap_or_else(|| {
            self.fonts.push(font.clone());
            self.fonts.len() - 1
        })
    }

    pub fn letter(&mut self, mut letter: Letter) {
        let numbers = [letter.rect[0], letter.rect[1], letter.rect[2], letter.rect[3], letter.size];
        if self.letters.len() < MOST * 10 && numbers.iter().all(|v| v.is_finite() && v.abs() < 1e6) {
            letter.tag = self.marks.iter().rev().find_map(|m| m.0);
            letter.artifact = self.marks.iter().any(|m| m.1);
            letter.annotation = self.annotation;
            self.letters.push(letter);
        }
    }

    pub fn image(&mut self, mut image: Image) {
        if self.images.len() < MOST {
            image.annotation = self.annotation;
            self.images.push(image);
        }
    }

    /// `opaque` if nothing shows through its filling.
    pub fn path(&mut self, path: &Path, ctm: Transform, clip: [f32; 4], fill: Option<[u8; 3]>, stroke: Option<([u8; 3], f32)>, opaque: bool) {
        if self.points > MOST * 10 || self.drawn.len() > MOST {
            return;
        }
        let lines = crate::interpret::flat(path, ctm);
        self.points += lines.iter().map(Vec::len).sum::<usize>();
        let b = crate::annotate::bounds(lines.iter().flatten().copied());
        let bounds = [b[0].max(clip[0]), b[1].max(clip[1]), b[2].min(clip[2]), b[3].min(clip[3])];
        let seen = bounds.iter().all(|v| v.is_finite()) && bounds[2] >= bounds[0] - 0.01 && bounds[3] >= bounds[1] - 0.01;
        if lines.is_empty() || !seen {
            return;
        }
        let straight = |w: &[(f32, f32)]| (w[0].0 - w[1].0).abs() < 0.1 || (w[0].1 - w[1].1).abs() < 0.1;
        if opaque && lines.len() == 1 && lines[0].len() == 5 && lines[0].windows(2).all(straight) && bounds[2] - bounds[0] > 3.0 && bounds[3] - bounds[1] > 3.0 {
            self.covers.push((self.letters.len(), bounds));
        }
        let (stroke, width) = stroke.map_or((None, 0.0), |(c, w)| (Some(c), w));
        self.drawn.push(Drawn { lines, bounds, fill, stroke, width, annotation: self.annotation });
    }
}

impl Document {
    /// Everything that a page draws, in the order of drawing.
    pub(crate) fn record(&self, index: usize) -> Result<Record, Error> {
        if let Some(complete) = self.completed(index) {
            return complete.record(index);
        }
        let page = self.page(index)?;
        let (w, h) = self.page_size(index);
        let size = (w.ceil() as u32, h.ceil() as u32);
        let mut run = crate::interpret::Interpreter::new(&self.file, &self.cache, size, page_transform(page, 1.0));
        run.record = Some(Default::default());
        run.page(page);
        Ok(run.record.map(|r| *r).unwrap_or_default())
    }
}
