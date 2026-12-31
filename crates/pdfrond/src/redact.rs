//! Redaction: taking what is in some areas out of the file, and drawing black boxes there.
//! Nothing may stay behind that shows what was there. So this goes through everything that a page draws, also what is hidden, in
//! forms, patterns and masks. Letters are taken out of their operators, pixels are blanked, and lines are cut at the edge.
//! The saved file is always written anew, as adding to it would keep the old version.
use crate::annotate::{apply, compressed, name, string};
use crate::color::Space;
use crate::document::{File, next_operator};
use crate::font::Font;
use crate::image;
use crate::links::decode_text;
use crate::object::{Data, Dict, Object, Stream};
use crate::parser::Parser;
use crate::save::write_plain;
use crate::shrink::{Pixels, jpeg, picture, refilled};
use crate::traces::mark_of;
use crate::{Document, Error, Kind, page_transform};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;
use tiny_skia::Transform;

/// A letter goes if at least this part of it is covered. With less, it can still be read beside the box.
const COVERED: f32 = 0.2;
const DEEPEST: usize = 20;
/// More operators than this are not gone through.
const OPERATORS: usize = 20_000_000;
/// A pattern that repeats more often than this within an area is only a texture.
const TILES: f32 = 200.0;
/// Gaps instead of letters are rounded to this many thousandths of the size, as the exact width could tell which letters fit.
const ROUGH: f32 = 50.0;
/// What says in words what something on the page is.
const WORDS: [&str; 4] = ["ActualText", "Alt", "E", "T"];

type Area = [f32; 4];
type Spot = (f32, f32);

/// A document after redaction.
pub struct Redacted {
    pub document: Document,
    /// The text that was in each area, if there was any.
    pub texts: Vec<String>,
    /// The fonts that may still tell which letters were there, as they could not be made anew.
    pub fonts: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Seg {
    Move(Spot),
    Line(Spot),
    Curve(Spot, Spot, Spot),
    Close,
}

/// What matters of the graphics state.
#[derive(Clone)]
struct State {
    ctm: Transform,
    font: Option<Arc<Font>>,
    size: f32,
    char_space: f32,
    word_space: f32,
    scale: f32,
    leading: f32,
    rise: f32,
    mode: i64,
    /// The patterns that areas and lines are painted with.
    patterns: [Option<u32>; 2],
}

/// Marked content that is open: where the operator is in the output, and what it says.
struct Mark {
    place: Range<usize>,
    tag: Object,
    dict: Dict,
    touched: bool,
}

/// New content, and the resources that go with it.
type Content = (Vec<u8>, Dict);

struct Work<'a> {
    file: &'a File,
    areas: Vec<Area>,
    /// The text in each area.
    texts: Vec<String>,
    /// Where the last letter that was taken out ended, to tell words apart.
    last: Vec<Option<Spot>>,
    fonts: HashMap<u32, Arc<Font>>,
    /// The marks of those fonts by their own numbers, and of those that lost letters.
    marks: HashMap<usize, u32>,
    lost: HashSet<u32>,
    changes: Vec<(u32, Object)>,
    /// New versions of images and forms by number, place and areas. `None` means that they stay as they are.
    known: HashMap<(u32, [u32; 6]), Option<Object>>,
    /// Forms that are being gone through, as one can contain itself.
    open: Vec<u32>,
    /// The numbers of marked content that something was taken out of.
    numbers: HashSet<i64>,
    operators: usize,
    /// The patterns that something in an area is painted with. The others stay as they are.
    patterns: HashSet<u32>,
    /// For names of new resources.
    names: usize,
}

fn matrix(m: &[f64]) -> Transform {
    if let [a, b, c, d, e, f] = *m {
        Transform::from_row(a as f32, b as f32, c as f32, d as f32, e as f32, f as f32)
    } else {
        Transform::identity()
    }
}

fn around(points: impl IntoIterator<Item = Spot>) -> Area {
    let start = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    points.into_iter().fold(start, |b, p| [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)])
}

fn corners([l, t, r, b]: Area) -> [Spot; 4] {
    [(l, t), (r, t), (r, b), (l, b)]
}

fn bounds(t: Transform, area: Area) -> Area {
    around(corners(area).map(|p| apply(t, p)))
}

/// How far two areas overlap across and along, which is negative if they do not.
fn overlap(a: Area, b: Area) -> (f32, f32) {
    (a[2].min(b[2]) - a[0].max(b[0]), a[3].min(b[3]) - a[1].max(b[1]))
}

fn holds(a: Area, p: Spot) -> bool {
    p.0 > a[0] && p.0 < a[2] && p.1 > a[1] && p.1 < a[3]
}

/// Which part of a line is inside of an area, from 0 to 1.
fn inside(area: Area, a: Spot, b: Spot) -> Option<(f32, f32)> {
    let (mut from, mut to) = (0.0f32, 1.0f32);
    for (start, by, low, high) in [(a.0, b.0 - a.0, area[0], area[2]), (a.1, b.1 - a.1, area[1], area[3])] {
        if by.abs() < 1e-9 {
            if start <= low || start >= high {
                return None;
            }
            continue;
        }
        let (x, y) = ((low - start) / by, (high - start) / by);
        (from, to) = (from.max(x.min(y)), to.min(x.max(y)));
    }
    (from < to).then_some((from, to))
}

fn between(a: Spot, b: Spot, t: f32) -> Spot {
    (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
}

/// The parts of a path as points, with whether they are closed. Curves near an area become short lines.
fn parts(path: &[Seg]) -> Vec<(Vec<Spot>, bool)> {
    let mut all: Vec<(Vec<Spot>, bool)> = vec![];
    for seg in path {
        // After a part was closed, the next one starts where it did.
        if !matches!(seg, Seg::Move(_) | Seg::Close)
            && let Some((points, true)) = all.last()
        {
            all.push((vec![points[0]], false));
        }
        match (*seg, all.last_mut()) {
            (Seg::Move(p), _) | (Seg::Line(p), None) => all.push((vec![p], false)),
            (Seg::Line(p), Some(part)) => part.0.push(p),
            (Seg::Curve(a, b, c), part) => {
                let part = match part {
                    Some(part) => part,
                    None => {
                        all.push((vec![a], false));
                        all.last_mut().unwrap()
                    }
                };
                let from = part.0[part.0.len() - 1];
                part.0.extend((1..=16).map(|i| {
                    let t = i as f32 / 16.0;
                    let (ab, bc, cd) = (between(from, a, t), between(a, b, t), between(b, c, t));
                    between(between(ab, bc, t), between(bc, cd, t), t)
                }));
            }
            (Seg::Close, Some(part)) => part.1 = true,
            (Seg::Close, None) => {}
        }
    }
    all
}

/// Cuts what is inside of an area out of an outline that is filled. It then runs straight from where it goes in to where it comes
/// out, which changes nothing outside.
fn cut_fill(points: &[Spot], area: Area) -> Vec<Spot> {
    let mut out = vec![];
    for i in 0..points.len() {
        let (a, b) = (points[i], points[(i + 1) % points.len()]);
        if !holds(area, a) {
            out.push(a);
        }
        if let Some((from, to)) = inside(area, a, b) {
            if !holds(area, a) && from > 0.0 {
                out.push(between(a, b, from));
            }
            if !holds(area, b) && to < 1.0 {
                out.push(between(a, b, to));
            }
        }
    }
    // Entirely inside, or only a line along the edge.
    if out.len() < 3 { vec![] } else { out }
}

/// Cuts what is inside of an area out of a line, which can leave several.
fn cut_line(points: &[Spot], area: Area) -> Vec<Vec<Spot>> {
    let mut all = vec![];
    let mut now: Vec<Spot> = points.first().filter(|p| !holds(area, **p)).copied().into_iter().collect();
    for pair in points.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        match inside(area, a, b) {
            None => {
                if now.is_empty() {
                    now.push(a);
                }
                now.push(b);
            }
            Some((from, to)) => {
                if from > 0.0 && !now.is_empty() {
                    now.push(between(a, b, from));
                }
                all.push(std::mem::take(&mut now));
                if to < 1.0 {
                    now = vec![between(a, b, to), b];
                }
            }
        }
    }
    all.push(now);
    all.retain(|l| l.len() > 1);
    all
}

/// What is left of a rectangle without an area: above and below it, and to its left and right.
fn beside(r: Area, area: Area) -> Vec<Area> {
    let (w, h) = overlap(r, area);
    if w <= 0.0 || h <= 0.0 {
        return vec![r];
    }
    let (top, bottom) = (r[1].max(area[1]), r[3].min(area[3]));
    let all = [[r[0], r[1], r[2], top], [r[0], bottom, r[2], r[3]], [r[0], top, area[0], bottom], [area[2], top, r[2], bottom]];
    all.into_iter().filter(|p| p[2] - p[0] > 0.5 && p[3] - p[1] > 0.5).collect()
}

/// Points on the displayed page as a path in the coordinates of the content.
fn write_part(out: &mut Vec<u8>, points: &[Spot], back: Transform, closed: bool) {
    for (i, p) in points.iter().enumerate() {
        let (x, y) = apply(back, *p);
        out.extend(format!("{x:.4} {y:.4} {} ", if i == 0 { "m" } else { "l" }).bytes());
    }
    if closed {
        out.extend(b"h ");
    }
    out.push(b'\n');
}

/// Text to compare: without differences of case and space.
fn plain(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// What to look for elsewhere: each text, and its words that are likely to be names or numbers.
fn wanted(texts: &[String]) -> Vec<String> {
    let mut all: Vec<String> = texts.iter().map(|t| plain(t)).filter(|t| t.chars().count() > 2).collect();
    let telling = |w: &&str| w.chars().count() > 3 && w.chars().any(|c| c.is_uppercase() || c.is_ascii_digit());
    let words = texts.iter().flat_map(|t| t.split_whitespace()).map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()));
    all.extend(words.filter(telling).map(plain));
    all.sort();
    all.dedup();
    all
}

fn mentions(text: &str, wanted: &[String]) -> bool {
    let text = plain(text);
    wanted.iter().any(|w| text.contains(w.as_str()))
}

impl Work<'_> {
    fn add(&mut self, object: Object) -> Object {
        let num = self.file.fresh_number();
        self.changes.push((num, object));
        Object::Ref(num, 0)
    }

    fn font(&mut self, object: &Object) -> Arc<Font> {
        if let Object::Ref(num, _) = object
            && let Some(font) = self.fonts.get(num)
        {
            return font.clone();
        }
        let dict = self.file.resolve(object);
        let font = Arc::new(Font::new(self.file, dict.dict().unwrap_or(&Dict::default())));
        self.marks.extend(mark_of(self.file, object).map(|m| (font.number, m)));
        if let Object::Ref(num, _) = object {
            self.fonts.insert(*num, font.clone());
        }
        font
    }

    /// The area that covers enough of a letter, if one does.
    fn covers(&self, letter: Area) -> Option<usize> {
        let (w, h) = ((letter[2] - letter[0]).max(0.01), (letter[3] - letter[1]).max(0.01));
        let middle = ((letter[0] + letter[2]) / 2.0, (letter[1] + letter[3]) / 2.0);
        let mut most = (0.0, None);
        let mut sum = 0.0;
        for (i, area) in self.areas.iter().enumerate() {
            let (x, y) = overlap(*area, letter);
            let part = if holds(*area, middle) { 1.0 } else { x.max(0.0) * y.max(0.0) / (w * h) };
            sum += part;
            if part > most.0 {
                most = (part, Some(i));
            }
        }
        most.1.filter(|_| sum >= COVERED)
    }

    fn state(&mut self, ctm: Transform) -> State {
        State { ctm, font: None, size: 1.0, char_space: 0.0, word_space: 0.0, scale: 1.0, leading: 0.0, rise: 0.0, mode: 0, patterns: [None; 2] }
    }

    /// Goes through what a page, form or pattern draws. `None` if it can stay as it is.
    fn content(&mut self, data: &[u8], resources: &Dict, ctm: Transform, depth: usize) -> Result<Option<Content>, Error> {
        let file = self.file;
        let base = ctm;
        let mut p = Parser::content(data);
        let mut operands = vec![];
        let mut out: Vec<u8> = Vec::with_capacity(data.len());
        let mut added: Vec<(&'static str, Arc<str>, Object)> = vec![];
        let mut used: HashSet<(&'static str, Arc<str>)> = HashSet::new();
        let mut changed = false;
        let mut state = self.state(ctm);
        let mut stack: Vec<State> = vec![];
        let (mut tm, mut line) = (Transform::identity(), Transform::identity());
        // How far the text still has to go because of letters that are gone, if more follows on the line.
        let mut owed = 0.0f32;
        // Whether letters that are part of the clip are gone, and whether some stay.
        let mut clip_text = (false, false);
        let mut marks: Vec<Mark> = vec![];
        // The path so far, as in the file and as it is.
        let (mut held, mut path): (Vec<u8>, Vec<Seg>) = Default::default();
        let mut clips: Option<&'static [u8]> = None;
        let named = |kind: &str, operands: &[Object]| -> Object {
            let all = file.get(resources, kind);
            let name = operands.last().and_then(Object::name);
            name.and_then(|n| Some(all.dict()?.raw(n).clone())).unwrap_or_default()
        };
        loop {
            let start = p.pos;
            let Some(op) = next_operator(&mut p, &mut operands) else { break };
            self.operators += 1;
            if self.operators > OPERATORS {
                return Err(Error("the page is too complex".into()));
            }
            let mut raw = &data[start..p.pos];
            let n = |i: usize| operands.get(i).and_then(Object::num).unwrap_or(0.0) as f32;
            let count = operands.len();
            let last_name = operands.last().and_then(|o| if let Object::Name(n) = o { Some(n.clone()) } else { None });
            let end = |path: &[Seg]| match path.last() {
                Some(Seg::Move(p) | Seg::Line(p) | Seg::Curve(_, _, p)) => *p,
                _ => path.iter().rev().find_map(|s| if let Seg::Move(p) = s { Some(*p) } else { None }).unwrap_or_default(),
            };
            match op {
                b"q" if stack.len() < 10_000 => stack.push(state.clone()),
                b"Q" => state = stack.pop().unwrap_or(state),
                b"cm" if count >= 6 => state.ctm = state.ctm.pre_concat(Transform::from_row(n(0), n(1), n(2), n(3), n(4), n(5))),

                b"m" | b"l" | b"c" | b"v" | b"y" | b"re" | b"h" | b"W" | b"W*" => {
                    let from = end(&path);
                    match op {
                        b"m" if count >= 2 => path.push(Seg::Move((n(0), n(1)))),
                        b"l" if count >= 2 => path.push(if path.is_empty() { Seg::Move((n(0), n(1))) } else { Seg::Line((n(0), n(1))) }),
                        b"c" if count >= 4 => path.push(Seg::Curve((n(0), n(1)), (n(2), n(3)), (n(4), n(5)))),
                        b"v" if count >= 4 => path.push(Seg::Curve(from, (n(0), n(1)), (n(2), n(3)))),
                        b"y" if count >= 4 => path.push(Seg::Curve((n(0), n(1)), (n(2), n(3)), (n(2), n(3)))),
                        b"re" if count >= 4 => {
                            let (x, y, w, h) = (n(0), n(1), n(2), n(3));
                            path.extend([Seg::Move((x, y)), Seg::Line((x + w, y)), Seg::Line((x + w, y + h)), Seg::Line((x, y + h)), Seg::Close]);
                        }
                        b"h" => path.push(Seg::Close),
                        b"W" => clips = Some(b"W"),
                        b"W*" => clips = Some(b"W*"),
                        _ => {}
                    }
                    held.extend(raw);
                    continue;
                }
                b"f" | b"F" | b"f*" | b"S" | b"s" | b"B" | b"B*" | b"b" | b"b*" | b"n" => {
                    let (clip, path) = (clips.take(), std::mem::take(&mut path));
                    let held = std::mem::take(&mut held);
                    if state.patterns != [None; 2] && self.is_near(&path, state.ctm) {
                        self.patterns.extend(state.patterns.iter().flatten());
                    }
                    match self.cut_path(&path, state.ctm, op, clip) {
                        Some(new) => {
                            out.push(b'\n');
                            out.extend(new);
                            changed = true;
                        }
                        None => {
                            out.extend(held);
                            out.extend(raw);
                        }
                    }
                    continue;
                }

                b"BT" => {
                    (tm, line, owed) = (Transform::identity(), Transform::identity(), 0.0);
                    clip_text = (false, false);
                }
                b"ET" => {
                    owed = 0.0;
                    if let (true, false) = clip_text {
                        // Nothing would be a clip any more, and what it hid would show.
                        out.extend(raw);
                        out.extend(b"\n0 0 m W n\n");
                        continue;
                    }
                }
                b"Tc" => state.char_space = n(0),
                b"Tw" => state.word_space = n(0),
                b"Tz" => state.scale = n(0) / 100.0,
                b"TL" => state.leading = n(0),
                b"Ts" => state.rise = n(0),
                b"Tr" => state.mode = n(0) as i64,
                b"Tf" if count >= 2 => {
                    state.font = Some(self.font(&named("Font", &operands[..1])));
                    state.size = n(1);
                    if let Some(Object::Name(n)) = operands.first() {
                        used.insert(("Font", n.clone()));
                    }
                }
                b"Td" | b"TD" => {
                    if op == b"TD" {
                        state.leading = -n(1);
                    }
                    line = line.pre_translate(n(0), n(1));
                    (tm, owed) = (line, 0.0);
                }
                b"Tm" if count >= 6 => {
                    line = Transform::from_row(n(0), n(1), n(2), n(3), n(4), n(5));
                    (tm, owed) = (line, 0.0);
                }
                b"T*" => {
                    line = line.pre_translate(0.0, -state.leading);
                    (tm, owed) = (line, 0.0);
                }
                b"Tj" | b"TJ" | b"'" | b"\"" => {
                    if op == b"\"" {
                        (state.word_space, state.char_space) = (n(0), n(1));
                    }
                    if matches!(op, b"'" | b"\"") {
                        line = line.pre_translate(0.0, -state.leading);
                        (tm, owed) = (line, 0.0);
                    }
                    let items = match operands.last() {
                        Some(Object::Array(all)) => all.to_vec(),
                        Some(text) => vec![text.clone()],
                        None => vec![],
                    };
                    if state.font.is_none() {
                        state.font = Some(self.font(&Object::Null));
                    }
                    let font = state.font.clone().unwrap();
                    let unit = state.size / 1000.0 * if font.is_vertical() { 1.0 } else { state.scale };
                    let new = self.cut_text(&items, &font, &state, &mut tm);
                    if state.mode >= 4 {
                        clip_text.0 |= new.is_some();
                        clip_text.1 |= new.as_ref().is_none_or(|n| n.0.iter().any(|o| o.str().is_some_and(|s| s.iter().any(|b| *b != b' '))));
                    }
                    if owed != 0.0 && unit != 0.0 {
                        out.extend(format!("\n[{:.3}] TJ", -owed / unit).bytes());
                    }
                    owed = 0.0;
                    if let Some((new, rest)) = new {
                        self.patterns.extend(state.patterns.iter().flatten());
                        match op {
                            b"'" => out.extend(b"\nT*"),
                            b"\"" => out.extend(format!("\n{} Tw {} Tc T*", n(0), n(1)).bytes()),
                            _ => {}
                        }
                        if !new.is_empty() {
                            out.push(b'\n');
                            write_plain(&mut out, &Object::Array(new.into()));
                            out.extend(b" TJ");
                        }
                        owed = -rest * unit;
                        changed = true;
                        marks.iter_mut().for_each(|m| m.touched = true);
                        continue;
                    }
                }

                b"gs" => {
                    let object = named("ExtGState", &operands);
                    let resolved = file.resolve(&object);
                    if let (Some(dict), Some(name)) = (resolved.dict(), &last_name) {
                        if let Some([font, size]) = file.get(dict, "Font").array() {
                            state.font = Some(self.font(font));
                            state.size = file.resolve(size).num().unwrap_or(1.0) as f32;
                        }
                        let mask = file.get(dict, "SMask");
                        let new = match mask.dict() {
                            Some(mask) => self.form(mask.raw("G"), state.ctm, resources, depth)?.map(|form| (mask.clone(), form)),
                            None => None,
                        };
                        if let Some((mut mask, form)) = new {
                            let mut dict = dict.clone();
                            mask.0.insert("G".into(), form);
                            dict.0.insert("SMask".into(), Object::Dict(mask.into()));
                            let new = self.name(&mut added, "ExtGState", Object::Dict(dict.into()));
                            write_named(&mut out, &[], &new, b"gs");
                            changed = true;
                            continue;
                        }
                        used.insert(("ExtGState", name.clone()));
                    }
                }
                b"scn" | b"SCN" if last_name.is_some() => {
                    let object = named("Pattern", &operands);
                    state.patterns[(op == b"SCN") as usize] = if let Object::Ref(num, _) = object { Some(num) } else { None };
                    if let Some(new) = self.pattern(&object, base, resources, depth)? {
                        let new = self.name(&mut added, "Pattern", new);
                        write_named(&mut out, &operands[..count - 1], &new, op);
                        changed = true;
                        continue;
                    }
                    used.insert(("Pattern", last_name.clone().unwrap()));
                }
                b"Do" => {
                    let object = named("XObject", &operands);
                    let resolved = file.resolve(&object);
                    let (Some(stream), Some(name)) = (resolved.stream(), &last_name) else { continue };
                    let new = match file.get(&stream.dict, "Subtype").name() {
                        Some("Image") => self.image(&object, state.ctm),
                        _ => self.form(&object, state.ctm, resources, depth)?,
                    };
                    match new {
                        None => drop(used.insert(("XObject", name.clone()))),
                        Some(new) => {
                            marks.iter_mut().for_each(|m| m.touched = true);
                            changed = true;
                            if !new.is_null() {
                                let new = self.name(&mut added, "XObject", new);
                                write_named(&mut out, &[], &new, b"Do");
                            }
                            continue;
                        }
                    }
                }
                b"BI" => {
                    let dict = p.inline_dict();
                    let skip = if data[p.pos.min(data.len())..].starts_with(b"\r\n") { 2 } else { 1 };
                    p.pos = (p.pos + skip).min(data.len());
                    let from = p.pos;
                    let to = crate::interpret::inline_end(data, from);
                    p.pos = (to + 2).min(data.len());
                    raw = &data[start..p.pos];
                    let stream = Stream { dict: spelled_out(file, dict, resources), data: Data::Owned(data[from..to].into()) };
                    if let Some(new) = self.image(&Object::Stream(stream.into()), state.ctm) {
                        marks.iter_mut().for_each(|m| m.touched = true);
                        changed = true;
                        if !new.is_null() {
                            let new = self.name(&mut added, "XObject", new);
                            write_named(&mut out, &[], &new, b"Do");
                        }
                        continue;
                    }
                }

                b"g" | b"rg" | b"k" | b"cs" | b"sc" => state.patterns[0] = None,
                b"G" | b"RG" | b"K" | b"CS" | b"SC" => state.patterns[1] = None,

                b"BMC" | b"BDC" => {
                    let tag = operands.first().cloned().unwrap_or_default();
                    let mut dict = Dict::default();
                    if op == b"BDC" && tag.name() != Some("OC") {
                        let object = match operands.last() {
                            Some(Object::Dict(d)) => Object::Dict(d.clone()),
                            _ => named("Properties", &operands),
                        };
                        dict = file.resolve(&object).dict().cloned().unwrap_or_default();
                    }
                    if op == b"BDC"
                        && let Some(name) = &last_name
                    {
                        used.insert(("Properties", name.clone()));
                    }
                    let from = out.len();
                    out.extend(raw);
                    marks.push(Mark { place: from..out.len(), tag, dict, touched: false });
                    continue;
                }
                b"EMC" => {
                    if let Some(mark) = marks.pop() {
                        self.end_mark(mark, &mut out);
                    }
                }
                _ => {}
            }
            out.extend(raw);
        }
        // What was never closed, the innermost first.
        while let Some(mark) = marks.pop() {
            self.end_mark(mark, &mut out);
        }
        if !changed {
            return Ok(None);
        }

        // Without what is no longer drawn, which would otherwise stay in the file.
        let mut new = resources.clone();
        for kind in ["XObject", "Pattern", "ExtGState", "Properties", "Font"] {
            let mut all = file.get(resources, kind).dict().cloned().unwrap_or_default();
            all.0.retain(|name, _| used.contains(&(kind, name.clone())));
            if kind == "Properties" {
                all.0.retain(|_, o| !file.resolve(o).dict().is_some_and(|d| WORDS.iter().any(|w| d.has(w))));
            }
            all.0.extend(added.iter().filter(|a| a.0 == kind).map(|(_, name, object)| (name.clone(), object.clone())));
            if all.0.is_empty() { new.0.remove(kind) } else { new.0.insert(kind.into(), Object::Dict(all.into())) };
        }
        Ok(Some((out, new)))
    }

    fn name(&mut self, added: &mut Vec<(&'static str, Arc<str>, Object)>, kind: &'static str, object: Object) -> Arc<str> {
        self.names += 1;
        let name: Arc<str> = format!("Redacted{}", self.names).into();
        added.push((kind, name.clone(), object));
        name
    }

    /// Takes the words that say what was there from marked content that lost something.
    fn end_mark(&mut self, mark: Mark, out: &mut Vec<u8>) {
        if !mark.touched {
            return;
        }
        let number = self.file.get(&mark.dict, "MCID").int();
        self.numbers.extend(number);
        // With a name, the words are in the resources, where they are taken out.
        if WORDS.iter().any(|w| mark.dict.has(w)) {
            let mut new = b"\n".to_vec();
            write_plain(&mut new, &mark.tag);
            new.extend(match number {
                Some(n) => format!(" <</MCID {n}>> BDC").into_bytes(),
                None => b" BMC".to_vec(),
            });
            out.splice(mark.place, new);
        }
    }

    /// The text of an operator without the letters in the areas, and how far it still has to go after the last one that stays,
    /// in thousandths of the size. `None` if all of them stay.
    fn cut_text(&mut self, items: &[Object], font: &Arc<Font>, state: &State, tm: &mut Transform) -> Option<(Vec<Object>, f32)> {
        let vertical = font.is_vertical();
        let mut out: Vec<Object> = vec![];
        let mut now: Vec<u8> = vec![];
        // The gap before the next letter, and whether some are missing there.
        let (mut gap, mut lost) = (0.0f32, false);
        let rough = |gap: f32, lost: bool| if lost { (gap / ROUGH).round() * ROUGH } else { gap };
        let mut cut = false;
        for item in items {
            if let Some(k) = self.file.resolve(item).num() {
                let shift = -k as f32 / 1000.0 * state.size;
                *tm = if vertical { tm.pre_translate(0.0, shift) } else { tm.pre_translate(shift * state.scale, 0.0) };
                gap += k as f32;
                continue;
            }
            let Some(bytes) = item.str() else { continue };
            for glyph in font.glyphs(bytes) {
                let local = Transform::from_row(state.size * state.scale, 0.0, 0.0, state.size, 0.0, state.rise);
                let place = state.ctm.pre_concat(*tm).pre_concat(local);
                let em = place.pre_scale(0.001, 0.001).pre_translate(-glyph.origin.0, -glyph.origin.1);
                let wide = if vertical { 1000.0 } else { glyph.advance };
                // Unseen letters, as on a scan, only have to be about where the seen ones are.
                let outline = font.outline(&glyph).filter(|_| state.mode != 3);
                let place = bounds(em, [0.0, -200.0, wide, 800.0]);
                let ink = match outline.map(|o| o.bounds()) {
                    Some(b) => bounds(em.pre_scale(glyph.stretch, 1.0), [b.left(), b.top(), b.right(), b.bottom()]),
                    None => place,
                };
                // The place counts too, as that is where a reader of the text takes it to be.
                let middle = ((place[0] + place[2]) / 2.0, (place[1] + place[3]) / 2.0);
                let covered = self.covers(ink).or_else(|| self.areas.iter().position(|a| holds(*a, middle)));
                let spacing = state.char_space + if glyph.is_space { state.word_space } else { 0.0 };
                let along = glyph.advance / 1000.0 * state.size + spacing;
                let code = &glyph.code.to_be_bytes()[4 - glyph.count as usize..];
                match covered {
                    Some(area) => {
                        (cut, lost) = (true, true);
                        self.lost.extend(self.marks.get(&font.number));
                        if !now.is_empty() {
                            out.push(Object::Str(std::mem::take(&mut now).into()));
                        }
                        gap -= if state.size == 0.0 { 0.0 } else { along / state.size * 1000.0 };
                        let text = font.unicode(&glyph).unwrap_or_else(|| "\u{FFFD}".into());
                        let high = apply(em, (0.0, 800.0));
                        let (from, to) = (apply(em, (0.0, 0.0)), apply(em, (wide, 0.0)));
                        let size = (high.0 - from.0).hypot(high.1 - from.1);
                        let far = |p: Spot| (p.0 - from.0).hypot(p.1 - from.1) > 0.25 * size;
                        if self.last[area].is_some_and(far) && !self.texts[area].ends_with(' ') {
                            self.texts[area].push(' ');
                        }
                        self.texts[area].push_str(&text);
                        self.last[area] = Some(to);
                    }
                    None => {
                        if gap != 0.0 {
                            if !now.is_empty() {
                                out.push(Object::Str(std::mem::take(&mut now).into()));
                            }
                            out.push(Object::Real(rough(gap, lost) as f64));
                            gap = 0.0;
                        }
                        lost = false;
                        now.extend(code);
                    }
                }
                *tm = if vertical { tm.pre_translate(0.0, along) } else { tm.pre_translate(along * state.scale, 0.0) };
            }
        }
        if !now.is_empty() {
            out.push(Object::Str(now.into()));
        }
        cut.then_some((out, rough(gap, lost)))
    }

    /// Whether a path may reach into an area.
    fn is_near(&self, path: &[Seg], ctm: Transform) -> bool {
        let points = path.iter().flat_map(|s| match *s {
            Seg::Move(p) | Seg::Line(p) => vec![p],
            Seg::Curve(a, b, c) => vec![a, b, c],
            Seg::Close => vec![],
        });
        let whole = around(points.map(|p| apply(ctm, p)));
        self.areas.iter().any(|a| overlap(*a, whole).0 >= 0.0 && overlap(*a, whole).1 >= 0.0)
    }

    /// A path without its parts in the areas, as operators that paint and clip like the old one. `None` if it stays.
    fn cut_path(&self, path: &[Seg], ctm: Transform, op: &[u8], clip: Option<&[u8]>) -> Option<Vec<u8>> {
        let to = |p: Spot| apply(ctm, p);
        let path: Vec<Seg> = path
            .iter()
            .map(|s| match *s {
                Seg::Move(p) => Seg::Move(to(p)),
                Seg::Line(p) => Seg::Line(to(p)),
                Seg::Curve(a, b, c) => Seg::Curve(to(a), to(b), to(c)),
                Seg::Close => Seg::Close,
            })
            .collect();
        // First without the work of cutting, as most paths are elsewhere.
        let whole = around(path.iter().flat_map(|s| match *s {
            Seg::Move(p) | Seg::Line(p) => vec![p],
            Seg::Curve(a, b, c) => vec![a, b, c],
            Seg::Close => vec![],
        }));
        let near: Vec<Area> = self.areas.iter().copied().filter(|a| overlap(*a, whole).0 >= 0.0 && overlap(*a, whole).1 >= 0.0).collect();
        if near.is_empty() {
            return None;
        }
        let closes = matches!(op, b"s" | b"b" | b"b*");
        let mut parts = parts(&path);
        if let Some(last) = parts.last_mut()
            && closes
        {
            last.1 = true;
        }
        let fills = matches!(op[0], b'f' | b'F' | b'B' | b'b');
        let strokes = matches!(op[0], b'S' | b's' | b'B' | b'b');
        // The way back to where it started counts too, where there is one.
        let touches = |(points, closed): &(Vec<Spot>, bool)| {
            let around = *closed || fills || clip.is_some();
            let last = points.last().copied().zip(points.first().copied()).filter(|_| around);
            let sides = points.windows(2).map(|w| (w[0], w[1])).chain(last);
            sides.into_iter().any(|(a, b)| near.iter().any(|area| holds(*area, a) || inside(*area, a, b).is_some()))
        };
        if !parts.iter().any(touches) {
            return None;
        }
        let Some(back) = ctm.invert() else {
            // It is flat, so there is nothing to see.
            return Some(if clip.is_some() { b"0 0 m W n\n".to_vec() } else { vec![] });
        };
        let mut out = vec![];
        let mut outline = vec![];
        if fills || clip.is_some() {
            for (points, _) in &parts {
                let cut = near.iter().fold(points.clone(), |points, area| cut_fill(&points, *area));
                if !cut.is_empty() {
                    write_part(&mut outline, &cut, back, true);
                }
            }
        }
        if fills && !outline.is_empty() {
            out.extend(&outline);
            out.extend(if op.ends_with(b"*") { &b"f*\n"[..] } else { b"f\n" });
        }
        if strokes {
            let mut any = false;
            for (points, closed) in &parts {
                let mut points = points.clone();
                if *closed {
                    points.push(points[0]);
                }
                let mut lines = vec![points];
                for area in &near {
                    lines = lines.iter().flat_map(|l| cut_line(l, *area)).collect();
                }
                for line in lines {
                    write_part(&mut out, &line, back, false);
                    any = true;
                }
            }
            if any {
                out.extend(b"S\n");
            }
        }
        if let Some(clip) = clip {
            // Without any area left, nothing shows.
            out.extend(if outline.is_empty() { b"0 0 m\n".to_vec() } else { outline });
            out.extend(clip);
            out.extend(b" n\n");
        }
        Some(out)
    }

    /// A form without what is in the areas. `None` if it stays, and null if it has to go.
    fn form(&mut self, object: &Object, ctm: Transform, outer: &Dict, depth: usize) -> Result<Option<Object>, Error> {
        let resolved = self.file.resolve(object);
        let Some(stream) = resolved.stream() else { return Ok(None) };
        let number = if let Object::Ref(num, _) = object { *num } else { 0 };
        if depth >= DEEPEST || number > 0 && self.open.contains(&number) {
            return Ok(Some(Object::Null));
        }
        let ctm = ctm.pre_concat(matrix(&self.file.numbers(stream.dict.raw("Matrix"))));
        let key = if let Object::Ref(num, _) = object { Some((*num, [ctm.sx, ctm.ky, ctm.kx, ctm.sy, ctm.tx, ctm.ty].map(f32::to_bits))) } else { None };
        if let Some(known) = key.and_then(|k| self.known.get(&k)) {
            return Ok(known.clone());
        }
        let data = self.file.decode(stream);
        let own = self.file.get(&stream.dict, "Resources");
        let resources = own.dict().unwrap_or(outer);
        self.open.push(number);
        let content = self.content(&data, resources, ctm, depth + 1);
        self.open.pop();
        let content = content?;
        // One without resources uses those around it, which may lose what it needs.
        let content = content.or_else(|| own.is_null().then(|| (data, outer.clone())));
        let new = content.map(|(data, resources)| {
            let mut dict = stream.dict.clone();
            for key in ["PieceInfo", "Metadata", "LastModified", "Ref", "DecodeParms", "Alternates"] {
                dict.0.remove(key);
            }
            dict.0.insert("Resources".into(), Object::Dict(resources.into()));
            self.add(compressed(dict, &data))
        });
        if let Some(key) = key {
            self.known.insert(key, new.clone());
        }
        Ok(new)
    }

    /// A pattern with text or images, without what is in the areas at any of the places where it repeats.
    fn pattern(&mut self, object: &Object, base: Transform, outer: &Dict, depth: usize) -> Result<Option<Object>, Error> {
        if let Object::Ref(num, _) = object
            && !self.patterns.contains(num)
        {
            return Ok(None);
        }
        let resolved = self.file.resolve(object);
        let Some(stream) = resolved.stream() else { return Ok(None) };
        let data = self.file.decode(stream);
        let own = self.file.get(&stream.dict, "Resources");
        let resources = own.dict().unwrap_or(outer);
        let (mut p, mut operands) = (Parser::content(&data), vec![]);
        let mut tells = false;
        while let Some(op) = next_operator(&mut p, &mut operands) {
            tells |= matches!(op, b"Tj" | b"TJ" | b"'" | b"\"" | b"Do" | b"BI");
        }
        let ctm = base.pre_concat(matrix(&self.file.numbers(stream.dict.raw("Matrix"))));
        let (Some(back), true) = (ctm.invert(), tells) else { return Ok(None) };
        let step = |key: &str| self.file.get(&stream.dict, key).num().map(|v| v.abs() as f32).filter(|v| *v > 0.01).unwrap_or(f32::MAX);
        let (across, along) = (step("XStep"), step("YStep"));
        let [x0, y0, x1, y1] = self.file.numbers(stream.dict.raw("BBox"))[..] else { return Ok(None) };
        let cell = [x0.min(x1) as f32, y0.min(y1) as f32, x0.max(x1) as f32, y0.max(y1) as f32];

        // Where the areas are, seen from the first place of the pattern.
        let mut areas = vec![];
        for (i, area) in self.areas.iter().enumerate() {
            let there = bounds(back, *area);
            let places = |low: f32, high: f32, from: f32, to: f32, step: f32| (((low - to) / step).ceil(), ((high - from) / step).floor());
            let (left, right) = places(there[0], there[2], cell[0], cell[2], across);
            let (bottom, top) = places(there[1], there[3], cell[1], cell[3], along);
            if (right - left + 1.0).max(0.0) * (top - bottom + 1.0).max(0.0) > TILES {
                continue;
            }
            for x in left as i32..=right as i32 {
                for y in bottom as i32..=top as i32 {
                    let by = (if x == 0 { 0.0 } else { x as f32 * across }, if y == 0 { 0.0 } else { y as f32 * along });
                    areas.push((i, [there[0] - by.0, there[1] - by.1, there[2] - by.0, there[3] - by.1]));
                }
            }
        }
        if areas.is_empty() {
            return Ok(None);
        }
        // In the coordinates of the pattern, with areas of its own.
        let (texts, last) = (vec![String::new(); areas.len()], vec![None; areas.len()]);
        let outside = (
            std::mem::replace(&mut self.areas, areas.iter().map(|a| a.1).collect()),
            std::mem::replace(&mut self.texts, texts),
            std::mem::replace(&mut self.last, last),
            std::mem::take(&mut self.known),
        );
        let content = self.content(&data, resources, Transform::identity(), depth + 1);
        let texts;
        (self.areas, texts, self.last, self.known) = (outside.0, std::mem::replace(&mut self.texts, outside.1), outside.2, outside.3);
        for ((area, _), text) in areas.into_iter().zip(texts) {
            if !text.is_empty() {
                self.texts[area].push(' ');
                self.texts[area].push_str(&text);
            }
        }
        Ok(content?.map(|(data, resources)| {
            let mut dict = stream.dict.clone();
            dict.0.remove("DecodeParms");
            dict.0.insert("Resources".into(), Object::Dict(resources.into()));
            self.add(compressed(dict, &data))
        }))
    }

    /// An image with its pixels in the areas blank. `None` if it stays, and null if it has to go.
    fn image(&mut self, object: &Object, ctm: Transform) -> Option<Object> {
        let whole = bounds(ctm, [0.0, 0.0, 1.0, 1.0]);
        let near = |a: &&Area| overlap(**a, whole).0 > 0.0 && overlap(**a, whole).1 > 0.0;
        self.areas.iter().find(near)?;
        let is_inside = |a: &Area| whole[0] >= a[0] && whole[1] >= a[1] && whole[2] <= a[2] && whole[3] <= a[3];
        if self.areas.iter().any(is_inside) {
            return Some(Object::Null);
        }
        let key = if let Object::Ref(num, _) = object { Some((*num, [ctm.sx, ctm.ky, ctm.kx, ctm.sy, ctm.tx, ctm.ty].map(f32::to_bits))) } else { None };
        if let Some(known) = key.and_then(|k| self.known.get(&k)) {
            return known.clone();
        }
        let resolved = self.file.resolve(object);
        let new = resolved.stream().and_then(|s| self.blank(s, ctm)).unwrap_or(Object::Null);
        let new = if new.is_null() { new } else { self.add(new) };
        if let Some(key) = key {
            self.known.insert(key, Some(new.clone()));
        }
        Some(new)
    }

    /// The image itself and its masks, without the pixels in the areas. `None` if it can not be read, and then it goes entirely.
    fn blank(&mut self, stream: &Stream, ctm: Transform) -> Option<Object> {
        let file = self.file;
        let mut dict = stream.dict.clone();
        for key in ["Alternates", "OPI", "Metadata", "PieceInfo", "LastModified", "SMaskInData"] {
            dict.0.remove(key);
        }
        for key in ["SMask", "Mask"] {
            if let Some(mask) = file.get(&dict, key).stream() {
                let mask = self.blank(mask, ctm)?;
                let mask = self.add(mask);
                dict.0.insert(key.into(), mask);
            }
        }
        let samples = image::whole(file, stream)?;
        let is_stencil = image::is_stencil(file, &dict);
        let space = Space::new(file, dict.raw("ColorSpace"), &Dict::default(), 0).map(|s| s.components());
        let mut channels = match samples.components {
            0 if is_stencil => 1,
            0 => space?,
            n => n,
        };
        let (w, h, mut bits) = (samples.width, samples.height, samples.bits);
        let mut data = samples.data;
        if let Some(alpha) = samples.alpha {
            if space == Some(channels + 1) {
                // It is one more colour.
                data = data.chunks_exact(channels).zip(alpha).flat_map(|(c, a)| c.iter().copied().chain([a]).collect::<Vec<_>>()).collect();
                channels += 1;
            } else if file.get(&stream.dict, "SMaskInData").int().is_some_and(|n| n > 0) {
                return None;
            }
        }
        let codec = file.filters(stream).last().map(|f| f.0.clone()).unwrap_or_default();
        if matches!(codec.as_str(), "JBIG2Decode" | "CCITTFaxDecode" | "CCF") {
            // These were unpacked to a byte each.
            bits = 1;
            let pack = |row: &[u8]| row.chunks(8).map(|p| p.iter().enumerate().fold(0, |b, (i, v)| b | (v & 0x80) >> i)).collect::<Vec<u8>>();
            data = data.chunks(w).flat_map(pack).collect();
        }
        let stride = (w * channels * bits).div_ceil(8);
        data.resize(stride.checked_mul(h)?, 0);
        // From pixels, whose first row is at the top, to the displayed page.
        let place = ctm.pre_concat(Transform::from_row(1.0 / w as f32, 0.0, 0.0, -1.0 / h as f32, 0.0, 1.0));
        let back = place.invert()?;
        for area in &self.areas {
            let [l, t, r, b] = bounds(back, *area);
            let (from, to) = ((l.floor().max(0.0) as usize, t.floor().max(0.0) as usize), (r.ceil().clamp(0.0, w as f32) as usize, b.ceil().clamp(0.0, h as f32) as usize));
            for y in from.1..to.1 {
                for x in from.0..to.0 {
                    let pixel = bounds(place, [x as f32, y as f32, x as f32 + 1.0, y as f32 + 1.0]);
                    let (across, along) = overlap(pixel, *area);
                    if across <= 0.0 || along <= 0.0 {
                        continue;
                    }
                    let row = &mut data[y * stride..(y + 1) * stride];
                    if bits == 8 {
                        row[x * channels..(x + 1) * channels].fill(0);
                    } else {
                        (x * channels * bits..(x + 1) * channels * bits).for_each(|bit| row[bit / 8] &= !(0x80 >> (bit % 8)));
                    }
                }
            }
        }
        if codec == "JPXDecode" && !dict.has("ColorSpace") {
            dict.0.insert("ColorSpace".into(), name(["DeviceGray", "DeviceRGB", "DeviceCMYK"][channels.min(4) / 2]));
        }
        if matches!(codec.as_str(), "DCTDecode" | "DCT" | "JPXDecode") && bits == 8 {
            let pixels = Pixels { data, size: (w, h), channels };
            if let Some(packed) = jpeg(&pixels, 92) {
                return Some(picture(&dict, &pixels, packed, "DCTDecode", None));
            }
            data = pixels.data;
        }
        dict.0.insert("Width".into(), Object::Int(w as i64));
        dict.0.insert("Height".into(), Object::Int(h as i64));
        if !is_stencil {
            dict.0.insert("BitsPerComponent".into(), Object::Int(bits as i64));
        }
        Some(refilled(&dict, miniz_oxide::deflate::compress_to_vec_zlib(&data, 6), "FlateDecode", None))
    }
}

fn write_named(out: &mut Vec<u8>, operands: &[Object], name: &Arc<str>, op: &[u8]) {
    out.push(b'\n');
    for operand in operands.iter().chain([&Object::Name(name.clone())]) {
        write_plain(out, operand);
        out.push(b' ');
    }
    out.extend(op);
}

/// The entries of an image inside of the content, with the long names that they have elsewhere.
fn spelled_out(file: &File, dict: Dict, resources: &Dict) -> Dict {
    const KEYS: [(&str, &str); 9] = [
        ("W", "Width"),
        ("H", "Height"),
        ("BPC", "BitsPerComponent"),
        ("CS", "ColorSpace"),
        ("F", "Filter"),
        ("DP", "DecodeParms"),
        ("D", "Decode"),
        ("IM", "ImageMask"),
        ("I", "Interpolate"),
    ];
    let mut new = Dict([("Type".into(), name("XObject")), ("Subtype".into(), name("Image"))].into());
    for (key, value) in dict.0 {
        let long = KEYS.iter().find(|k| k.0 == &*key).map_or(key.clone(), |k| k.1.into());
        new.0.insert(long, value);
    }
    let space = |o: &Object| match o.name() {
        Some("G") => name("DeviceGray"),
        Some("RGB") => name("DeviceRGB"),
        Some("CMYK") => name("DeviceCMYK"),
        Some("I") => name("Indexed"),
        Some(n) => file.get(resources, "ColorSpace").dict().map(|d| d.raw(n).clone()).filter(|o| !o.is_null()).unwrap_or(o.clone()),
        None => o.clone(),
    };
    let old = new.raw("ColorSpace").clone();
    if let Some(all) = old.array() {
        new.0.insert("ColorSpace".into(), Object::Array(all.iter().map(space).collect::<Vec<_>>().into()));
    } else if !old.is_null() {
        new.0.insert("ColorSpace".into(), space(&old));
    }
    new
}

impl Document {
    /// A version without anything in some areas of pages, which are black instead. They are in points on the displayed page: left,
    /// top, right and bottom. Comments and form fields that reach into them go entirely, and drawings, highlights, shapes and text boxes only
    /// where they are covered.
    pub fn redact(&self, areas: &[(usize, [f32; 4])]) -> Result<Redacted, Error> {
        let mut pages: Vec<usize> = areas.iter().map(|a| a.0).collect();
        pages.sort();
        pages.dedup();
        let mut new = self.with([]);
        let mut texts = vec![];
        let mut lost = HashSet::new();
        for page in pages {
            let own: Vec<Area> = areas.iter().filter(|a| a.0 == page).map(|a| a.1).filter(|a| a[2] > a[0] && a[3] > a[1]).collect();
            if own.is_empty() {
                continue;
            }
            new.page(page)?;
            if new.file.pages[page].num.is_none() {
                new = new.with_sound_tree()?.0;
            }
            new = new.without_annotations_in(page, &own, &mut texts, &mut lost)?;
            let numbers;
            let mut found;
            (new, found, numbers) = new.redact_page(page, &own, &mut lost)?;
            new = new.without_descriptions(page, &numbers).without_settings(page);
            // The page is read again, in case something was missed.
            let left = |c: &crate::TextChar| own.iter().any(|a| {
                let (x, y) = overlap(*a, [c.x, c.y, c.x + c.width, c.y + c.height]);
                x > 0.5 * c.width && y > 0.8 * c.height && !c.text.trim().is_empty()
            });
            if new.text(page)?.iter().any(left) {
                return Err(Error(format!("some of the text on page {} can't be removed", page + 1)));
            }
            texts.append(&mut found);
        }
        texts.iter_mut().for_each(|t| *t = t.split_whitespace().collect::<Vec<_>>().join(" "));
        texts.retain(|t| !t.is_empty());
        let (mut new, fonts) = new.without_mentions(&texts).without_traces(&lost);
        new.file.anew = true;
        Ok(Redacted { document: new, texts, fonts })
    }

    /// The pages that still have one of these texts.
    pub fn pages_with(&self, texts: &[String]) -> Vec<usize> {
        let wanted: Vec<String> = texts.iter().map(|t| plain(t)).filter(|t| t.chars().count() > 2).collect();
        if wanted.is_empty() {
            return vec![];
        }
        (0..self.page_count()).filter(|page| {
            let text = self.page_text(*page);
            mentions(text.slice(0..text.len()), &wanted)
        }).collect()
    }

    /// Without the comments and fields there. Their text goes to `texts`, and the marks of their fonts to `lost`.
    fn without_annotations_in(&self, page: usize, areas: &[Area], texts: &mut Vec<String>, lost: &mut HashSet<u32>) -> Result<Document, Error> {
        let reaches = |d: &Document| -> Vec<(usize, bool)> {
            let place = page_transform(&d.file.pages[page], 1.0);
            let list = d.file.get(&d.file.pages[page].dict, "Annots");
            let mut found = vec![];
            for (id, object) in list.array().unwrap_or_default().iter().enumerate() {
                let object = d.file.resolve(object);
                let Some(dict) = object.dict() else { continue };
                let [a, b, c, e] = d.file.numbers(dict.raw("Rect"))[..] else { continue };
                let rect = bounds(place, [a as f32, b as f32, c as f32, e as f32]);
                let kind = d.file.get(dict, "Subtype");
                let touches = |area: &Area| overlap(*area, rect).0 > 1.0 && overlap(*area, rect).1 > 1.0 || holds(*area, (rect[0], rect[1]));
                let kind = kind.name().unwrap_or_default();
                if kind != "Popup" && !d.is_cut(page, id, kind, dict) && areas.iter().any(touches) {
                    found.push((id, kind == "Widget"));
                }
            }
            found
        };
        let list = self.file.get(&self.file.pages[page].dict, "Annots");
        for (id, _) in reaches(self) {
            let object = self.file.resolve(&list.array().unwrap_or_default()[id]);
            let said = |key: &str| object.dict().map(|d| self.file.get(d, key)).and_then(|o| Some(decode_text(o.str()?)));
            texts.extend(["Contents", "V"].into_iter().filter_map(said));
            let looks = object.dict().map(|d| self.file.get(d, "AP")).unwrap_or_default();
            looks.dict().iter().flat_map(|d| d.0.values()).for_each(|o| self.font_marks(o, 0, lost));
        }
        let mut new = self.with([]);
        let fields: Vec<usize> = reaches(self).into_iter().filter(|r| r.1).map(|r| r.0).collect();
        // The last first, so that the others keep their places.
        for id in fields.iter().rev() {
            new = new.remove_field(page, *id).map_err(|e| Error(format!("a form field on page {} can't be removed: {}", page + 1, e.0)))?;
        }
        if !fields.is_empty() {
            new = new.without_xfa();
        }
        let others: Vec<usize> = reaches(&new).into_iter().map(|r| r.0).collect();
        let new = if others.is_empty() { new } else { new.remove_several(page, &others)? };
        new.with_cut_annotations(page, areas)
    }

    /// Whether redacting only takes a part of something that was added. What does not show or can not be drawn goes as a whole.
    fn is_cut(&self, page: usize, id: usize, kind: &str, dict: &Dict) -> bool {
        const KINDS: [&str; 11] = ["Ink", "Highlight", "Underline", "StrikeOut", "FreeText", "Square", "Circle", "Line", "Polygon", "PolyLine", "Stamp"];
        let hidden = self.file.get(dict, "F").int().unwrap_or(0) & (1 << 1 | 1 << 5) != 0;
        KINDS.contains(&kind) && !hidden && crate::interpret::look(&self.file, dict).is_some() && self.annotations(page).iter().any(|a| a.id == id)
    }

    /// Drawings and highlights end at the areas. Text boxes, shapes and pictures of which something shows there become a part of the page,
    /// from which the rest is then cut like anything else on it.
    fn with_cut_annotations(&self, page: usize, areas: &[Area]) -> Result<Document, Error> {
        const FINE: f32 = 2.0;
        let shows_there = |id: usize| {
            areas.iter().any(|a| {
                // One pixel more at each side, as what is drawn there is only a part of one.
                let from = |v: f32| ((v * FINE).floor() - 1.0).max(0.0) as u32;
                let (left, top) = (from(a[0]), from(a[1]));
                let to = |v: f32, from: u32| ((v * FINE).ceil() + 1.0 - from as f32).clamp(1.0, 20_000.0) as u32;
                let part = [left, top, to(a[2], left), to(a[3], top)];
                let drawn = self.render_some(page, FINE, part, crate::Show::Only(vec![id]));
                drawn.map_or(true, |r| r.rgba.chunks_exact(4).any(|p| p[3] > 0))
            })
        };
        let there: Vec<crate::Annotation> = self.annotations(page).into_iter().filter(|a| shows_there(a.id)).collect();
        if there.is_empty() {
            return Ok(self.with([]));
        }
        let mut new = self.with([]);
        let (mut onto_page, mut gone) = (vec![], vec![]);
        for a in there {
            match a.kind {
                Kind::Drawing if !a.strokes.is_empty() => {
                    let mut strokes = (*a.strokes).clone();
                    let reach = a.width / 2.0;
                    for area in areas {
                        // Its line is as wide as that, with round ends.
                        let area = [area[0] - reach, area[1] - reach, area[2] + reach, area[3] + reach];
                        strokes = strokes.iter().flat_map(|s| if let [dot] = s[..] { if holds(area, dot) { vec![] } else { vec![s.clone()] } } else { cut_line(s, area) }).collect();
                    }
                    if strokes.is_empty() { gone.push(a.id) } else { new = new.redraw(page, a.id, &strokes)? }
                }
                Kind::Mark(_) => {
                    // Only level and upright ones have parts that are rectangles.
                    let level = a.quads.iter().all(|q| q.iter().zip(q.iter().cycle().skip(1)).all(|(a, b)| (a.0 - b.0).abs() < 0.1 || (a.1 - b.1).abs() < 0.1));
                    let mut parts = if level { a.parts.clone() } else { vec![] };
                    for area in areas {
                        parts = parts.into_iter().flat_map(|p| beside(p, *area)).collect();
                    }
                    if parts.is_empty() {
                        gone.push(a.id);
                    } else {
                        // What it says is often the text that it is on.
                        new = new.remark(page, a.id, &parts, self.page_text(page).turn())?.without_words(page, a.id);
                    }
                }
                _ => onto_page.push(a.id),
            }
        }
        // What goes onto the page is gone from the list, so the others have other places in it then.
        let before = |id: usize| id - onto_page.iter().filter(|o| **o < id).count();
        let gone: Vec<usize> = gone.iter().map(|g| before(*g)).collect();
        if !onto_page.is_empty()
            && let Some((flat, ..)) = new.flatten_page(page, Some(&onto_page))?
        {
            new = flat;
        }
        if gone.is_empty() { Ok(new) } else { new.remove_several(page, &gone) }
    }

    /// Without what an annotation says.
    fn without_words(&self, page: usize, id: usize) -> Document {
        let list = self.file.get(&self.file.pages[page].dict, "Annots");
        let Some(Object::Ref(num, _)) = list.array().and_then(|l| l.get(id)) else { return self.with([]) };
        let Some(mut dict) = self.file.object(*num).dict().cloned() else { return self.with([]) };
        for key in ["Contents", "RC", "Subj"] {
            dict.0.remove(key);
        }
        self.with([(*num, Object::Dict(dict.into()))])
    }

    /// The other form in the file, which has the values of the fields as well.
    fn without_xfa(&self) -> Document {
        self.change_root(|file, root| {
            let old = root.raw("AcroForm").clone();
            let mut form = file.resolve(&old).dict().cloned().unwrap_or_default();
            form.0.remove("XFA")?;
            let form = Object::Dict(form.into());
            Some(if let Object::Ref(num, _) = old {
                vec![(num, form)]
            } else {
                root.0.insert("AcroForm".into(), form);
                vec![]
            })
        })
    }

    pub(crate) fn change_root(&self, change: impl FnOnce(&File, &mut Dict) -> Option<Vec<(u32, Object)>>) -> Document {
        let old = self.file.trailer.raw("Root").clone();
        let mut root = self.file.resolve(&old).dict().cloned().unwrap_or_default();
        let (Object::Ref(num, _), Some(mut changes)) = (&old, change(&self.file, &mut root)) else { return self.with([]) };
        changes.push((*num, Object::Dict(root.into())));
        self.with(changes)
    }

    /// What the page itself draws. With the text of each area, and the numbers of the marked content that lost something.
    fn redact_page(&self, index: usize, areas: &[Area], lost: &mut HashSet<u32>) -> Result<(Document, Vec<String>, HashSet<i64>), Error> {
        let file = &self.file;
        let page = self.page(index)?;
        let num = page.num.ok_or_else(|| Error("this page is stored in a way that can't be edited".into()))?;
        let place = page_transform(page, 1.0);
        let back = place.invert().ok_or_else(|| Error("this page has no size".into()))?;
        let data = self.content_of(index);
        let resources = page.resources.dict().cloned().unwrap_or_default();
        let mut patterns = HashSet::new();
        // Which patterns paint in the areas is only known at the end, and then those have to change as well.
        let (mut work, content) = loop {
            let mut work = Work {
                file,
                areas: areas.to_vec(),
                texts: vec![String::new(); areas.len()],
                last: vec![None; areas.len()],
                fonts: HashMap::new(),
                marks: HashMap::new(),
                lost: HashSet::new(),
                changes: vec![],
                known: HashMap::new(),
                open: vec![],
                numbers: HashSet::new(),
                operators: 0,
                patterns: std::mem::take(&mut patterns),
                names: 0,
            };
            let before = work.patterns.len();
            let content = work.content(&data, &resources, place, 0)?;
            if work.patterns.len() == before {
                break (work, content);
            }
            patterns = work.patterns;
        };
        let (content, resources) = content.unwrap_or((data, resources));

        // What the content leaves open would change the boxes.
        let (mut missing, mut open) = (0, 0usize);
        let (mut p, mut operands) = (Parser::content(&content), vec![]);
        while let Some(op) = next_operator(&mut p, &mut operands) {
            match op {
                b"q" => open += 1,
                b"Q" if open == 0 => missing += 1,
                b"Q" => open -= 1,
                b"BI" => {
                    p.inline_dict();
                    p.pos = (crate::interpret::inline_end(&content, (p.pos + 1).min(content.len())) + 2).min(content.len());
                }
                _ => {}
            }
        }
        let mut whole = b"q ".repeat(missing + 1);
        whole.extend(content);
        whole.extend(b"\n");
        whole.extend(b"Q ".repeat(open + 1));
        whole.extend(b"\n/Artifact BMC q 0 g\n");
        for area in areas {
            write_part(&mut whole, &corners(*area), back, true);
        }
        whole.extend(b"f Q EMC\n");

        let mut dict = (*page.dict).clone();
        for key in ["Thumb", "PieceInfo", "Metadata", "LastModified"] {
            dict.0.remove(key);
        }
        let stream = work.add(compressed(Dict::default(), &whole));
        dict.0.insert("Contents".into(), stream);
        dict.0.insert("Resources".into(), Object::Dict(resources.into()));
        work.changes.push((num, Object::Dict(dict.into())));
        lost.extend(&work.lost);
        let Work { changes, texts, numbers, .. } = work;
        Ok((self.with(changes), texts, numbers))
    }

    /// The structure of the document can say in words what is on a page, for reading it aloud. Not for what is gone.
    fn without_descriptions(&self, page: usize, numbers: &HashSet<i64>) -> Document {
        struct Walk<'a> {
            file: &'a File,
            page: Option<u32>,
            numbers: &'a HashSet<i64>,
            seen: HashSet<u32>,
            changes: Vec<(u32, Object)>,
        }
        impl Walk<'_> {
            /// The new version of a part, and whether something in it is gone.
            fn part(&mut self, object: &Object, page: Option<u32>, depth: usize) -> (Object, bool) {
                if let Object::Ref(num, _) = object
                    && (depth > 200 || !self.seen.insert(*num))
                {
                    return (object.clone(), false);
                }
                let own = |d: &Dict| if let Object::Ref(num, _) = d.raw("Pg") { Some(*num) } else { page };
                let new = match self.file.resolve(object) {
                    Object::Int(n) => return (object.clone(), page == self.page && self.numbers.contains(&n)),
                    Object::Array(all) => {
                        let parts: Vec<_> = all.iter().map(|o| self.part(o, page, depth + 1)).collect();
                        if !parts.iter().any(|p| p.1) {
                            return (object.clone(), false);
                        }
                        Object::Array(parts.into_iter().map(|p| p.0).collect::<Vec<_>>().into())
                    }
                    Object::Dict(d) if d.has("MCID") => {
                        let gone = d.raw("MCID").int().is_some_and(|n| self.numbers.contains(&n));
                        return (object.clone(), gone && own(&d) == self.page);
                    }
                    Object::Dict(d) => {
                        let (kids, true) = self.part(d.raw("K"), own(&d), depth + 1) else { return (object.clone(), false) };
                        let mut d = (*d).clone();
                        WORDS.iter().for_each(|w| drop(d.0.remove(*w)));
                        d.0.insert("K".into(), kids);
                        Object::Dict(d.into())
                    }
                    _ => return (object.clone(), false),
                };
                if let Object::Ref(num, _) = object {
                    self.changes.push((*num, new));
                    return (object.clone(), true);
                }
                (new, true)
            }
        }
        let root = self.file.get(&self.file.trailer, "Root");
        let tree = root.dict().map(|r| self.file.get(r, "StructTreeRoot")).unwrap_or_default();
        let (Some(tree), false) = (tree.dict(), numbers.is_empty()) else { return self.with([]) };
        let mut walk = Walk { file: &self.file, page: self.file.pages[page].num, numbers, seen: HashSet::new(), changes: vec![] };
        let (kids, _) = walk.part(tree.raw("K"), None, 0);
        let mut changes = walk.changes;
        if let (Some(Object::Ref(num, _)), false) = (root.dict().map(|r| r.raw("StructTreeRoot")), matches!(kids, Object::Ref(..))) {
            let mut tree = tree.clone();
            tree.0.insert("K".into(), kids);
            changes.push((*num, Object::Dict(tree.into())));
        }
        self.with(changes)
    }

    /// Without the title, other details and bookmarks that have some of the text, and without the metadata in XML, which often
    /// has older ones too.
    fn without_mentions(&self, texts: &[String]) -> Document {
        let wanted = wanted(texts);
        let file = &self.file;
        let mut changes = vec![];
        let about = file.trailer.raw("Info").clone();
        let has = |o: &Object| file.resolve(o).str().is_some_and(|s| mentions(&decode_text(s), &wanted));
        let mut trailer = None;
        if let Some(dict) = file.resolve(&about).dict()
            && dict.0.values().any(has)
        {
            let mut dict = dict.clone();
            dict.0.retain(|_, v| !has(v));
            match &about {
                Object::Ref(num, _) => changes.push((*num, Object::Dict(dict.into()))),
                _ => trailer = Some(Object::Dict(dict.into())),
            }
        }
        let root = file.get(&file.trailer, "Root");
        let outlines = root.dict().map(|r| file.get(r, "Outlines")).unwrap_or_default();
        let mut queue: Vec<Object> = outlines.dict().map(|o| o.raw("First").clone()).into_iter().collect();
        let mut seen = HashSet::new();
        while let Some(object) = queue.pop() {
            let Object::Ref(num, _) = object else { continue };
            let resolved = file.object(num);
            let (Some(dict), true) = (resolved.dict(), seen.insert(num)) else { continue };
            queue.extend([dict.raw("First").clone(), dict.raw("Next").clone()]);
            if has(dict.raw("Title")) {
                let mut dict = dict.clone();
                dict.0.insert("Title".into(), string("[Redacted]"));
                changes.push((num, Object::Dict(dict.into())));
            }
        }
        let mut new = self.with(changes).change_root(|_, root| root.0.remove("Metadata").map(|_| vec![]));
        if let Some(about) = trailer {
            new.file.trailer.0.insert("Info".into(), about);
        }
        new
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file with one page of 200 by 100 points. Its objects start at 5.
    fn file(content: &str, resources: &str, page: &str, objects: &[String], trailer: &str) -> Document {
        let text = format!(
            "%PDF-1.7\n1 0 obj <</Type/Catalog/Pages 2 0 R{trailer}>> endobj\n2 0 obj <</Type/Pages/Count 1/Kids[3 0 R]>> endobj\n\
             3 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 200 100]/Contents 4 0 R/Resources<</Font<</F <</Type/Font/Subtype/Type1\
             /BaseFont/Courier>>>>{resources}>>{page}>> endobj\n{}\n{}\ntrailer <</Root 1 0 R/Info 90 0 R>>",
            stream(4, "", content),
            objects.join("\n")
        );
        Document::open(text.into_bytes()).unwrap()
    }

    fn stream(num: u32, entries: &str, content: &str) -> String {
        format!("{num} 0 obj <<{entries}/Length {}>> stream\n{content}\nendstream endobj", content.len())
    }

    /// Everything in a saved file, unpacked.
    fn all(document: &Document) -> String {
        let data = document.save();
        let again = Document::open(data.clone()).unwrap();
        let mut out = String::from_utf8_lossy(&data).into_owned();
        for (num, _) in again.file.objects() {
            let (object, data) = again.dump(num);
            out += &object;
            out += &String::from_utf8_lossy(&data);
        }
        out
    }

    fn text(document: &Document) -> String {
        document.text(0).unwrap().into_iter().map(|c| c.text).collect()
    }

    /// Letters of Courier at 10 points are 6 wide, and these are on a line whose foot is at `y` from the bottom.
    fn letters(from: usize, to: usize, y: f32) -> [f32; 4] {
        [10.0 + from as f32 * 6.0 + 0.2, 100.0 - y - 8.0, 10.0 + to as f32 * 6.0 - 0.2, 100.0 - y + 2.0]
    }

    #[test]
    fn letters_go_and_the_others_stay_in_place() {
        for show in ["(ab Secret cd) Tj", "[(ab S) -20 (ecr) 20 (et cd)] TJ", "10 TL 0 10 Td (ab Secret cd) '", "10 TL 0 10 Td 0 0 (ab Secret cd) \""] {
            let old = file(&format!("BT /F 10 Tf 10 50 Td {show} ( ef) Tj ET"), "", "", &[], "");
            let new = old.redact(&[(0, letters(3, 9, 50.0))]).unwrap();
            assert_eq!(new.texts, ["Secret"], "{show}");
            assert_eq!(text(&new.document), "ab  cd ef", "{show}");
            let place = |d: &Document, c: &str| d.text(0).unwrap().into_iter().rfind(|t| t.text == c).unwrap().x;
            for c in ["a", "c", "d", "e", "f"] {
                assert!((place(&old, c) - place(&new.document, c)).abs() < 0.3, "{show} {c}");
            }
            assert!(!all(&new.document).contains("ecr"), "{show}");
            assert!(all(&old).contains("ecr"));
            // The box is black.
            let page = new.document.render(0, 1.0).unwrap();
            assert_eq!(page.rgba[(45 * 200 + 40) * 4], 0);
        }
    }

    #[test]
    fn the_end_of_a_line_goes_with_its_width() {
        let new = file("BT /F 10 Tf 10 50 Td (ab Secret) Tj 0 -20 Td (next) Tj ET", "", "", &[], "").redact(&[(0, letters(3, 9, 50.0))]).unwrap();
        assert_eq!(text(&new.document), "ab next");
        let content = String::from_utf8(new.document.file.decode(new.document.file.resolve(new.document.file.pages[0].dict.raw("Contents")).stream().unwrap())).unwrap();
        assert!(content.contains("[(ab )] TJ") && !content.contains("] TJ\n["), "{content}");
    }

    #[test]
    fn nothing_stays_elsewhere() {
        let objects = [
            stream(5, "/Type/XObject/Subtype/Form/BBox[0 0 200 100]", "BT /F 10 Tf 10 30 Td (in Secret) Tj ET"),
            stream(6, "/Type/Pattern/PatternType 1/PaintType 1/TilingType 1/BBox[0 0 200 100]/XStep 200/YStep 100/Resources<</Font<</F <</Type/Font/Subtype/Type1/BaseFont/Courier>>>>>>", "BT /F 10 Tf 10 10 Td (pt Secret) Tj ET"),
            "7 0 obj <</Type/Annot/Subtype/Text/Rect[30 50 50 70]/Contents(About Secret)>> endobj".into(),
            "8 0 obj <</Type/Annot/Subtype/Widget/FT/Tx/T(name)/V(Secret)/Rect[30 50 60 60]/P 3 0 R>> endobj".into(),
            "9 0 obj <</Type/StructTreeRoot/K 10 0 R>> endobj".into(),
            "10 0 obj <</S/P/Pg 3 0 R/ActualText(ab Secret)/K[0 <</S/Span/Alt(Secret)/K 1>>]>> endobj".into(),
            "11 0 obj <</First 12 0 R/Last 12 0 R>> endobj 12 0 obj <</Title(The Secret)/Parent 11 0 R/Dest[3 0 R/Fit]>> endobj".into(),
            stream(13, "/Type/Metadata/Subtype/XML", "<x>Secret</x>"),
            stream(14, "/Type/XObject/Subtype/Form/BBox[0 0 200 100]", "(unused Secret) Tj"),
            "90 0 obj <</Title(A Secret letter)/Author(Me)>> endobj".into(),
        ];
        let content = "/P <</MCID 0/ActualText(ab Secret)>> BDC BT /F 10 Tf 10 50 Td (ab Secret) Tj ET EMC /Q /N BDC BT /F 10 Tf 10 50 Td (ab Secret) Tj ET EMC \
                       /X Do /Pattern cs /M scn 0 0 200 100 re f Q Q";
        let old = file(
            content,
            "/XObject<</X 5 0 R/Y 14 0 R>>/Pattern<</M 6 0 R>>/Properties<</N <</MCID 1/E(Secret)>>>>",
            "/Annots[7 0 R 8 0 R]/PieceInfo<</A(Secret)>>",
            &objects,
            "/StructTreeRoot 9 0 R/Outlines 11 0 R/Metadata 13 0 R/AcroForm<</Fields[8 0 R]/XFA(Secret)>>",
        );
        let areas = [50.0, 30.0, 10.0].map(|y| (0, letters(3, 9, y)));
        let new = old.redact(&areas).unwrap();
        let left = all(&new.document);
        for word in ["Secret", "ecret", "S\0e\0c"] {
            assert!(!left.contains(word), "{word} in {left}");
        }
        assert!(left.contains("Author") && left.contains("[Redacted]"), "{left}");
        assert!(new.texts.iter().any(|t| t.contains("Secret")) && new.document.pages_with(&["Secret".into()]).is_empty());
        assert_eq!(old.pages_with(&["Secret".into()]), [0]);
        // Also not after another change, as that must not bring the old file back.
        assert!(!all(&new.document.with_title("New").unwrap()).contains("Secret"));
        // A repeated `Q` does not get in the way of the boxes.
        assert_eq!(new.document.render(0, 1.0).unwrap().rgba[(45 * 200 + 40) * 4], 0);
    }

    #[test]
    fn only_what_is_covered_goes() {
        use crate::{Dash, End, Figure, Mark, New, Shape};
        const BLUE: [u8; 3] = [0, 0, 255];
        for turns in 0..4 {
            let mut page = Document::blank(300.0, 300.0).unwrap().rotate_page(0, turns).unwrap();
            let line = [vec![(20.0, 40.0), (280.0, 40.0)], vec![(20.0, 60.0), (60.0, 60.0)]];
            let shape = Shape::new([80.0, 80.0, 220.0, 140.0]);
            let text = Shape::new([20.0, 160.0, 290.0, 190.0]);
            let parts = [[20.0, 200.0, 280.0, 215.0]];
            let new = [
                New::Drawing { strokes: &line, width: 6.0, color: BLUE },
                New::Figure { figure: Figure::Box, shape, width: 4.0, color: BLUE, fill: None, fill_opacity: 1.0, round: 0.0, dash: Dash::Solid, ends: [End::None; 2] },
                New::Text { shape: text, text: "public words then secretive words at the end", faces: &[], size: 12.0, color: BLUE, grows: false },
                New::Mark { mark: Mark::Highlight, parts: &parts, turn: 0, color: BLUE },
                // Beside the area, though its frame reaches around it.
                New::Figure { figure: Figure::Box, shape: Shape::new([10.0, 10.0, 290.0, 290.0]), width: 2.0, color: BLUE, fill: None, fill_opacity: 1.0, round: 0.0, dash: Dash::Solid, ends: [End::None; 2] },
            ];
            for one in new {
                page = page.annotate(0, one).unwrap().0;
            }
            let at = |d: &Document, x: usize, y: usize| {
                let r = d.render(0, 1.0).unwrap();
                <[u8; 3]>::try_from(&r.rgba[(y * 300 + x) * 4..][..3]).unwrap()
            };
            let area = [120.0, 20.0, 180.0, 250.0];
            let words = page.page_text(0);
            let words = words.slice(0..words.len()).to_string();
            assert!(words.contains("secretive"));
            let new = page.redact(&[(0, area)]).unwrap();
            let done = Document::open(new.document.save()).unwrap();
            for (x, y) in [(50, 40), (250, 40), (40, 60), (81, 110), (219, 110), (100, 82), (200, 82), (11, 150)] {
                assert_eq!(at(&done, x, y), BLUE, "{x} {y} at {turns}");
            }
            assert!(at(&done, 60, 207)[2] == 255 && at(&done, 60, 207)[0] < 100 && at(&done, 240, 207)[0] < 100);
            assert!((130..170).all(|x| [40, 82, 175, 207].iter().all(|y| at(&done, x, *y) == [0; 3])));
            // The drawing, the highlight and the box around all of it are still what they were.
            let kinds: Vec<_> = done.annotations(0).iter().map(|a| a.kind).collect();
            assert_eq!(kinds, [Kind::Drawing, Kind::Mark(Mark::Highlight), Kind::Figure(Figure::Box)], "{turns}");
            let strokes = done.annotations(0)[0].strokes.clone();
            assert!(strokes.len() == 3 && strokes.iter().flatten().all(|p| p.0 <= 117.1 || p.0 >= 182.9), "{strokes:?}");
            // Nothing in the file says what was there.
            let left = done.page_text(0);
            let left = left.slice(0..left.len());
            assert!(left.contains("public") && !left.contains("secretive"), "{left}");
            assert!(!all(&done).contains("secretive"));
            let coded: String = "secretive".bytes().map(|b| format!("{b:02X}")).collect();
            assert!(all(&page).contains(&coded) && !all(&done).to_uppercase().contains(&coded));
        }
    }

    #[test]
    fn pixels_are_blank() {
        // Four by two pixels over the whole page, of which the right half goes.
        for (entries, data, bits) in [("/ColorSpace/DeviceGray/BitsPerComponent 8", "abcdefgh", 8), ("/ImageMask true", "\u{70}\u{70}", 1)] {
            let image = stream(5, &format!("/Type/XObject/Subtype/Image/Width 4/Height 2{entries}"), data);
            let mask = "6 0 obj <<>> endobj".to_string();
            let old = file("q 200 0 0 100 0 0 cm /X Do Q", "/XObject<</X 5 0 R>>", "", &[image, mask], "");
            let new = old.redact(&[(0, [100.0, 0.0, 200.0, 100.0])]).unwrap().document;
            let resources = new.file.pages[0].resources.dict().unwrap().clone();
            let images = new.file.get(&resources, "XObject");
            let image = new.file.resolve(images.dict().unwrap().0.values().next().unwrap());
            let data = new.file.decode(image.stream().unwrap());
            if bits == 8 { assert_eq!(data, b"ab\0\0ef\0\0") } else { assert_eq!(data, [0x40, 0x40]) }
            assert!(!all(&new).contains("abcd"));
            // One that is covered entirely is gone.
            let none = old.redact(&[(0, [0.0, 0.0, 200.0, 100.0])]).unwrap().document;
            assert!(!none.file.pages[0].resources.dict().unwrap().has("XObject"));
        }
        // The same inside of the content, with short names.
        let old = file("q 200 0 0 100 0 0 cm BI /W 4 /H 2 /CS /G /BPC 8 ID abcdefgh EI Q", "", "", &[], "");
        let new = all(&old.redact(&[(0, [100.0, 0.0, 200.0, 100.0])]).unwrap().document);
        assert!(!new.contains("abcd") && new.contains("ab\0\0ef"), "{new}");
    }

    #[test]
    fn lines_and_areas_end_at_the_edge() {
        let square = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
        // A corner is cut off, one in the middle is not touched, and what is inside goes.
        let cut = cut_fill(&square, [5.0, 5.0, 20.0, 20.0]);
        assert_eq!(cut, [(0.0, 0.0), (10.0, 0.0), (10.0, 5.0), (5.0, 10.0), (0.0, 10.0)]);
        assert_eq!(cut_fill(&square, [3.0, 3.0, 6.0, 6.0]), square);
        assert!(cut_fill(&square, [-1.0, -1.0, 11.0, 11.0]).is_empty());
        let line = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)];
        assert_eq!(cut_line(&line, [4.0, -1.0, 6.0, 1.0]), [vec![(0.0, 0.0), (4.0, 0.0)], vec![(6.0, 0.0), (10.0, 0.0), (10.0, 10.0)]]);
        assert_eq!(cut_line(&line, [4.0, -1.0, 11.0, 5.0]), [vec![(0.0, 0.0), (4.0, 0.0)], vec![(10.0, 5.0), (10.0, 10.0)]]);
        // In a page: the point inside is no longer in the file, and the rest looks the same.
        let old = file("10 10 m 57.123 63.456 l 150 10 l h f 1 w 5 5 m 58.321 61.987 l 190 5 l S", "", "", &[], "");
        let area = [50.0, 30.0, 70.0, 60.0];
        let new = old.redact(&[(0, area)]).unwrap().document;
        let left = all(&new);
        assert!(!["57.123", "63.456", "58.321", "61.987"].iter().any(|n| left.contains(n)), "{left}");
        let (a, b) = (old.render(0, 1.0).unwrap().rgba, new.render(0, 1.0).unwrap().rgba);
        for y in 0..100 {
            for x in 0..200 {
                let i = (y * 200 + x) * 4;
                let near = (48..=72).contains(&x) && (28..=62).contains(&y);
                assert!(near || a[i].abs_diff(b[i]) < 40, "{x} {y}: {} {}", a[i], b[i]);
            }
        }
    }
}
