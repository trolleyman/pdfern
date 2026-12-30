//! Headers, footers and watermarks, marked the way Acrobat does, so that both can take them off again.
//! Each is a form drawn from a content stream of its own, and the content of the page stays as it is.
use crate::annotate::{Picture, Rgb, Run, apply, bounds, compressed, corners, dict, draw_outline, fraction, lay_out, name, numbers};
use crate::annotate::{picture_object, string};
use crate::content::write_matrix;
use crate::document::{File, Page, next_operator};
use crate::links::decode_text;
use crate::object::{Dict, Object, Stream};
use crate::parser::Parser;
use crate::stand_in::{Class, StandIn, Style, standard_dict};
use crate::{Document, Error, page_transform};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write;
use std::sync::Arc;
use tiny_skia::Transform;

/// In the dictionary of a content stream made here: what it is for.
const LAYER: &str = "PdfrondLayer";
/// Where Acrobat says what a form is.
const COMPOUND: &str = "ADBE_CompoundType";
/// How much of the size of text its letters reach above and below their line.
const ABOVE: f32 = 0.72;
const BELOW: f32 = 0.21;

/// Text at the top and bottom of pages. In it, `{page}`, `{pages}`, `{date}` and `{file}` stand for what they say.
#[derive(Clone, Debug, PartialEq)]
pub struct HeaderFooter {
    /// Left, centre and right at the top, then at the bottom.
    pub texts: [String; 6],
    /// The size of the text in points, and how far it is from the edges.
    pub size: f32,
    pub margin: f32,
    pub color: Rgb,
    /// The first and last page that count, or none for all.
    pub pages: Option<(usize, usize)>,
    /// The first of these counts, but shows nothing.
    pub skip_first: bool,
    /// The number of the first of these pages.
    pub start: u32,
}

#[derive(Clone)]
pub enum Stamp {
    Text(String),
    Picture(Arc<Picture>),
    /// The picture that the document has already, by its object, with its width and height.
    Kept(u32, f32, f32),
}

/// Text or a picture across pages.
#[derive(Clone)]
pub struct Watermark {
    pub stamp: Stamp,
    /// How much of the page it takes up, from 0 to 1.
    pub size: f32,
    /// In degrees, counterclockwise.
    pub angle: f32,
    pub opacity: f32,
    pub color: Rgb,
    /// Below what is on the page.
    pub under: bool,
    pub pages: Option<(usize, usize)>,
}

/// What the placeholders stand for.
#[derive(Clone, Copy)]
pub struct Facts<'a> {
    pub date: &'a str,
    pub file: &'a str,
    /// The time now, as files have it.
    pub time: &'a str,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Running {
    HeaderFooter,
    Watermark,
}

impl Running {
    fn names(self) -> &'static [&'static str] {
        match self {
            Running::HeaderFooter => &["Header", "Footer"],
            Running::Watermark => &["Watermark"],
        }
    }

    fn is(self, file: &File, form: &Dict) -> bool {
        compound(file, form).is_some_and(|k| self.names().contains(&k.as_str()))
    }
}

impl HeaderFooter {
    pub fn is_empty(&self) -> bool {
        self.texts.iter().all(|t| t.trim().is_empty())
    }
}

/// The pages from the first to the last, as far as there are any.
fn range(pages: Option<(usize, usize)>, count: usize) -> std::ops::Range<usize> {
    let (first, last) = pages.unwrap_or((0, usize::MAX));
    first.min(count)..last.saturating_add(1).min(count).max(first.min(count))
}

/// What Acrobat says that a form is, such as `Header`.
pub(crate) fn compound(file: &File, form: &Dict) -> Option<String> {
    let about = file.get(form, "PieceInfo");
    let kind = file.get(about.dict()?, COMPOUND);
    let kind = kind.dict().map(|d| file.get(d, "Private")).unwrap_or(kind);
    kind.name().map(str::to_string).or_else(|| kind.str().map(decode_text))
}

/// Whether a form is a header, footer or watermark, which are changed in a panel of their own.
pub(crate) fn is_running(file: &File, form: &Dict) -> bool {
    [Running::HeaderFooter, Running::Watermark].iter().any(|k| k.is(file, form))
}

/// Letters that change their shape next to others, or go from right to left, so that a font alone is not enough.
fn needs_shaping(c: char) -> bool {
    matches!(c as u32, 0x300..=0x36F | 0x590..=0x109F | 0x1100..=0x11FF | 0x1780..=0x18AF | 0x1A00..=0x1CFF | 0x200B..=0x200F
        | 0x20D0..=0x20FF | 0xA800..=0xABFF | 0xFB1D..=0xFDFF | 0xFE00..=0xFE0F | 0xFE20..=0xFE2F | 0xFE70..=0xFEFF | 0x1F000..)
}

/// Writes text with fonts that have its letters.
struct Writer<'a> {
    document: &'a Document,
    fonts: Vec<StandIn>,
    /// Draw all other letters as shapes, because a font could not be embedded.
    shapes: bool,
}

impl<'a> Writer<'a> {
    fn new(document: &'a Document, shapes: bool) -> Self {
        let style = Style { family: String::new(), class: Class::Sans, bold: false, italic: false };
        Writer { document, fonts: vec![StandIn::standard(&document.file, &style)], shapes }
    }

    /// A line as content that starts at 0, and its width.
    fn line(&mut self, text: &str, size: f32) -> (String, f32) {
        let text: String = text.chars().map(|c| if c.is_whitespace() { ' ' } else { c }).filter(|c| !c.is_control()).collect();
        self.typed(&text, size).unwrap_or_else(|| self.shaped(&text, size))
    }

    fn typed(&mut self, text: &str, size: f32) -> Option<(String, f32)> {
        let mut parts: Vec<(usize, Vec<u8>)> = vec![];
        let mut wide = 0.0;
        for c in text.chars() {
            if needs_shaping(c) {
                return None;
            }
            let known = self.fonts.iter_mut().enumerate().find_map(|(i, f)| Some((i, f.encode(c)?)));
            let (font, (code, advance)) = match known {
                Some(known) => known,
                None if self.shapes => return None,
                None => {
                    let mut font = StandIn::with(c)?;
                    let code = font.encode(c)?;
                    self.fonts.push(font);
                    (self.fonts.len() - 1, code)
                }
            };
            wide += advance * size / 1000.0;
            match parts.last_mut() {
                Some((last, codes)) if *last == font => codes.extend(code),
                _ => parts.push((font, code)),
            }
        }
        let mut out = String::from("BT ");
        for (font, codes) in parts {
            let _ = write!(out, "/F{font} {size:.3} Tf <");
            codes.iter().for_each(|b| {
                let _ = write!(out, "{b:02X}");
            });
            out.push_str("> Tj ");
        }
        out.push_str("ET\n");
        Some((out, wide))
    }

    fn shaped(&self, text: &str, size: f32) -> (String, f32) {
        let lines = lay_out(self.document, &standard_dict("Helvetica"), text, size, f32::INFINITY);
        let (mut out, mut x) = (String::new(), 0.0);
        for run in lines.iter().flatten() {
            match run {
                Run::Text(bytes, ..) => {
                    let _ = write!(out, "BT /F0 {size:.3} Tf {x:.3} 0 Td <");
                    bytes.iter().for_each(|b| {
                        let _ = write!(out, "{b:02X}");
                    });
                    out.push_str("> Tj ET\n");
                }
                Run::Outline(path, ..) => draw_outline(&mut out, path, size / 1000.0, x, 0.0),
            }
            x += run.width();
        }
        (out, x)
    }

    /// The fonts for the resources of what was written, or none if one can not be embedded.
    fn finish(mut self, objects: &mut Vec<(u32, Object)>) -> Option<Object> {
        let mut fonts = Dict::default();
        for (i, font) in self.fonts.iter_mut().enumerate() {
            let mut one = Dict::default();
            let name = font.add(&self.document.file, &mut one, objects)?;
            fonts.0.insert(format!("F{i}").as_str().into(), one.0.remove(&name)?);
        }
        Some(Object::Dict(fonts.into()))
    }
}

/// Something drawn on a page, before it is a form.
struct Drawn {
    kind: &'static str,
    content: String,
    /// What is drawn on, with the origin at the bottom left of the page as it is displayed.
    area: [f32; 4],
}

fn color(c: Rgb) -> String {
    let [r, g, b] = fraction(c);
    format!("{r:.3} {g:.3} {b:.3} rg\n")
}

fn drawn_lines(wanted: &HeaderFooter, facts: Facts, page: usize, count: usize, size: (f32, f32), writer: &mut Writer) -> Vec<Drawn> {
    let pages = range(wanted.pages, count);
    if !pages.contains(&page) || wanted.skip_first && page == pages.start {
        return vec![];
    }
    let number = |page: usize| (wanted.start as usize + page - pages.start).to_string();
    let filled = |text: &str| {
        // One after the other, so that a file called {page} stays that.
        let all = [("{page}", number(page)), ("{pages}", number(pages.end - 1)), ("{date}", facts.date.into()), ("{file}", facts.file.into())];
        let (mut out, mut rest) = (String::new(), text);
        while let Some(at) = rest.find('{') {
            out.push_str(&rest[..at]);
            rest = &rest[at..];
            let (from, to) = all.iter().find(|a| rest.starts_with(a.0)).map_or(("{", "{"), |a| (a.0, a.1.as_str()));
            out.push_str(to);
            rest = &rest[from.len()..];
        }
        out + rest
    };
    let mut out = vec![];
    for (kind, texts) in [("Header", &wanted.texts[..3]), ("Footer", &wanted.texts[3..])] {
        let base = if kind == "Header" { size.1 - wanted.margin - wanted.size * ABOVE } else { wanted.margin + wanted.size * BELOW };
        let mut content = String::new();
        for (i, text) in texts.iter().enumerate().filter(|t| !t.1.trim().is_empty()) {
            let (line, wide) = writer.line(filled(text).trim(), wanted.size);
            let x = wanted.margin + (size.0 - 2.0 * wanted.margin - wide) * i as f32 / 2.0;
            let _ = write!(content, "q 1 0 0 1 {x:.3} {base:.3} cm\n{line}Q\n");
        }
        if !content.is_empty() {
            let area = [0.0, base - wanted.size * 0.5, size.0, base + wanted.size * 1.2];
            out.push(Drawn { kind, content: color(wanted.color) + &content, area });
        }
    }
    out
}

/// Something of a size in the middle of a page, turned and as large as wanted.
fn across(wanted: &Watermark, own: (f32, f32), page: (f32, f32)) -> (Transform, [f32; 4]) {
    let (sin, cos) = wanted.angle.to_radians().sin_cos();
    let wide = (own.0 * cos).abs() + (own.1 * sin).abs();
    let high = (own.0 * sin).abs() + (own.1 * cos).abs();
    let scale = (page.0 / wide.max(1e-3)).min(page.1 / high.max(1e-3)) * wanted.size;
    let place = Transform::from_translate(-own.0 / 2.0, -own.1 / 2.0)
        .post_concat(Transform::from_row(cos, sin, -sin, cos, 0.0, 0.0))
        .post_scale(scale, scale)
        .post_translate(page.0 / 2.0, page.1 / 2.0);
    // Letters can reach a little further than their box.
    let more = own.1 * 0.3;
    let area = bounds(corners([-more, -more, own.0 + more, own.1 + more]).map(|p| apply(place, p)));
    (place, area)
}

// The content of pages

/// The streams that a page draws, in order.
pub(crate) fn streams(file: &File, page: &Page) -> Vec<Object> {
    let raw = page.dict.raw("Contents");
    match file.resolve(raw) {
        Object::Array(all) => all.to_vec(),
        Object::Null => vec![],
        _ => vec![raw.clone()],
    }
}

/// Which of the streams made here this is, if any.
fn layer(file: &File, object: &Object) -> Option<String> {
    Some(file.resolve(object).stream()?.dict.raw(LAYER).name()?.to_string())
}

fn layer_stream(kind: &str, content: &str) -> Object {
    let mut about = dict([(LAYER, name(kind))]);
    // Compressing would make such short ones longer.
    about.0.insert("Length".into(), Object::Int(content.len() as i64));
    Object::Stream(Arc::new(Stream { dict: about, data: crate::object::Data::Owned(content.as_bytes().into()) }))
}

/// All streams as one, and where each begins.
fn joined(file: &File, list: &[Object]) -> (Vec<u8>, Vec<usize>) {
    let (mut data, mut starts) = (vec![], vec![]);
    for object in list {
        starts.push(data.len());
        if let Some(stream) = file.resolve(object).stream() {
            data.extend(file.decode(stream));
        }
        data.push(b'\n');
    }
    (data, starts)
}

/// Goes through content: each operator with its operands, and where it begins and ends.
fn operators(data: &[u8], mut each: impl FnMut(&[u8], &[Object], usize, usize)) {
    let (mut p, mut operands) = (Parser::content(data), vec![]);
    loop {
        let start = p.pos;
        let Some(op) = next_operator(&mut p, &mut operands) else { return };
        if op == b"BI" {
            p.inline_dict();
            p.pos = (crate::interpret::inline_end(data, (p.pos + 1).min(data.len())) + 2).min(data.len());
        }
        each(op, &operands, start, p.pos);
    }
}

/// The streams with parts of what they are together blanked out.
fn without(file: &File, list: &mut Vec<Object>, cuts: &[(usize, usize)], add: &mut dyn FnMut(Object) -> Object) {
    let (mut data, mut starts) = joined(file, list);
    for (from, to) in cuts {
        data[*from..*to].fill(b' ');
    }
    starts.push(data.len());
    for (i, object) in std::mem::take(list).into_iter().enumerate() {
        let (from, to) = (starts[i], starts[i + 1]);
        if !cuts.iter().any(|(a, b)| *a < to && *b > from) {
            list.push(object);
            continue;
        }
        if data[from..to].iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let mut about = Dict::default();
        if let Some(layer) = layer(file, &object) {
            about.0.insert(LAYER.into(), name(&layer));
        }
        list.push(add(compressed(about, &data[from..to - 1])));
    }
}

/// Whether what comes after all of this has the coordinates of the page again.
fn is_wrapped(kinds: &[Option<String>]) -> bool {
    let is = |k: &Option<String>, kind: &str| k.as_deref() == Some(kind);
    let Some(open) = kinds.iter().position(|k| !is(k, "Under")).filter(|i| is(&kinds[*i], "Open")) else {
        return kinds.iter().all(|k| is(k, "Under"));
    };
    let Some(close) = closing(kinds, open) else { return false };
    kinds[close + 1..].iter().all(|k| is(k, "Header") || is(k, "Over"))
}

/// Where what one opens is closed.
fn closing(kinds: &[Option<String>], open: usize) -> Option<usize> {
    let mut depth = 0;
    for (i, kind) in kinds.iter().enumerate().skip(open) {
        match kind.as_deref() {
            Some("Open") => depth += 1,
            Some("Close") => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return Some(i);
        }
    }
    None
}

/// Puts the content of a page between saving and restoring the coordinates, whatever it does to them.
pub(crate) fn wrap(file: &File, list: &mut Vec<Object>, add: &mut dyn FnMut(Object) -> Object) {
    let (data, _) = joined(file, list);
    let (mut open, mut extra) = (0, vec![]);
    operators(&data, |op, _, _, end| match op {
        b"q" => open += 1,
        // Nothing happens at one too many. Now it would end what is opened here.
        b"Q" if open == 0 => extra.push((end - 1, end)),
        b"Q" => open -= 1,
        _ => {}
    });
    if !extra.is_empty() {
        without(file, list, &extra, add);
    }
    list.insert(0, add(layer_stream("Open", "q\n")));
    list.push(add(layer_stream("Close", &format!("\n{}\n", ["Q"].repeat(open + 1).join(" ")))));
}

/// Takes away what is no longer needed for that.
fn unwrap(file: &File, list: &mut Vec<Object>, new: &HashMap<u32, Object>) {
    loop {
        let kinds: Vec<Option<String>> = list.iter().map(|o| made(file, new, o)).collect();
        let is = |i: usize, kind: &str| kinds[i].as_deref() == Some(kind);
        let Some(last) = kinds.len().checked_sub(1).filter(|i| is(*i, "Close")) else { return };
        let Some(open) = (0..last).rev().find(|i| is(*i, "Open") && closing(&kinds, *i) == Some(last)) else { return };
        list.remove(last);
        list.remove(open);
    }
}

/// The same as `layer`, also for objects that are not in the file yet.
fn made(file: &File, new: &HashMap<u32, Object>, object: &Object) -> Option<String> {
    let known = if let Object::Ref(num, _) = object { new.get(num) } else { None };
    layer(file, known.unwrap_or(object))
}

/// A page without some of these, if it had any.
fn stripped(file: &File, page: &Page, kind: Running, add: &mut dyn FnMut(Object) -> Object) -> Option<(Vec<Object>, Dict)> {
    let resources = page.resources.dict().cloned().unwrap_or_default();
    let mut objects = file.get(&resources, "XObject").dict().cloned().unwrap_or_default();
    let is_it = |o: &Object| {
        file.resolve(o).stream().is_some_and(|s| kind.is(file, &s.dict))
    };
    let names: HashSet<Arc<str>> = objects.0.iter().filter(|(_, o)| is_it(o)).map(|(n, _)| n.clone()).collect();
    let own: &[&str] = if kind == Running::Watermark { &["Under", "Over"] } else { &["Header"] };
    let mut list = streams(file, page);
    // Compressing once took away what says that a form is one, but not the layer that draws it.
    if names.is_empty() && !list.iter().any(|o| layer(file, o).is_some_and(|l| own.contains(&l.as_str()))) {
        return None;
    }
    list.retain(|o| !layer(file, o).is_some_and(|l| own.contains(&l.as_str())));

    // Those of other programs, and of files that lost what tells ours apart.
    let (data, _) = joined(file, &list);
    let mut cuts: Vec<(usize, usize)> = vec![];
    // Where marked content begins, whether it is an artifact, how deep it is, and whether one of them is in it.
    let mut open: Vec<(usize, bool, i32, bool)> = vec![];
    let mut depth = 0;
    operators(&data, |op, operands, start, end| match op {
        b"q" => depth += 1,
        b"Q" => depth -= 1,
        b"BMC" | b"BDC" => open.push((start, operands.first().and_then(Object::name) == Some("Artifact"), depth, false)),
        b"EMC" => {
            if let Some((from, true, before, true)) = open.pop()
                && before == depth
            {
                cuts.retain(|c| c.0 < from);
                cuts.push((from, end));
            }
        }
        b"Do" if operands.last().and_then(Object::name).is_some_and(|n| names.contains(n)) => {
            cuts.push((start, end));
            open.last_mut().into_iter().for_each(|o| o.3 = true);
        }
        _ => {}
    });
    if !cuts.is_empty() {
        without(file, &mut list, &cuts, add);
    }
    objects.0.retain(|n, _| !names.contains(n));
    let mut resources = resources;
    if objects.0.is_empty() {
        resources.0.remove("XObject");
    } else {
        resources.0.insert("XObject".into(), Object::Dict(objects.into()));
    }
    Some((list, resources))
}

impl Document {
    /// A version with this header and footer instead of what there was, or without any.
    /// With `only`, just these pages change, which is for showing it.
    pub fn with_header_footer(&self, wanted: Option<&HeaderFooter>, facts: Facts, only: Option<&[usize]>) -> Result<Document, Error> {
        let Some(wanted) = wanted.filter(|w| !w.is_empty()) else { return self.run(Running::HeaderFooter, BTreeMap::new(), None, facts, only) };
        let sound = wanted.size.is_finite() && (0.5..=1000.0).contains(&wanted.size) && (0.0..=14400.0).contains(&wanted.margin);
        if !sound {
            return Err(Error("the size or margin is not possible".into()));
        }
        let texts = wanted.texts.iter().map(|t| string(t)).collect::<Vec<_>>();
        let mut settings = dict([
            ("Texts", Object::Array(texts.into())),
            ("Size", Object::Real(wanted.size as f64)),
            ("Margin", Object::Real(wanted.margin as f64)),
            ("Color", Object::Array(Arc::new(wanted.color.map(|v| Object::Int(v as i64)).to_vec()))),
            ("SkipFirst", Object::Bool(wanted.skip_first)),
            ("Start", Object::Int(wanted.start as i64)),
        ]);
        settings.0.extend(written_pages(wanted.pages));
        let make = |shapes: bool| {
            let mut writer = Writer::new(self, shapes);
            let mut drawn = BTreeMap::new();
            for page in self.chosen(only) {
                drawn.insert(page, drawn_lines(wanted, facts, page, self.page_count(), self.page_size(page), &mut writer));
            }
            let mut objects = vec![];
            Some((drawn, writer.finish(&mut objects)?, objects))
        };
        let (drawn, fonts, objects) = make(false).or_else(|| make(true)).ok_or_else(|| Error("no font for this text".into()))?;
        let look = Look { resources: dict([("Font", fonts)]), settings, objects, under: false };
        self.run(Running::HeaderFooter, drawn, Some(look), facts, only)
    }

    /// The same for a watermark.
    pub fn with_watermark(&self, wanted: Option<&Watermark>, facts: Facts, only: Option<&[usize]>) -> Result<Document, Error> {
        let is_empty = |w: &&Watermark| matches!(&w.stamp, Stamp::Text(t) if t.trim().is_empty());
        let Some(wanted) = wanted.filter(|w| !is_empty(w)) else { return self.run(Running::Watermark, BTreeMap::new(), None, facts, only) };
        if !(0.001..=10.0).contains(&wanted.size) || !wanted.angle.is_finite() || !(0.0..=1.0).contains(&wanted.opacity) {
            return Err(Error("the size, angle or opacity is not possible".into()));
        }
        let mut settings = dict([
            ("Size", Object::Real(wanted.size as f64)),
            ("Angle", Object::Real(wanted.angle as f64)),
            ("Opacity", Object::Real(wanted.opacity as f64)),
            ("Color", Object::Array(Arc::new(wanted.color.map(|v| Object::Int(v as i64)).to_vec()))),
            ("Under", Object::Bool(wanted.under)),
        ]);
        settings.0.extend(written_pages(wanted.pages));
        let opacity = Object::Real(wanted.opacity as f64);
        let state = dict([("Type", name("ExtGState")), ("ca", opacity.clone()), ("CA", opacity)]);
        let mut resources = dict([("ExtGState", Object::Dict(Arc::new(dict([("G", Object::Dict(state.into()))]))))]);
        let mut objects = vec![];
        let mut picture = |image: Object, w: f32, h: f32| {
            settings.0.insert("Picture".into(), image.clone());
            settings.0.insert("PictureSize".into(), numbers([w, h]));
            resources.0.insert("XObject".into(), Object::Dict(Arc::new(dict([("I", image)]))));
            (format!("{w:.3} 0 0 {h:.3} 0 0 cm /I Do\n"), (w, h))
        };
        let (content, own) = match &wanted.stamp {
            Stamp::Text(text) => {
                settings.0.insert("Text".into(), string(text));
                const SIZE: f32 = 100.0;
                let mut write = |shapes: bool| {
                    let mut writer = Writer::new(self, shapes);
                    let line = writer.line(text.trim(), SIZE);
                    objects.clear();
                    Some((line, writer.finish(&mut objects)?))
                };
                let ((line, wide), fonts) = write(false).or_else(|| write(true)).ok_or_else(|| Error("no font for this text".into()))?;
                resources.0.insert("Font".into(), fonts);
                (format!("{}1 0 0 1 0 {:.3} cm\n{line}", color(wanted.color), SIZE * BELOW), (wide, SIZE * (ABOVE + BELOW)))
            }
            Stamp::Kept(num, w, h) => picture(Object::Ref(*num, self.file.generation(*num)), *w, *h),
            Stamp::Picture(new) => {
                let mut add = |object: Object| {
                    let num = self.file.fresh_number();
                    objects.push((num, object));
                    Object::Ref(num, 0)
                };
                picture(picture_object(new, &mut add), new.width as f32, new.height as f32)
            }
        };
        let pages = range(wanted.pages, self.page_count());
        let drawn = self.chosen(only).into_iter().filter(|p| pages.contains(p)).map(|page| {
            let (place, area) = across(wanted, own, self.page_size(page));
            (page, vec![Drawn { kind: "Watermark", content: format!("/G gs {} cm\n{content}", write_matrix(place)), area }])
        });
        let drawn = drawn.collect();
        self.run(Running::Watermark, drawn, Some(Look { resources, settings, objects, under: wanted.under }), facts, only)
    }

    fn chosen(&self, only: Option<&[usize]>) -> Vec<usize> {
        only.map_or_else(|| (0..self.page_count()).collect(), |o| o.iter().copied().filter(|p| *p < self.page_count()).collect())
    }

    /// Takes the old ones off and puts the new ones on.
    fn run(&self, kind: Running, drawn: BTreeMap<usize, Vec<Drawn>>, look: Option<Look>, facts: Facts, only: Option<&[usize]>) -> Result<Document, Error> {
        let file = &self.file;
        let pages = self.chosen(only);
        if pages.iter().any(|p| file.pages[*p].num.is_none()) {
            return self.with_sound_tree()?.0.run(kind, drawn, look, facts, only);
        }
        if file.next_number() > i32::MAX as u32 - 1000 {
            return Err(Error("the file has no numbers left for new objects".into()));
        }
        let mut new: HashMap<u32, Object> = HashMap::new();
        let mut add = |object: Object| {
            let num = file.fresh_number();
            new.insert(num, object);
            Object::Ref(num, 0)
        };
        let under = look.as_ref().is_some_and(|l| l.under);
        let shared = look.map(|look| {
            let shared = (add(Object::Dict(look.resources.into())), add(Object::Dict(look.settings.into())));
            (shared, look.objects)
        });
        // Pages with the same on them share it.
        let mut forms: HashMap<String, Object> = HashMap::new();
        let mut changed = vec![];
        for index in pages {
            let page = &file.pages[index];
            let Some(num) = page.num else { continue };
            let old = stripped(file, page, kind, &mut add);
            let own = drawn.get(&index).map(Vec::as_slice).unwrap_or_default();
            if old.is_none() && own.is_empty() {
                continue;
            }
            let (list, mut resources) = old.unwrap_or_else(|| (streams(file, page), page.resources.dict().cloned().unwrap_or_default()));
            let mut content = String::new();
            for one in own {
                let Some(((resource, settings), _)) = &shared else { continue };
                // From what is displayed, with the origin at the bottom left, to the page.
                let back = page_transform(page, 1.0).invert().ok_or_else(|| Error("the page has no size".into()))?;
                let back = back.pre_concat(Transform::from_row(1.0, 0.0, 0.0, -1.0, 0.0, self.page_size(index).1));
                let key = format!("{} {} {:?} {}", one.kind, write_matrix(back), one.area, one.content);
                let form = forms.entry(key).or_insert_with(|| {
                    let piece = |private: Object| {
                        Object::Dict(Arc::new(dict([("LastModified", string(facts.time)), ("Private", private)])))
                    };
                    let about = dict([(COMPOUND, piece(name(one.kind))), ("PDFrond", piece(settings.clone()))]);
                    let matrix = [back.sx, back.ky, back.kx, back.sy, back.tx, back.ty];
                    let form = dict([
                        ("Type", name("XObject")),
                        ("Subtype", name("Form")),
                        ("BBox", numbers(one.area)),
                        ("Matrix", numbers(matrix)),
                        ("Resources", resource.clone()),
                        ("LastModified", string(facts.time)),
                        ("PieceInfo", Object::Dict(about.into())),
                    ]);
                    add(compressed(form, one.content.as_bytes()))
                });
                let mut objects = file.get(&resources, "XObject").dict().cloned().unwrap_or_default();
                let free = (0..).map(|n| if n == 0 { format!("Pf{}", one.kind) } else { format!("Pf{}{n}", one.kind) });
                let free = free.into_iter().find(|n| !objects.has(n)).unwrap_or_default();
                let _ = writeln!(content, "/Artifact <</Subtype /{} /Type /Pagination>> BDC q /{free} Do Q EMC", one.kind);
                objects.0.insert(free.as_str().into(), form.clone());
                resources.0.insert("XObject".into(), Object::Dict(objects.into()));
            }
            changed.push((num, page, list, resources, content));
        }
        // What was just made has to be known for going through it again.
        let mut staged = file.clone();
        staged.changes.extend(new.iter().map(|(n, o)| (*n, o.clone())));
        let mut ready = vec![];
        for (num, page, mut list, resources, content) in changed {
            let mut add = |object: Object| {
                let num = file.fresh_number();
                new.insert(num, object);
                Object::Ref(num, 0)
            };
            if !content.is_empty() && under {
                list.insert(0, add(layer_stream("Under", &content)));
            } else if !content.is_empty() {
                let kinds: Vec<Option<String>> = list.iter().map(|o| layer(&staged, o)).collect();
                if !is_wrapped(&kinds) {
                    wrap(&staged, &mut list, &mut add);
                }
                list.push(add(layer_stream(if kind == Running::Watermark { "Over" } else { "Header" }, &content)));
            }
            unwrap(&staged, &mut list, &new);
            let mut page = (*page.dict).clone();
            page.0.insert("Contents".into(), Object::Array(list.into()));
            page.0.insert("Resources".into(), Object::Dict(resources.into()));
            ready.push((num, Object::Dict(page.into())));
        }
        new.extend(shared.into_iter().flat_map(|s| s.1));
        new.extend(ready);
        Ok(self.with(new))
    }

    /// The settings of the first one made here, and what is on the pages at all, also from other programs.
    fn running(&self, kind: Running) -> (bool, Option<Dict>) {
        let file = &self.file;
        let mut seen = HashSet::new();
        let mut any = false;
        for page in &file.pages {
            let Some(objects) = page.resources.dict().and_then(|r| file.get(r, "XObject").dict().cloned()) else { continue };
            for object in objects.0.values() {
                if matches!(object, Object::Ref(num, _) if !seen.insert(*num)) {
                    continue;
                }
                let object = file.resolve(object);
                let Some(form) = object.stream() else { continue };
                if !kind.is(file, &form.dict) {
                    continue;
                }
                any = true;
                let about = file.get(&form.dict, "PieceInfo");
                let own = about.dict().map(|a| file.get(a, "PDFrond")).unwrap_or_default();
                if let Some(settings) = own.dict().and_then(|o| file.get(o, "Private").dict().cloned()) {
                    return (true, Some(settings));
                }
            }
        }
        (any, None)
    }

    /// Without what a page says about its header, footer and watermark for changing them later, which has their text. For redaction.
    pub(crate) fn without_settings(&self, index: usize) -> Document {
        let file = &self.file;
        let Some(page) = file.pages.get(index) else { return self.with([]) };
        let mut resources = page.resources.dict().cloned().unwrap_or_default();
        let mut objects = file.get(&resources, "XObject").dict().cloned().unwrap_or_default();
        let mut changes = vec![];
        for object in objects.0.values_mut() {
            let resolved = file.resolve(object);
            let Some(form) = resolved.stream() else { continue };
            let Some(mut about) = file.get(&form.dict, "PieceInfo").dict().cloned() else { continue };
            // Acrobat keeps the text in its own settings.
            let compound = file.get(&about, COMPOUND).dict().cloned();
            let has_own = compound.as_ref().is_some_and(|c| c.has("DocSettings"));
            if about.0.remove("PDFrond").is_none() && !has_own {
                continue;
            }
            if let Some(mut compound) = compound {
                compound.0.remove("DocSettings");
                about.0.insert(COMPOUND.into(), Object::Dict(compound.into()));
            }
            // Other pages can have the same form.
            let mut dict = form.dict.clone();
            dict.0.insert("PieceInfo".into(), Object::Dict(about.into()));
            let num = file.fresh_number();
            changes.push((num, Object::Stream(Arc::new(Stream { dict, data: form.data.clone() }))));
            *object = Object::Ref(num, 0);
        }
        let (Some(num), false) = (page.num, changes.is_empty()) else { return self.with([]) };
        resources.0.insert("XObject".into(), Object::Dict(objects.into()));
        let mut dict = (*page.dict).clone();
        dict.0.insert("Resources".into(), Object::Dict(resources.into()));
        changes.push((num, Object::Dict(dict.into())));
        self.with(changes)
    }

    /// Whether there are any, also from Acrobat.
    pub fn has_running(&self, kind: Running) -> bool {
        self.running(kind).0
    }

    /// The header and footer that were made here, to change them.
    pub fn header_footer(&self) -> Option<HeaderFooter> {
        let settings = self.running(Running::HeaderFooter).1?;
        let file = &self.file;
        let texts = file.get(&settings, "Texts");
        let texts: Vec<String> = texts.array()?.iter().map(|t| file.resolve(t).str().map(decode_text).unwrap_or_default()).collect();
        let number = |key: &str| file.get(&settings, key).num().map(|v| v as f32);
        Some(HeaderFooter {
            texts: texts.try_into().ok()?,
            size: number("Size")?,
            margin: number("Margin")?,
            color: self.read_color(&settings)?,
            pages: self.read_pages(&settings),
            skip_first: file.get(&settings, "SkipFirst").bool().unwrap_or(false),
            start: file.get(&settings, "Start").int().and_then(|v| v.try_into().ok()).unwrap_or(1),
        })
    }

    pub fn watermark(&self) -> Option<Watermark> {
        let settings = self.running(Running::Watermark).1?;
        let file = &self.file;
        let number = |key: &str| file.get(&settings, key).num().map(|v| v as f32);
        let stamp = match settings.raw("Picture") {
            Object::Ref(num, _) => {
                let [w, h] = file.numbers(settings.raw("PictureSize"))[..] else { return None };
                Stamp::Kept(*num, w as f32, h as f32)
            }
            _ => Stamp::Text(decode_text(file.get(&settings, "Text").str()?)),
        };
        Some(Watermark {
            stamp,
            size: number("Size")?,
            angle: number("Angle")?,
            opacity: number("Opacity")?,
            color: self.read_color(&settings)?,
            under: file.get(&settings, "Under").bool().unwrap_or(false),
            pages: self.read_pages(&settings),
        })
    }

    /// The document without the text across all of its pages that PDFrond added, and that text.
    pub(crate) fn own_watermark(&self) -> Option<(Document, crate::layout::Across)> {
        let mark = self.watermark()?;
        let Stamp::Text(text) = &mark.stamp else { return None };
        if self.page_count() == 0 || range(mark.pages, self.page_count()) != (0..self.page_count()) {
            return None;
        }
        const SIZE: f32 = 100.0;
        let page = self.page_size(0);
        let wide = Writer::new(self, false).line(text.trim(), SIZE).1;
        let place = across(&mark, (wide, SIZE * (ABOVE + BELOW)), page).0;
        let scale = place.sx.hypot(place.ky);
        let plain = self.with_watermark(None, Facts { date: "", file: "", time: "D:20000101000000Z" }, None).ok()?;
        let across = crate::layout::Across {
            text: text.trim().into(),
            middle: (page.0 / 2.0, page.1 / 2.0),
            size: (wide * scale, crate::layout::LINE * SIZE * scale),
            angle: mark.angle,
            color: mark.color,
            opacity: mark.opacity,
        };
        Some((plain, across))
    }

    fn read_color(&self, settings: &Dict) -> Option<Rgb> {
        let parts: Vec<u8> = self.file.numbers(settings.raw("Color")).iter().map(|v| *v as u8).collect();
        parts.try_into().ok()
    }

    fn read_pages(&self, settings: &Dict) -> Option<(usize, usize)> {
        let [first, last] = self.file.numbers(settings.raw("Pages"))[..] else { return None };
        Some((first as usize, last as usize))
    }
}

fn written_pages(pages: Option<(usize, usize)>) -> Option<(Arc<str>, Object)> {
    let (first, last) = pages?;
    Some(("Pages".into(), Object::Array(vec![Object::Int(first as i64), Object::Int(last as i64)].into())))
}

/// What all that is drawn has in common.
struct Look {
    resources: Dict,
    settings: Dict,
    objects: Vec<(u32, Object)>,
    under: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::object::Data;

    const FACTS: Facts = Facts { date: "29 December 2026", file: "report.pdf", time: "D:20261229120000+00'00'" };

    /// Pages of 300 by 200 whose visible part does not start at 0, the second of another size.
    fn pages(rotate: u16, content: &str) -> Document {
        let kids: String = (0..4).map(|i| format!("{} 0 R ", 10 + i)).collect();
        let size = |i: usize| if i == 1 { "/MediaBox[0 0 500 600]/CropBox[50 60 450 560]" } else { "" };
        let all: String = (0..4).map(|i| format!("{} 0 obj <</Type/Page/Parent 2 0 R{}/Contents 4 0 R>> endobj\n", 10 + i, size(i))).collect();
        let file = format!(
            "%PDF-1.7\n1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj\n2 0 obj <</Type/Pages/Count 4/Kids[{kids}]/MediaBox[0 0 400 300]\
             /CropBox[10 20 310 220]/Rotate {rotate}/Resources<</Font<</F 5 0 R>>>>>> endobj\n{all}\
             4 0 obj <</Length {}>> stream\n{content}\nendstream endobj\n\
             5 0 obj <</Type/Font/Subtype/Type1/BaseFont/Helvetica>> endobj\ntrailer <</Root 1 0 R/Size 20>>",
            content.len()
        );
        Document::open(file.into_bytes()).unwrap()
    }

    const PLAIN: &str = "0.5 0 0 0.5 30 40 cm 1 0 0 rg 100 100 90 60 re f BT /F 20 Tf 0 g 60 200 Td (Words here) Tj ET";
    /// Saves without restoring, restores without having saved, and clips what comes after.
    const BAD: &str = "1 0 0 rg Q Q q 2 0 0 2 5 5 cm 40 40 30 30 re f q 0 1 0 rg Q Q 60 60 80 80 re W n 0 0 1 rg Q 70 70 200 60 re f q 3 0 0 3 0 0 cm q";

    fn footer() -> HeaderFooter {
        let texts = ["", "{file}", "", "Left", "Page {page} of {pages}", "{date}"].map(str::to_string);
        HeaderFooter { texts, size: 10.0, margin: 20.0, color: [200, 0, 0], pages: None, skip_first: false, start: 1 }
    }

    fn draft(under: bool) -> Watermark {
        Watermark { stamp: Stamp::Text("DRAFT".into()), size: 0.8, angle: 45.0, opacity: 0.5, color: [0, 0, 255], under, pages: None }
    }

    fn again(document: &Document) -> Document {
        Document::open(document.save()).unwrap()
    }

    fn look(document: &Document, page: usize) -> Vec<u8> {
        document.render(page, 1.0).unwrap().rgba
    }

    fn same(a: &Document, b: &Document) -> bool {
        (0..a.page_count()).all(|p| look(a, p) == look(b, p))
    }

    fn words(document: &Document, page: usize) -> String {
        document.text(page).unwrap().iter().map(|c| c.text.as_str()).collect()
    }

    #[test]
    fn removing_leaves_the_page_as_it_was() {
        for content in [PLAIN, BAD, ""] {
            for rotate in [0, 90, 180, 270] {
                let old = pages(rotate, content);
                let both = old.with_header_footer(Some(&footer()), FACTS, None).unwrap();
                assert!((0..4).all(|p| look(&old, p) != look(&both, p)), "{rotate}");
                let marked = again(&both).with_watermark(Some(&draft(false)), FACTS, None).unwrap();
                let marked = again(&marked);
                assert!(marked.has_running(Running::Watermark) && marked.has_running(Running::HeaderFooter));
                // In either order.
                let first = marked.with_watermark(None, FACTS, None).unwrap();
                assert!(same(&first, &both), "{rotate} {content}");
                let second = marked.with_header_footer(None, FACTS, None).unwrap().with_watermark(None, FACTS, None).unwrap();
                for new in [first.with_header_footer(None, FACTS, None).unwrap(), second] {
                    let new = again(&new);
                    assert!(same(&new, &old), "{rotate} {content}");
                    assert!(!new.has_running(Running::Watermark) && !new.has_running(Running::HeaderFooter));
                    let whole = String::from_utf8_lossy(&new.save_anew()).into_owned();
                    assert!(!whole.contains("Pdfrond") && !whole.contains("PDFrond") && !whole.contains(COMPOUND), "{whole}");
                }
            }
        }
    }

    #[test]
    fn compressing_keeps_them_changeable() {
        let marked = again(&pages(0, PLAIN).with_watermark(Some(&draft(false)), FACTS, None).unwrap().with_header_footer(Some(&footer()), FACTS, None).unwrap());
        let mut shrinker = crate::shrink::Shrinker::new(&marked);
        while shrinker.step() {}
        let small = Document::open(shrinker.finish(crate::shrink::Level::Best)).unwrap();
        assert!(small.watermark().is_some() && small.header_footer().is_some());
        assert!(!small.with_watermark(None, FACTS, None).unwrap().has_running(Running::Watermark));
    }

    #[test]
    fn lines_are_where_they_should_be() {
        for content in [PLAIN, BAD] {
            for rotate in [0, 90, 180, 270] {
                let old = pages(rotate, content);
                let new = again(&old.with_header_footer(Some(&footer()), FACTS, None).unwrap());
                for page in 0..4 {
                    let (w, h) = new.page_size(page);
                    let text = new.text(page).unwrap();
                    let own = &text[old.text(page).unwrap().len()..];
                    let find = |wanted: &str| {
                        let whole: String = own.iter().map(|c| c.text.as_str()).collect();
                        let at = whole.find(wanted).unwrap_or_else(|| panic!("{wanted} in {whole}"));
                        (&own[at], &own[at + wanted.len() - 1])
                    };
                    let (first, last) = find("report.pdf");
                    let middle = (first.x + last.x + last.width) / 2.0;
                    assert!((middle - w / 2.0).abs() < 0.5 && first.turn == 0 && (15.0..25.0).contains(&first.y), "{rotate} {first:?}");
                    let (first, _) = find("Left");
                    assert!((first.x - 20.0).abs() < 0.5 && (h - 35.0..h - 20.0).contains(&(first.y + first.height / 2.0)), "{first:?}");
                    let (_, last) = find("29 December 2026");
                    assert!((last.x + last.width - w + 20.0).abs() < 0.5, "{last:?}");
                    find(&format!("Page {} of 4", page + 1));
                }
            }
        }
    }

    #[test]
    fn numbers_and_ranges() {
        let old = pages(0, "");
        let some = HeaderFooter { pages: Some((1, 9)), skip_first: true, start: 5, ..footer() };
        let new = old.with_header_footer(Some(&some), FACTS, None).unwrap();
        assert!(new.same_page(&old, 0) && new.same_page(&old, 1));
        assert!(words(&new, 2).contains("Page 6 of 7") && words(&new, 3).contains("Page 7 of 7"));
        let named = Facts { file: "{page}.pdf", ..FACTS };
        assert!(words(&old.with_header_footer(Some(&footer()), named, None).unwrap(), 0).contains("{page}.pdf"));
        // The settings come back, and new ones replace the old.
        let new = again(&new);
        assert_eq!(new.header_footer(), Some(some));
        let new = new.with_header_footer(Some(&footer()), FACTS, None).unwrap();
        assert!(words(&new, 2).contains("Page 3 of 4") && !words(&new, 2).contains("Page 6"));
        // Only some pages, to show it.
        let shown = old.with_header_footer(Some(&footer()), FACTS, Some(&[2])).unwrap();
        assert!(shown.same_page(&old, 1) && words(&shown, 2).contains("Page 3 of 4"));
        let empty = HeaderFooter { texts: Default::default(), ..footer() };
        assert!(same(&new.with_header_footer(Some(&empty), FACTS, None).unwrap(), &old));
    }

    #[test]
    fn watermarks_below_and_above() {
        let old = pages(90, "1 0 0 rg 0 0 400 140 re f");
        let pixel = |d: &Document, x: usize, y: usize| {
            let r = d.render(0, 1.0).unwrap();
            <[u8; 3]>::try_from(&r.rgba[(y * r.width as usize + x) * 4..][..3]).unwrap()
        };
        let picture = Picture::from_rgba(2, 1, &[0, 255, 0, 255, 0, 255, 0, 255]).unwrap();
        let mark = Watermark { stamp: Stamp::Picture(Arc::new(picture)), angle: 0.0, opacity: 1.0, size: 1.0, ..draft(true) };
        // The left of the displayed page is red.
        let below = again(&old.with_watermark(Some(&mark), FACTS, None).unwrap());
        assert_eq!((pixel(&below, 60, 150), pixel(&below, 160, 150), pixel(&below, 160, 20)), ([255, 0, 0], [0, 255, 0], [255; 3]));
        let Some(kept) = below.watermark() else { panic!("no settings") };
        assert!(kept.under && matches!(kept.stamp, Stamp::Kept(_, 2.0, 1.0)));
        // With the picture that is there already.
        let above = Watermark { under: false, opacity: 0.5, ..kept };
        let above = again(&below.with_watermark(Some(&above), FACTS, None).unwrap());
        let mixed = pixel(&above, 60, 150);
        assert!((120..136).contains(&mixed[0]) && (120..136).contains(&mixed[1]), "{mixed:?}");
        assert!(same(&above.with_watermark(None, FACTS, None).unwrap(), &old));
        // It is not in the way of the text, nor of moving things.
        let old = pages(0, PLAIN);
        let new = old.with_watermark(Some(&draft(false)), FACTS, None).unwrap();
        assert_eq!(words(&new, 0), words(&old, 0));
        assert_eq!(new.items(0).unwrap().list.len(), old.items(0).unwrap().list.len());
    }

    #[test]
    fn after_other_changes() {
        for content in [PLAIN, BAD] {
            let old = pages(90, content);
            let new = old.with_header_footer(Some(&footer()), FACTS, None).unwrap().with_watermark(Some(&draft(true)), FACTS, None).unwrap();
            let size = (420.0, 595.0);
            let new = again(&new.resize_pages(&[0, 1, 2, 3], size, true).unwrap());
            let new = new.with_header_footer(Some(&footer()), FACTS, None).unwrap().with_watermark(Some(&draft(false)), FACTS, None).unwrap();
            let same_size = old.resize_pages(&[0, 1, 2, 3], size, true).unwrap();
            let fresh = same_size.with_header_footer(Some(&footer()), FACTS, None).unwrap().with_watermark(Some(&draft(false)), FACTS, None).unwrap();
            assert!(same(&new, &fresh));
            let gone = new.with_watermark(None, FACTS, None).unwrap().with_header_footer(None, FACTS, None).unwrap();
            assert!(same(&gone, &same_size));
        }
    }

    #[test]
    fn those_of_acrobat_can_go() {
        let own = "q 1 0 0 rg 20 40 50 50 re f Q\nQ\n/Artifact <</Contents (x)/Subtype /Watermark /Type /Pagination >>BDC \nq\n0.7 0.7 -0.7 0.7 90 60 cm\n/Fm0 Do\nQ\nEMC \n\
            /Artifact <</Subtype /Footer>>BDC q 0 0 1 rg 100 100 20 20 re f Q EMC /P BMC 0 1 0 rg 60 60 20 20 re f EMC";
        let form = "0 0 0 rg 0 0 80 30 re f";
        let file = |content: &str| {
            let file = format!(
                "%PDF-1.7\n1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj 2 0 obj <</Type/Pages/Count 1/Kids[3 0 R]>> endobj\n\
                 3 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 200 200]/Contents[6 0 R 4 0 R]/Resources<</XObject<</Fm0 5 0 R>>>>>> endobj\n\
                 4 0 obj <</Length {}>> stream\n{content}\nendstream endobj\n6 0 obj <</Length 2>> stream\nq\n\nendstream endobj\n\
                 5 0 obj <</Type/XObject/Subtype/Form/BBox[0 0 80 30]/PieceInfo<</ADBE_CompoundType<</Private/Watermark>>>>/Length {}>> stream\n\
                 {form}\nendstream endobj\ntrailer <</Root 1 0 R/Size 7>>",
                content.len(),
                form.len()
            );
            Document::open(file.into_bytes()).unwrap()
        };
        let old = file(own);
        assert!(old.has_running(Running::Watermark) && !old.has_running(Running::HeaderFooter) && old.watermark().is_none());
        let new = again(&old.with_watermark(None, FACTS, None).unwrap());
        let start = own.find("/Artifact").unwrap();
        let end = own.find("EMC").unwrap() + 3;
        let without = file(&format!("{}{}", &own[..start], &own[end..]));
        assert!(look(&new, 0) == look(&without, 0) && look(&new, 0) != look(&old, 0));
        let content: Vec<u8> = streams(&new.file, &new.file.pages[0]).iter().flat_map(|o| new.file.decode(new.file.resolve(o).stream().unwrap())).collect();
        assert!(!String::from_utf8_lossy(&content).contains("Watermark"));
        // Its footer is part of the page, as word processors write them, and stays.
        assert!(String::from_utf8_lossy(&content).contains("/Footer"));
    }

    #[test]
    fn redaction_forgets_the_settings() {
        let texts = ["Secret", "", "", "", "Footer", ""].map(str::to_string);
        let first = HeaderFooter { pages: Some((0, 0)), texts, ..footer() };
        let old = pages(0, PLAIN).with_header_footer(Some(&first), FACTS, None).unwrap();
        let new = again(&old.redact(&[(0, [0.0, 0.0, 300.0, 40.0])]).unwrap().document);
        assert!(words(&new, 0).contains("Footer") && !words(&new, 0).contains("Secret"));
        assert_eq!(new.header_footer(), None);
        let all: String = new.file.objects().iter().map(|(n, _)| new.dump(*n)).map(|(o, d)| o + &String::from_utf8_lossy(&d)).collect();
        let bytes: String = "Secret".bytes().map(|b| format!("{b}, ")).collect();
        assert!(!all.contains("Secret") && !all.contains(bytes.trim_end_matches(", ")) && !all.contains("536563726574"));
        // What is left can still be removed.
        let gone = new.with_header_footer(None, FACTS, None).unwrap();
        assert!(!words(&gone, 0).contains("Footer"));
    }

    #[test]
    fn a_page_shares_its_content() {
        // All have the same stream, which must stay as it is.
        let old = pages(0, BAD);
        let new = old.with_header_footer(Some(&HeaderFooter { pages: Some((0, 0)), ..footer() }), FACTS, None).unwrap();
        assert!((1..4).all(|p| look(&new, p) == look(&old, p)));
        assert!(matches!(&new.file.object(4), Object::Stream(s) if matches!(s.data, Data::File(_))));
    }
}
