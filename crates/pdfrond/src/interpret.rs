//! Runs content streams, painting to a pixmap and optionally collecting text.
use crate::TextChar;
use crate::collect::{self, Record};
use crate::color::{Function, Space};
use crate::document::{File, Page, next_operator};
use crate::font::Font;
use crate::image;
use crate::object::{Dict, Object, Stream};
use crate::parser::{Parser, is_space};
use crate::shading;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, OnceLock, RwLock};
use tiny_skia::*;

const MAX_NESTING: u32 = 20;
/// Bytes of decoded images to keep between renders.
const IMAGE_CACHE: usize = 64 << 20;

/// Things worth keeping between pages.
#[derive(Default)]
pub struct Cache {
    fonts: RwLock<HashMap<u32, Arc<Font>>>,
    images: RwLock<(usize, HashMap<(u32, u32, u32, [usize; 4]), Arc<Pixmap>>)>,
    /// The layers that are hidden at the start.
    hidden: OnceLock<Arc<HashSet<u32>>>,
    glyphs: RwLock<HashMap<GlyphKey, Option<Arc<GlyphBitmap>>>>,
}

impl Cache {
    pub(crate) fn hidden_at_first(&self, file: &File) -> Arc<HashSet<u32>> {
        self.hidden.get_or_init(|| crate::optional::hidden_at_first(file).into()).clone()
    }

    pub(crate) fn hidden_layers(&self, file: &File) -> Arc<HashSet<u32>> {
        crate::optional::hidden_now(file, &self.hidden_at_first(file))
    }
}

/// The font's number, the glyph, its scaling, and its position within a pixel.
type GlyphKey = (usize, u32, [u32; 4], u8);

/// Glyph coverage, placed relative to the whole pixel holding the glyph origin.
struct GlyphBitmap {
    x: i32,
    y: i32,
    width: usize,
    coverage: Vec<u8>,
}

/// Glyphs larger than this many pixels are drawn as paths.
const GLYPH_LIMIT: f32 = 96.0;
const GLYPH_COUNT: usize = 20_000;

impl GlyphBitmap {
    fn new(path: &Path, transform: Transform) -> Option<GlyphBitmap> {
        let path = path.clone().transform(transform)?;
        let b = path.bounds();
        let (x, y) = (b.left().floor(), b.top().floor());
        let (w, h) = ((b.right().ceil() - x).max(1.0) as u32, (b.bottom().ceil() - y).max(1.0) as u32);
        let mut mask = Mask::new(w, h)?;
        mask.fill_path(&path, FillRule::Winding, true, Transform::from_translate(-x, -y));
        Some(GlyphBitmap { x: x as i32, y: y as i32, width: w as usize, coverage: mask.data().to_vec() })
    }
}

#[derive(Clone)]
enum Ink {
    Solid([f32; 3]),
    /// A pattern, and the colour for uncoloured ones.
    Pattern(Object, [f32; 3]),
}

/// Transfer functions for red, green and blue, by input value.
struct Transfer([[u8; 256]; 3]);

impl Transfer {
    fn new(file: &File, object: &Object) -> Option<Transfer> {
        let table = |object: &Object| -> Option<[u8; 256]> {
            let f = Function::new(file, object, 0).filter(|f| f.accepts(1))?;
            Some(std::array::from_fn(|v| {
                let v = f.eval(&[v as f64 / 255.0]).first().copied().unwrap_or(0.0);
                (v.clamp(0.0, 1.0) * 255.0).round() as u8
            }))
        };
        let each = match object.array() {
            Some([r, g, b, ..]) => [table(r)?, table(g)?, table(b)?],
            Some(_) => return None,
            None if object.name().is_some() => return None,
            None => [table(object)?; 3],
        };
        Some(Transfer(each))
    }

    fn color(&self, c: [f32; 3]) -> [f32; 3] {
        std::array::from_fn(|i| self.0[i][(c[i].clamp(0.0, 1.0) * 255.0).round() as usize] as f32 / 255.0)
    }

    /// Changes premultiplied pixels.
    fn pixels(&self, map: &mut Pixmap) {
        for p in map.data_mut().chunks_exact_mut(4).filter(|p| p[3] != 0) {
            let a = p[3] as u32;
            for i in 0..3 {
                let v = ((p[i] as u32 * 255 + a / 2) / a).min(255) as usize;
                p[i] = ((self.0[i][v] as u32 * a + 127) / 255) as u8;
            }
        }
    }
}

/// The clip as a device rectangle, plus a mask when it is not just that rectangle.
#[derive(Clone)]
struct Clip {
    rect: [f32; 4],
    mask: Option<Arc<Mask>>,
}

#[derive(Clone)]
struct State {
    ctm: Transform,
    fill: Ink,
    stroke: Ink,
    fill_space: Space,
    stroke_space: Space,
    fill_alpha: f32,
    stroke_alpha: f32,
    blend: BlendMode,
    soft: Option<Arc<Mask>>,
    transfer: Option<Arc<Transfer>>,
    clip: Clip,
    /// The clip combined with the soft mask, built when first needed.
    combined: Arc<OnceLock<Option<Arc<Mask>>>>,
    width: f32,
    cap: LineCap,
    join: LineJoin,
    miter: f32,
    dash: (Vec<f32>, f32),
    font: Option<Arc<Font>>,
    /// What the resources call it. Not if it came with a graphics state.
    font_name: Option<Arc<str>>,
    /// The operators that chose the colours in force, for areas and for lines: the first and the last.
    inks: [Option<(usize, usize)>; 2],
    size: f32,
    char_space: f32,
    word_space: f32,
    scale: f32,
    leading: f32,
    rise: f32,
    mode: i64,
}

/// One operator of a page, for changing its content.
pub struct Step {
    /// Where it is in the content, with its operands.
    pub start: usize,
    pub end: usize,
    pub kind: StepKind,
    /// The operator itself. Longer ones than this do not exist.
    pub op: [u8; 3],
    /// The name among its operands, if it has one.
    pub name: Option<Arc<str>>,
}

impl Step {
    pub fn op(&self) -> &[u8] {
        let length = self.op.iter().position(|b| *b == 0).unwrap_or(3);
        &self.op[..length]
    }
}

/// How text is drawn.
pub struct Look {
    pub font: Arc<Font>,
    pub name: Option<Arc<str>>,
    pub size: f32,
    pub char_space: f32,
    pub word_space: f32,
    pub scale: f32,
    /// The operators that chose the colours, for areas and for lines.
    pub inks: [Option<(usize, usize)>; 2],
    /// The colour, unless it is a pattern.
    pub color: Option<[f32; 3]>,
}

/// A glyph that an operator of the page draws.
#[derive(Clone, Copy)]
pub struct Shown {
    /// How far it is from where the text of the operator starts, and how far the next one is from it without kerning.
    pub x: f32,
    pub wide: f32,
    /// Its code, as so many bytes.
    pub bytes: [u8; 4],
    pub count: u8,
    /// Which character of the text of the page it is, unless it is hidden.
    pub char: usize,
}

/// Lines or an area that the page draws.
pub struct Drawn {
    /// The operator with which its path begins.
    pub from: usize,
    pub ctm: Transform,
    /// Its lines on the displayed page, with curves as many short ones.
    pub lines: Vec<Vec<(f32, f32)>>,
    pub filled: bool,
    /// How wide its lines are, or 0 without any.
    pub width: f32,
    /// The part of the page where it can be seen.
    pub clip: [f32; 4],
}

pub enum StepKind {
    /// With the transform to the displayed page.
    Save(Transform),
    Restore,
    /// `BT` and `ET`.
    Begin,
    End,
    /// Says where text goes, and maybe how far lines are apart.
    Place { leading: Option<f32> },
    Show {
        ctm: Transform,
        tm: Transform,
        /// What it added to the text of the page.
        chars: std::ops::Range<usize>,
        /// For operators that also go to the next line: the text, and the spacing they set.
        quoted: Option<(Vec<u8>, Option<(f32, f32)>)>,
        /// Whether it is filled, outlined, unseen or part of the clip, as `Tr` has it.
        mode: i64,
        /// Where the line begins, as the operators after it see it.
        line: Transform,
        /// The glyphs it draws, among those of the page, and how far it goes along the line.
        glyphs: std::ops::Range<usize>,
        long: f32,
        look: Option<Arc<Look>>,
    },
    /// An image or a form, which fills this box.
    Picture { ctm: Transform, bbox: [f32; 4] },
    /// Lines, areas and shadings. With what is drawn, unless it can not be told apart from the rest of the page.
    Paint(Option<Box<Drawn>>),
    /// Part of a path.
    Path,
    Other,
}

pub struct Interpreter<'a> {
    file: &'a File,
    cache: &'a Cache,
    pub canvas: Option<Pixmap>,
    pub text: Option<Vec<TextChar>>,
    /// Everything drawn, with how it looks, if it is wanted.
    pub record: Option<Box<Record>>,
    /// The operators of the page itself, if they are wanted.
    pub steps: Option<Vec<Step>>,
    /// Whether headers, footers and watermarks count among these.
    pub with_running: bool,
    /// The glyphs of these operators.
    pub shown: Vec<Shown>,
    /// How far the text of the last operator has come.
    along: f32,
    traced_points: usize,
    pub show: crate::Show,
    pub warnings: BTreeSet<String>,
    size: (u32, u32),
    /// Page space to device space, which patterns are relative to.
    base: Transform,
    state: State,
    stack: Vec<State>,
    depth: u32,
    /// The forms that are being drawn, by where their content is.
    open_forms: Vec<usize>,
    operators: u64,
    /// The hidden layers, which stay the same until all is drawn.
    hidden: OnceLock<Arc<HashSet<u32>>>,
}

fn matrix(m: &[f64]) -> Transform {
    match m {
        [a, b, c, d, e, f] => {
            Transform::from_row(*a as f32, *b as f32, *c as f32, *d as f32, *e as f32, *f as f32)
        }
        _ => Transform::identity(),
    }
}

fn map(t: Transform, x: f32, y: f32) -> (f32, f32) {
    let mut p = Point::from_xy(x, y);
    t.map_point(&mut p);
    (p.x, p.y)
}

/// The device bounds of a rectangle after a transform.
fn bounds(t: Transform, r: [f32; 4]) -> [f32; 4] {
    let p = [map(t, r[0], r[1]), map(t, r[2], r[1]), map(t, r[2], r[3]), map(t, r[0], r[3])];
    let fold = |f: fn(f32, f32) -> f32, get: fn(&(f32, f32)) -> f32| p.iter().map(get).reduce(f).unwrap_or(0.0);
    [fold(f32::min, |p| p.0), fold(f32::min, |p| p.1), fold(f32::max, |p| p.0), fold(f32::max, |p| p.1)]
}

fn intersect(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])]
}

fn rect_path(r: [f32; 4]) -> Option<Path> {
    let mut b = PathBuilder::new();
    b.move_to(r[0], r[1]);
    b.line_to(r[2], r[1]);
    b.line_to(r[2], r[3]);
    b.line_to(r[0], r[3]);
    b.close();
    b.finish()
}

/// The whole pixels that a part of the canvas touches: left, top, width and height. None if there are none.
fn pixels(r: [f32; 4], size: (u32, u32)) -> Option<IntRect> {
    let (left, top) = (r[0].max(0.0).floor(), r[1].max(0.0).floor());
    let (right, bottom) = (r[2].min(size.0 as f32).ceil(), r[3].min(size.1 as f32).ceil());
    // Also not if one of them is not a number.
    (right > left && bottom > top).then(|| IntRect::from_ltrb(left as i32, top as i32, right as i32, bottom as i32)).flatten()
}

/// What is left of a clip within a path, and within `edge` if that is given. All of it is inside of `rect`, so nothing else has to be drawn:
/// some pages clip thousands of times to small parts.
fn narrowed(current: Option<&Mask>, path: &Path, rule: FillRule, edge: Option<&Path>, rect: [f32; 4], size: (u32, u32)) -> Option<Mask> {
    let mut out = Mask::new(size.0, size.1)?;
    let Some(area) = pixels(rect, size) else { return Some(out) };
    let (left, top, wide, high) = (area.x() as usize, area.y() as usize, area.width() as usize, area.height() as usize);
    let place = Transform::from_translate(-(left as f32), -(top as f32));
    let mut part = Mask::new(area.width(), area.height())?;
    part.fill_path(path, rule, true, place);
    // As tiny-skia multiplies.
    let both = |a: u8, b: u8| {
        let v = a as u32 * b as u32 + 128;
        ((v + (v >> 8)) >> 8) as u8
    };
    if let Some(edge) = edge {
        let mut frame = Mask::new(area.width(), area.height())?;
        frame.fill_path(edge, FillRule::Winding, true, place);
        part.data_mut().iter_mut().zip(frame.data()).for_each(|(a, b)| *a = both(*a, *b));
    }
    for (y, row) in part.data().chunks_exact(wide).enumerate().take(high) {
        let at = (top + y) * size.0 as usize + left;
        let new = &mut out.data_mut()[at..at + wide];
        match current {
            Some(m) => new.iter_mut().zip(row.iter().zip(&m.data()[at..at + wide])).for_each(|(n, (a, b))| *n = both(*b, *a)),
            None => new.copy_from_slice(row),
        }
    }
    Some(out)
}

/// The smallest part of a picture that has everything on it that can be seen.
fn painted(map: &Pixmap) -> Option<IntRect> {
    let wide = map.width() as usize;
    let rows = || map.pixels().chunks_exact(wide);
    let is_seen = |p: &PremultipliedColorU8| p.alpha() != 0;
    let top = rows().position(|r| r.iter().any(is_seen))?;
    let bottom = rows().rposition(|r| r.iter().any(is_seen))?;
    let (mut left, mut right) = (wide, 0);
    for row in rows().take(bottom + 1).skip(top) {
        left = row[..left].iter().position(is_seen).unwrap_or(left);
        right = right + row[right..].iter().rposition(is_seen).map_or(0, |i| i + 1);
    }
    IntRect::from_ltrb(left as i32, top as i32, right as i32, bottom as i32 + 1)
}

/// Whether a device path is just its own bounding rectangle.
fn is_rect(path: &Path) -> bool {
    let b = path.bounds();
    let on = |v: f32, a: f32, b: f32| (v - a).abs() < 0.01 || (v - b).abs() < 0.01;
    let corner = |p: Point| on(p.x, b.left(), b.right()) && on(p.y, b.top(), b.bottom());
    let mut last: Option<Point> = None;
    let mut corners = 0;
    for s in path.segments() {
        match s {
            PathSegment::MoveTo(p) if last.is_none() => {
                if !corner(p) {
                    return false;
                }
                last = Some(p);
                corners = 1;
            }
            PathSegment::LineTo(p) => {
                let Some(l) = last else { return false };
                if !corner(p) || ((p.x - l.x).abs() > 0.01 && (p.y - l.y).abs() > 0.01) {
                    return false;
                }
                last = Some(p);
                corners += 1;
            }
            PathSegment::Close => {}
            _ => return false,
        }
    }
    corners == 4 || corners == 5
}

/// Maps have millions of points, of which nobody wants to move a single line.
const MOST_POINTS: usize = 400_000;

/// The lines of a path after a transform, with curves as short ones.
pub(crate) fn flat(path: &Path, t: Transform) -> Vec<Vec<(f32, f32)>> {
    let mut all: Vec<Vec<(f32, f32)>> = vec![];
    let at = |p: Point| map(t, p.x, p.y);
    for segment in path.segments() {
        if let PathSegment::MoveTo(p) = segment {
            all.push(vec![at(p)]);
            continue;
        }
        let Some(line) = all.last_mut() else { continue };
        let from = line[line.len() - 1];
        let mut curve = |a: (f32, f32), b: (f32, f32), c: (f32, f32)| {
            line.extend((1..=8).map(|i| {
                let (s, r) = (i as f32 / 8.0, 1.0 - i as f32 / 8.0);
                let mix = |p: f32, a: f32, b: f32, c: f32| r * r * r * p + 3.0 * r * r * s * a + 3.0 * r * s * s * b + s * s * s * c;
                (mix(from.0, a.0, b.0, c.0), mix(from.1, a.1, b.1, c.1))
            }));
        };
        match segment {
            PathSegment::LineTo(p) => line.push(at(p)),
            PathSegment::QuadTo(a, b) => curve(at(a), at(a), at(b)),
            PathSegment::CubicTo(a, b, c) => curve(at(a), at(b), at(c)),
            PathSegment::Close => line.push(line[0]),
            PathSegment::MoveTo(_) => {}
        }
    }
    // Rectangles leave the pen at their start.
    all.retain(|l| l.len() > 1);
    all
}

fn blend_mode(name: &str) -> BlendMode {
    match name {
        "Multiply" => BlendMode::Multiply,
        "Screen" => BlendMode::Screen,
        "Overlay" => BlendMode::Overlay,
        "Darken" => BlendMode::Darken,
        "Lighten" => BlendMode::Lighten,
        "ColorDodge" => BlendMode::ColorDodge,
        "ColorBurn" => BlendMode::ColorBurn,
        "HardLight" => BlendMode::HardLight,
        "SoftLight" => BlendMode::SoftLight,
        "Difference" => BlendMode::Difference,
        "Exclusion" => BlendMode::Exclusion,
        "Hue" => BlendMode::Hue,
        "Saturation" => BlendMode::Saturation,
        "Color" => BlendMode::Color,
        "Luminosity" => BlendMode::Luminosity,
        _ => BlendMode::SourceOver,
    }
}

/// How an annotation looks now, and where that goes on the page.
pub(crate) fn look(file: &File, a: &Dict) -> Option<(Arc<Stream>, Transform)> {
    let appearance = file.get(a, "AP");
    let Some(appearance) = appearance.dict() else { return None };
    let mut normal = file.get(appearance, "N");
    if let Object::Dict(states) = &normal {
        let state = file.get(a, "AS");
        normal = state.name().map(|s| file.get(states, s)).unwrap_or_default();
    }
    let Some(form) = normal.stream().cloned() else { return None };
    let numbers = |d: &Dict, k: &str| -> Option<[f32; 4]> {
        let v = file.numbers(d.raw(k));
        let [a, b, c, d] = v[..] else { return None };
        Some([a.min(c) as f32, b.min(d) as f32, a.max(c) as f32, b.max(d) as f32])
    };
    let (Some(rect), Some(bbox)) = (numbers(a, "Rect"), numbers(&form.dict, "BBox")) else { return None };
    let m = matrix(&file.numbers(form.dict.raw("Matrix")));
    let b = bounds(m, bbox);
    let (w, h) = (b[2] - b[0], b[3] - b[1]);
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let (sx, sy) = ((rect[2] - rect[0]) / w, (rect[3] - rect[1]) / h);
    let fit = Transform::from_row(sx, 0.0, 0.0, sy, rect[0] - b[0] * sx, rect[1] - b[1] * sy);
    Some((form, fit))
}

impl<'a> Interpreter<'a> {
    pub fn new(file: &'a File, cache: &'a Cache, size: (u32, u32), base: Transform) -> Self {
        let state = State {
            ctm: base,
            fill: Ink::Solid([0.0; 3]),
            stroke: Ink::Solid([0.0; 3]),
            fill_space: Space::Gray,
            stroke_space: Space::Gray,
            fill_alpha: 1.0,
            stroke_alpha: 1.0,
            blend: BlendMode::SourceOver,
            soft: None,
            transfer: None,
            clip: Clip { rect: [0.0, 0.0, size.0 as f32, size.1 as f32], mask: None },
            combined: Default::default(),
            width: 1.0,
            cap: LineCap::Butt,
            join: LineJoin::Miter,
            miter: 10.0,
            dash: (vec![], 0.0),
            font: None,
            font_name: None,
            inks: [None; 2],
            size: 1.0,
            char_space: 0.0,
            word_space: 0.0,
            scale: 1.0,
            leading: 0.0,
            rise: 0.0,
            mode: 0,
        };
        Interpreter {
            file,
            cache,
            canvas: None,
            text: None,
            record: None,
            steps: None,
            with_running: false,
            shown: vec![],
            along: 0.0,
            hidden: OnceLock::new(),
            traced_points: 0,
            show: crate::Show::All,
            warnings: BTreeSet::new(),
            size,
            base,
            state,
            stack: Vec::new(),
            depth: 0,
            open_forms: vec![],
            operators: 0,
        }
    }

    fn warn(&mut self, what: &str) {
        if self.warnings.len() < 50 {
            self.warnings.insert(what.to_string());
        }
    }

    pub fn page(&mut self, page: &Page) {
        if !matches!(self.show, crate::Show::Only(_) | crate::Show::Above(_)) {
            self.contents(page);
        }
        self.annotations(page);
    }

    /// Goes through what the page itself draws, and returns the content.
    pub fn trace(&mut self, page: &Page) -> Vec<u8> {
        self.contents(page)
    }

    /// The same for a form, whose coordinates are placed on the page by `ctm`.
    pub fn trace_form(&mut self, form: &Stream, ctm: Transform, outer: &Dict) -> Vec<u8> {
        let data = self.file.decode(form);
        self.state.ctm = ctm.pre_concat(matrix(&self.file.numbers(form.dict.raw("Matrix"))));
        let own = self.file.get(&form.dict, "Resources");
        self.run(&data, own.dict().unwrap_or(outer));
        data
    }

    fn contents(&mut self, page: &Page) -> Vec<u8> {
        let contents = self.file.get(&page.dict, "Contents");
        let mut data = Vec::new();
        match &contents {
            Object::Stream(s) => data = self.file.decode(s),
            Object::Array(a) => {
                for o in a.iter() {
                    if let Some(s) = self.file.resolve(o).stream() {
                        data.extend(self.file.decode(s));
                        data.push(b'\n');
                    }
                }
            }
            _ => {}
        }
        let empty = Dict::default();
        let resources = page.resources.clone();
        let initial = self.state.clone();
        self.run(&data, resources.dict().unwrap_or(&empty));
        self.stack.clear();
        self.state = initial;
        data
    }

    fn annotations(&mut self, page: &Page) {
        let annotations = self.file.get(&page.dict, "Annots");
        for (id, a) in annotations.array().unwrap_or_default().iter().enumerate() {
            match &self.show {
                crate::Show::Without(hidden) if hidden.contains(&id) => continue,
                crate::Show::Only(shown) if !shown.contains(&id) => continue,
                crate::Show::Above(below) if below.first().is_some_and(|b| id <= *b) || below.contains(&id) => continue,
                _ => {}
            }
            let a = self.file.resolve(a);
            let Some(a) = a.dict() else { continue };
            let flags = self.file.get(a, "F").int().unwrap_or(0);
            // Hidden, or not for viewing on screen.
            if flags & (1 << 1 | 1 << 5) != 0
                || self.file.get(a, "Subtype").name() == Some("Popup")
                || self.is_hidden(a.raw("OC"))
                // Answers show with their comment. The other parts of a group are on the page as usual.
                || self.file.get(a, "Subtype").name() == Some("Text")
                    && self.file.get(a, "IRT").dict().is_some()
                    && self.file.get(a, "RT").name() != Some("Group")
            {
                continue;
            }
            let Some((form, fit)) = look(self.file, a) else { continue };
            let saved = self.state.clone();
            if page.rotate != 0 && self.file.get(a, "Subtype").name() == Some("Text") {
                // Comments hang from their top left corner and stay upright.
                let rect = self.file.numbers(a.raw("Rect"));
                let (left, top) = (rect[0].min(rect[2]) as f32, rect[1].max(rect[3]) as f32);
                self.state.ctm = self.state.ctm.pre_concat(Transform::from_rotate_at(page.rotate as f32, left, top));
            }
            self.state.ctm = self.state.ctm.pre_concat(fit);
            if let Some(record) = &mut self.record {
                record.annotation = Some(id);
            }
            self.form(&form, &Dict::default());
            self.state = saved;
        }
    }

    // Optional content

    fn is_hidden(&self, content: &Object) -> bool {
        let hidden = self.hidden.get_or_init(|| self.cache.hidden_layers(self.file));
        crate::optional::is_hidden(self.file, content, hidden)
    }

    // Painting

    /// The mask to paint `area` (in device space) with. `Err` means nothing is visible.
    fn mask(&self, area: [f32; 4]) -> Result<Option<Arc<Mask>>, ()> {
        let s = &self.state;
        let visible = intersect(area, s.clip.rect);
        // Hairlines have no width of their own, so allow a pixel around everything.
        if visible[2] + 1.0 < visible[0] || visible[3] + 1.0 < visible[1] || s.clip.rect[2] <= s.clip.rect[0] || s.clip.rect[3] <= s.clip.rect[1] {
            return Err(());
        }
        let r = s.clip.rect;
        let inside = area[0] >= r[0] && area[1] >= r[1] && area[2] <= r[2] && area[3] <= r[3];
        let full = r[0] <= 0.0 && r[1] <= 0.0 && r[2] >= self.size.0 as f32 && r[3] >= self.size.1 as f32;
        if s.clip.mask.is_none() && s.soft.is_none() && (inside || full) {
            return Ok(None);
        }
        Ok(s.combined
            .get_or_init(|| {
                let mask = match &s.clip.mask {
                    Some(m) => m.clone(),
                    None if full => return s.soft.clone(),
                    None => Arc::new(self.rect_mask(r)?),
                };
                let Some(soft) = &s.soft else { return Some(mask) };
                let mut mask = (*mask).clone();
                for (a, b) in mask.data_mut().iter_mut().zip(soft.data()) {
                    *a = (*a as u32 * *b as u32 / 255) as u8;
                }
                Some(Arc::new(mask))
            })
            .clone())
    }

    fn rect_mask(&self, r: [f32; 4]) -> Option<Mask> {
        let mut mask = Mask::new(self.size.0, self.size.1)?;
        mask.fill_path(&rect_path(r)?, FillRule::Winding, true, Transform::identity());
        Some(mask)
    }

    fn clip_to(&mut self, path: &Path, rule: FillRule, transform: Transform) {
        let Some(path) = path.clone().transform(transform) else { return self.clip_all() };
        let b = path.bounds();
        let rect = intersect(self.state.clip.rect, [b.left(), b.top(), b.right(), b.bottom()]);
        if self.canvas.is_some() && !(is_rect(&path) && self.state.clip.mask.is_none()) {
            let current = &self.state.clip;
            let r = current.rect;
            let edge = r[0] > 0.0 || r[1] > 0.0 || r[2] < self.size.0 as f32 || r[3] < self.size.1 as f32;
            let edge = rect_path(r).filter(|_| edge && current.mask.is_none());
            let mask = narrowed(current.mask.as_deref(), &path, rule, edge.as_ref(), rect, self.size);
            self.state.clip.mask = mask.map(Arc::new);
        }
        self.state.clip.rect = rect;
        self.state.combined = Default::default();
    }

    fn clip_all(&mut self) {
        self.state.clip.rect = [0.0; 4];
        self.state.combined = Default::default();
    }

    /// Fills a path, or strokes it if `stroke` is given.
    fn paint(&mut self, path: &Path, transform: Transform, rule: FillRule, stroke: Option<&Stroke>) {
        if self.canvas.is_none() {
            return;
        }
        let b = path.bounds();
        let mut area = [b.left(), b.top(), b.right(), b.bottom()];
        if let Some(s) = stroke {
            let grow = s.width * if s.line_join == LineJoin::Miter { s.miter_limit.max(1.5) } else { 1.5 } / 2.0;
            area = [area[0] - grow, area[1] - grow, area[2] + grow, area[3] + grow];
        }
        let mut area = bounds(transform, area);
        if stroke.is_some() {
            area = [area[0] - 1.0, area[1] - 1.0, area[2] + 1.0, area[3] + 1.0];
        }
        if area.iter().any(|v| !v.is_finite()) {
            return;
        }
        let Ok(mask) = self.mask(area) else { return };
        let (ink, alpha) = if stroke.is_some() {
            (self.state.stroke.clone(), self.state.stroke_alpha)
        } else {
            (self.state.fill.clone(), self.state.fill_alpha)
        };
        let blend_mode = self.state.blend;
        // Thin filled shapes such as table rules would otherwise fade or vanish.
        let thin = stroke.is_none() && (area[2] - area[0] < 1.0 || area[3] - area[1] < 1.0) && b.width().min(b.height()) == 0.0;
        let draw = |canvas: &mut Pixmap, paint: &Paint| match stroke {
            Some(s) => canvas.stroke_path(path, paint, s, transform, mask.as_deref()),
            None if thin => canvas.stroke_path(path, paint, &Stroke { width: 0.0, ..Default::default() }, transform, mask.as_deref()),
            None => canvas.fill_path(path, paint, rule, transform, mask.as_deref()),
        };
        match ink {
            Ink::Solid(c) => {
                let c = self.state.transfer.as_ref().map_or(c, |t| t.color(c));
                let color = Color::from_rgba(c[0], c[1], c[2], alpha).unwrap_or(Color::BLACK);
                let paint = Paint { shader: Shader::SolidColor(color), blend_mode, ..Default::default() };
                if let Some(canvas) = &mut self.canvas {
                    draw(canvas, &paint);
                }
            }
            Ink::Pattern(pattern, color) => {
                // Patterns repaint the canvas themselves, so it must not be borrowed here.
                let visible = intersect(area, self.state.clip.rect);
                if let Some((tile, place, mode)) = self.pattern(&pattern, color, visible) {
                    // tiny-skia applies the path's transform to the shader too, so undo that.
                    let Some(inverse) = transform.invert() else { return };
                    let place = place.post_concat(inverse);
                    let shader = Pattern::new(tile.as_ref(), mode, FilterQuality::Bilinear, alpha, place);
                    let paint = Paint { shader, blend_mode, ..Default::default() };
                    if let Some(canvas) = &mut self.canvas {
                        draw(canvas, &paint);
                    }
                }
            }
        }
    }

    /// Paints a small filled glyph from the cache. Returns false if it needs the general path.
    fn quick_glyph(&mut self, font: &Arc<Font>, id: u32, path: &Path, em: Transform) -> bool {
        let Ink::Solid(color) = self.state.fill else { return false };
        let color = self.state.transfer.as_ref().map_or(color, |t| t.color(color));
        if self.state.blend != BlendMode::SourceOver {
            return false;
        }
        let b = path.bounds();
        let area = bounds(em, [b.left(), b.top(), b.right(), b.bottom()]);
        if !(area[2] - area[0] < GLYPH_LIMIT && area[3] - area[1] < GLYPH_LIMIT) {
            return false;
        }
        let area = [area[0] - 1.0, area[1] - 1.0, area[2] + 1.0, area[3] + 1.0];
        let Ok(mask) = self.mask(area) else { return true };
        // Quarter pixel positions look the same as exact ones.
        let (qx, qy) = ((em.tx * 4.0).round() as i32, (em.ty * 4.0).round() as i32);
        let (px, py) = (qx.div_euclid(4), qy.div_euclid(4));
        let (sx, sy) = (qx.rem_euclid(4), qy.rem_euclid(4));
        let scaling = [em.sx, em.ky, em.kx, em.sy];
        // Rounding hides the float noise that would make each occurrence look unique.
        let key = (font.number, id, scaling.map(|v| ((v * 1e6).round() / 1e6 + 0.0).to_bits()), (sx * 4 + sy) as u8);
        let known = self.cache.glyphs.read().unwrap().get(&key).cloned();
        let bitmap = known.unwrap_or_else(|| {
            let place = Transform::from_row(em.sx, em.ky, em.kx, em.sy, sx as f32 / 4.0, sy as f32 / 4.0);
            let bitmap = GlyphBitmap::new(path, place).map(Arc::new);
            let mut glyphs = self.cache.glyphs.write().unwrap();
            if glyphs.len() >= GLYPH_COUNT {
                glyphs.clear();
            }
            glyphs.insert(key, bitmap.clone());
            bitmap
        });
        let (Some(bitmap), Some(canvas)) = (bitmap, &mut self.canvas) else { return true };
        let (w, h) = (canvas.width() as i32, canvas.height() as i32);
        let alpha = (self.state.fill_alpha * 255.0).round() as u32;
        let color = color.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u32);
        let source = [color[0], color[1], color[2], 255];
        let data = canvas.data_mut();
        let left = px + bitmap.x;
        let (from, to) = ((-left).max(0), (w - left).min(bitmap.width as i32));
        if from >= to {
            return true;
        }
        for (row, line) in bitmap.coverage.chunks_exact(bitmap.width).enumerate() {
            let y = py + bitmap.y + row as i32;
            if y < 0 || y >= h {
                continue;
            }
            let start = (y * w + left + from) as usize;
            let line = &line[from as usize..to as usize];
            let pixels = data[start * 4..(start + line.len()) * 4].chunks_exact_mut(4);
            for (i, (pixel, coverage)) in pixels.zip(line).enumerate() {
                let mut a = *coverage as u32;
                if a == 0 {
                    continue;
                }
                if alpha != 255 {
                    a = (a * alpha + 127) / 255;
                }
                if let Some(mask) = &mask {
                    a = (a * mask.data()[start + i] as u32 + 127) / 255;
                }
                for (d, s) in pixel.iter_mut().zip(source) {
                    *d = ((s * a + *d as u32 * (255 - a) + 127) / 255) as u8;
                }
            }
        }
        true
    }

    fn pattern(&mut self, pattern: &Object, color: [f32; 3], area: [f32; 4]) -> Option<(Pixmap, Transform, SpreadMode)> {
        let dict = pattern.dict()?;
        let place = self.base.pre_concat(matrix(&self.file.numbers(dict.raw("Matrix"))));
        if self.file.get(dict, "PatternType").int() == Some(2) {
            let shading = self.file.get(dict, "Shading");
            let (map, x, y) = self.shade(&shading, place, area, true)?;
            return Some((map, Transform::from_translate(x, y), SpreadMode::Pad));
        }
        if self.depth >= 6 {
            return None;
        }
        let stream = pattern.stream()?;
        let [x0, y0, x1, y1] = self.file.numbers(dict.raw("BBox"))[..] else { return None };
        let step = |k: &str, d: f64| self.file.get(dict, k).num().map(f64::abs).filter(|s| *s > 0.0).unwrap_or(d) as f32;
        let (sx, sy) = (step("XStep", x1 - x0), step("YStep", y1 - y0));
        let device = |x: f32, y: f32| (place.sx * x + place.kx * y).hypot(place.ky * x + place.sy * y);
        let w = device(sx, 0.0).round().clamp(1.0, 3000.0);
        let h = device(0.0, sy).round().clamp(1.0, 3000.0);
        let data = self.file.decode(stream);
        let resources = self.file.get(dict, "Resources");
        // With only a few tiles in view, draw each in place. That is exact, and cheap for huge steps.
        let seen = bounds(place.invert()?, area);
        let (bx0, by0, bx1, by1) = (x0.min(x1) as f32, y0.min(y1) as f32, x0.max(x1) as f32, y0.max(y1) as f32);
        let range = |low: f32, high: f32, b0: f32, b1: f32, step: f32| {
            // Only tiles that reach into the area.
            (((low - b1) / step).floor() as i64 + 1, ((high - b0) / step).ceil() as i64 - 1)
        };
        let (i0, i1) = range(seen[0], seen[2], bx0, bx1, sx);
        let (j0, j1) = range(seen[1], seen[3], by0, by1, sy);
        let tiles = (i1.saturating_sub(i0) + 1).saturating_mul(j1.saturating_sub(j0) + 1);
        if (1..=16).contains(&tiles) {
            let x = area[0].floor().max(0.0);
            let y = area[1].floor().max(0.0);
            let w = (area[2].ceil().min(self.size.0 as f32) - x).max(1.0) as u32;
            let h = (area[3].ceil().min(self.size.1 as f32) - y).max(1.0) as u32;
            let mut canvas = Pixmap::new(w, h);
            for j in j0..=j1 {
                for i in i0..=i1 {
                    let tile = place.post_translate(-x, -y).pre_translate(i as f32 * sx, j as f32 * sy);
                    let mut sub = Interpreter::new(self.file, self.cache, (w, h), tile);
                    sub.canvas = canvas.take();
                    sub.depth = self.depth + 1;
                    (sub.state.fill, sub.state.stroke) = (Ink::Solid(color), Ink::Solid(color));
                    sub.clip_to(&rect_path([bx0, by0, bx1, by1])?, FillRule::Winding, tile);
                    sub.run(&data, resources.dict().unwrap_or(&Dict::default()));
                    self.warnings.append(&mut sub.warnings);
                    canvas = sub.canvas;
                }
            }
            return Some((canvas?, Transform::from_translate(x, y), SpreadMode::Pad));
        }
        let cell = Transform::from_row(w / sx, 0.0, 0.0, h / sy, -x0.min(x1) as f32 * w / sx, -y0.min(y1) as f32 * h / sy);
        let mut sub = Interpreter::new(self.file, self.cache, (w as u32, h as u32), cell);
        sub.canvas = Pixmap::new(w as u32, h as u32);
        sub.depth = self.depth + 1;
        sub.state.fill = Ink::Solid(color);
        sub.state.stroke = Ink::Solid(color);
        sub.run(&data, resources.dict().unwrap_or(&Dict::default()));
        self.warnings.append(&mut sub.warnings);
        Some((sub.canvas?, place.pre_concat(cell.invert()?), SpreadMode::Repeat))
    }

    fn shade(&mut self, shading: &Object, place: Transform, area: [f32; 4], background: bool) -> Option<(Pixmap, f32, f32)> {
        let x = area[0].floor().max(0.0);
        let y = area[1].floor().max(0.0);
        let w = (area[2].ceil().min(self.size.0 as f32) - x).max(1.0) as u32;
        let h = (area[3].ceil().min(self.size.1 as f32) - y).max(1.0) as u32;
        let local = place.post_translate(-x, -y);
        let mut warnings = Vec::new();
        let map = shading::render(self.file, shading, local, w, h, background, &mut |s| warnings.push(s.to_string()));
        warnings.iter().for_each(|s| self.warn(s));
        let mut map = map?;
        if let Some(transfer) = &self.state.transfer {
            transfer.pixels(&mut map);
        }
        Some((map, x, y))
    }

    fn draw_image(&mut self, object: &Object, id: Option<u32>, resources: &Dict) {
        if self.record.is_some() {
            self.record_image(object, id, resources);
        }
        let (Some(stream), true) = (object.stream(), self.canvas.is_some()) else { return };
        let ctm = self.state.ctm;
        let area = bounds(ctm, [0.0, 0.0, 1.0, 1.0]);
        let Ok(mask) = self.mask(area) else { return };
        let target = (ctm.sx.hypot(ctm.ky), ctm.kx.hypot(ctm.sy));
        let stencil = image::is_stencil(self.file, &stream.dict);
        if let (true, Ink::Pattern(..)) = (stencil, &self.state.fill) {
            return self.pattern_stencil(stream, resources, area);
        }
        let color = if let Ink::Solid(c) = self.state.fill { c } else { [0.0; 3] };
        // Of a huge image, only what can be seen of it.
        let seen = intersect(area, self.state.clip.rect);
        let part = image::seen_part(self.file, stream, |wide, high| {
            let r = bounds(ctm.invert()?, seen);
            let across = |v: f32| (v.clamp(0.0, 1.0) * wide) as usize;
            let down = |v: f32| ((1.0 - v).clamp(0.0, 1.0) * high) as usize;
            (seen[0] < seen[2] && seen[1] < seen[3]).then(|| [across(r[0]), down(r[3]), across(r[2]) + 1, down(r[1]) + 1])
        });
        let whole = target;
        let (mut target, mut inner) = (target, Transform::identity());
        let size = |key: &str| self.file.get(&stream.dict, key).num().unwrap_or(1.0).max(1.0) as f32;
        let place = part.as_ref().map(|p| p.0);
        if let Some([l, t, r, b]) = place.map(|p| p.map(|v| v as f32)) {
            let (wide, high) = ((r - l) / size("Width"), (b - t) / size("Height"));
            target = (target.0 * wide, target.1 * high);
            inner = Transform::from_row(wide, 0.0, 0.0, high, l / size("Width"), 1.0 - b / size("Height"));
        }
        let key = id.filter(|_| !stencil).map(|n| (n, whole.0 as u32, whole.1 as u32, place.unwrap_or_default()));
        let cached = key.and_then(|k| self.cache.images.read().unwrap().1.get(&k).cloned());
        let map = cached.or_else(|| {
            let mut warnings = Vec::new();
            let mut decode = |stream: &Stream, target, is_part| {
                image::decode(self.file, stream, resources, color, target, is_part, &mut |s| warnings.push(s.to_string()))
            };
            let cut = part.as_ref().and_then(|(place, data)| image::cut(self.file, stream, *place, data));
            let map = match (cut.and_then(|cut| decode(&cut, target, true)), place) {
                (Some(map), _) => Some(map),
                (None, None) => decode(stream, target, false),
                // It is stored in some other way after all.
                (None, Some(_)) => {
                    (target, inner) = (whole, Transform::identity());
                    decode(stream, target, false)
                }
            };
            warnings.iter().for_each(|s| self.warn(s));
            if map.is_none() {
                self.warn("undecodable image");
            }
            let map = Arc::new(map?);
            if let Some(key) = key {
                let mut images = self.cache.images.write().unwrap();
                let bytes = map.data().len();
                if images.0 + bytes > IMAGE_CACHE {
                    images.1.clear();
                    images.0 = 0;
                }
                if bytes < IMAGE_CACHE / 2 {
                    images.0 += bytes;
                    images.1.insert(key, map.clone());
                }
            }
            Some(map)
        });
        let Some(mut map) = map else { return };
        if let Some(transfer) = &self.state.transfer {
            transfer.pixels(Arc::make_mut(&mut map));
        }
        let (w, h) = (map.width() as f32, map.height() as f32);
        let place = ctm.pre_concat(inner).pre_concat(Transform::from_row(1.0 / w, 0.0, 0.0, -1.0 / h, 0.0, 1.0));
        // Enlarged low resolution images look sharp in other viewers, not blurred.
        let quality = if target.0 > w * 3.0 && target.1 > h * 3.0 { FilterQuality::Nearest } else { FilterQuality::Bilinear };
        let shader = Pattern::new((*map).as_ref(), SpreadMode::Pad, quality, self.state.fill_alpha, place);
        let paint = Paint { shader, blend_mode: self.state.blend, ..Default::default() };
        let mut path = rect_path([0.0, 0.0, 1.0, 1.0]).and_then(|p| p.transform(ctm));
        // Cover whole pixels when upright, so that strips of one picture meet without seams.
        if (ctm.kx.abs() < 1e-3 && ctm.ky.abs() < 1e-3) || (ctm.sx.abs() < 1e-3 && ctm.sy.abs() < 1e-3) {
            let r = [(area[0] + 0.01).floor(), (area[1] + 0.01).floor(), (area[2] - 0.01).ceil(), (area[3] - 0.01).ceil()];
            path = rect_path([r[0], r[1], r[2].max(r[0] + 1.0), r[3].max(r[1] + 1.0)]);
        }
        if let (Some(path), Some(canvas)) = (path, &mut self.canvas) {
            canvas.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), mask.as_deref());
        }
    }

    /// Paints a stencil with a pattern by using the stencil as a soft mask.
    fn pattern_stencil(&mut self, stream: &Stream, resources: &Dict, area: [f32; 4]) {
        let ctm = self.state.ctm;
        let target = (ctm.sx.hypot(ctm.ky), ctm.kx.hypot(ctm.sy));
        let Some(map) = image::decode(self.file, stream, resources, [0.0; 3], target, false, &mut |_| {}) else { return };
        let Some(mut layer) = Pixmap::new(self.size.0, self.size.1) else { return };
        let (w, h) = (map.width() as f32, map.height() as f32);
        let place = ctm.pre_concat(Transform::from_row(1.0 / w, 0.0, 0.0, -1.0 / h, 0.0, 1.0));
        let paint = PixmapPaint { quality: FilterQuality::Bilinear, ..Default::default() };
        layer.draw_pixmap(0, 0, map.as_ref(), &paint, place, None);
        let saved = self.state.clone();
        self.set_soft(Some(Mask::from_pixmap(layer.as_ref(), MaskType::Alpha)));
        if let Some(path) = rect_path(area) {
            self.paint(&path, Transform::identity(), FillRule::Winding, None);
        }
        self.state = saved;
    }

    fn set_soft(&mut self, mask: Option<Mask>) {
        self.state.soft = match (mask, &self.state.soft) {
            (Some(mut m), Some(old)) => {
                for (a, b) in m.data_mut().iter_mut().zip(old.data()) {
                    *a = (*a as u32 * *b as u32 / 255) as u8;
                }
                Some(Arc::new(m))
            }
            (m, _) => m.map(Arc::new),
        };
        self.state.combined = Default::default();
    }

    // Forms and groups

    /// Runs `f` on a fresh transparent canvas and returns what it painted.
    fn layer(&mut self, f: impl FnOnce(&mut Self)) -> Option<Pixmap> {
        let empty = Pixmap::new(self.size.0, self.size.1)?;
        let below = self.canvas.replace(empty);
        f(self);
        std::mem::replace(&mut self.canvas, below)
    }

    fn form(&mut self, form: &Stream, outer: &Dict) {
        if self.depth >= MAX_NESTING || self.is_hidden(form.dict.raw("OC")) {
            return;
        }
        let place = match &form.data {
            crate::object::Data::File(range) => range.start,
            crate::object::Data::Owned(data) => data.as_ptr() as usize,
        };
        // One that draws itself would never end.
        if self.open_forms.contains(&place) {
            return self.warn("form within itself");
        }
        self.open_forms.push(place);
        // The letters of a watermark would get between those of the text when that is selected.
        let is_watermark = self.text.is_some() && crate::running::compound(self.file, &form.dict).as_deref() == Some("Watermark");
        let text = if is_watermark { self.text.take() } else { None };
        self.draw_form(form, outer);
        if is_watermark {
            self.text = text;
        }
        self.open_forms.pop();
    }

    fn draw_form(&mut self, form: &Stream, outer: &Dict) {
        let group = self.file.get(&form.dict, "Group");
        let transparent = group.dict().is_some_and(|g| self.file.get(g, "S").name() == Some("Transparency"));
        let s = &self.state;
        let isolate = transparent
            && self.canvas.is_some()
            && (s.fill_alpha < 1.0 || s.blend != BlendMode::SourceOver || s.soft.is_some());
        if !isolate {
            return self.form_contents(form, outer);
        }
        let saved = self.state.clone();
        self.state.fill_alpha = 1.0;
        self.state.stroke_alpha = 1.0;
        self.state.blend = BlendMode::SourceOver;
        self.state.soft = None;
        self.state.combined = Default::default();
        let layer = self.layer(|s| s.form_contents(form, outer));
        self.state = saved;
        let whole = [0.0, 0.0, self.size.0 as f32, self.size.1 as f32];
        if let (Some(layer), Ok(mask)) = (layer, self.mask(whole)) {
            let paint = PixmapPaint { opacity: self.state.fill_alpha, blend_mode: self.state.blend, quality: FilterQuality::Nearest };
            // The clip already applied inside the group, but only the soft mask knows about edges.
            let mask = if self.state.soft.is_some() { mask } else { None };
            // Often only a small part of it has something on it.
            if let (Some(canvas), Some(area)) = (&mut self.canvas, painted(&layer)) {
                let shader = Pattern::new(layer.as_ref(), SpreadMode::Pad, paint.quality, paint.opacity, Transform::identity());
                let paint = Paint { shader, blend_mode: paint.blend_mode, anti_alias: false, force_hq_pipeline: false };
                canvas.fill_rect(area.to_rect(), &paint, Transform::identity(), mask.as_deref());
            }
        }
    }

    fn form_contents(&mut self, form: &Stream, outer: &Dict) {
        let saved = self.state.clone();
        let stack = std::mem::take(&mut self.stack);
        self.state.ctm = self.state.ctm.pre_concat(matrix(&self.file.numbers(form.dict.raw("Matrix"))));
        if let [a, b, c, d] = self.file.numbers(form.dict.raw("BBox"))[..]
            && let Some(path) = rect_path([a as f32, b as f32, c as f32, d as f32])
        {
            self.clip_to(&path, FillRule::Winding, self.state.ctm);
            if let Some(record) = self.record.as_mut().filter(|_| form.dict.has("PTEX.FileName")) {
                record.figures.push(self.state.clip.rect);
            }
        }
        let base = std::mem::replace(&mut self.base, self.state.ctm);
        let data = self.file.decode(form);
        let resources = self.file.get(&form.dict, "Resources");
        self.depth += 1;
        self.run(&data, resources.dict().unwrap_or(outer));
        self.depth -= 1;
        self.base = base;
        self.stack = stack;
        self.state = saved;
    }

    fn soft_mask(&mut self, object: &Object, resources: &Dict) {
        self.state.soft = None;
        self.state.combined = Default::default();
        let (Some(dict), true) = (object.dict(), self.canvas.is_some()) else { return };
        let group = self.file.get(dict, "G");
        let Some(form) = group.stream() else { return };
        if self.depth >= MAX_NESTING {
            return;
        }
        let luminosity = self.file.get(dict, "S").name() == Some("Luminosity");
        // Taken literally, a black mask that paints nothing would hide everything. Other viewers ignore it.
        if luminosity && self.file.decode(form).iter().all(|b| is_space(*b) || matches!(b, b'q' | b'Q')) {
            return;
        }
        let transfer = Function::new(self.file, dict.raw("TR"), 0);
        let saved = self.state.clone();
        self.state = Interpreter::new(self.file, self.cache, self.size, self.base).state;
        self.state.ctm = saved.ctm;
        let mut backdrop = [0.0; 3];
        if luminosity {
            let attributes = self.file.get(&form.dict, "Group");
            let space = attributes.dict().and_then(|g| Space::new(self.file, g.raw("CS"), resources, 0)).unwrap_or(Space::Gray);
            let bc = self.file.numbers(dict.raw("BC"));
            backdrop = space.rgb(&if bc.is_empty() { space.initial() } else { bc });
        }
        let layer = self.layer(|s| {
            if let (true, Some(c)) = (luminosity, &mut s.canvas) {
                c.fill(Color::from_rgba(backdrop[0], backdrop[1], backdrop[2], 1.0).unwrap_or(Color::BLACK));
            }
            s.form_contents(form, resources);
        });
        self.state = saved;
        let kind = if luminosity { MaskType::Luminance } else { MaskType::Alpha };
        // The clip can only get smaller for as long as this is in use, so the rest is never asked for.
        let mut mask = layer.and_then(|l| {
            let mut mask = Mask::new(self.size.0, self.size.1)?;
            if let Some(area) = pixels(self.state.clip.rect, self.size) {
                let part = Mask::from_pixmap(l.as_ref().clone_rect(area)?.as_ref(), kind);
                let (wide, all) = (area.width() as usize, self.size.0 as usize);
                for (y, row) in part.data().chunks_exact(wide).enumerate() {
                    let at = (area.y() as usize + y) * all + area.x() as usize;
                    mask.data_mut()[at..at + wide].copy_from_slice(row);
                }
            }
            Some(mask)
        });
        if let (Some(m), Some(f)) = (&mut mask, transfer.filter(|f| !matches!(f, Function::Identity))) {
            let table: Vec<u8> = (0..256)
                .map(|v| (f.eval(&[v as f64 / 255.0]).first().copied().unwrap_or(0.0).clamp(0.0, 1.0) * 255.0) as u8)
                .collect();
            m.data_mut().iter_mut().for_each(|v| *v = table[*v as usize]);
        }
        self.set_soft(mask);
    }

    fn graphics_state(&mut self, dict: &Dict, resources: &Dict) {
        let file = self.file;
        for (key, value) in &dict.0 {
            let value = file.resolve(value);
            let number = value.num().map(|n| n as f32);
            match (&**key, number) {
                ("LW", Some(n)) => self.state.width = n,
                ("LC", Some(n)) => self.state.cap = cap(n),
                ("LJ", Some(n)) => self.state.join = join(n),
                ("ML", Some(n)) => self.state.miter = n,
                ("ca", Some(n)) => self.state.fill_alpha = n.clamp(0.0, 1.0),
                ("CA", Some(n)) => self.state.stroke_alpha = n.clamp(0.0, 1.0),
                ("D", _) => {
                    if let Some([d, phase]) = value.array() {
                        self.state.dash = (numbers32(&file.numbers(d)), phase.num().unwrap_or(0.0) as f32);
                    }
                }
                ("Font", _) => {
                    if let Some([font, size]) = value.array() {
                        self.state.font = self.load_font(font);
                        self.state.font_name = None;
                        self.state.size = file.resolve(size).num().unwrap_or(1.0) as f32;
                    }
                }
                ("BM", _) => {
                    let first = value.array().and_then(|a| a.first()).map(|o| file.resolve(o));
                    self.state.blend = blend_mode(first.as_ref().unwrap_or(&value).name().unwrap_or_default());
                }
                ("SMask", _) => self.soft_mask(&value, resources),
                // TR2 matters more than TR if both are given.
                ("TR", _) if dict.has("TR2") => {}
                ("TR" | "TR2", _) => self.state.transfer = Transfer::new(file, &value).map(Arc::new),
                _ => {}
            }
        }
    }

    // Text

    fn load_font(&mut self, object: &Object) -> Option<Arc<Font>> {
        let id = if let Object::Ref(n, _) = object { Some(*n) } else { None };
        if let Some(font) = id.and_then(|n| self.cache.fonts.read().unwrap().get(&n).cloned()) {
            return Some(font);
        }
        let dict = self.file.resolve(object);
        let font = Arc::new(Font::new(self.file, dict.dict()?));
        if let Some(n) = id {
            self.cache.fonts.write().unwrap().insert(n, font.clone());
        }
        Some(font)
    }

    /// Draws text, or only goes past it if it is hidden.
    fn show(&mut self, bytes: &[u8], tm: &mut Transform, clip: &mut Option<PathBuilder>, hidden: bool) {
        let Some(font) = self.state.font.clone() else { return };
        if font.missing_cjk {
            self.warn("East Asian font not embedded");
        }
        let vertical = font.is_vertical();
        let traced = self.steps.is_some() && self.depth == 0;
        for glyph in font.glyphs(bytes) {
            let s = &self.state;
            let (size, scale, mode) = (s.size, s.scale, s.mode);
            let local = Transform::from_row(size * scale, 0.0, 0.0, size, 0.0, s.rise);
            let place = s.ctm.pre_concat(*tm).pre_concat(local);
            let em = place.pre_scale(0.001, 0.001).pre_translate(-glyph.origin.0, -glyph.origin.1);
            let spacing = s.char_space + if glyph.is_space { s.word_space } else { 0.0 };

            let wide = (glyph.advance / 1000.0 * size + spacing) * if vertical { 1.0 } else { scale };
            if traced {
                let char = self.text.as_ref().filter(|_| !hidden).map_or(usize::MAX, Vec::len);
                let mut bytes = [0; 4];
                bytes[..glyph.count as usize].copy_from_slice(&glyph.code.to_be_bytes()[4 - glyph.count as usize..]);
                self.shown.push(Shown { x: self.along, wide, bytes, count: glyph.count, char });
                self.along += wide;
            }
            if self.text.is_some() && !hidden {
                let text = font.unicode(&glyph).unwrap_or_else(|| "\u{FFFD}".into());
                let w = if vertical { 1000.0 } else { glyph.advance };
                let b = bounds(em, [0.0, -200.0, w, 800.0]);
                // Along the line of an upright character, or down from one of vertical text.
                let turn = (em.ky.atan2(em.sx) / std::f32::consts::FRAC_PI_2).round().rem_euclid(4.0) as u8;
                let angle = em.ky.atan2(em.sx).to_degrees();
                let is_slanted = (angle - (angle / 90.0).round() * 90.0).abs() > 0.5;
                let slant = is_slanted.then(|| (bounds(Transform::from_rotate(-angle).pre_concat(em), [0.0, -200.0, w, 800.0]), angle));
                if let Some(out) = &mut self.text {
                    out.push(TextChar { text, x: b[0], y: b[1], width: b[2] - b[0], height: b[3] - b[1], turn, slant });
                }
            }
            if self.record.is_some() && !hidden {
                self.record_letter(&font, &glyph, em);
            }
            if hidden || self.record.is_some() {
                // Nothing to see.
            } else if let Some(type3) = &font.type3 {
                if let (Some(Some(proc)), true) = (type3.procs.get(glyph.id as usize), mode != 3 && self.depth < 8) {
                    let saved = self.state.clone();
                    let stack = std::mem::take(&mut self.stack);
                    self.state.ctm = place.pre_concat(matrix(&type3.matrix));
                    let data = self.file.decode(proc);
                    self.depth += 1;
                    self.run(&data, type3.resources.dict().unwrap_or(&Dict::default()));
                    self.depth -= 1;
                    self.stack = stack;
                    self.state = saved;
                }
            } else if self.canvas.is_some()
                && (mode != 3)
                && let Some(path) = font.outline(&glyph)
            {
                let em = em.pre_scale(glyph.stretch, 1.0);
                let id = glyph.id;
                if matches!(mode, 0 | 2 | 4 | 6) && !self.quick_glyph(&font, id, &path, em) {
                    self.paint(&path, em, FillRule::Winding, None);
                }
                if matches!(mode, 1 | 2 | 5 | 6)
                    && let Some(inverse) = self.state.ctm.invert()
                    // Stroke in user space, so that the line width is not scaled with the glyph.
                    && let Some(path) = (*path).clone().transform(inverse.pre_concat(em))
                {
                    let stroke = self.stroke_style();
                    self.paint(&path, self.state.ctm, FillRule::Winding, Some(&stroke));
                }
                if mode >= 4
                    && let Some(path) = (*path).clone().transform(em)
                {
                    clip.get_or_insert_default().push_path(&path);
                }
            }
            *tm = if vertical {
                tm.pre_translate(0.0, glyph.advance / 1000.0 * size + spacing)
            } else {
                tm.pre_translate((glyph.advance / 1000.0 * size + spacing) * scale, 0.0)
            };
        }
    }

    fn stroke_style(&self) -> Stroke {
        let s = &self.state;
        let (mut dash, phase) = s.dash.clone();
        if dash.len() % 2 == 1 {
            dash.extend(dash.clone());
        }
        let scale = (s.ctm.sx * s.ctm.sy - s.ctm.kx * s.ctm.ky).abs().sqrt();
        Stroke {
            // Thinner lines are drawn fainter, but keep them all visible.
            width: if s.width * scale < 0.3 && scale > 0.0 { 0.3 / scale } else { s.width },
            miter_limit: s.miter,
            line_cap: s.cap,
            line_join: s.join,
            dash: StrokeDash::new(dash, phase),
        }
    }

    fn set_color(&mut self, stroke: bool, space: Space, operands: &[Object], resources: &Dict) {
        let values: Vec<f64> = operands.iter().filter_map(Object::num).collect();
        let ink = match &space {
            Space::Pattern(base) => {
                let patterns = self.file.get(resources, "Pattern");
                let name = operands.last().and_then(Object::name);
                let pattern = name.and_then(|n| Some(self.file.get(patterns.dict()?, n))).unwrap_or_default();
                let color = base.as_ref().map_or([0.0; 3], |b| b.rgb(&values));
                Ink::Pattern(pattern, color)
            }
            s => Ink::Solid(s.rgb(&values)),
        };
        if stroke {
            (self.state.stroke, self.state.stroke_space) = (ink, space);
        } else {
            (self.state.fill, self.state.fill_space) = (ink, space);
        }
    }

    // The main loop

    fn run(&mut self, data: &[u8], resources: &Dict) {
        let file = self.file;
        let mut p = Parser::content(data);
        let mut operands = Vec::new();
        let mut path = PathBuilder::new();
        let mut at = (0f32, 0f32);
        let mut started = false;
        let mut pending_clip = None;
        let (mut tm, mut line) = (Transform::identity(), Transform::identity());
        let mut text_clip = None;
        // Marked content nesting, with whether each level is hidden.
        let mut marks: Vec<bool> = Vec::new();
        let floor = self.stack.len();
        let marked = self.record.as_ref().map_or(0, |r| r.marks.len());
        let named = |kind: &str, operands: &[Object]| -> Object {
            let name = operands.last().and_then(Object::name);
            let dict = file.get(resources, kind);
            name.and_then(|n| Some(dict.dict()?.raw(n).clone())).unwrap_or_default()
        };
        // The content of forms is not the page's own.
        let traced = self.depth == 0 && self.steps.is_some();
        loop {
            let start = p.pos;
            if traced {
                self.end_step(start);
            }
            let Some(op) = next_operator(&mut p, &mut operands) else { break };
            if traced {
                let kind = self.step(op, &operands, tm, line, marks.contains(&true), &named);
                self.along = 0.0;
                self.note_ink(op);
                if let Some(steps) = &mut self.steps {
                    let mut short = [0; 3];
                    short.iter_mut().zip(op).for_each(|(a, b)| *a = *b);
                    let name = operands.iter().rev().find_map(|o| if let Object::Name(n) = o { Some(n.clone()) } else { None });
                    steps.push(Step { start, end: start, kind, op: short, name });
                }
            }
            self.operators += 1;
            if self.operators > 50_000_000 {
                return self.warn("page too complex");
            }
            let n = |i: usize| operands.get(i).and_then(Object::num).unwrap_or(0.0) as f32;
            let count = operands.len();
            let hidden = marks.contains(&true);
            match op {
                b"q" => {
                    if self.stack.len() < 10_000 {
                        self.stack.push(self.state.clone());
                    }
                }
                b"Q" => {
                    if self.stack.len() > floor
                        && let Some(s) = self.stack.pop()
                    {
                        self.state = s;
                    }
                }
                b"cm" if count >= 6 => {
                    self.state.ctm = self.state.ctm.pre_concat(Transform::from_row(n(0), n(1), n(2), n(3), n(4), n(5)));
                }
                b"w" => self.state.width = n(0).abs(),
                b"J" => self.state.cap = cap(n(0)),
                b"j" => self.state.join = join(n(0)),
                b"M" => self.state.miter = n(0),
                b"d" if count >= 2 => self.state.dash = (numbers32(&file.numbers(&operands[0])), n(1)),
                b"gs" => {
                    if let Some(d) = file.resolve(&named("ExtGState", &operands)).dict() {
                        self.graphics_state(d, resources);
                    }
                }

                b"m" if count >= 2 => {
                    at = (n(0), n(1));
                    path.move_to(at.0, at.1);
                    started = true;
                }
                b"l" if count >= 2 => {
                    at = (n(0), n(1));
                    if started { path.line_to(at.0, at.1) } else { path.move_to(at.0, at.1) }
                    started = true;
                }
                b"c" | b"v" | b"y" if count >= 4 => {
                    if !started {
                        path.move_to(n(0), n(1));
                        started = true;
                        if op == b"v" {
                            at = (n(0), n(1));
                        }
                    }
                    let (a, b, c) = match op {
                        b"c" => ((n(0), n(1)), (n(2), n(3)), (n(4), n(5))),
                        b"v" => (at, (n(0), n(1)), (n(2), n(3))),
                        _ => ((n(0), n(1)), (n(2), n(3)), (n(2), n(3))),
                    };
                    path.cubic_to(a.0, a.1, b.0, b.1, c.0, c.1);
                    at = c;
                }
                b"h" => {
                    path.close();
                    if let Some(p) = path.last_point() {
                        at = (p.x, p.y);
                    }
                }
                b"re" if count >= 4 => {
                    let (x, y, w, h) = (n(0), n(1), n(2), n(3));
                    path.move_to(x, y);
                    path.line_to(x + w, y);
                    path.line_to(x + w, y + h);
                    path.line_to(x, y + h);
                    path.close();
                    path.move_to(x, y);
                    at = (x, y);
                    started = true;
                }
                b"W" => pending_clip = Some(FillRule::Winding),
                b"W*" => pending_clip = Some(FillRule::EvenOdd),
                b"f" | b"F" | b"f*" | b"S" | b"s" | b"B" | b"B*" | b"b" | b"b*" | b"n" => {
                    if matches!(op, b"s" | b"b" | b"b*") {
                        path.close();
                    }
                    let finished = std::mem::take(&mut path).finish();
                    started = false;
                    let ctm = self.state.ctm;
                    if let (Some(path), false, true) = (&finished, hidden, self.record.is_some()) {
                        self.record_path(path, op);
                    }
                    if let (Some(path), false) = (&finished, hidden) {
                        let rule = if op.ends_with(b"*") { FillRule::EvenOdd } else { FillRule::Winding };
                        if matches!(op[0], b'f' | b'F' | b'B' | b'b') {
                            self.paint(path, ctm, rule, None);
                        }
                        let valid_dash = self.state.dash.0.iter().all(|d| *d >= 0.0);
                        if matches!(op[0], b'S' | b's' | b'B' | b'b') && valid_dash {
                            let stroke = self.stroke_style();
                            self.paint(path, ctm, rule, Some(&stroke));
                        }
                    }
                    if let (true, Some(path), false, None) = (traced, &finished, hidden || op == b"n", pending_clip) {
                        self.trace_path(path, ctm, op);
                    }
                    if let Some(rule) = pending_clip.take() {
                        match finished {
                            Some(path) => self.clip_to(&path, rule, ctm),
                            None => self.clip_all(),
                        }
                    }
                }

                b"g" => self.set_color(false, Space::Gray, &operands, resources),
                b"G" => self.set_color(true, Space::Gray, &operands, resources),
                b"rg" => self.set_color(false, Space::Rgb, &operands, resources),
                b"RG" => self.set_color(true, Space::Rgb, &operands, resources),
                b"k" => self.set_color(false, Space::Cmyk, &operands, resources),
                b"K" => self.set_color(true, Space::Cmyk, &operands, resources),
                b"cs" | b"CS" => {
                    let space = operands.first().and_then(|o| Space::new(file, o, resources, 0));
                    if let Some(space) = space {
                        let initial: Vec<Object> = space.initial().into_iter().map(Object::Real).collect();
                        self.set_color(op == b"CS", space, &initial, resources);
                    } else {
                        self.warn("unknown colour space");
                    }
                }
                b"sc" | b"scn" => self.set_color(false, self.state.fill_space.clone(), &operands, resources),
                b"SC" | b"SCN" => self.set_color(true, self.state.stroke_space.clone(), &operands, resources),
                b"sh" if !hidden && self.record.is_some() => {
                    let area = self.state.clip.rect;
                    self.record.iter_mut().for_each(|r| r.shaded.push(area));
                }
                b"sh" if !hidden && self.canvas.is_some() => {
                    let shading = file.resolve(&named("Shading", &operands));
                    let area = self.state.clip.rect;
                    if let Ok(mask) = self.mask([0.0, 0.0, self.size.0 as f32, self.size.1 as f32])
                        && let Some((map, x, y)) = self.shade(&shading, self.state.ctm, area, false)
                    {
                        let paint = PixmapPaint {
                            opacity: self.state.fill_alpha,
                            blend_mode: self.state.blend,
                            quality: FilterQuality::Nearest,
                        };
                        if let Some(c) = &mut self.canvas {
                            c.draw_pixmap(x as i32, y as i32, map.as_ref(), &paint, Transform::identity(), mask.as_deref());
                        }
                    }
                }

                b"Do" => {
                    let raw = named("XObject", &operands);
                    let object = file.resolve(&raw);
                    let Some(stream) = object.stream() else { continue };
                    if hidden || self.is_hidden(stream.dict.raw("OC")) {
                        continue;
                    }
                    match file.get(&stream.dict, "Subtype").name() {
                        Some("Image") => {
                            let id = if let Object::Ref(n, _) = raw { Some(n) } else { None };
                            self.draw_image(&object, id, resources);
                        }
                        _ => self.form(stream, resources),
                    }
                }
                b"BI" => {
                    let dict = p.inline_dict();
                    // One whitespace character follows, but some writers use a two character line break.
                    let skip = if data[p.pos.min(data.len())..].starts_with(b"\r\n") { 2 } else { 1 };
                    p.pos = (p.pos + skip).min(data.len());
                    let start = p.pos;
                    let end = inline_end(data, start);
                    p.pos = (end + 2).min(data.len());
                    let bytes = data[start..end].into();
                    let stream = Stream { dict, data: crate::object::Data::Owned(bytes) };
                    if !hidden {
                        self.draw_image(&Object::Stream(stream.into()), None, resources);
                    }
                }

                b"BT" => {
                    tm = Transform::identity();
                    line = tm;
                }
                b"ET" => {
                    if let Some(path) = text_clip.take().and_then(PathBuilder::finish) {
                        self.clip_to(&path, FillRule::Winding, Transform::identity());
                    }
                }
                b"Tc" => self.state.char_space = n(0),
                b"Tw" => self.state.word_space = n(0),
                b"Tz" => self.state.scale = n(0) / 100.0,
                b"TL" => self.state.leading = n(0),
                b"Ts" => self.state.rise = n(0),
                b"Tr" => self.state.mode = n(0) as i64,
                b"Tf" if count >= 2 => {
                    let font = named("Font", &operands[..1]);
                    self.state.font = self.load_font(&font);
                    self.state.font_name = if let Some(Object::Name(n)) = operands.first() { Some(n.clone()) } else { None };
                    if self.state.font.is_none() {
                        // Acrobat falls back to a default font here.
                        self.state.font = Some(Arc::new(Font::new(file, &Dict::default())));
                    }
                    self.state.size = n(1);
                }
                b"Td" | b"TD" => {
                    if op == b"TD" {
                        self.state.leading = -n(1);
                    }
                    line = line.pre_translate(n(0), n(1));
                    tm = line;
                }
                b"Tm" if count >= 6 => {
                    line = Transform::from_row(n(0), n(1), n(2), n(3), n(4), n(5));
                    tm = line;
                }
                b"T*" => {
                    line = line.pre_translate(0.0, -self.state.leading);
                    tm = line;
                }
                b"Tj" | b"'" | b"\"" => {
                    if op == b"\"" {
                        self.state.word_space = n(0);
                        self.state.char_space = n(1);
                    }
                    if op != b"Tj" {
                        line = line.pre_translate(0.0, -self.state.leading);
                        tm = line;
                    }
                    if let Some(s) = operands.last().and_then(Object::str) {
                        self.show(s, &mut tm, &mut text_clip, hidden);
                    }
                }
                b"TJ" => {
                    let items = operands.first().and_then(Object::array).unwrap_or_default();
                    for item in items {
                        if let Some(s) = item.str() {
                            self.show(s, &mut tm, &mut text_clip, hidden);
                        } else if let Some(k) = item.num() {
                            let shift = -k as f32 / 1000.0 * self.state.size;
                            let vertical = self.state.font.as_ref().is_some_and(|f| f.is_vertical());
                            if traced {
                                self.along += if vertical { shift } else { shift * self.state.scale };
                            }
                            tm = if vertical {
                                tm.pre_translate(0.0, shift)
                            } else {
                                tm.pre_translate(shift * self.state.scale, 0.0)
                            };
                        }
                    }
                }

                b"BMC" => {
                    marks.push(false);
                    self.record_mark(&operands, &Object::Null);
                }
                b"BDC" => {
                    if self.record.is_some() {
                        self.record_mark(&operands, &named("Properties", &operands));
                    }
                    let is_oc = operands.first().and_then(Object::name) == Some("OC");
                    marks.push(is_oc && self.is_hidden(&named("Properties", &operands)));
                }
                b"EMC" => {
                    marks.pop();
                    if let Some(record) = self.record.as_mut().filter(|r| r.marks.len() > marked) {
                        record.marks.pop();
                    }
                }
                _ => {}
            }
        }
        self.stack.truncate(floor);
        if let Some(record) = &mut self.record {
            record.marks.truncate(marked);
        }
    }

    // Keeping what is drawn, with how it looks

    fn record_letter(&mut self, font: &Arc<Font>, glyph: &crate::font::Glyph, em: Transform) {
        let s = &self.state;
        let vertical = font.is_vertical();
        let ink = if matches!(s.mode, 1 | 5) { &s.stroke } else { &s.fill };
        let color = if let Ink::Solid(c) = ink { *c } else { [0.0; 3] };
        let angle = em.ky.atan2(em.sx) / std::f32::consts::FRAC_PI_2;
        let width = if vertical { 1000.0 } else { glyph.advance };
        let rect = bounds(em, [0.0, -200.0, width, 800.0]);
        let (from, to) = if vertical { (map(em, 500.0, 800.0), map(em, 500.0, -200.0)) } else { (map(em, 0.0, 0.0), map(em, width, 0.0)) };
        // How far the top of a letter is to the right of its foot.
        let across = em.sx.hypot(em.ky).max(1e-9);
        let lean = (em.sx * em.kx + em.ky * em.sy) / across;
        let tall = (em.sx * em.sy - em.kx * em.ky).abs() / across;
        let c = s.clip.rect;
        let middle = ((rect[0] + rect[2]) / 2.0, (rect[1] + rect[3]) / 2.0);
        let inside = middle.0 >= c[0] - 1.0 && middle.0 <= c[2] + 1.0 && middle.1 >= c[1] - 1.0 && middle.1 <= c[3] + 1.0;
        let alpha = if matches!(s.mode, 1 | 5) { s.stroke_alpha } else { s.fill_alpha };
        let letter = collect::Letter {
            // What has no shape either is as good as a space.
            text: font.unicode(glyph).unwrap_or_else(|| if font.type3.is_none() && font.outline(glyph).is_none() { " " } else { "\u{FFFD}" }.into()),
            rect,
            from,
            to,
            size: tall * 1000.0,
            font: 0,
            color: collect::bytes(color),
            opacity: alpha,
            turn: if vertical { 1 } else { angle.round().rem_euclid(4.0) as u8 },
            askew: (angle - angle.round()).abs() > 0.04,
            vertical,
            heavy: matches!(s.mode, 2 | 6) && s.width > 0.0,
            leaning: lean > 0.12 * tall && lean < tall,
            seen: !matches!(s.mode, 3 | 7) && alpha > 0.02,
            tag: None,
            artifact: false,
            annotation: None,
        };
        if let Some(record) = self.record.as_mut().filter(|_| inside) {
            let font = record.font(font);
            record.letter(collect::Letter { font, ..letter });
        }
    }

    fn record_path(&mut self, path: &Path, op: &[u8]) {
        let s = &self.state;
        let of = |ink: &Ink| if let Ink::Solid(c) = ink { collect::bytes(*c) } else { [200; 3] };
        let filled = matches!(op[0], b'f' | b'F' | b'B' | b'b') && s.fill_alpha > 0.02;
        let drawn = matches!(op[0], b'S' | b's' | b'B' | b'b') && s.stroke_alpha > 0.02;
        let scale = (s.ctm.sx * s.ctm.sy - s.ctm.kx * s.ctm.ky).abs().sqrt();
        let (fill, stroke) = (filled.then(|| of(&s.fill)), drawn.then(|| (of(&s.stroke), s.width * scale)));
        let (ctm, clip) = (s.ctm, s.clip.rect);
        let opaque = filled && s.fill_alpha > 0.99 && s.blend == BlendMode::SourceOver && s.soft.is_none() && matches!(s.fill, Ink::Solid(_));
        if let Some(record) = self.record.as_mut().filter(|_| filled || drawn) {
            record.path(path, ctm, clip, fill, stroke, opaque);
        }
    }

    fn record_image(&mut self, object: &Object, id: Option<u32>, resources: &Dict) {
        let s = &self.state;
        let color = if let Ink::Solid(c) = s.fill { c } else { [0.0; 3] };
        let image = collect::Image {
            object: object.clone(),
            id,
            resources: resources.clone(),
            ctm: s.ctm,
            clip: s.clip.rect,
            color,
            annotation: None,
        };
        let plain = |k: &str| object.dict().is_none_or(|d| d.raw(k).is_null());
        let opaque = s.fill_alpha > 0.99 && s.blend == BlendMode::SourceOver && s.soft.is_none() && ["SMask", "Mask", "ImageMask", "IM"].iter().all(|k| plain(k));
        let cover = intersect(bounds(s.ctm, [0.0, 0.0, 1.0, 1.0]), s.clip.rect);
        if let Some(record) = self.record.as_mut().filter(|_| s.fill_alpha > 0.02) {
            record.image(image);
            if opaque {
                record.covers.push((record.letters.len(), cover));
            }
        }
    }

    fn record_mark(&mut self, operands: &[Object], named: &Object) {
        // The numbers in forms are not those of the page.
        let own = self.depth == 0;
        let file = self.file;
        let Some(record) = &mut self.record else { return };
        let dict = operands.last().filter(|o| o.dict().is_some()).cloned().unwrap_or_else(|| file.resolve(named));
        let number = dict.dict().and_then(|d| file.get(d, "MCID").int()).filter(|_| own);
        let artifact = operands.first().and_then(Object::name) == Some("Artifact");
        if record.marks.len() < 1000 {
            record.marks.push((number, artifact));
        }
    }

    /// Remembers what the last operator draws.
    fn trace_path(&mut self, path: &Path, ctm: Transform, op: &[u8]) {
        let Some(steps) = self.steps.as_mut() else { return };
        let last = steps.len() - 1;
        let from = last - steps[..last].iter().rev().take_while(|s| matches!(s.kind, StepKind::Path)).count();
        // Something else in between would be in the way of moving it.
        if from == last || self.traced_points > MOST_POINTS {
            return;
        }
        let lines = flat(path, ctm);
        self.traced_points += lines.iter().map(Vec::len).sum::<usize>();
        let filled = matches!(op[0], b'f' | b'F' | b'B' | b'b');
        let drawn = matches!(op[0], b'S' | b's' | b'B' | b'b');
        let scale = (ctm.sx * ctm.sy - ctm.kx * ctm.ky).abs().sqrt();
        let width = if drawn { (self.state.width * scale).max(0.3) } else { 0.0 };
        // What nobody can see is not to be found either.
        let seen = filled && self.state.fill_alpha > 0.0 || drawn && self.state.stroke_alpha > 0.0;
        if seen {
            steps[last].kind = StepKind::Paint(Some(Box::new(Drawn { from, ctm, lines, filled, width, clip: self.state.clip.rect })));
        }
    }

    /// Remembers which operator, about to be the next step, chose a colour.
    fn note_ink(&mut self, op: &[u8]) {
        let at = self.steps.as_ref().map_or(0, Vec::len);
        let which = op.first().is_some_and(u8::is_ascii_uppercase) as usize;
        match op {
            b"g" | b"rg" | b"k" | b"cs" | b"G" | b"RG" | b"K" | b"CS" => self.state.inks[which] = Some((at, at)),
            b"sc" | b"scn" | b"SC" | b"SCN" => self.state.inks[which] = Some((self.state.inks[which].map_or(at, |i| i.0), at)),
            _ => {}
        }
    }

    /// Now it is known how far the last operator reached.
    fn end_step(&mut self, end: usize) {
        let count = self.text.as_ref().map_or(0, Vec::len);
        let (shown, along) = (self.shown.len(), self.along);
        if let Some(step) = self.steps.as_mut().and_then(|s| s.last_mut()) {
            step.end = end;
            if let StepKind::Show { chars, glyphs, long, .. } = &mut step.kind {
                chars.end = count;
                (glyphs.end, *long) = (shown, along);
            }
        }
    }

    fn step(&self, op: &[u8], operands: &[Object], tm: Transform, line: Transform, hidden: bool, named: &dyn Fn(&str, &[Object]) -> Object) -> StepKind {
        let ctm = self.state.ctm;
        let n = |i: usize| operands.get(i).and_then(Object::num).unwrap_or(0.0) as f32;
        match op {
            b"q" => StepKind::Save(ctm),
            b"Q" => StepKind::Restore,
            b"BT" => StepKind::Begin,
            b"ET" => StepKind::End,
            b"TD" => StepKind::Place { leading: Some(-n(1)) },
            b"Td" | b"Tm" | b"T*" => StepKind::Place { leading: None },
            b"Tj" | b"TJ" | b"'" | b"\"" => {
                let next_line = matches!(op, b"'" | b"\"");
                let quoted = next_line.then(|| {
                    let text = operands.last().and_then(Object::str).unwrap_or_default().to_vec();
                    (text, (op == b"\"").then(|| (n(0), n(1))))
                });
                let line = if next_line { line.pre_translate(0.0, -self.state.leading) } else { line };
                let tm = if next_line { line } else { tm };
                let count = self.text.as_ref().map_or(0, Vec::len);
                let shown = self.shown.len();
                let s = &self.state;
                let spacing = quoted.as_ref().and_then(|q| q.1).unwrap_or((s.word_space, s.char_space));
                let look = s.font.clone().map(|font| {
                    let color = if let Ink::Solid(c) = &s.fill { Some(*c) } else { None };
                    let (word_space, char_space) = spacing;
                    Look { font, name: s.font_name.clone(), size: s.size, char_space, word_space, scale: s.scale, inks: s.inks, color }
                });
                let look = look.map(Arc::new);
                StepKind::Show { ctm, tm, chars: count..count, quoted, mode: s.mode, line, glyphs: shown..shown, long: 0.0, look }
            }
            // Still there, but not to be moved.
            b"BI" | b"Do" if hidden => StepKind::Other,
            b"BI" => StepKind::Picture { ctm, bbox: [0.0, 0.0, 1.0, 1.0] },
            b"Do" => {
                let object = self.file.resolve(&named("XObject", operands));
                let Some(stream) = object.stream() else { return StepKind::Other };
                if self.is_hidden(stream.dict.raw("OC")) || !self.with_running && crate::running::is_running(self.file, &stream.dict) {
                    return StepKind::Other;
                }
                if self.file.get(&stream.dict, "Subtype").name() != Some("Form") {
                    return StepKind::Picture { ctm, bbox: [0.0, 0.0, 1.0, 1.0] };
                }
                let area = numbers32(&self.file.numbers(stream.dict.raw("BBox")));
                let [a, b, c, d] = area[..] else { return StepKind::Other };
                let inner = matrix(&self.file.numbers(stream.dict.raw("Matrix")));
                StepKind::Picture { ctm, bbox: bounds(inner, [a.min(c), b.min(d), a.max(c), b.max(d)]) }
            }
            b"f" | b"F" | b"f*" | b"S" | b"s" | b"B" | b"B*" | b"b" | b"b*" | b"sh" => StepKind::Paint(None),
            b"m" | b"l" | b"c" | b"v" | b"y" | b"h" | b"re" => StepKind::Path,
            _ => StepKind::Other,
        }
    }
}

fn cap(n: f32) -> LineCap {
    match n as i32 {
        1 => LineCap::Round,
        2 => LineCap::Square,
        _ => LineCap::Butt,
    }
}

fn join(n: f32) -> LineJoin {
    match n as i32 {
        1 => LineJoin::Round,
        2 => LineJoin::Bevel,
        _ => LineJoin::Miter,
    }
}

fn numbers32(v: &[f64]) -> Vec<f32> {
    v.iter().map(|n| *n as f32).collect()
}

/// Finds the `EI` that ends inline image data.
pub(crate) fn inline_end(data: &[u8], start: usize) -> usize {
    let mut at = start;
    while let Some(found) = crate::parser::find(data, b"EI", at) {
        at = found + 1;
        let before = found == start || is_space(data[found - 1]);
        let after = data.get(found + 2).is_none_or(|b| is_space(*b));
        // Image bytes can look like `EI`, but what follows a real one is plain text.
        let tail = &data[(found + 2).min(data.len())..(found + 12).min(data.len())];
        if before && after && tail.iter().all(|b| is_space(*b) && *b != 0 || (32..127).contains(b)) {
            return found;
        }
    }
    data.len()
}

#[cfg(test)]
mod odd_files {
    use crate::Document;

    fn draws(content: &str, objects: &str) {
        let file = format!(
            "%PDF-1.7\n1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj 2 0 obj <</Type/Pages/Count 1/Kids[3 0 R]>> endobj\n\
             3 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 90 90]/Contents 4 0 R/Resources<</ColorSpace<</S[/Separation]>>/XObject<</X 5 0 R>>>>>> endobj\n\
             4 0 obj <</Length {}>> stream\n{content}\nendstream endobj\n{objects}\ntrailer <</Root 1 0 R/Size 7>>",
            content.len()
        );
        let document = Document::open(file.into_bytes()).unwrap();
        assert!(document.render(0, 1.0).is_ok());
    }

    #[test]
    fn small_damaged_files_do_no_harm() {
        draws("/S cs 1 scn 0 0 9 9 re f", "");
        let image = |entries: &str| {
            draws("9 0 0 9 0 0 cm /X Do", &format!("5 0 obj <</Type/XObject/Subtype/Image{entries}/Length 2>> stream\nab\nendstream endobj"));
        };
        image("/Width 1/Height 1/BitsPerComponent 8/ColorSpace[/DeviceN[]/DeviceRGB<</FunctionType 2/Domain[0 1]/N 1>>]");
        image("/Width 1/Height 4000000000000000000/BitsPerComponent 8/ColorSpace/DeviceGray");
        image("/Width 8/Height 100000000000000/BitsPerComponent 1/ColorSpace/DeviceGray/Filter/CCITTFaxDecode/DecodeParms<</Columns 8/K -1>>");
        draws(
            "9 0 0 9 0 0 cm /X Do",
            "5 0 obj <</Type/XObject/Subtype/Image/Width 1/Height 1/BitsPerComponent 8/ColorSpace/DeviceGray/SMask 6 0 R/Length 1>> stream\na\nendstream endobj\n\
             6 0 obj <</Type/XObject/Subtype/Image/Width 1/BitsPerComponent 1/ColorSpace/DeviceGray/Filter/CCITTFaxDecode/Length 0>> stream\n\nendstream endobj",
        );
    }

    #[test]
    fn a_form_within_itself_ends() {
        let start = std::time::Instant::now();
        draws(
            "/X Do",
            "5 0 obj <</Type/XObject/Subtype/Form/BBox[0 0 9 9]/Resources<</XObject<</X 5 0 R>>>>/Length 17>> stream\n/X Do /X Do /X Do\nendstream endobj",
        );
        assert!(start.elapsed().as_secs() < 5);
    }
}

#[cfg(test)]
mod parts {
    use super::*;

    fn blob(points: &[(f32, f32)]) -> Path {
        let mut b = PathBuilder::new();
        b.move_to(points[0].0, points[0].1);
        for p in points[1..].chunks_exact(2) {
            b.quad_to(p[0].0, p[0].1, p[1].0, p[1].1);
        }
        b.close();
        b.finish().unwrap()
    }

    #[test]
    fn small_clips_are_like_whole_ones() {
        let size = (90, 70);
        let first = blob(&[(5.0, 5.0), (80.0, 2.0), (70.0, 60.0), (10.0, 68.0), (5.0, 20.0)]);
        let second = blob(&[(30.5, 10.25), (95.0, 30.0), (50.0, 50.0), (20.0, 40.0), (25.0, 12.0)]);
        let mut whole = Mask::new(size.0, size.1).unwrap();
        whole.fill_path(&first, FillRule::Winding, true, Transform::identity());
        whole.intersect_path(&second, FillRule::Winding, true, Transform::identity());
        let bounds = |p: &Path| [p.bounds().left(), p.bounds().top(), p.bounds().right(), p.bounds().bottom()];
        let mine = narrowed(None, &first, FillRule::Winding, None, bounds(&first), size).unwrap();
        let both = intersect(bounds(&first), bounds(&second));
        let mine = narrowed(Some(&mine), &second, FillRule::Winding, None, both, size).unwrap();
        // Where a curve meets a pixel exactly, it can be rounded either way.
        let apart = mine.data().iter().zip(whole.data()).filter(|(a, b)| a.abs_diff(**b) > 1).count();
        assert!(apart < 10 && whole.data().iter().any(|v| *v == 255), "{apart}");
        // Nothing is left outside.
        assert!(narrowed(None, &first, FillRule::Winding, None, [50.0, 0.0, 40.0, 0.0], size).unwrap().data().iter().all(|v| *v == 0));
    }

    #[test]
    fn finds_what_is_painted() {
        let mut map = Pixmap::new(20, 10).unwrap();
        assert!(painted(&map).is_none());
        for (x, y) in [(3, 2), (15, 4), (7, 8)] {
            map.pixels_mut()[y * 20 + x] = PremultipliedColorU8::from_rgba(1, 1, 1, 1).unwrap();
        }
        assert_eq!(painted(&map), IntRect::from_ltrb(3, 2, 16, 9));
    }
}
