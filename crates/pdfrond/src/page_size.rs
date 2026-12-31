//! Changing the size of pages, and with it that of what is on them.
//! Without scaling, only the boxes of a page change, around the same middle, so everything else stays as it is in the file.
//! With scaling, a matrix goes before the content of the page, and all numbers of its annotations, form fields and of links
//! to places on it are changed, so that they can be edited as before.
use crate::annotate::{compressed, string};
use crate::document::Page;
use crate::links::decode_text;
use crate::object::{Dict, Object, Stream};
use crate::{Document, Error};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

/// The shortest and longest side of a page in points. Other programs do not go further than this.
const SIDES: std::ops::RangeInclusive<f32> = 3.0..=14400.0;
const DEEPEST: usize = 100;

/// Where points of a page go: each is scaled, then moved.
#[derive(Clone, Copy, PartialEq)]
struct Fit {
    scale: f64,
    by: [f64; 2],
}

impl Fit {
    fn to(self, v: f64, axis: usize) -> f64 {
        rounded(v * self.scale + self.by[axis])
    }
}

/// Three decimals are plenty for points.
fn rounded(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

fn reals<const N: usize>(values: [f64; N]) -> Object {
    Object::Array(Arc::new(values.map(Object::Real).to_vec()))
}

/// The text with the size that `Tf` sets scaled, or none if it is 0, which stands for as large as fits.
fn scaled_font(text: &[u8], scale: f64) -> Option<String> {
    let text = String::from_utf8_lossy(text);
    let mut words: Vec<String> = text.split_whitespace().map(str::to_string).collect();
    let at = words.iter().rposition(|w| w == "Tf")?.checked_sub(1)?;
    let size: f64 = words[at].parse().ok().filter(|s| *s > 0.0)?;
    words[at] = rounded(size * scale).to_string();
    Some(words.join(" "))
}

/// Formatted text with its sizes scaled, such as `12pt`. Only inside of tags, or anywhere if there are none.
fn scaled_style(text: &str, scale: f64) -> String {
    let mut out = String::new();
    let mut rest = 0;
    for (at, _) in text.match_indices("pt") {
        let before = &text[..at];
        let start = before.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.').len();
        let in_tag = before.rfind('<').map_or(!text.contains('<'), |open| before.rfind('>').is_none_or(|close| close < open));
        if let Ok(size) = before[start..].parse::<f64>()
            && in_tag
        {
            out.push_str(&text[rest..start]);
            out.push_str(&rounded(size * scale).to_string());
            rest = at;
        }
    }
    out + &text[rest..]
}

impl Document {
    /// A version in which some pages have another size, in points as they are displayed. What is on them stays in the middle.
    /// With `scale` it becomes as large as fits, and otherwise it keeps its size, even if it is larger than the page then.
    pub fn resize_pages(&self, pages: &[usize], size: (f32, f32), scale: bool) -> Result<Document, Error> {
        if !SIDES.contains(&size.0) || !SIDES.contains(&size.1) {
            return Err(Error("pages can not have this size".into()));
        }
        for index in pages {
            self.page(*index)?;
        }
        // Pages that are not objects of their own become that.
        if pages.iter().any(|p| self.file.pages[*p].num.is_none()) {
            return self.with_sound_tree()?.0.resize_pages(pages, size, scale);
        }
        let pages: HashSet<usize> = pages.iter().copied().collect();
        let (changes, fits, patterns, on) = Default::default();
        let mut work = Resize { document: self, changes, fits, patterns, on };
        for page in &self.file.pages {
            let list = self.file.get(&page.dict, "Annots");
            let numbers: HashSet<u32> = list.array().unwrap_or_default().iter().filter_map(number).collect();
            numbers.into_iter().for_each(|n| *work.on.entry(n).or_default() += 1);
        }
        for index in pages {
            let now = self.page_size(index);
            if (now.0 - size.0).abs() > 0.01 || (now.1 - size.1).abs() > 0.01 {
                work.page(index, size, scale);
            }
        }
        if !work.fits.is_empty() {
            work.destinations();
        }
        let scaled: Vec<(usize, f32)> = work.fits.iter().map(|(page, fit)| (*page, fit.scale as f32)).collect();
        self.with(work.changes).with_texts_redrawn(&scaled)
    }

    /// Whether a page says that it only shows a part of itself.
    fn is_cropped(&self, page: &Page) -> bool {
        let mut node = (*page.dict).clone();
        for _ in 0..DEEPEST {
            if let [a, b, c, d] = self.file.numbers(node.raw("MediaBox"))[..] {
                let [l, t, r, h] = page.crop;
                return l > a.min(c) + 0.01 || t > b.min(d) + 0.01 || r < a.max(c) - 0.01 || h < b.max(d) - 0.01;
            }
            let Some(above) = self.file.get(&node, "Parent").dict().cloned() else { break };
            node = above;
        }
        false
    }
}

fn number(object: &Object) -> Option<u32> {
    if let Object::Ref(num, _) = object { Some(*num) } else { None }
}

struct Resize<'a> {
    document: &'a Document,
    changes: BTreeMap<u32, Object>,
    /// The pages that are scaled.
    fits: HashMap<usize, Fit>,
    /// Patterns that were scaled already, as pages often share them.
    patterns: HashMap<u32, Vec<(Fit, Object)>>,
    /// On how many pages each annotation is.
    on: HashMap<u32, usize>,
}

impl Resize<'_> {
    fn object(&self, num: u32) -> Object {
        self.changes.get(&num).cloned().unwrap_or_else(|| self.document.file.object(num))
    }

    fn add(&mut self, object: Object) -> Object {
        let num = self.document.file.fresh_number();
        self.changes.insert(num, object);
        Object::Ref(num, 0)
    }

    fn page(&mut self, index: usize, size: (f32, f32), scale: bool) {
        let file = &self.document.file;
        let page = &file.pages[index];
        let Some(num) = page.num else { return };
        // As the page itself sees it, before it is turned.
        let (w, h) = if page.rotate % 180 == 0 { size } else { (size.1, size.0) };
        let (w, h) = (rounded(w as f64), rounded(h as f64));
        let [x0, y0, x1, y1] = page.crop;
        let middle = [(x0 + x1) / 2.0, (y0 + y1) / 2.0];
        let mut new = (*page.dict).clone();
        let grown = (w / (x1 - x0)).min(h / (y1 - y0));
        // Also at the same scale if something is cut off, which would show beside it.
        let [left, bottom] = if scale && ((grown - 1.0).abs() > 1e-4 || self.document.is_cropped(page)) {
            let fit = Fit { scale: grown, by: [w / 2.0 - middle[0] * grown, h / 2.0 - middle[1] * grown] };
            self.scale(&mut new, page, fit);
            self.fits.insert(index, fit);
            [0.0, 0.0]
        } else {
            [rounded(middle[0] - w / 2.0), rounded(middle[1] - h / 2.0)]
        };
        let area = reals([left, bottom, left + w, bottom + h]);
        new.0.insert("MediaBox".into(), area.clone());
        new.0.insert("CropBox".into(), area);
        // Where to cut the old page, how long its points are, and what it looked like when it was small.
        for key in ["BleedBox", "TrimBox", "ArtBox", "UserUnit", "Thumb"] {
            new.0.remove(key);
        }
        self.changes.insert(num, Object::Dict(new.into()));
    }

    fn scale(&mut self, new: &mut Dict, page: &Page, fit: Fit) {
        let file = &self.document.file;
        // The content stays as it is, since other pages can have the same. This has no `q` of its own: a page with one `Q` too
        // many, of which there are some, would end it too early.
        let mut before = format!("{0:.8} 0 0 {0:.8} {1:.5} {2:.5} cm\n", fit.scale, fit.by[0], fit.by[1]);
        if self.document.is_cropped(page) {
            // What was cut off could show beside the page now.
            let [x0, y0, x1, y1] = page.crop;
            before += &format!("{x0} {y0} {} {} re W n\n", x1 - x0, y1 - y0);
        }
        let old = new.raw("Contents").clone();
        let own = match file.resolve(&old) {
            Object::Array(all) => all.to_vec(),
            Object::Null => vec![],
            _ => vec![old],
        };
        if !own.is_empty() {
            let before = self.add(compressed(Dict::default(), before.as_bytes()));
            new.0.insert("Contents".into(), Object::Array(Arc::new([vec![before], own].concat())));
        }

        // Patterns do not follow the matrix of the content.
        let resources = page.resources.dict().cloned().unwrap_or_default();
        if let Some(patterns) = file.get(&resources, "Pattern").dict() {
            let scaled = patterns.0.iter().map(|(name, pattern)| (name.clone(), self.pattern(pattern, fit))).collect();
            let mut resources = resources;
            resources.0.insert("Pattern".into(), Object::Dict(Dict(scaled).into()));
            new.0.insert("Resources".into(), Object::Dict(resources.into()));
        }
        // Scales of maps and plans, which would be wrong.
        new.0.remove("VP");

        let list = file.get(new, "Annots");
        let Some(list) = list.array() else { return };
        let mut moved: HashMap<u32, Object> = HashMap::new();
        let mut annotations = vec![];
        for entry in list {
            // Some files list one twice.
            if let Some(known) = number(entry).and_then(|n| moved.get(&n)) {
                annotations.push(known.clone());
                continue;
            }
            let object = file.resolve(entry);
            let Object::Dict(dict) = &object else {
                annotations.push(entry.clone());
                continue;
            };
            let scaled = Object::Dict(self.annotation(dict, fit).into());
            annotations.push(match number(entry) {
                // It keeps its number, unless it is on another page too, which must not change.
                Some(num) if self.on.get(&num) == Some(&1) => {
                    self.changes.insert(num, scaled);
                    entry.clone()
                }
                Some(num) => {
                    let copy = self.add(scaled);
                    moved.insert(num, copy.clone());
                    copy
                }
                None => self.add(scaled),
            });
        }
        new.0.insert("Annots".into(), Object::Array(annotations.into()));
    }

    fn pattern(&mut self, pattern: &Object, fit: Fit) -> Object {
        let known = number(pattern).and_then(|n| self.patterns.get(&n)?.iter().find(|p| p.0 == fit).map(|p| p.1.clone()));
        if let Some(known) = known {
            return known;
        }
        let file = &self.document.file;
        let object = file.resolve(pattern);
        let Some(mut dict) = object.dict().cloned() else { return pattern.clone() };
        let [a, b, c, d, e, f] = file.numbers(dict.raw("Matrix")).try_into().unwrap_or([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
        let s = fit.scale;
        dict.0.insert("Matrix".into(), reals([a * s, b * s, c * s, d * s, e * s + fit.by[0], f * s + fit.by[1]]));
        let new = self.add(match &object {
            Object::Stream(stream) => Object::Stream(Arc::new(Stream { dict, data: stream.data.clone() })),
            _ => Object::Dict(dict.into()),
        });
        if let Some(num) = number(pattern) {
            self.patterns.entry(num).or_default().push((fit, new.clone()));
        }
        new
    }

    /// Points as pairs of numbers, or lists of them.
    fn points(&self, object: &Object, fit: Fit) -> Object {
        let object = self.document.file.resolve(object);
        let Some(list) = object.array() else { return object };
        let point = |(i, v): (usize, &Object)| match self.document.file.resolve(v) {
            Object::Array(inner) => self.points(&Object::Array(inner), fit),
            other => other.num().map_or(other, |v| Object::Real(fit.to(v, i % 2))),
        };
        Object::Array(Arc::new(list.iter().enumerate().map(point).collect()))
    }

    /// A length, or lists of them.
    fn lengths(&self, object: &Object, scale: f64) -> Object {
        match self.document.file.resolve(object) {
            Object::Array(list) => Object::Array(Arc::new(list.iter().map(|v| self.lengths(v, scale)).collect())),
            other => other.num().map_or(other, |v| Object::Real(rounded(v * scale))),
        }
    }

    /// Viewers stretch the appearance of an annotation to its rectangle, so that one can stay as it is.
    fn annotation(&self, old: &Dict, fit: Fit) -> Dict {
        let file = &self.document.file;
        let mut new = old.clone();
        for key in ["Rect", "QuadPoints", "InkList", "L", "Vertices", "CL", "Path"] {
            if old.has(key) {
                new.0.insert(key.into(), self.points(old.raw(key), fit));
            }
        }
        for key in ["RD", "Border", "LL", "LLE", "LLO", "CO", "PdfrondRound"] {
            if old.has(key) {
                new.0.insert(key.into(), self.lengths(old.raw(key), fit.scale));
            }
        }
        let kind = file.get(old, "Subtype");
        let kind = kind.name().unwrap_or_default();
        let mut style = file.get(old, "BS").dict().cloned().unwrap_or_default();
        for key in ["W", "D"] {
            if style.has(key) {
                let scaled = self.lengths(style.raw(key), fit.scale);
                style.0.insert(key.into(), scaled);
            }
        }
        // Without a width, lines are one point wide.
        let framed = || file.get(old, "MK").dict().is_some_and(|m| m.has("BC"));
        let drawn = matches!(kind, "Ink" | "Square" | "Circle" | "Line" | "Polygon" | "PolyLine");
        let has_line = drawn || kind == "Widget" && framed();
        if has_line && !style.has("W") && !old.has("Border") {
            style.0.insert("W".into(), Object::Real(rounded(fit.scale)));
        }
        if !style.0.is_empty() {
            new.0.insert("BS".into(), Object::Dict(style.into()));
        }
        if matches!(kind, "FreeText" | "Widget") {
            // Fields can get this from the whole form, which has to stay as it is for others.
            let look = if kind == "Widget" { self.document.inherited(old, "DA") } else { file.get(old, "DA") };
            let look = look.str().unwrap_or_default();
            if let Some(scaled) = scaled_font(look, fit.scale) {
                new.0.insert("DA".into(), Object::Str(scaled.into_bytes().into()));
            } else if kind == "FreeText" {
                // The size that text has if nothing is said.
                let look = format!("{} /Helv {} Tf", String::from_utf8_lossy(look), rounded(12.0 * fit.scale));
                new.0.insert("DA".into(), Object::Str(look.trim().as_bytes().into()));
            }
        }
        if kind == "FreeText" {
            for key in ["DS", "RC"] {
                if let Object::Str(text) = file.get(old, key) {
                    new.0.insert(key.into(), string(&scaled_style(&decode_text(&text), fit.scale)));
                }
            }
        }
        new
    }

    // Links and bookmarks

    /// Moves the places on scaled pages that links, bookmarks and names anywhere in the document lead to.
    fn destinations(&mut self) {
        let file = &self.document.file;
        let (numbers, seen, queue) = Default::default();
        let mut places = Places { document: self.document, fits: &self.fits, numbers, seen, queue };
        for (i, page) in file.pages.iter().enumerate() {
            places.numbers.extend(page.num.map(|n| (n, i)));
        }
        let mut found: Vec<(u32, Object)> = vec![];
        if let Object::Ref(root, _) = *file.trailer.raw("Root")
            && let Some(mut catalog) = file.object(root).dict().cloned()
            && places.entries(&mut catalog, &["OpenAction", "Outlines", "Dests", "Names"])
        {
            found.push((root, Object::Dict(catalog.into())));
        }
        const KEYS: [&str; 4] = ["Dest", "A", "AA", "PA"];
        let mut known = HashSet::new();
        for num in file.pages.iter().filter_map(|p| p.num) {
            let object = self.object(num);
            let Some(page) = object.dict() else { continue };
            let list = file.get(page, "Annots");
            let mut list = list.array().unwrap_or_default().to_vec();
            let mut changed = false;
            for entry in &mut list {
                let own = number(entry);
                if own.is_some_and(|n| !known.insert(n)) {
                    continue;
                }
                let object = own.map_or_else(|| entry.clone(), |n| self.object(n));
                let Object::Dict(dict) = object else { continue };
                let mut dict = (*dict).clone();
                if places.entries(&mut dict, &KEYS) {
                    match own {
                        Some(num) => found.push((num, Object::Dict(dict.into()))),
                        None => (*entry, changed) = (Object::Dict(dict.into()), true),
                    }
                }
            }
            if changed {
                let mut page = page.clone();
                page.0.insert("Annots".into(), Object::Array(list.into()));
                found.push((num, Object::Dict(page.into())));
            }
        }
        while let Some(num) = places.queue.pop() {
            let new = places.moved(&self.object(num), 0);
            found.extend(new.map(|new| (num, new)));
        }
        self.changes.extend(found);
    }
}

/// Finds where links lead, in objects and what they refer to.
struct Places<'a> {
    document: &'a Document,
    fits: &'a HashMap<usize, Fit>,
    /// The places of all pages by their object numbers.
    numbers: HashMap<u32, usize>,
    seen: HashSet<u32>,
    queue: Vec<u32>,
}

impl Places<'_> {
    /// Changes some entries. Whether any of them had to.
    fn entries(&mut self, dict: &mut Dict, keys: &[&str]) -> bool {
        let mut changed = false;
        for key in keys {
            if let Some(new) = self.moved(dict.raw(key), 0) {
                dict.0.insert((*key).into(), new);
                changed = true;
            }
        }
        changed
    }

    /// The object with its places moved, or none if it can stay. What it refers to comes later.
    fn moved(&mut self, object: &Object, depth: usize) -> Option<Object> {
        let file = &self.document.file;
        match object {
            Object::Ref(num, _) => {
                if !self.numbers.contains_key(num) && self.seen.insert(*num) {
                    self.queue.push(*num);
                }
                None
            }
            Object::Array(list) if depth < DEEPEST => {
                if let Some(new) = self.destination(list) {
                    return Some(new);
                }
                let mut new = None;
                for (i, entry) in list.iter().enumerate() {
                    if let Some(moved) = self.moved(entry, depth + 1) {
                        new.get_or_insert_with(|| (**list).clone())[i] = moved;
                    }
                }
                Some(Object::Array(new?.into()))
            }
            Object::Dict(dict) if depth < DEEPEST => {
                // These would lead through the whole document.
                if matches!(file.get(dict, "Type").name(), Some("Page" | "Pages" | "Catalog" | "StructElem" | "StructTreeRoot")) {
                    return None;
                }
                // In another file.
                let elsewhere = matches!(file.get(dict, "S").name(), Some("GoToR" | "GoToE" | "Launch"));
                let mut new = None;
                for (key, value) in &dict.0 {
                    if matches!(&**key, "Parent" | "Prev" | "Last" | "SE") || elsewhere && &**key == "D" {
                        continue;
                    }
                    if let Some(moved) = self.moved(value, depth + 1) {
                        new.get_or_insert_with(|| (**dict).clone()).0.insert(key.clone(), moved);
                    }
                }
                Some(Object::Dict(new?.into()))
            }
            _ => None,
        }
    }

    /// The same place on a page, if the list is one and the page is scaled.
    fn destination(&self, list: &[Object]) -> Option<Object> {
        let file = &self.document.file;
        let kind = file.resolve(list.get(1)?);
        // Which entries are positions, across or up.
        let positions: &[(usize, usize)] = match kind.name()? {
            "XYZ" => &[(2, 0), (3, 1)],
            "FitH" | "FitBH" => &[(2, 1)],
            "FitV" | "FitBV" => &[(2, 0)],
            "FitR" => &[(2, 0), (3, 1), (4, 0), (5, 1)],
            _ => return None,
        };
        let page = match &list[0] {
            Object::Ref(num, _) => *self.numbers.get(num)?,
            other => usize::try_from(other.int()?).ok()?,
        };
        let fit = self.fits.get(&page)?;
        let mut new = list.to_vec();
        for (i, axis) in positions {
            if let Some(v) = list.get(*i).and_then(|v| file.resolve(v).num()) {
                new[*i] = Object::Real(fit.to(v, *axis));
            }
        }
        Some(Object::Array(new.into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Annotation, Change, Figure, Fill, ItemKind, Kind, Mark, New, Rework, Shape, Target};

    const CONTENT: &str = "1 0 0 rg 20 40 50 20 re f BT /F 12 Tf 0 g 100 150 Td (Some words) Tj ET Q\n\
        q 40 0 0 40 200 60 cm /I Do Q /Pattern cs /P scn 120 40 60 60 re f";

    /// Three pages of 300 by 200 with the same content, of which the first can be turned. The visible part does not start at 0.
    fn three(rotate: u16) -> Document {
        let boxes = "/MediaBox[0 0 400 300]/CropBox[10 20 310 220]";
        let file = format!(
            "%PDF-1.7\n1 0 obj <</Type/Catalog/Pages 2 0 R/Outlines 20 0 R/Names<</Dests 22 0 R>>/OpenAction[3 0 R/FitH 120]\
             /AcroForm<</Fields[11 0 R]/DA(/Helv 10 Tf 0 g)>>>> endobj\n\
             2 0 obj <</Type/Pages/Count 3/Kids[3 0 R 4 0 R 5 0 R]{boxes}/Contents 6 0 R\
             /Resources<</Font<</F 7 0 R>>/XObject<</I 8 0 R>>/Pattern<</P 9 0 R>>>>>> endobj\n\
             3 0 obj <</Type/Page/Parent 2 0 R/Rotate {rotate}/Contents 6 0 R/Annots[10 0 R 11 0 R 12 0 R]/TrimBox[20 20 90 90]>> endobj\n\
             4 0 obj <</Type/Page/Parent 2 0 R/Contents 6 0 R/Annots[10 0 R <</Subtype/Link/Rect[10 20 30 40]/Dest[3 0 R/XYZ 110 120 null]>>]>> endobj\n\
             5 0 obj <</Type/Page/Parent 2 0 R/Annots[<</Subtype/Link/Rect[10 20 30 40]/A<</S/GoTo/D(there)>>>>\
             <</Subtype/Link/Rect[10 20 30 40]/Dest[4 0 R/XYZ 110 120 null]>>]>> endobj\n\
             6 0 obj <</Length {}>> stream\n{CONTENT}\nendstream endobj\n\
             7 0 obj <</Type/Font/Subtype/Type1/BaseFont/Helvetica>> endobj\n\
             8 0 obj <</Type/XObject/Subtype/Image/Width 1/Height 1/BitsPerComponent 8/ColorSpace/DeviceRGB/Length 3>> stream\n\u{0}\u{0}z\nendstream endobj\n\
             9 0 obj <</PatternType 2/Shading<</ShadingType 2/ColorSpace/DeviceRGB/Coords[120 0 180 0]/Function<</FunctionType 2/N 1\
             /Domain[0 1]/C0[0 0 0]/C1[0 1 0]>>>>>> endobj\n\
             10 0 obj <</Type/Annot/Subtype/Square/Rect[60 70 100 90]/C[0 0 1]>> endobj\n\
             11 0 obj <</Type/Annot/Subtype/Widget/FT/Tx/T(name)/V(x)/Rect[110 120 210 140]>> endobj\n\
             12 0 obj <</Type/Annot/Subtype/FreeText/Rect[20 150 120 180]/DS(font: Helvetica 10pt)/RC(<p style=\"font-size:10.5pt\">8pt</p>)\
             /DA(0 g /Helv 10 Tf)/Contents(Hi)>> endobj\n\
             20 0 obj <</First 21 0 R/Last 21 0 R>> endobj 21 0 obj <</Title(One)/Parent 20 0 R/Dest[0/XYZ 110 120 2]>> endobj\n\
             22 0 obj <</Names[(there) 23 0 R]>> endobj 23 0 obj <</D[3 0 R/FitR 110 60 120 120]>> endobj\n\
             trailer <</Root 1 0 R/Size 24>>",
            CONTENT.len()
        );
        Document::open(file.into_bytes()).unwrap()
    }

    fn again(document: &Document) -> Document {
        Document::open(document.save()).unwrap()
    }

    fn near(a: &[f32], b: &[f32]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.12)
    }

    fn pixel(document: &Document, page: usize, (x, y): (f32, f32)) -> [u8; 3] {
        let image = document.render(page, 1.0).unwrap();
        image.rgba[(y as usize * image.width as usize + x as usize) * 4..][..3].try_into().unwrap()
    }

    /// Where a point of a displayed page goes, and how much larger things are.
    fn way(old: (f32, f32), new: (f32, f32), scale: bool) -> (impl Fn((f32, f32)) -> (f32, f32), f32) {
        let s = if scale { (new.0 / old.0).min(new.1 / old.1) } else { 1.0 };
        (move |(x, y)| (new.0 / 2.0 + (x - old.0 / 2.0) * s, new.1 / 2.0 + (y - old.1 / 2.0) * s), s)
    }

    fn moved(to: &impl Fn((f32, f32)) -> (f32, f32), r: [f32; 4]) -> [f32; 4] {
        let (a, b) = (to((r[0], r[1])), to((r[2], r[3])));
        [a.0, a.1, b.0, b.1]
    }

    #[test]
    fn pages_get_their_size_and_others_stay() {
        for rotate in [0, 90, 180, 270] {
            let old = three(rotate);
            for (size, scale) in [((595.276, 841.89), true), ((595.276, 841.89), false), ((100.0, 80.0), true), ((100.0, 80.0), false)] {
                let new = old.resize_pages(&[0], size, scale).unwrap();
                // It has a link to the first page.
                assert!(new.same_page(&old, 1) || scale);
                let new = again(&new);
                let is = new.page_size(0);
                assert!(near(&[is.0, is.1], &[size.0, size.1]), "{rotate} {is:?}");
                assert_eq!(new.page_turn(0), rotate);
                assert!(!new.file.pages[0].dict.has("TrimBox"));
                for page in [1, 2] {
                    assert!(new.render(page, 1.0).unwrap().rgba == old.render(page, 1.0).unwrap().rgba, "{rotate} {page}");
                }
                assert_eq!(new.annotations(1), old.annotations(1));
            }
        }
        let old = three(0);
        assert!(old.resize_pages(&[0], (300.0, 200.0), true).unwrap().same_page(&old, 0));
        for bad in [(0.0, 100.0), (f32::NAN, 100.0), (100.0, 20000.0)] {
            assert!(old.resize_pages(&[0], bad, true).is_err());
        }
        assert!(old.resize_pages(&[3], (100.0, 100.0), true).is_err());
    }

    #[test]
    fn content_is_scaled_or_stays_in_the_middle() {
        for rotate in [0, 90, 180, 270] {
            let old = three(rotate);
            let before = old.items(0).unwrap();
            for (size, scale) in [((700.0, 900.0), true), ((700.0, 900.0), false), ((150.0, 150.0), true)] {
                let new = again(&old.resize_pages(&[0], size, scale).unwrap());
                let (to, _) = way(old.page_size(0), size, scale);
                let after = new.items(0).unwrap();
                assert_eq!(after.list.len(), before.list.len());
                for (a, b) in before.list.iter().zip(&after.list) {
                    // The margin around shapes stays as it is.
                    let far = if a.kind == crate::ItemKind::Shape { 1.1 } else { 0.0 };
                    let want = moved(&to, a.rect);
                    let is_near = near(&want, &b.rect) || want.iter().zip(b.rect).all(|(a, b)| (a - b).abs() < far);
                    assert!(is_near, "{rotate} {size:?} {scale}: {:?} {:?}", a.rect, b.rect);
                }
                // The red box, both ends of the pattern, and the picture.
                let shown = crate::page_transform(&old.file.pages[0], 1.0);
                for at in [(45.0, 50.0), (123.0, 90.0), (150.0, 90.0), (177.0, 90.0), (220.0, 80.0)] {
                    let at = crate::annotate::apply(shown, at);
                    let (a, b) = (pixel(&old, 0, at), pixel(&new, 0, to(at)));
                    assert!(a.iter().zip(b).all(|(a, b)| a.abs_diff(b) < 12), "{rotate} {size:?} {scale} {at:?}: {a:?} {b:?}");
                }
            }
        }
    }

    #[test]
    fn what_was_cut_off_stays_hidden() {
        let content = "1 0 0 rg 0 0 400 300 re f";
        let old = three(0);
        let old = old.with([(6, compressed(Dict::default(), content.as_bytes()))]);
        for (size, top) in [((300.0, 400.0), 100.0), ((600.0, 900.0), 250.0)] {
            let new = old.resize_pages(&[0], size, true).unwrap();
            assert_eq!((pixel(&new, 0, (150.0, top - 5.0)), pixel(&new, 0, (150.0, top + 5.0))), ([255; 3], [255, 0, 0]));
        }
    }

    #[test]
    fn the_page_can_still_be_changed() {
        for rotate in [0, 90] {
            let new = three(rotate).resize_pages(&[0], (700.0, 900.0), true).unwrap();
            // Once more, as people try several sizes.
            let new = again(&new.resize_pages(&[0], (400.0, 300.0), true).unwrap());
            let items = new.items(0).unwrap();
            for kind in [ItemKind::Text, ItemKind::Picture] {
                let (i, item) = items.list.iter().enumerate().find(|(_, i)| i.kind == kind).unwrap();
                let steps: Vec<usize> = item.lines.iter().flat_map(|l| l.1.clone()).collect();
                let after = again(&new.rework(0, &items, &steps, &Rework::Move(7.0, -5.0)).unwrap()).items(0).unwrap();
                for (j, (a, b)) in items.list.iter().zip(&after.list).enumerate() {
                    let by = if i == j { (7.0, -5.0) } else { (0.0, 0.0) };
                    assert!(near(&moved(&|p| (p.0 + by.0, p.1 + by.1), a.rect), &b.rect), "{rotate} {i} {j}");
                }
            }
        }
    }

    /// One of everything that can be added.
    fn marked(rotate: u16) -> Document {
        let mut page = three(rotate);
        let (blue, shape) = ([0, 0, 255], |r: [f32; 4], angle| Shape { angle, ..Shape::new(r) });
        let picture = crate::Picture::from_rgba(2, 1, &[255, 0, 0, 255, 0, 255, 0, 255]).unwrap();
        let stroke = [vec![(30.0, 30.0), (60.0, 50.0), (90.0, 30.0)]];
        let figure = |figure, shape| New::Figure { figure, shape, width: 2.0, color: blue, fill: None, fill_opacity: 1.0, round: 4.0, dash: Default::default(), ends: Default::default() };
        for new in [
            New::Mark { mark: Mark::Highlight, parts: &[[20.0, 20.0, 80.0, 32.0], [20.0, 34.0, 60.0, 46.0]], turn: 0, color: blue },
            New::Comment { at: (50.0, 60.0), text: "Hello", color: blue },
            New::Text { shape: shape([30.0, 80.0, 100.0, 90.0], 0.0), text: "Words that need some lines", faces: &[], size: 10.0, color: blue, grows: false },
            New::Text { shape: shape([110.0, 80.0, 170.0, 90.0], 30.0), text: "It grows", faces: &[], size: 10.0, color: blue, grows: true },
            New::Drawing { strokes: &stroke, width: 3.0, color: blue },
            New::Picture { shape: Shape { crop: [0.0, 0.0, 0.5, 1.0], ..shape([60.0, 120.0, 90.0, 140.0], 20.0) }, picture: &picture },
            figure(Figure::Box, shape([100.0, 20.0, 150.0, 50.0], 10.0)),
            figure(Figure::Oval, shape([100.0, 20.0, 150.0, 50.0], 0.0)),
            figure(Figure::Triangle, shape([100.0, 20.0, 150.0, 50.0], 0.0)),
            figure(Figure::Line, Figure::Line.between((20.0, 150.0), (120.0, 170.0), 2.0)),
        ] {
            page = page.annotate(0, new).unwrap().0;
        }
        page
    }

    #[test]
    fn annotations_follow_and_can_be_changed() {
        for rotate in [0, 90, 180, 270] {
            let old = marked(rotate);
            for (size, scale) in [((700.0, 900.0), true), ((150.0, 120.0), true), ((700.0, 900.0), false)] {
                let new = again(&old.resize_pages(&[0], size, scale).unwrap());
                let (to, s) = way(old.page_size(0), size, scale);
                let all = new.annotations(0);
                assert_eq!(all.len(), old.annotations(0).len());
                for (at, a, b) in old.annotations(0).iter().zip(&all).enumerate().map(|(at, (a, b))| (at, a, b)) {
                    let what = format!("{rotate} {size:?} {scale} {:?}\n{a:?}\n{b:?}", a.kind);
                    // The margin of a text box has a fixed width.
                    let own_text = a.kind == Kind::Text && a.text != "Hi";
                    let more = if own_text { 6.0 * (1.0 - s) } else { 0.0 };
                    let (center, size) = (to(a.shape.center), a.shape.size);
                    assert!(near(&[center.0, center.1], &[b.shape.center.0, b.shape.center.1]), "{what}");
                    // The height of a line is only for pressing it.
                    let high = if a.kind == Kind::Figure(Figure::Line) { b.shape.size.1 } else { size.1 * s + more };
                    assert!(near(&[size.0 * s + more, high], &[b.shape.size.0, b.shape.size.1]), "{what}");
                    assert!(near(&[a.shape.angle], &[b.shape.angle]) && near(&a.shape.crop, &b.shape.crop), "{what}");
                    assert!(near(&[a.text_size * s, a.width * s, a.round * s], &[b.text_size, b.width, b.round]), "{what}");
                    assert!(own_text || near(&moved(&to, a.rect), &b.rect), "{what}");
                    assert!(a.parts.iter().zip(&b.parts).all(|(a, b)| near(&moved(&to, *a), b)), "{what}");
                    assert_eq!((a.kind, &a.text, a.color, a.grows, a.parts.len()), (b.kind, &b.text, b.color, b.grows, b.parts.len()));
                    if own_text {
                        let rows = |d: &Document, a: &Annotation| -> Vec<usize> {
                            d.text_rows(0, a.id, &a.text).iter().map(|r| r.places.len()).collect()
                        };
                        assert_eq!(rows(&old, a), rows(&new, b), "{what}");
                    }
                    // Another colour is drawn anew, in the same place.
                    let changed = new.change_annotation(0, b.id, Change::Color([0, 128, 0])).map(|d| d.annotations(0).remove(at));
                    if let (Ok(c), false) = (changed, matches!(a.kind, Kind::Comment) || b.grows) {
                        assert!(near(&c.rect, &b.rect) || a.text == "Hi", "{what}\n{c:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn fields_follow() {
        for rotate in [0, 90] {
            let old = three(rotate);
            let new = again(&old.resize_pages(&[0], (900.0, 900.0), true).unwrap());
            let (to, s) = way(old.page_size(0), (900.0, 900.0), true);
            let (a, b) = (old.form_fields(0).remove(0), new.form_fields(0).remove(0));
            assert!(near(&moved(&to, a.rect), &b.rect) && near(&[a.text_size * s], &[b.text_size]), "{a:?} {b:?}");
            let filled = new.fill(0, b.id, Fill::Text("New")).unwrap();
            assert_eq!(filled.form_fields(0)[0].text, "New");
            assert!(near(&filled.form_fields(0)[0].rect, &b.rect));
        }
    }

    #[test]
    fn links_lead_to_the_same_places() {
        for rotate in [0, 90, 180, 270] {
            let old = three(rotate);
            for scale in [true, false] {
                let new = again(&old.resize_pages(&[0], (700.0, 900.0), scale).unwrap());
                let (to, _) = way(old.page_size(0), (700.0, 900.0), scale);
                let height = |t: &Target| if let Target::Page(0, Some(h)) = t { *h } else { panic!("{t:?}") };
                for page in [1, 2] {
                    let (a, b) = (&old.links(page)[0], &new.links(page)[0]);
                    assert_eq!(a.rect, b.rect);
                    assert!(near(&[to((0.0, height(&a.target))).1], &[height(&b.target)]), "{rotate} {scale} {page} {a:?} {b:?}");
                }
                let marks = [&old, &new].map(|d| height(d.bookmarks()[0].target.as_ref().unwrap()));
                assert!(near(&[to((0.0, marks[0])).1], &marks[1..]), "{rotate} {scale} {marks:?}");
                // To a page that stays.
                assert_eq!(old.links(2)[1], new.links(2)[1]);
            }
        }
        let new = three(0).resize_pages(&[0], (600.0, 400.0), true).unwrap();
        let root = new.file.get(&new.file.trailer, "Root");
        let open = new.file.get(root.dict().unwrap(), "OpenAction");
        assert_eq!(open.array().unwrap()[2].num(), Some(200.0));
    }

    #[test]
    fn several_pages_at_once() {
        let old = three(90);
        let new = again(&old.resize_pages(&[0, 1, 2, 2], (500.0, 500.0), true).unwrap());
        assert!((0..3).all(|p| new.page_size(p) == (500.0, 500.0)));
        // The same annotation on two pages that are turned differently.
        for page in [0, 1] {
            let (to, _) = way(old.page_size(page), (500.0, 500.0), true);
            assert!(near(&moved(&to, old.annotations(page)[0].rect), &new.annotations(page)[0].rect));
        }
        // Pages without numbers get some.
        let file = "%PDF-1.7\n1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj\n\
            2 0 obj <</Type/Pages/Count 1/Kids[<</Type/Page/MediaBox[0 0 100 120]>>]>> endobj trailer <</Root 1 0 R/Size 3>>";
        let odd = Document::open(file.as_bytes().to_vec()).unwrap();
        assert_eq!(again(&odd.resize_pages(&[0], (300.0, 200.0), true).unwrap()).page_size(0), (300.0, 200.0));
    }

    #[test]
    fn sizes_in_strings() {
        assert_eq!(scaled_font(b"0 g /Helv 12 Tf 1 Tr", 2.5).as_deref(), Some("0 g /Helv 30 Tf 1 Tr"));
        assert_eq!(scaled_font(b"/Helv 0 Tf", 2.0), None);
        assert_eq!(scaled_font(b"Tf", 2.0), None);
        assert_eq!(scaled_style("font: Helvetica 10pt; margin:1.5pt", 2.0), "font: Helvetica 20pt; margin:3pt");
        assert_eq!(scaled_style("<p style=\"font-size:10.5pt\">8pt, \u{e9}9pt</p>", 2.0), "<p style=\"font-size:21pt\">8pt, \u{e9}9pt</p>");
    }
}
