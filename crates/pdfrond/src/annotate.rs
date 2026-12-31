//! Marking up pages: highlights, comments, text boxes, drawings and pictures, all of which are annotations.
//! Every change makes a new version of the document. Positions are in points from the top-left of the displayed page.
use crate::document::Page;
use crate::font::{shaped, text_width, win_ansi_byte};
use crate::links::{decode_text, displayed};
use crate::object::{Data, Dict, Object, Stream};
use crate::{Document, Error, font::Font, page_transform};
use std::collections::HashSet;
use std::fmt::Write;
use std::sync::Arc;
use tiny_skia::{PathSegment, Point, Transform};

mod links;
mod replies;
pub use replies::{Answer, Byline, Comment, State, Status, read_date};

pub type Rgb = [u8; 3];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mark {
    Highlight,
    Underline,
    StrikeOut,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Mark(Mark),
    /// An icon with a comment.
    Comment,
    /// Text on the page.
    Text,
    Drawing,
    Picture,
    Figure(Figure),
    /// Made by other programs: lines, attached files.
    Other,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Figure {
    Box,
    Oval,
    Triangle,
    /// From the middle of the left side of its shape to that of the right one, as is the next.
    Line,
    Arrow,
}

impl Figure {
    /// Whether it goes from one point to another, rather than around something.
    pub fn is_line(self) -> bool {
        matches!(self, Figure::Line | Figure::Arrow)
    }

    /// Which of the two something with these ends is.
    pub fn with_ends(ends: [End; 2]) -> Figure {
        if ends == [End::None; 2] { Figure::Line } else { Figure::Arrow }
    }

    /// How long the head of an arrow is, for the width of its line.
    fn head(width: f32) -> f32 {
        4.0 * width + 4.0
    }

    /// The shape of a line between two points.
    pub fn between(self, a: (f32, f32), b: (f32, f32), width: f32) -> Shape {
        let high = if self == Figure::Arrow { Figure::head(width) * 0.9 } else { width }.max(1.0);
        let angle = (b.1 - a.1).atan2(b.0 - a.0).to_degrees();
        let size = ((b.0 - a.0).hypot(b.1 - a.1).max(0.1), high);
        Shape { center: ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0), size, angle: angle.rem_euclid(360.0), ..Shape::new([0.0; 4]) }
    }
}

/// What a line begins or ends with.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum End {
    #[default]
    None,
    Arrow,
    /// Only two lines.
    Open,
    Circle,
    Square,
    Bar,
}

impl End {
    pub const ALL: [End; 6] = [End::None, End::Arrow, End::Open, End::Circle, End::Square, End::Bar];

    fn name(self) -> &'static str {
        match self {
            End::None => "None",
            End::Arrow => "ClosedArrow",
            End::Open => "OpenArrow",
            End::Circle => "Circle",
            End::Square => "Square",
            End::Bar => "Butt",
        }
    }
}

/// How a line is broken up.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Dash {
    #[default]
    Solid,
    Dashed,
    Dotted,
}

impl Dash {
    pub const ALL: [Dash; 3] = [Dash::Solid, Dash::Dashed, Dash::Dotted];

    /// The operators for it. Dots are round.
    fn operators(self, width: f32) -> String {
        match self {
            Dash::Solid => String::new(),
            Dash::Dashed => format!("[{:.3} {:.3}] 0 d ", 4.0 * width, 2.5 * width),
            Dash::Dotted => format!("1 J [0 {:.3}] 0 d ", 2.0 * width),
        }
    }

    /// The style of the border, for programs that draw it themselves.
    fn style(self, width: f32) -> Object {
        let mut style = dict([("W", Object::Real(width as f64))]);
        let gaps = match self {
            Dash::Solid => return Object::Dict(style.into()),
            Dash::Dashed => [4.0 * width, 2.5 * width],
            Dash::Dotted => [width, width],
        };
        style.0.insert("S".into(), name("D"));
        style.0.insert("D".into(), numbers(gaps));
        Object::Dict(style.into())
    }
}

/// Where something is that can be turned.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Shape {
    pub center: (f32, f32),
    /// Width and height before turning, of what is left after cropping.
    pub size: (f32, f32),
    /// Clockwise, in degrees.
    pub angle: f32,
    /// The part of the picture that shows: left, top, right, bottom as fractions of it.
    pub crop: [f32; 4],
}

impl Shape {
    pub fn new(rect: [f32; 4]) -> Shape {
        let [a, b, c, d] = rect;
        Shape { center: ((a + c) / 2.0, (b + d) / 2.0), size: (c - a, d - b), angle: 0.0, crop: [0.0, 0.0, 1.0, 1.0] }
    }

    /// Maps from the middle of the shape, before turning, to the page.
    fn transform(&self) -> Transform {
        Transform::from_rotate(self.angle).post_translate(self.center.0, self.center.1)
    }

    /// The corners on the page, clockwise from what is the top left before turning.
    pub fn corners(&self) -> [(f32, f32); 4] {
        let (w, h) = (self.size.0 / 2.0, self.size.1 / 2.0);
        [(-w, -h), (w, -h), (w, h), (-w, h)].map(|p| apply(self.transform(), p))
    }

    /// A point on the page as seen from the middle of the shape, before turning.
    pub fn to_local(&self, p: (f32, f32)) -> (f32, f32) {
        apply(self.transform().invert().unwrap_or_default(), p)
    }

    /// The other way around.
    pub fn to_page(&self, p: (f32, f32)) -> (f32, f32) {
        apply(self.transform(), p)
    }

    pub fn contains(&self, p: (f32, f32)) -> bool {
        let (x, y) = self.to_local(p);
        x.abs() <= self.size.0 / 2.0 && y.abs() <= self.size.1 / 2.0
    }

    /// Whether a point is on it, or not further away than `reach`.
    pub(crate) fn is_near(&self, p: (f32, f32), reach: f32) -> bool {
        let (x, y) = self.to_local(p);
        x.abs() <= self.size.0 / 2.0 + reach && y.abs() <= self.size.1 / 2.0 + reach
    }

    fn is_valid(&self) -> bool {
        let numbers = [self.center.0, self.center.1, self.angle, self.size.0, self.size.1];
        let [a, b, c, d] = self.crop;
        numbers.iter().all(|v| v.is_finite() && v.abs() < 1e6)
            && self.size.0 > 0.01
            && self.size.1 > 0.01
            && 0.0 <= a && a < c && c <= 1.0
            && 0.0 <= b && b < d && d <= 1.0
    }
}

/// Something added to a page.
#[derive(Clone, Debug, PartialEq)]
pub struct Annotation {
    /// Its place among those of the page. Stays the same until something is removed.
    pub id: usize,
    pub kind: Kind,
    /// Everything it covers.
    pub rect: [f32; 4],
    /// The parts of a highlight, one for each line.
    pub parts: Vec<[f32; 4]>,
    /// The corners of those, clockwise, which fit text at any angle.
    pub quads: Vec<[(f32, f32); 4]>,
    pub shape: Shape,
    /// The comment, or what a text box says.
    pub text: String,
    pub author: String,
    pub color: Rgb,
    pub text_size: f32,
    /// Whether a text box is as wide as its text, up to the edge of the page, rather than of a fixed width.
    pub grows: bool,
    /// Of a text box: where each face begins, as bytes of the text. Before the first it is the plain one.
    pub faces: Vec<(usize, Face)>,
    /// The lines of a drawing, and how wide they are.
    pub strokes: Arc<Vec<Vec<(f32, f32)>>>,
    pub width: f32,
    /// From 0 for invisible to 1.
    pub opacity: f32,
    /// Whether it only tints what is below, as highlights do. Drawn without the page, it would cover that.
    pub tints: bool,
    /// Inside of a figure, and how opaque that is. `opacity` is only for its line.
    pub fill: Option<Rgb>,
    pub fill_opacity: f32,
    /// The radius of the corners of a box.
    pub round: f32,
    /// How the lines of a figure are, and what a line begins and ends with.
    pub dash: Dash,
    pub ends: [End; 2],
    /// The file asks not to change it.
    pub locked: bool,
    /// The file asks not to change what it says.
    pub fixed_text: bool,
}

impl Annotation {
    pub fn contains(&self, (x, y): (f32, f32)) -> bool {
        let inside = |r: &[f32; 4]| x >= r[0] && x <= r[2] && y >= r[1] && y <= r[3];
        match self.kind {
            Kind::Mark(_) if !self.quads.is_empty() => self.quads.iter().any(|q| {
                // It is on the same side of all four of them.
                let side = |i: usize| (q[(i + 1) % 4].0 - q[i].0) * (y - q[i].1) - (q[(i + 1) % 4].1 - q[i].1) * (x - q[i].0);
                (0..4).all(|i| side(i) >= -0.01) || (0..4).all(|i| side(i) <= 0.01)
            }),
            Kind::Text | Kind::Picture => self.shape.contains((x, y)),
            // Between its lines, what is below can be reached.
            Kind::Drawing if !self.strokes.is_empty() => {
                let reach = self.width / 2.0 + 4.0;
                let near = |a: (f32, f32), b: (f32, f32)| {
                    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                    let along = (((x - a.0) * dx + (y - a.1) * dy) / (dx * dx + dy * dy).max(1e-6)).clamp(0.0, 1.0);
                    (a.0 + along * dx - x).hypot(a.1 + along * dy - y) <= reach
                };
                let on = |s: &Vec<(f32, f32)>| s.first().is_some_and(|p| near(*p, *p)) || s.windows(2).any(|p| near(p[0], p[1]));
                inside(&[self.rect[0] - 4.0, self.rect[1] - 4.0, self.rect[2] + 4.0, self.rect[3] + 4.0]) && self.strokes.iter().any(on)
            }
            Kind::Figure(figure) => {
                let (px, py) = self.shape.to_local((x, y));
                let w = self.shape.size.0 / 2.0;
                if figure.is_line() {
                    return px.abs() <= w + 3.0 && py.abs() <= (self.width / 2.0).max(1.0) + 4.0;
                }
                let deep = self.depth((x, y));
                // Without a filling, what is inside of it can be reached.
                deep >= -3.0 && (self.fill.is_some() || deep <= self.width + 3.0)
            }
            _ => inside(&self.rect),
        }
    }

    /// How far inside of the edge of a figure a point is, about. Outside it is less than 0.
    fn depth(&self, at: (f32, f32)) -> f32 {
        let (px, py) = self.shape.to_local(at);
        let (w, h) = (self.shape.size.0 / 2.0, self.shape.size.1 / 2.0);
        match self.kind {
            Kind::Figure(Figure::Triangle) => {
                // Below both of its sloping sides, and above the lowest one.
                let slope = (w * (py + h) / (2.0 * h.max(0.01)) - px.abs()) * h / w.hypot(2.0 * h).max(0.01) * 2.0;
                slope.min(h - py)
            }
            Kind::Figure(Figure::Oval) => (1.0 - (px / w.max(0.01)).hypot(py / h.max(0.01))) * w.min(h),
            _ => {
                // The line goes around a circle at each corner.
                let round = self.round.max(0.0).min(w).min(h);
                let (x, y) = (px.abs() - (w - round), py.abs() - (h - round));
                round - x.max(0.0).hypot(y.max(0.0)) - x.max(y).min(0.0)
            }
        }
    }

    /// Whether a point is inside of a figure that goes around something, also of one without a filling.
    pub fn surrounds(&self, at: (f32, f32)) -> bool {
        matches!(self.kind, Kind::Figure(f) if !f.is_line()) && self.depth(at) >= 0.0
    }
}

/// The fonts for text boxes, which every PDF viewer has.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Family {
    #[default]
    Sans,
    Serif,
    Mono,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Face {
    pub family: Family,
    pub bold: bool,
    pub italic: bool,
    /// Instead of the colour of the text box.
    pub color: Option<Rgb>,
}

impl Face {
    /// How many fonts there are.
    const COUNT: usize = 12;

    /// The font and the colour as one number, for the file.
    fn code(self) -> i64 {
        let color = self.color.map_or(0, |[r, g, b]| 1 << 24 | (r as i64) << 16 | (g as i64) << 8 | b as i64);
        color << 4 | self.number() as i64
    }

    fn from_code(n: i64) -> Face {
        let color = (n >> 4 & 1 << 24 != 0).then(|| [n >> 20, n >> 12, n >> 4].map(|v| v as u8));
        Face { color, ..Face::from_number((n & 15) as usize) }
    }

    fn number(self) -> usize {
        self.family as usize * 4 + self.bold as usize * 2 + self.italic as usize
    }

    fn from_number(n: usize) -> Face {
        let family = [Family::Sans, Family::Serif, Family::Mono][(n / 4).min(2)];
        Face { family, bold: n & 2 != 0, italic: n & 1 != 0, color: None }
    }

    /// The name of the standard font.
    fn font(self) -> &'static str {
        const NAMES: [&str; Face::COUNT] = [
            "Helvetica", "Helvetica-Oblique", "Helvetica-Bold", "Helvetica-BoldOblique",
            "Times-Roman", "Times-Italic", "Times-Bold", "Times-BoldItalic",
            "Courier", "Courier-Oblique", "Courier-Bold", "Courier-BoldOblique",
        ];
        NAMES[self.number()]
    }

    /// The face of the character at a place in a text.
    pub fn at(faces: &[(usize, Face)], place: usize) -> Face {
        faces.iter().rfind(|f| f.0 <= place).map_or(Face::default(), |f| f.1)
    }

    /// Without what says nothing: faces that begin where another does, or are the same as before, or are past the end.
    pub fn tidy(faces: &[(usize, Face)], length: usize) -> Vec<(usize, Face)> {
        let mut out: Vec<(usize, Face)> = vec![];
        for (at, face) in faces.iter().filter(|f| f.0 < length) {
            if out.last().is_some_and(|l| l.0 == *at) {
                out.pop();
            }
            if out.last().map_or(Face::default(), |l| l.1) != *face {
                out.push((*at, *face));
            }
        }
        out
    }

    /// With another face for a part of the text.
    pub fn set(faces: &[(usize, Face)], part: std::ops::Range<usize>, length: usize, change: impl Fn(Face) -> Face) -> Vec<(usize, Face)> {
        let mut out: Vec<(usize, Face)> = faces.iter().copied().filter(|f| f.0 < part.start).collect();
        out.push((part.start, change(Face::at(faces, part.start))));
        out.extend(faces.iter().filter(|f| f.0 > part.start && f.0 < part.end).map(|f| (f.0, change(f.1))));
        out.push((part.end, Face::at(faces, part.end)));
        out.extend(faces.iter().filter(|f| f.0 > part.end));
        Face::tidy(&out, length)
    }
}

/// What can be added to a page.
pub enum New<'a> {
    /// `turn` is which way the text runs, as `PageText::turn` says.
    Mark { mark: Mark, parts: &'a [[f32; 4]], turn: u8, color: Rgb },
    /// The same for text at any angle, with corners as `PageText::quads` gives them.
    MarkQuads { mark: Mark, quads: &'a [[(f32, f32); 4]], color: Rgb },
    Comment { at: (f32, f32), text: &'a str, color: Rgb },
    /// The height is what the text needs, whatever the shape says.
    Text { shape: Shape, text: &'a str, faces: &'a [(usize, Face)], size: f32, color: Rgb, grows: bool },
    Drawing { strokes: &'a [Vec<(f32, f32)>], width: f32, color: Rgb },
    /// The same, but what is below shows through as with a highlight.
    Marker { strokes: &'a [Vec<(f32, f32)>], width: f32, color: Rgb },
    Picture { shape: Shape, picture: &'a Picture },
    /// `scale` is how large it is compared to `Document::stamp_size`. From then on it is like a picture.
    Stamp { stamp: RubberStamp<'a>, center: (f32, f32), scale: f32 },
    /// Without a line if that has no width.
    Figure { figure: Figure, shape: Shape, width: f32, color: Rgb, fill: Option<Rgb>, fill_opacity: f32, round: f32, dash: Dash, ends: [End; 2] },
}

/// A word in a frame, such as "Approved", with who and when below it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct RubberStamp<'a> {
    pub name: &'a str,
    /// Can be empty.
    pub details: &'a str,
    pub color: Rgb,
}

pub enum Change<'a> {
    /// What a comment or text box says. All of a text box gets the face that it starts with.
    Text(&'a str),
    /// What a text box says, and where each face begins.
    Styled(&'a str, &'a [(usize, Face)]),
    TextSize(f32),
    /// Whether a text box is as wide as its text.
    Grows(bool),
    /// Of the lines of a drawing or figure.
    Width(f32),
    /// Inside of a figure.
    Fill(Option<Rgb>),
    /// The same as `Opacity` for the inside of a figure.
    FillOpacity(f32),
    /// The radius of the corners of a box.
    Round(f32),
    /// How the lines of a figure are.
    Dash(Dash),
    /// What a line begins and ends with.
    Ends([End; 2]),
    Color(Rgb),
    /// From 0 for invisible to 1. Of a figure, that is only its line.
    Opacity(f32),
    /// Moves anything.
    Move(f32, f32),
    /// Moves, turns, resizes and crops text boxes, pictures and drawings, as far as each can.
    Shape(Shape),
}

/// Where something goes among what lies on top of each other.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Stack {
    Front,
    /// Above the next thing that covers a part of it.
    Forward,
    /// Below the next thing that it covers a part of.
    Backward,
    Back,
}

/// A picture, ready to go into a document.
pub struct Picture {
    pub width: u32,
    pub height: u32,
    dict: Dict,
    data: Vec<u8>,
    /// Transparency, if there is any.
    mask: Option<Vec<u8>>,
    /// How to turn or mirror it, as a matrix for the unit square.
    turn: Option<[i8; 6]>,
}

pub(crate) fn name(text: &str) -> Object {
    Object::Name(text.into())
}

pub(crate) fn numbers(values: impl IntoIterator<Item = f32>) -> Object {
    // Three decimals are plenty for points, and keep files small.
    Object::Array(Arc::new(values.into_iter().map(|v| Object::Real((v as f64 * 1000.0).round() / 1000.0)).collect()))
}

pub(crate) fn dict<const N: usize>(entries: [(&str, Object); N]) -> Dict {
    Dict(entries.into_iter().map(|(k, v)| (k.into(), v)).collect())
}

fn stream(mut dict: Dict, data: Vec<u8>) -> Object {
    dict.0.insert("Length".into(), Object::Int(data.len() as i64));
    Object::Stream(Arc::new(Stream { dict, data: Data::Owned(data.into()) }))
}

pub(crate) fn compressed(mut dict: Dict, data: &[u8]) -> Object {
    dict.0.insert("Filter".into(), name("FlateDecode"));
    stream(dict, miniz_oxide::deflate::compress_to_vec_zlib(data, 6))
}

pub(crate) fn string(text: &str) -> Object {
    if text.bytes().all(|b| (32..127).contains(&b) || b == b'\n') {
        return Object::Str(text.as_bytes().into());
    }
    Object::Str([0xFE, 0xFF].into_iter().chain(text.encode_utf16().flat_map(u16::to_be_bytes)).collect())
}

pub(crate) fn apply(t: Transform, (x, y): (f32, f32)) -> (f32, f32) {
    let mut p = Point::from_xy(x, y);
    t.map_point(&mut p);
    (p.x, p.y)
}

fn can_draw(strokes: &[Vec<(f32, f32)>], width: f32) -> bool {
    width.is_finite() && strokes.iter().any(|s| !s.is_empty()) && strokes.iter().flatten().all(is_finite)
}

fn is_finite(p: &(f32, f32)) -> bool {
    p.0.abs() < 1e6 && p.1.abs() < 1e6
}

pub(crate) fn bounds(points: impl IntoIterator<Item = (f32, f32)>) -> [f32; 4] {
    points.into_iter().fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |r, (x, y)| [r[0].min(x), r[1].min(y), r[2].max(x), r[3].max(y)])
}

pub(crate) fn corners([a, b, c, d]: [f32; 4]) -> [(f32, f32); 4] {
    [(a, b), (c, b), (a, d), (c, d)]
}

pub(crate) fn fraction(color: Rgb) -> [f32; 3] {
    color.map(|v| v as f32 / 255.0)
}

/// One row filter after the other, whichever makes the smallest numbers, as PNG encoders do.
fn predict(data: &[u8], row: usize, step: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + data.len() / row.max(1));
    let blank = vec![0; row];
    let mut above = &blank[..];
    for line in data.chunks_exact(row) {
        let left = |i: usize| if i >= step { line[i - step] } else { 0 };
        let sub: Vec<u8> = (0..row).map(|i| line[i].wrapping_sub(left(i))).collect();
        let up: Vec<u8> = (0..row).map(|i| line[i].wrapping_sub(above[i])).collect();
        let cost = |v: &[u8]| v.iter().map(|b| (*b as i8).unsigned_abs() as u64).sum::<u64>();
        let (tag, best) = if cost(&up) <= cost(&sub) { (2, up) } else { (1, sub) };
        out.push(tag);
        out.extend(best);
        above = line;
    }
    out
}

impl Picture {
    fn base(width: u32, height: u32, space: &str) -> Dict {
        dict([
            ("Type", name("XObject")),
            ("Subtype", name("Image")),
            ("Width", Object::Int(width as i64)),
            ("Height", Object::Int(height as i64)),
            ("BitsPerComponent", Object::Int(8)),
            ("ColorSpace", name(space)),
        ])
    }

    /// From rows of red, green, blue and opacity.
    pub fn from_rgba(width: u32, height: u32, rgba: &[u8]) -> Option<Picture> {
        if width == 0 || height == 0 || rgba.len() != width as usize * height as usize * 4 {
            return None;
        }
        let pack = |data: Vec<u8>, channels: usize| {
            miniz_oxide::deflate::compress_to_vec_zlib(&predict(&data, width as usize * channels, channels), 6)
        };
        let gray = rgba.chunks_exact(4).all(|p| p[0] == p[1] && p[1] == p[2]);
        let channels = if gray { 1 } else { 3 };
        let mut dict = Self::base(width, height, if gray { "DeviceGray" } else { "DeviceRGB" });
        dict.0.insert("Filter".into(), name("FlateDecode"));
        dict.0.insert("DecodeParms".into(), Self::predictor(width, channels));
        let data = pack(rgba.chunks_exact(4).flat_map(|p| &p[..channels]).copied().collect(), channels);
        let mask = rgba.chunks_exact(4).any(|p| p[3] != 255).then(|| pack(rgba.chunks_exact(4).map(|p| p[3]).collect(), 1));
        Some(Picture { width, height, dict, data, mask, turn: None })
    }

    fn predictor(width: u32, channels: usize) -> Object {
        let entries = [("Predictor", 15), ("Colors", channels as i64), ("BitsPerComponent", 8), ("Columns", width as i64)];
        Object::Dict(Arc::new(dict(entries.map(|(k, v)| (k, Object::Int(v))))))
    }

    /// Takes a JPEG file as it is, without losing quality. Only for grey and ordinary colour ones.
    pub fn from_jpeg(data: Vec<u8>) -> Option<Picture> {
        let mut decoder = zune_jpeg::JpegDecoder::new(zune_core::bytestream::ZCursor::new(&data));
        decoder.decode_headers().ok()?;
        let info = decoder.info()?;
        let space = match info.components {
            1 => "DeviceGray",
            3 => "DeviceRGB",
            _ => return None,
        };
        let (width, height) = (info.width as u32, info.height as u32);
        let mut dict = Self::base(width, height, space);
        dict.0.insert("Filter".into(), name("DCTDecode"));
        Some(Picture { width, height, dict, data, mask: None, turn: None })
    }

    /// Turns it as the orientation in a photo says, a number from 1 to 8.
    pub fn oriented(mut self, orientation: u8) -> Picture {
        self.turn = match orientation {
            2 => Some([-1, 0, 0, 1, 1, 0]),
            3 => Some([-1, 0, 0, -1, 1, 1]),
            4 => Some([1, 0, 0, -1, 0, 1]),
            5 => Some([0, -1, -1, 0, 1, 1]),
            6 => Some([0, -1, 1, 0, 0, 1]),
            7 => Some([0, 1, 1, 0, 0, 0]),
            8 => Some([0, 1, -1, 0, 1, 0]),
            _ => None,
        };
        if (5..=8).contains(&orientation) {
            (self.width, self.height) = (self.height, self.width);
        }
        self
    }
}

/// Collects the objects of a new version.
struct Edit<'a> {
    document: &'a Document,
    page: &'a Page,
    /// As it is displayed.
    page_size: (f32, f32),
    /// The page's own number.
    num: u32,
    /// From page space to the displayed page.
    shown: Transform,
    annotations: Vec<Object>,
    changes: Vec<(u32, Object)>,
}

impl<'a> Edit<'a> {
    fn new(document: &'a Document, index: usize) -> Result<Edit<'a>, Error> {
        let page = document.page(index)?;
        let num = page.num.ok_or_else(|| Error("this page is stored in a way that can't be edited".into()))?;
        // Other programs read them as signed numbers.
        if document.file.next_number() > i32::MAX as u32 - 1000 {
            return Err(Error("the file has no numbers left for new objects".into()));
        }
        let annotations = document.file.get(&page.dict, "Annots").array().unwrap_or_default().to_vec();
        Ok(Edit { document, page, page_size: document.page_size(index), num, shown: page_transform(page, 1.0), annotations, changes: vec![] })
    }

    fn add(&mut self, object: Object) -> Object {
        let num = self.document.file.fresh_number();
        self.changes.push((num, object));
        Object::Ref(num, 0)
    }

    /// The version with these changes. The page is always replaced, which is how others notice that it changed.
    fn done(mut self) -> Document {
        let mut page = (*self.page.dict).clone();
        if self.annotations.is_empty() {
            page.0.remove("Annots");
        } else {
            page.0.insert("Annots".into(), Object::Array(self.annotations.into()));
        }
        self.changes.push((self.num, Object::Dict(page.into())));
        self.document.with(self.changes)
    }

    fn to_page(&self, p: (f32, f32)) -> (f32, f32) {
        apply(self.shown.invert().unwrap_or_default(), p)
    }

    /// Puts an annotation back in its place, or at the end.
    fn put(&mut self, id: Option<usize>, annotation: Dict) -> usize {
        let object = Object::Dict(annotation.into());
        match id {
            Some(id) => {
                // It keeps its number, which replies and pop-ups refer to.
                if let Object::Ref(num, _) = self.annotations[id]
                    && !self.is_shared(num)
                {
                    self.changes.push((num, object));
                } else {
                    self.annotations[id] = self.add(object);
                }
                id
            }
            None => {
                let new = self.add(object);
                self.annotations.push(new);
                self.annotations.len() - 1
            }
        }
    }

    /// Whether an annotation is on another page too, which must not change.
    fn is_shared(&self, num: u32) -> bool {
        let file = &self.document.file;
        let has = |page: &Page| {
            let list = file.get(&page.dict, "Annots");
            list.array().unwrap_or_default().iter().any(|a| matches!(a, Object::Ref(n, _) if *n == num))
        };
        file.pages.iter().any(|p| p.num != Some(self.num) && has(p))
    }

    fn base(&self, subtype: &str, color: Rgb) -> Dict {
        let mut base = dict([
            ("Type", name("Annot")),
            ("Subtype", name(subtype)),
            // Printed too.
            ("F", Object::Int(4)),
            ("C", numbers(fraction(color))),
        ]);
        base.0.insert("P".into(), Object::Ref(self.num, self.document.file.generation(self.num)));
        base
    }

    fn set_appearance(&mut self, annotation: &mut Dict, form: Object, rect: [f32; 4]) {
        let form = self.add(form);
        annotation.0.insert("AP".into(), Object::Dict(Arc::new(dict([("N", form)]))));
        annotation.0.insert("Rect".into(), numbers(rect));
        annotation.0.remove("AS");
    }

    /// An appearance drawn right on the page.
    /// Makes what is drawn as see-through as the annotation is, and blends it as that says.
    fn with_state(&self, annotation: &Dict, content: &str, mut resources: Dict) -> (String, Dict) {
        let file = &self.document.file;
        let (line, fill) = opacities(file, annotation);
        let multiply = file.get(annotation, "BM").name() == Some("Multiply");
        if resources.has("ExtGState") || line.min(fill) >= 1.0 && !multiply {
            return (content.into(), resources);
        }
        let mut state = Dict::default();
        if line.min(fill) < 1.0 {
            state.0.extend([("CA".into(), Object::Real(line)), ("ca".into(), Object::Real(fill))]);
        }
        if multiply {
            state.0.insert("BM".into(), name("Multiply"));
        }
        resources.0.insert("ExtGState".into(), Object::Dict(Arc::new(dict([("G", Object::Dict(state.into()))]))));
        (format!("/G gs {content}"), resources)
    }

    fn draw_flat(&mut self, annotation: &mut Dict, content: &str, resources: Dict, rect: [f32; 4]) {
        let (content, resources) = self.with_state(annotation, content, resources);
        let form = dict([
            ("Type", name("XObject")),
            ("Subtype", name("Form")),
            ("BBox", numbers(rect)),
            ("Resources", Object::Dict(resources.into())),
        ]);
        self.set_appearance(annotation, compressed(form, content.as_bytes()), rect);
    }

    /// An appearance in a box that can be turned. In it, the origin is the bottom left before cropping, and `full` its size.
    fn draw_box(&mut self, annotation: &mut Dict, content: &str, resources: Dict, shape: &Shape, extra: Vec<(&str, Object)>) {
        let (content, resources) = self.with_state(annotation, content, resources);
        let [l, t, r, b] = shape.crop;
        let full = (shape.size.0 / (r - l), shape.size.1 / (b - t));
        let bbox = [l * full.0, (1.0 - b) * full.1, r * full.0, (1.0 - t) * full.1];
        let (sin, cos) = (self.page.rotate as f32 - shape.angle).to_radians().sin_cos();
        let mut form = dict([
            ("Type", name("XObject")),
            ("Subtype", name("Form")),
            ("BBox", numbers(bbox)),
            ("Matrix", Object::Array(Arc::new([cos, sin, -sin, cos, 0.0, 0.0].map(|v| Object::Real((v as f64 * 1e6).round() / 1e6)).to_vec()))),
            ("Resources", Object::Dict(resources.into())),
            ("PdfrondFull", numbers([full.0, full.1])),
        ]);
        form.0.extend(extra.into_iter().map(|(k, v)| (k.into(), v)));
        let rect = bounds(shape.corners().map(|p| self.to_page(p)));
        self.set_appearance(annotation, compressed(form, content.as_bytes()), rect);
    }

    /// `turn` is which way the text runs, in quarter turns clockwise.
    fn mark(&mut self, annotation: &mut Dict, mark: Mark, parts: &[[f32; 4]], turn: u8, color: Rgb) {
        let mut quads = vec![];
        for part in parts {
            // The corners as the text sees them.
            let [a, b, c, d] = corners(*part);
            let quad = match turn % 4 {
                1 => [b, d, a, c],
                2 => [d, c, b, a],
                3 => [c, a, d, b],
                _ => [a, b, c, d],
            };
            quads.push(quad.map(|p| self.to_page(p)));
        }
        self.mark_quads(annotation, mark, &quads, color);
    }

    /// The corners are the top left, top right, bottom left and bottom right as the text sees them, on the page itself.
    fn mark_quads(&mut self, annotation: &mut Dict, mark: Mark, quads: &[[(f32, f32); 4]], color: Rgb) {
        let wavy = self.document.file.get(annotation, "Subtype").name() == Some("Squiggly");
        let mut content = String::new();
        let [r, g, b] = fraction(color);
        let _ = writeln!(content, "/G gs {r:.3} {g:.3} {b:.3} rg {r:.3} {g:.3} {b:.3} RG");
        for [tl, tr, bl, br] in quads.iter().copied() {
            let height = (bl.0 - tl.0).hypot(bl.1 - tl.1);
            let at = |v: f32| [(tl, bl), (tr, br)].map(|(t, b)| (t.0 + (b.0 - t.0) * v, t.1 + (b.1 - t.1) * v));
            let mut line = |v: f32| {
                let [a, b] = at(v);
                let _ = writeln!(content, "{:.3} w {:.3} {:.3} m {:.3} {:.3} l S", (height / 14.0).max(0.5), a.0, a.1, b.0, b.1);
            };
            match mark {
                Mark::Underline if wavy => {
                    let [from, to] = [at(0.88), at(0.98)];
                    let steps = (2.0 * (tr.0 - tl.0).hypot(tr.1 - tl.1) / height.max(1.0) * 3.0).clamp(2.0, 1000.0) as usize;
                    let _ = write!(content, "{:.3} w ", (height / 20.0).max(0.4));
                    for i in 0..=steps {
                        let ([a, b], v) = (if i % 2 == 0 { from } else { to }, i as f32 / steps as f32);
                        let operator = if i == 0 { "m" } else { "l" };
                        let _ = write!(content, "{:.3} {:.3} {operator} ", a.0 + (b.0 - a.0) * v, a.1 + (b.1 - a.1) * v);
                    }
                    content.push_str("S\n");
                }
                Mark::Underline => line(0.93),
                Mark::StrikeOut => line(0.56),
                Mark::Highlight => {
                    let _ = writeln!(
                        content,
                        "{:.3} {:.3} m {:.3} {:.3} l {:.3} {:.3} l {:.3} {:.3} l h",
                        tl.0, tl.1, tr.0, tr.1, br.0, br.1, bl.0, bl.1
                    );
                }
            }
        }
        if mark == Mark::Highlight {
            // All at once, as it would be darker where two of them overlap.
            content.push_str("f\n");
        }
        let rect = bounds(quads.iter().flatten().copied());
        annotation.0.insert("QuadPoints".into(), numbers(quads.iter().flatten().flat_map(|p| [p.0, p.1])));
        // Text stays black under the colour.
        let blend = if mark == Mark::Highlight { "Multiply" } else { "Normal" };
        let mut state = dict([("BM", name(blend))]);
        if let Some(v) = self.document.file.get(annotation, "CA").num().filter(|v| (0.0..1.0).contains(v)) {
            state.0.extend([("CA".into(), Object::Real(v)), ("ca".into(), Object::Real(v))]);
        }
        let state = dict([("G", Object::Dict(state.into()))]);
        self.draw_flat(annotation, &content, dict([("ExtGState", Object::Dict(state.into()))]), rect);
    }

    fn comment_icon(&mut self, annotation: &mut Dict, at: (f32, f32), color: Rgb) {
        let [r, g, b] = fraction(color);
        // A speech bubble with three lines.
        let content = format!(
            "{r:.3} {g:.3} {b:.3} rg 0.25 G 0.8 w 1 j 1 J
             4 18.5 m 16 18.5 l 17.4 18.5 18.5 17.4 18.5 16 c 18.5 8.5 l 18.5 7.1 17.4 6 16 6 c 9.5 6 l 5.5 2 l 5.5 6 l
             4 6 l 2.6 6 1.5 7.1 1.5 8.5 c 1.5 16 l 1.5 17.4 2.6 18.5 4 18.5 c b
             5.5 15 m 14.5 15 l 5.5 12.2 m 14.5 12.2 l 5.5 9.4 m 11 9.4 l S"
        );
        let (content, resources) = self.with_state(annotation, &content, Dict::default());
        let form = dict([
            ("Type", name("XObject")),
            ("Subtype", name("Form")),
            ("BBox", numbers([0.0, 0.0, ICON, ICON])),
            ("Resources", Object::Dict(resources.into())),
        ]);
        // Viewers hang it from its top left corner, upright however the page is turned.
        let (x, y) = self.to_page(at);
        self.set_appearance(annotation, compressed(form, content.as_bytes()), [x, y - ICON, x + ICON, y]);
    }

    fn drawing(&mut self, annotation: &mut Dict, strokes: &[Vec<(f32, f32)>], width: f32, color: Rgb) {
        let strokes: Vec<Vec<(f32, f32)>> = strokes.iter().map(|s| s.iter().map(|p| self.to_page(*p)).collect()).collect();
        let [r, g, b] = fraction(color);
        let mut content = format!("{r:.3} {g:.3} {b:.3} RG {width:.3} w 1 J 1 j\n");
        let mut style = self.document.file.get(annotation, "BS").dict().cloned().unwrap_or_default();
        if self.document.file.get(&style, "S").name() == Some("D") {
            let dashes = self.document.file.numbers(style.raw("D"));
            let dashes = if dashes.iter().any(|d| *d > 0.0) && dashes.iter().all(|d| *d >= 0.0) { dashes } else { vec![3.0] };
            let dashes: Vec<String> = dashes.iter().map(|d| format!("{d:.3}")).collect();
            let _ = writeln!(content, "[{}] 0 d", dashes.join(" "));
        }
        let outer = bounds(strokes.iter().flatten().copied());
        for stroke in &strokes {
            let at = |i: isize| stroke[i.clamp(0, stroke.len() as isize - 1) as usize];
            let Some(first) = stroke.first() else { continue };
            if stroke.len() == 1 {
                // Not every program draws lines without length.
                let (x, y, h) = (first.0, first.1, width / 2.0);
                let k = h * 0.5523;
                let _ = writeln!(content, "{r:.3} {g:.3} {b:.3} rg {:.3} {y:.3} m", x + h);
                for (dx, dy) in [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)] {
                    // A quarter from this side to the next.
                    let (ex, ey) = (-dy, dx);
                    let _ = writeln!(
                        content,
                        "{:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c",
                        x + dx * h + ex * k, y + dy * h + ey * k, x + ex * h + dx * k, y + ey * h + dy * k, x + ex * h, y + ey * h
                    );
                }
                content.push_str("f\n");
                continue;
            }
            let _ = writeln!(content, "{:.3} {:.3} m", first.0, first.1);
            // A smooth curve through all points. It does not go further out than they do, or its frame would cut it off.
            let within = |p: (f32, f32)| (p.0.clamp(outer[0], outer[2]), p.1.clamp(outer[1], outer[3]));
            for i in 0..stroke.len() as isize - 1 {
                let (p0, p1, p2, p3) = (at(i - 1), at(i), at(i + 1), at(i + 2));
                let a = within((p1.0 + (p2.0 - p0.0) / 6.0, p1.1 + (p2.1 - p0.1) / 6.0));
                let b = within((p2.0 - (p3.0 - p1.0) / 6.0, p2.1 - (p3.1 - p1.1) / 6.0));
                let _ = writeln!(content, "{:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c", a.0, a.1, b.0, b.1, p2.0, p2.1);
            }
            content.push_str("S\n");
        }
        let [a, b, c, d] = outer;
        let list = strokes.iter().map(|s| numbers(s.iter().flat_map(|p| [p.0, p.1]))).collect::<Vec<_>>();
        annotation.0.insert("InkList".into(), Object::Array(list.into()));
        style.0.insert("W".into(), Object::Real(width as f64));
        annotation.0.insert("BS".into(), Object::Dict(style.into()));
        self.draw_flat(annotation, &content, Dict::default(), [a - width, b - width, c + width, d + width]);
    }

    /// The shape for a text box that is as wide as its text. The side where lines begin stays where it is.
    fn grown(&self, annotation: &Dict, mut shape: Shape, text: &str, faces: &[(usize, Face)], size: f32) -> Shape {
        let widest = lay_out_faces(self.document, faces, text, size, f32::MAX);
        let widest = widest.iter().map(|l| l.iter().map(Run::width).sum::<f32>()).fold(0.0, f32::max);
        // From the left, or from the right for text that is read from there.
        let way = if self.document.text_align(annotation, text) > 0.9 { -1.0 } else { 1.0 };
        let side = -way * shape.size.0 / 2.0;
        let start = shape.to_page((side, 0.0));
        let ahead = shape.to_page((side + way, 0.0));
        let (dx, dy) = (ahead.0 - start.0, ahead.1 - start.1);
        // How far it is from there to the edge of the page.
        let (w, h) = (self.page_size.0, self.page_size.1);
        let reach = |from: f32, by: f32, whole: f32| match by {
            by if by > 1e-3 => (whole - from) / by,
            by if by < -1e-3 => -from / by,
            _ => f32::MAX,
        };
        let room = reach(start.0, dx, w).min(reach(start.1, dy, h));
        // A little more, so that rounding does not break the line, and for the cursor.
        let width = (widest + 2.0 * PADDING + 1.0).min(room).max(2.0 * PADDING + size);
        shape.center = (start.0 + dx * width / 2.0, start.1 + dy * width / 2.0);
        shape.size.0 = width;
        shape
    }

    fn text(&mut self, annotation: &mut Dict, shape: Shape, text: &str, faces: &[(usize, Face)], size: f32, color: Rgb) {
        let faces = Face::tidy(faces, text.len());
        let looks = looks(&faces);
        let shape = if annotation.has(GROWS) { self.grown(annotation, shape, text, &faces, size) } else { shape };
        let lines = lay_out_faces(self.document, &faces, text, size, shape.size.0 - 2.0 * PADDING);
        // One with a background does not shrink around the text.
        let high = 2.0 * PADDING + lines.len() as f32 * size * LINE;
        let filled = annotation.has("C") && shape.size.1 > high;
        let shape = if filled { shape } else { with_height(shape, lines.len(), size) };
        let [r, g, b] = fraction(color);
        let file = &self.document.file;
        let mut content = String::new();
        let background: Vec<f32> = file.numbers(annotation.raw("C")).iter().map(|v| *v as f32).collect();
        let operator = match background.len() {
            1 => "g",
            3 => "rg",
            4 => "k",
            _ => "",
        };
        if !operator.is_empty() {
            background.iter().for_each(|v| {
                let _ = write!(content, "{v:.3} ");
            });
            let _ = writeln!(content, "{operator} 0 0 {:.3} {:.3} re f", shape.size.0, shape.size.1);
        }
        let border = file.get(annotation, "BS").dict().and_then(|s| file.get(s, "W").num()).unwrap_or(0.0) as f32;
        let border = if border < shape.size.0.min(shape.size.1) / 2.0 { border.max(0.0) } else { 0.0 };
        let edge = self.document.border_color(annotation).unwrap_or(color);
        let [er, eg, eb] = fraction(edge);
        if border > 0.0 {
            let (w, h) = (shape.size.0 - border, shape.size.1 - border);
            let _ = writeln!(content, "{er:.3} {eg:.3} {eb:.3} RG {border:.3} w {0:.3} {0:.3} {w:.3} {h:.3} re S", border / 2.0);
        }
        let _ = writeln!(content, "{r:.3} {g:.3} {b:.3} rg");
        let align = self.document.text_align(annotation, text);
        // The plain one also goes into the appearance string.
        let mut painted = color;
        let mut paint = |content: &mut String, face: Face| {
            let wanted = face.color.unwrap_or(color);
            if wanted != painted {
                let [r, g, b] = fraction(wanted);
                let _ = writeln!(content, "{r:.3} {g:.3} {b:.3} rg");
                painted = wanted;
            }
        };
        let mut used = [false; Face::COUNT];
        used[0] = true;
        for (i, line) in lines.iter().enumerate() {
            let base = shape.size.1 - PADDING - size * (LINE * i as f32 + 0.93);
            let long: f32 = line.iter().map(Run::width).sum();
            let mut x = PADDING + (shape.size.0 - 2.0 * PADDING - long).max(0.0) * align;
            for run in line {
                match run {
                    Run::Text(bytes, width, look) => {
                        let face = looks[*look].number();
                        used[face] = true;
                        paint(&mut content, looks[*look]);
                        let _ = write!(content, "BT /{} {size:.3} Tf {x:.3} {base:.3} Td <", resource(face));
                        bytes.iter().for_each(|b| {
                            let _ = write!(content, "{b:02X}");
                        });
                        content.push_str("> Tj ET\n");
                        x += width;
                    }
                    Run::Outline(path, width, look) => {
                        paint(&mut content, looks[*look]);
                        draw_outline(&mut content, path, size / 1000.0, x, base);
                        x += width;
                    }
                }
            }
        }
        let mut fonts = Dict::default();
        for face in (0..Face::COUNT).filter(|f| used[*f]) {
            let font = self.add(Object::Dict(standard_font(Face::from_number(face)).into()));
            fonts.0.insert(resource(face).as_str().into(), font);
        }
        let fonts = Object::Dict(Arc::new(fonts));
        // Where each begins and which it is, after the length of the text that this is for.
        annotation.0.remove("PdfrondFaces");
        if !faces.is_empty() {
            let numbers = faces.iter().flat_map(|(at, face)| [*at as i64, face.code()]);
            let numbers = std::iter::once(text.len() as i64).chain(numbers).map(Object::Int).collect();
            annotation.0.insert("PdfrondFaces".into(), Object::Array(Arc::new(numbers)));
        }
        annotation.0.insert("Contents".into(), string(text));
        annotation.0.insert("DA".into(), string(&format!("{er:.3} {eg:.3} {eb:.3} RG {r:.3} {g:.3} {b:.3} rg /Helv {size:.3} Tf")));
        annotation.0.insert("BS".into(), Object::Dict(Arc::new(dict([("W", Object::Real(border as f64))]))));
        // These would contradict the new text.
        for key in ["RC", "DS", "RD", "CL", "IC", "BE"] {
            annotation.0.remove(key);
        }
        self.draw_box(annotation, &content, dict([("Font", fonts)]), &shape, vec![]);
    }

    fn figure(&mut self, annotation: &mut Dict, figure: Figure, shape: Shape, look: FigureLook) {
        let FigureLook { width, color, fill, round, dash, .. } = look;
        if figure.is_line() {
            return self.line(annotation, figure, shape, look);
        }
        let (w, h) = shape.size;
        // The line is inside of the shape, so that the shape is all there is of it.
        let path = |inset: f32| {
            let (w, h) = ((w - 2.0 * inset).max(0.0), (h - 2.0 * inset).max(0.0));
            let (rx, ry) = match figure {
                Figure::Oval => (w / 2.0, h / 2.0),
                _ => [(round - inset).max(0.0).min(w / 2.0).min(h / 2.0); 2].into(),
            };
            let (l, b, r, t) = (inset, inset, inset + w, inset + h);
            if figure == Figure::Triangle {
                // Its sides come closer by the same everywhere, for which the sharp corners move further.
                let (half, high) = (shape.size.0 / 2.0, shape.size.1);
                let side = half.hypot(high);
                let up = inset * side / half.max(0.01);
                let along = inset * (side + half) / high.max(0.01);
                let (top, left, right) = (high - up, along, shape.size.0 - along);
                return format!("{half:.3} {:.3} m {right:.3} {b:.3} l {left:.3} {b:.3} l h ", top.max(b));
            }
            if rx <= 0.0 || ry <= 0.0 {
                return format!("{l:.3} {b:.3} {w:.3} {h:.3} re ");
            }
            let (kx, ky) = (rx * 0.4477, ry * 0.4477);
            let mut out = format!("{:.3} {b:.3} m {:.3} {b:.3} l ", l + rx, r - rx);
            let _ = write!(out, "{:.3} {b:.3} {r:.3} {:.3} {r:.3} {:.3} c {r:.3} {:.3} l ", r - kx, b + ky, b + ry, t - ry);
            let _ = write!(out, "{r:.3} {:.3} {:.3} {t:.3} {:.3} {t:.3} c {:.3} {t:.3} l ", t - ky, r - kx, r - rx, l + rx);
            let _ = write!(out, "{:.3} {t:.3} {l:.3} {:.3} {l:.3} {:.3} c {l:.3} {:.3} l ", l + kx, t - ky, t - ry, b + ry);
            let _ = write!(out, "{l:.3} {:.3} {:.3} {b:.3} {:.3} {b:.3} c h ", b + ky, l + kx, l + rx);
            out
        };
        let width = width.min(w.min(h) / 2.0);
        let mut content = String::new();
        let see_through = opacities(&self.document.file, annotation).0 < 1.0;
        if let Some([r, g, b]) = fill.map(fraction) {
            // Up to the middle of the line, or to its edge where both would show.
            let _ = writeln!(content, "{r:.3} {g:.3} {b:.3} rg {}f", path(if see_through { width } else { width / 2.0 }));
        }
        if width > 0.0 {
            let [r, g, b] = fraction(color);
            let _ = writeln!(content, "{r:.3} {g:.3} {b:.3} RG {width:.3} w {}{}S", dash.operators(width), path(width / 2.0));
        }
        annotation.0.insert("C".into(), numbers(fraction(color)));
        match fill {
            Some(fill) => annotation.0.insert("IC".into(), numbers(fraction(fill))),
            None => annotation.0.remove("IC"),
        };
        annotation.0.insert("BS".into(), dash.style(width));
        annotation.0.insert("PdfrondRound".into(), Object::Real(round as f64));
        for key in ["RD", "BE", "Border"] {
            annotation.0.remove(key);
        }
        if figure == Figure::Triangle {
            let corners = [(0.0, -h / 2.0), (w / 2.0, h / 2.0), (-w / 2.0, h / 2.0)].map(|p| self.to_page(shape.to_page(p)));
            annotation.0.insert("Vertices".into(), numbers(corners.iter().flat_map(|p| [p.0, p.1])));
            annotation.0.insert("PdfrondFigure".into(), name("Triangle"));
        }
        self.draw_box(annotation, &content, Dict::default(), &shape, vec![]);
    }

    fn line(&mut self, annotation: &mut Dict, figure: Figure, shape: Shape, look: FigureLook) {
        let width = look.width.max(0.25);
        let half = shape.size.0 / 2.0;
        let ends = [(-half, 0.0), (half, 0.0)].map(|p| shape.to_page(p));
        // As high as the line needs now.
        let shape = figure.between(ends[0], ends[1], width);
        let (long, middle) = (shape.size.0, shape.size.1 / 2.0);
        let [r, g, b] = fraction(look.color);
        let mut content = format!("{r:.3} {g:.3} {b:.3} RG {r:.3} {g:.3} {b:.3} rg {width:.3} w ");
        let has_both = !look.ends.contains(&End::None);
        let head = Figure::head(width).min(if has_both { long / 2.0 } else { long });
        // How much of the line is below each end.
        let below = look.ends.map(|end| match end {
            End::None | End::Bar => 0.0,
            End::Arrow => head * 0.8,
            End::Open => width * 0.8,
            End::Circle | End::Square => head * 0.6,
        });
        let _ = writeln!(content, "q {}{:.3} {middle:.3} m {:.3} {middle:.3} l S Q", look.dash.operators(width), below[0], long - below[1]);
        for (end, tip, way) in [(look.ends[0], 0.0, 1.0), (look.ends[1], long, -1.0)] {
            let (back, wing) = (tip + way * head, head * 0.45);
            let _ = match end {
                End::None => Ok(()),
                End::Arrow => writeln!(content, "{tip:.3} {middle:.3} m {back:.3} {:.3} l {back:.3} {:.3} l h f", middle + wing, middle - wing),
                End::Open => {
                    // As sharp as the other one, without the tip going past the end.
                    let (tip, wing) = (tip + way * width * 0.8, wing - width / 2.0);
                    writeln!(content, "{back:.3} {:.3} m {tip:.3} {middle:.3} l {back:.3} {:.3} l S", middle + wing, middle - wing)
                }
                End::Circle => {
                    let (radius, x) = (head * 0.33, tip + way * head * 0.33);
                    let k = radius * 0.5523;
                    let (l, r, t, b) = (x - radius, x + radius, middle + radius, middle - radius);
                    writeln!(
                        content,
                        "{r:.3} {middle:.3} m {r:.3} {:.3} {:.3} {t:.3} {x:.3} {t:.3} c {:.3} {t:.3} {l:.3} {:.3} {l:.3} {middle:.3} c \
                         {l:.3} {:.3} {:.3} {b:.3} {x:.3} {b:.3} c {:.3} {b:.3} {r:.3} {:.3} {r:.3} {middle:.3} c h f",
                        middle + k, x + k, x - k, middle + k, middle - k, x - k, x + k, middle - k
                    )
                }
                End::Square => {
                    let side = head * 0.62;
                    writeln!(content, "{:.3} {:.3} {side:.3} {side:.3} re f", if way > 0.0 { tip } else { tip - side }, middle - side / 2.0)
                }
                End::Bar => {
                    let x = tip + way * width / 2.0;
                    writeln!(content, "{x:.3} {:.3} m {x:.3} {:.3} l S", middle + wing, middle - wing)
                }
            };
        }
        let ends = ends.map(|p| self.to_page(p));
        annotation.0.insert("L".into(), numbers(ends.iter().flat_map(|p| [p.0, p.1])));
        annotation.0.insert("LE".into(), Object::Array(look.ends.map(|e| name(e.name())).to_vec().into()));
        annotation.0.insert("C".into(), numbers(fraction(look.color)));
        annotation.0.insert("BS".into(), look.dash.style(width));
        self.draw_box(annotation, &content, Dict::default(), &shape, vec![]);
    }

    /// Shows an image or form in a box. `unit` is its extent in its own coordinates.
    fn boxed(&mut self, annotation: &mut Dict, inner: Object, unit: [f32; 4], shape: &Shape) {
        let [l, t, r, b] = shape.crop;
        let full = (shape.size.0 / (r - l), shape.size.1 / (b - t));
        let (sx, sy) = (full.0 / (unit[2] - unit[0]), full.1 / (unit[3] - unit[1]));
        let content = format!("q {sx:.5} 0 0 {sy:.5} {:.4} {:.4} cm /X Do Q", -unit[0] * sx, -unit[1] * sy);
        let objects = Object::Dict(Arc::new(dict([("X", inner)])));
        self.draw_box(annotation, &content, dict([("XObject", objects)]), shape, vec![("PdfrondUnit", numbers(unit))]);
    }
}

#[derive(Clone, Copy)]
struct FigureLook {
    width: f32,
    color: Rgb,
    fill: Option<Rgb>,
    round: f32,
    dash: Dash,
    ends: [End; 2],
}

impl Annotation {
    fn figure_look(&self) -> FigureLook {
        FigureLook { width: self.width, color: self.color, fill: self.fill, round: self.round, dash: self.dash, ends: self.ends }
    }
}

/// Marks a text box that is as wide as its text.
const GROWS: &str = "PdfrondGrows";
/// The side of the icon of a comment.
const ICON: f32 = 20.0;
fn set_opacity(annotation: &mut Dict, v: f32) {
    set_opacities(annotation, v, v);
}

/// Of the lines, and of what is filled.
fn set_opacities(annotation: &mut Dict, line: f32, fill: f32) {
    let [line, fill] = [line, fill].map(|v| (v.clamp(0.0, 1.0) as f64 * 1000.0).round() / 1000.0);
    let mut set = |key: &str, wanted: Option<f64>| match wanted {
        Some(v) => drop(annotation.0.insert(key.into(), Object::Real(v))),
        None => drop(annotation.0.remove(key)),
    };
    set("CA", (line < 1.0).then_some(line));
    set("ca", (fill != line).then_some(fill));
}

/// The same as the file has it. Without one for what is filled, that of the lines goes for both.
fn opacities(file: &crate::document::File, annotation: &Dict) -> (f64, f64) {
    let line = file.get(annotation, "CA").num().map_or(1.0, |v| v.clamp(0.0, 1.0));
    (line, file.get(annotation, "ca").num().map_or(line, |v| v.clamp(0.0, 1.0)))
}

/// Around the text of a text box, and between its lines, in multiples of the text size.
pub const PADDING: f32 = 3.0;
pub const LINE: f32 = 1.2;

/// What the content of a text box calls the font for a face.
fn resource(face: usize) -> String {
    if face == 0 { "Helv".into() } else { format!("F{face}") }
}

fn standard_font(face: Face) -> Dict {
    dict([
        ("Type", name("Font")),
        ("Subtype", name("Type1")),
        ("BaseFont", name(face.font())),
        ("Encoding", name("WinAnsiEncoding")),
    ])
}

/// Part of a line of a text box, and its width.
pub(crate) enum Run {
    /// Last, which of the looks it has, for text boxes.
    Text(Vec<u8>, f32, usize),
    /// A character that the standard font lacks, drawn as a shape.
    Outline(Option<Arc<tiny_skia::Path>>, f32, usize),
}

impl Run {
    pub(crate) fn width(&self) -> f32 {
        match self {
            Run::Text(_, w, _) | Run::Outline(_, w, _) => *w,
        }
    }
}

/// One row of a text box: where characters start, as bytes of the text, and how far from the left of the first possible
/// one. The last place is the end of the row.
#[derive(Clone, Debug, PartialEq)]
pub struct TextRow {
    pub places: Vec<(usize, f32)>,
}

/// A character of a text box, and its width.
fn measured(font: &Font, c: char, size: f32) -> (Run, f32) {
    let width = |b: &[u8]| font.glyphs(b)[0].advance * size / 1000.0;
    match win_ansi_byte(c) {
        Some(b) => (Run::Text(vec![b], 0.0, 0), width(&[b])),
        // How letters join only shows once it is known which are on a line.
        None => match text_width(c) {
            Some(advance) => (Run::Outline(None, 0.0, 0), advance * size / 1000.0),
            None => (Run::Text(vec![b'?'], 0.0, 0), width(b"?")),
        },
    }
}

/// Where the lines of a paragraph start, and its end.
fn line_starts(chars: impl ExactSizeIterator<Item = (char, f32)> + Clone, width: f32) -> Vec<usize> {
    let count = chars.len();
    let mut starts = vec![0];
    let (mut start, mut space, mut used) = (0, None, 0.0);
    for (i, (c, w)) in chars.clone().enumerate() {
        if used + w > width && i > start && c != ' ' {
            // After the last space, or in the middle of a word that is too long.
            start = space.filter(|s| *s > start).unwrap_or(i);
            used = chars.clone().take(i).skip(start).map(|c| c.1).sum();
            starts.push(start);
        }
        used += w;
        if c == ' ' {
            space = Some(i + 1);
        }
    }
    starts.push(count);
    starts
}

/// Where characters are. `measure` tells how wide the character at a byte of the text is.
fn place_rows(text: &str, measure: &dyn Fn(usize, char) -> f32, wrap: f32, room: f32, align: f32) -> Vec<TextRow> {
    let mut rows = vec![];
    let mut from = 0;
    for paragraph in text.split('\n') {
        let chars: Vec<(usize, char, f32)> = paragraph
            .char_indices()
            .map(|(i, c)| (from + i, if c == '\t' { ' ' } else { c }))
            .filter(|(_, c)| !c.is_control())
            .map(|(i, c)| (i, c, measure(i, c)))
            .collect();
        let end = from + paragraph.len();
        let backwards = is_right_to_left(paragraph);
        for pair in line_starts(chars.iter().map(|c| (c.1, c.2)), wrap).windows(2) {
            let line = &chars[pair[0]..pair[1]];
            let long: f32 = line.iter().map(|c| c.2).sum::<f32>() - line.last().filter(|c| c.1 == ' ').map_or(0.0, |c| c.2);
            let left = (room - long).max(0.0) * align;
            let place = |used: f32| if backwards { left + long - used } else { left + used };
            let mut used = 0.0;
            let mut places = vec![];
            for (i, _, w) in line {
                places.push((*i, place(used)));
                used += w;
            }
            places.push((chars.get(pair[1]).map_or(end, |c| c.0), place(used)));
            rows.push(TextRow { places });
        }
        from = end + 1;
    }
    rows
}

/// Breaks text into lines that fit the width.
pub(crate) fn lay_out(document: &Document, font: &Dict, text: &str, size: f32, width: f32) -> Vec<Vec<Run>> {
    break_lines(&[Font::new(&document.file, font)], &|_| 0, text, size, width)
}

/// The same with the faces of a text box.
fn lay_out_faces(document: &Document, faces: &[(usize, Face)], text: &str, size: f32, width: f32) -> Vec<Vec<Run>> {
    let looks = looks(faces);
    let fonts = face_fonts(document, &looks);
    let look = |at| looks.iter().position(|l| *l == Face::at(faces, at)).unwrap_or(0);
    break_lines(&fonts, &look, text, size, width)
}

/// All the faces there are, each once. The first is the plain one.
fn looks(faces: &[(usize, Face)]) -> Vec<Face> {
    let mut looks = vec![Face::default()];
    for (_, face) in faces {
        if !looks.contains(face) {
            looks.push(*face);
        }
    }
    looks
}

/// The font of each.
fn face_fonts(document: &Document, looks: &[Face]) -> Vec<Font> {
    looks.iter().map(|l| Font::new(&document.file, &standard_font(*l))).collect()
}

/// `face` tells which look the character at a byte of the text has. There is a font for each.
fn break_lines(fonts: &[Font], face: &dyn Fn(usize) -> usize, text: &str, size: f32, width: f32) -> Vec<Vec<Run>> {
    let mut lines = vec![];
    let mut from = 0;
    for paragraph in text.split('\n') {
        let chars: Vec<(char, Run, f32, usize)> = paragraph
            .char_indices()
            .map(|(i, c)| (from + i, if c == '\t' { ' ' } else { c }))
            .filter(|(_, c)| !c.is_control())
            .map(|(i, c)| {
                let face = face(i);
                let (run, w) = measured(&fonts[face], c, size);
                (c, run, w, face)
            })
            .collect();
        from += paragraph.len() + 1;
        let starts = line_starts(chars.iter().map(|c| (c.0, c.2)), width);
        if chars.iter().any(|c| win_ansi_byte(c.0).is_none()) {
            let byte_width = |b: u8, face: usize| fonts[face].glyphs(&[b])[0].advance * size / 1000.0;
            let text: String = chars.iter().map(|c| c.0).collect();
            let base = first_direction(&text);
            for pair in starts.windows(2) {
                let mut line = &chars[pair[0]..pair[1]];
                while let [rest @ .., (' ', ..)] = line {
                    line = rest;
                }
                let line: Vec<(char, usize)> = line.iter().map(|c| (c.0, c.3)).collect();
                lines.push(visual_line(&line, base, size, &byte_width));
            }
            continue;
        }
        let mut chars = chars.into_iter();
        for pair in starts.windows(2) {
            let mut line: Vec<Run> = vec![];
            let count = pair[1] - pair[0];
            for (i, (c, run, w, face)) in chars.by_ref().take(count).enumerate() {
                // The line break stands for the space.
                if c == ' ' && i + 1 == count {
                    continue;
                }
                match (line.last_mut(), run) {
                    (Some(Run::Text(bytes, width, now)), Run::Text(new, ..)) if *now == face => {
                        bytes.extend(new);
                        *width += w;
                    }
                    (_, Run::Text(bytes, ..)) => line.push(Run::Text(bytes, w, face)),
                    (_, Run::Outline(path, ..)) => line.push(Run::Outline(path, w, face)),
                }
            }
            lines.push(line);
        }
    }
    lines
}

/// The direction of the first letter that has one.
fn first_direction(text: &str) -> unicode_bidi::Level {
    unicode_bidi::BidiInfo::new(text, None).paragraphs.first().map_or(unicode_bidi::Level::ltr(), |p| p.level)
}

/// Whether text is read from right to left.
pub(crate) fn is_right_to_left(text: &str) -> bool {
    first_direction(text).is_rtl()
}

/// What a bracket looks like from the other side.
fn mirrored(c: char) -> char {
    const PAIRS: [(char, char); 6] = [('(', ')'), ('[', ']'), ('{', '}'), ('<', '>'), ('\u{ab}', '\u{bb}'), ('\u{2039}', '\u{203a}')];
    PAIRS.iter().find_map(|(a, b)| if c == *a { Some(*b) } else if c == *b { Some(*a) } else { None }).unwrap_or(c)
}

/// A line with characters that the standard fonts lack, from left to right. With each character comes its face.
fn visual_line(line: &[(char, usize)], base: unicode_bidi::Level, size: f32, byte_width: &dyn Fn(u8, usize) -> f32) -> Vec<Run> {
    let text: String = line.iter().map(|c| c.0).collect();
    let info = unicode_bidi::BidiInfo::new(&text, Some(base));
    let Some(paragraph) = info.paragraphs.first() else { return vec![] };
    let (levels, runs) = info.visual_runs(paragraph, 0..text.len());
    let places: Vec<(usize, char, usize)> = text.char_indices().zip(line).map(|((i, c), (_, face))| (i, c, *face)).collect();
    let mut out: Vec<Run> = vec![];
    let byte = |b: u8, face: usize, out: &mut Vec<Run>| match out.last_mut() {
        Some(Run::Text(bytes, width, now)) if *now == face => {
            bytes.push(b);
            *width += byte_width(b, face);
        }
        _ => out.push(Run::Text(vec![b], byte_width(b, face), face)),
    };
    for run in runs {
        let backwards = levels[run.start].is_rtl();
        // Parts for each standard font and for others.
        let mut parts: Vec<(bool, usize, String)> = vec![];
        for (_, c, face) in places.iter().filter(|p| run.contains(&p.0)) {
            let standard = win_ansi_byte(*c).is_some();
            match parts.last_mut() {
                // Letters of others only join within a part, so one in several colours looks a little different.
                Some((kind, now, part)) if *kind == standard && now == face => part.push(*c),
                _ => parts.push((standard, *face, (*c).into())),
            }
        }
        if backwards {
            parts.reverse();
        }
        for (standard, face, part) in parts {
            if !standard {
                for glyph in shaped(&part, backwards) {
                    match glyph {
                        Some((path, width)) => out.push(Run::Outline(path, width * size / 1000.0, face)),
                        None => byte(b'?', face, &mut out),
                    }
                }
            } else if backwards {
                part.chars().rev().filter_map(|c| win_ansi_byte(mirrored(c))).for_each(|b| byte(b, face, &mut out));
            } else {
                part.chars().filter_map(win_ansi_byte).for_each(|b| byte(b, face, &mut out));
            }
        }
    }
    out
}

/// Gives a text box the height of its lines, keeping its top where it is.
fn with_height(mut shape: Shape, lines: usize, size: f32) -> Shape {
    let height = 2.0 * PADDING + size * LINE * lines as f32;
    let top = -shape.size.1 / 2.0;
    shape.center = apply(shape.transform(), (0.0, top + height / 2.0));
    shape.size.1 = height;
    shape
}

pub(crate) fn draw_outline(out: &mut String, path: &Option<Arc<tiny_skia::Path>>, scale: f32, x: f32, y: f32) {
    let Some(path) = path else { return };
    let at = |p: Point| (x + p.x * scale, y + p.y * scale);
    let mut last = (0.0, 0.0);
    for segment in path.segments() {
        let _ = match segment {
            PathSegment::MoveTo(p) => {
                last = at(p);
                writeln!(out, "{:.3} {:.3} m", last.0, last.1)
            }
            PathSegment::LineTo(p) => {
                last = at(p);
                writeln!(out, "{:.3} {:.3} l", last.0, last.1)
            }
            PathSegment::QuadTo(c, p) => {
                let (from, c, to) = (last, at(c), at(p));
                last = to;
                let third = |a: f32, b: f32| a + (b - a) * 2.0 / 3.0;
                writeln!(
                    out,
                    "{:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c",
                    third(from.0, c.0), third(from.1, c.1), third(to.0, c.0), third(to.1, c.1), to.0, to.1
                )
            }
            PathSegment::CubicTo(a, b, p) => {
                let (a, b) = (at(a), at(b));
                last = at(p);
                writeln!(out, "{:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c", a.0, a.1, b.0, b.1, last.0, last.1)
            }
            PathSegment::Close => writeln!(out, "h"),
        };
    }
    out.push_str("f\n");
}

impl Document {
    pub(crate) fn numbers<const N: usize>(&self, dict: &Dict, key: &str) -> Option<[f32; N]> {
        let v: Vec<f32> = self.file.numbers(dict.raw(key)).into_iter().map(|v| v as f32).collect();
        v.try_into().ok()
    }

    fn normal_appearance(&self, annotation: &Dict) -> Option<Arc<Stream>> {
        let appearance = self.file.get(annotation, "AP");
        self.file.get(appearance.dict()?, "N").stream().cloned()
    }

    /// The colour of the border of a text box.
    fn border_color(&self, annotation: &Dict) -> Option<Rgb> {
        let text = self.file.get(annotation, "DA");
        let text = String::from_utf8_lossy(text.str()?).into_owned();
        let words: Vec<&str> = text.split_whitespace().collect();
        let Some(at) = words.iter().rposition(|w| *w == "RG").filter(|at| *at >= 3) else {
            return Some(self.text_style(annotation).0);
        };
        let byte = |i: usize| words[i].parse::<f32>().map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8).ok();
        Some([byte(at - 3)?, byte(at - 2)?, byte(at - 1)?])
    }

    /// The colour in the formatted text of a text box, which wins over its appearance string.
    fn formatted_color(&self, annotation: &Dict) -> Option<Rgb> {
        ["RC", "DS"].into_iter().find_map(|key| {
            let text = match self.file.get(annotation, key) {
                Object::Str(text) => decode_text(&text),
                Object::Stream(s) => decode_text(&self.file.decode(&s)),
                _ => return None,
            };
            // Not that of the background.
            let mut found = text.match_indices("color").filter(|(at, _)| !text[..*at].ends_with('-'));
            found.find_map(|(at, _)| {
                let hex = text[at + 5..].trim_start().strip_prefix(':')?.trim_start().strip_prefix('#')?.get(..6)?;
                let value = u32::from_str_radix(hex, 16).ok()?;
                Some([(value >> 16) as u8, (value >> 8) as u8, value as u8])
            })
        })
    }

    /// The colour and size in the appearance string of a text box.
    pub(crate) fn text_style(&self, annotation: &Dict) -> (Rgb, f32) {
        let text = self.file.get(annotation, "DA");
        let text = String::from_utf8_lossy(text.str().unwrap_or_default()).into_owned();
        let words: Vec<&str> = text.split_whitespace().collect();
        let before = |operator: &str, back: usize| -> Option<f32> {
            let at = words.iter().rposition(|w| *w == operator)?;
            words.get(at.checked_sub(back)?)?.parse().ok()
        };
        let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        let color = match (before("rg", 3), before("rg", 2), before("rg", 1), before("g", 1)) {
            (Some(r), Some(g), Some(b), _) => [r, g, b].map(byte),
            (_, _, _, Some(v)) => [byte(v); 3],
            _ => [0; 3],
        };
        (self.formatted_color(annotation).unwrap_or(color), before("Tf", 1).filter(|s| *s > 0.0).unwrap_or(12.0))
    }

    /// The share of the free space of a line of a text box that goes before it.
    fn text_align(&self, annotation: &Dict, text: &str) -> f32 {
        match self.file.get(annotation, "Q").int() {
            Some(1) => 0.5,
            Some(2) => 1.0,
            None if is_right_to_left(text) => 1.0,
            _ => 0.0,
        }
    }

    /// Where the characters of a text box are if it says `text`, for a cursor. Not exact where directions mix.
    pub fn text_rows(&self, page: usize, id: usize, text: &str) -> Vec<TextRow> {
        let find = || {
            let page = self.file.pages.get(page)?;
            let list = self.file.get(&page.dict, "Annots");
            let object = self.file.resolve(list.array()?.get(id)?);
            let a = object.dict()?;
            let now = self.annotation(page, id, a)?;
            Some((now.text_size, now.shape.size.0 - 2.0 * PADDING, self.text_align(a, text), now.faces))
        };
        let Some((size, width, align, faces)) = find() else { return vec![] };
        // Only those it has, as this is done again and again while it is resized.
        let looks = looks(&faces);
        let fonts = face_fonts(self, &looks);
        let font = |at| &fonts[looks.iter().position(|l| *l == Face::at(&faces, at)).unwrap_or(0)];
        place_rows(text, &|i, c| measured(font(i), c, size).1, width, width, align)
    }

    /// The same for text in one font. It is broken to fit `wrap`, and aligned in `room`.
    pub(crate) fn plain_rows(&self, font: &Dict, text: &str, size: f32, wrap: f32, room: f32, align: f32) -> Vec<TextRow> {
        let font = Font::new(&self.file, font);
        place_rows(text, &|_, c| measured(&font, c, size).1, wrap, room, align)
    }

    /// The faces of a text box. None if another program changed what it says since.
    fn faces(&self, annotation: &Dict, text: &str) -> Vec<(usize, Face)> {
        let numbers: Vec<i64> = self.file.numbers(annotation.raw("PdfrondFaces")).iter().map(|n| *n as i64).collect();
        match numbers.split_first() {
            Some((length, faces)) if *length == text.len() as i64 => {
                let faces: Vec<_> = faces.chunks_exact(2).map(|f| (f[0] as usize, Face::from_code(f[1]))).collect();
                if faces.is_sorted_by_key(|f| f.0) { Face::tidy(&faces, text.len()) } else { vec![] }
            }
            _ => vec![],
        }
    }

    /// What was added to a page, with the topmost last. Links and form fields are not among them.
    pub fn annotations(&self, index: usize) -> Vec<Annotation> {
        let Some(page) = self.file.pages.get(index) else { return vec![] };
        let list = self.file.get(&page.dict, "Annots");
        let list = list.array().unwrap_or_default();
        let shown = |a: &&Dict| !self.is_layer_hidden(a.raw("OC"));
        list.iter().enumerate().filter_map(|(id, a)| self.annotation(page, id, self.file.resolve(a).dict().filter(shown)?)).collect()
    }

    fn annotation(&self, page: &Page, id: usize, a: &Dict) -> Option<Annotation> {
        let flags = self.file.get(a, "F").int().unwrap_or(0);
        if flags & 0b10_0010 != 0 {
            return None;
        }
        let form = self.normal_appearance(a);
        let subtype = self.file.get(a, "Subtype");
        let kind = match subtype.name()? {
            // Answers belong to what they answer.
            _ if self.is_answer(a) => return None,
            "Popup" | "Link" | "Widget" => return None,
            "Highlight" => Kind::Mark(Mark::Highlight),
            "Underline" | "Squiggly" => Kind::Mark(Mark::Underline),
            "StrikeOut" => Kind::Mark(Mark::StrikeOut),
            "Text" => Kind::Comment,
            "FreeText" => Kind::Text,
            "Ink" => Kind::Drawing,
            "Stamp" if form.is_some() => Kind::Picture,
            "Square" => Kind::Figure(Figure::Box),
            "Circle" => Kind::Figure(Figure::Oval),
            "Polygon" if self.file.get(a, "PdfrondFigure").name() == Some("Triangle") => Kind::Figure(Figure::Triangle),
            // Other ends would be lost by changing them.
            "Line" => self.ends(a).map_or(Kind::Other, |ends| Kind::Figure(Figure::with_ends(ends))),
            _ => Kind::Other,
        };
        let mut rect = displayed(page, &self.file.numbers(a.raw("Rect")))?;
        if kind == Kind::Comment && page.rotate != 0 {
            // It hangs from its top left corner and stays upright.
            let r = self.file.numbers(a.raw("Rect"));
            let (x, y) = apply(page_transform(page, 1.0), (r[0].min(r[2]) as f32, r[1].max(r[3]) as f32));
            rect = [x, y, x + (r[2] - r[0]).abs() as f32, y + (r[3] - r[1]).abs() as f32];
        }
        let quads = self.file.numbers(a.raw("QuadPoints"));
        let parts = quads.chunks_exact(8).filter_map(|q| {
            let points = q.chunks_exact(2).map(|p| (p[0] as f32, p[1] as f32));
            displayed(page, &bounds(points).map(|v| v as f64))
        });
        // Programs differ in the order of the corners.
        let to_view = page_transform(page, 1.0);
        let clockwise = quads.chunks_exact(8).map(|q| {
            let mut q: [(f32, f32); 4] = std::array::from_fn(|i| apply(to_view, (q[2 * i] as f32, q[2 * i + 1] as f32)));
            let middle = (q.iter().map(|p| p.0).sum::<f32>() / 4.0, q.iter().map(|p| p.1).sum::<f32>() / 4.0);
            q.sort_by(|a, b| (a.1 - middle.1).atan2(a.0 - middle.0).total_cmp(&(b.1 - middle.1).atan2(b.0 - middle.0)));
            q
        });
        let clockwise = clockwise.collect();
        let text = |key: &str| decode_text(self.file.get(a, key).str().unwrap_or_default()).replace("\r\n", "\n").replace('\r', "\n");
        let (text_color, text_size) = if kind == Kind::Text { self.text_style(a) } else { ([0; 3], 0.0) };
        let color = match &self.file.numbers(a.raw("C"))[..] {
            _ if kind == Kind::Text => text_color,
            [v] => [(v * 255.0) as u8; 3],
            [r, g, b] => [r, g, b].map(|v| (v * 255.0).round() as u8),
            _ => [0; 3],
        };
        let (strokes, width) = if matches!(kind, Kind::Drawing | Kind::Figure(_)) { self.strokes(page, a) } else { (vec![], 0.0) };
        let line = if let Kind::Figure(figure) = kind { Some(figure).filter(|f| f.is_line()) } else { None };
        let line = line.and_then(|figure| {
            let [x, y, u, v] = self.numbers::<4>(a, "L")?;
            let [from, to] = [(x, y), (u, v)].map(|p| apply(page_transform(page, 1.0), p));
            Some(figure.between(from, to, width))
        });
        Some(Annotation {
            id,
            kind,
            rect,
            parts: parts.collect(),
            quads: clockwise,
            // A drawing only grows and shrinks, and its form says nothing about how it is turned.
            shape: line.or_else(|| form.filter(|_| kind != Kind::Drawing).and_then(|f| self.shape(page, &f.dict, rect))).unwrap_or(Shape::new(rect)),
            grows: a.has(GROWS),
            faces: if kind == Kind::Text { self.faces(a, &text("Contents")) } else { vec![] },
            text: if kind == Kind::Text { text("Contents") } else { self.said(a) },
            author: text("T"),
            color,
            text_size,
            strokes: Arc::new(strokes),
            width,
            fill: match &self.file.numbers(a.raw("IC"))[..] {
                [r, g, b] if matches!(kind, Kind::Figure(_)) => Some([r, g, b].map(|v| (v * 255.0).round() as u8)),
                _ => None,
            },
            fill_opacity: opacities(&self.file, a).1 as f32,
            dash: if matches!(kind, Kind::Figure(_)) { self.dash(a, width) } else { Dash::Solid },
            ends: self.ends(a).filter(|_| kind == Kind::Figure(Figure::Arrow)).unwrap_or_default(),
            round: self.file.get(a, "PdfrondRound").num().unwrap_or(0.0) as f32,
            opacity: self.file.get(a, "CA").num().map_or(1.0, |v| v.clamp(0.0, 1.0)) as f32,
            tints: kind == Kind::Mark(Mark::Highlight) || self.file.get(a, "BM").name() == Some("Multiply"),
            locked: flags & 0b1100_0000 != 0,
            fixed_text: flags & 0b10_0100_0000 != 0,
        })
    }

    /// What a line begins and ends with. Nothing if that is something else, which would be lost by changing the line.
    fn ends(&self, a: &Dict) -> Option<[End; 2]> {
        let read = |o: &Object| End::ALL.into_iter().find(|e| self.file.resolve(o).name() == Some(e.name()));
        match self.file.get(a, "LE").array() {
            None => Some([End::None; 2]),
            Some([from, to]) => Some([read(from)?, read(to)?]),
            _ => None,
        }
    }

    fn dash(&self, a: &Dict, width: f32) -> Dash {
        let style = self.file.get(a, "BS");
        let Some(style) = style.dict().filter(|s| self.file.get(s, "S").name() == Some("D")) else { return Dash::Solid };
        // Other programs have the usual one of 3 points.
        let long = self.file.numbers(style.raw("D")).first().map_or(3.0, |v| *v as f32);
        if long <= 1.2 * width { Dash::Dotted } else { Dash::Dashed }
    }

    /// Whether an appearance is neither slanted nor mirrored, also not by stretching it to its rectangle.
    fn only_turned(&self, page: &Page, form: &Dict, rect: [f32; 4]) -> bool {
        let Some(m) = self.numbers::<6>(form, "Matrix") else { return true };
        let Some(bbox) = self.numbers::<4>(form, "BBox") else { return true };
        if (m[0] - m[3]).abs() > 1e-3 || (m[1] + m[2]).abs() > 1e-3 {
            return false;
        }
        let quarters = m[0].abs() < 1e-3 || m[1].abs() < 1e-3;
        let turned = bounds(corners(bbox).map(|p| apply(Transform::from_row(m[0], m[1], m[2], m[3], m[4], m[5]), p)));
        let (mut w, mut h) = (rect[2] - rect[0], rect[3] - rect[1]);
        if page.rotate % 180 != 0 {
            (w, h) = (h, w);
        }
        let grown = (w / (turned[2] - turned[0]), h / (turned[3] - turned[1]));
        quarters || (grown.0 / grown.1 - 1.0).abs() <= 0.02
    }

    /// Works out how the appearance of an annotation is turned and cropped.
    fn shape(&self, page: &Page, form: &Dict, rect: [f32; 4]) -> Option<Shape> {
        let m: [f32; 6] = self.numbers(form, "Matrix").unwrap_or([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
        let bbox: [f32; 4] = self.numbers(form, "BBox")?;
        let (mut m, mut w, mut h) = (m, (bbox[2] - bbox[0]).abs(), (bbox[3] - bbox[1]).abs());
        if !self.only_turned(page, form, rect) {
            // Then all of it is taken for the picture.
            let all = bounds(corners(bbox).map(|p| apply(Transform::from_row(m[0], m[1], m[2], m[3], m[4], m[5]), p)));
            (m, w, h) = ([1.0, 0.0, 0.0, 1.0, 0.0, 0.0], all[2] - all[0], all[3] - all[1]);
        }
        if w <= 0.0 || h <= 0.0 {
            return None;
        }
        let angle = (page.rotate as f32 - m[1].atan2(m[0]).to_degrees()).rem_euclid(360.0);
        let mut shape = Shape { size: (w, h), angle, ..Shape::new(rect) };
        // Viewers stretch the appearance to the rectangle, which only keeps its shape if both sides grow alike.
        let turned = bounds(shape.corners());
        let grown = ((rect[2] - rect[0]) / (turned[2] - turned[0]), (rect[3] - rect[1]) / (turned[3] - turned[1]));
        // On its side, its width grows with the height of the rectangle.
        let on_side = (angle / 90.0).round() as i32 % 2 == 1;
        shape.size = if on_side { (w * grown.1, h * grown.0) } else { (w * grown.0, h * grown.1) };
        if let Some([fw, fh]) = self.numbers(form, "PdfrondFull")
            && fw > 0.0
            && fh > 0.0
        {
            let crop = [bbox[0] / fw, 1.0 - bbox[3] / fh, bbox[2] / fw, 1.0 - bbox[1] / fh];
            // Rounding must not make an uncropped picture look cropped.
            shape.crop = crop.map(|v| if v < 1e-3 { 0.0 } else if v > 0.999 { 1.0 } else { v });
        }
        shape.is_valid().then_some(shape)
    }

    /// A version with something more on a page, and its id.
    pub fn annotate(&self, page: usize, new: New) -> Result<(Document, usize), Error> {
        let mut edit = Edit::new(self, page)?;
        let invalid = || Error("it has no size".into());
        let annotation = match new {
            New::Mark { mark, parts, turn, color } => {
                if parts.is_empty() || !parts.iter().flatten().all(|v| v.abs() < 1e6) {
                    return Err(invalid());
                }
                let mut a = edit.base(["Highlight", "Underline", "StrikeOut"][mark as usize], color);
                edit.mark(&mut a, mark, parts, turn, color);
                a
            }
            New::MarkQuads { mark, quads, color } => {
                if quads.is_empty() || !quads.iter().flatten().all(|p| p.0.abs() < 1e6 && p.1.abs() < 1e6) {
                    return Err(invalid());
                }
                let mut a = edit.base(["Highlight", "Underline", "StrikeOut"][mark as usize], color);
                let quads: Vec<_> = quads.iter().map(|q| q.map(|p| edit.to_page(p))).collect();
                edit.mark_quads(&mut a, mark, &quads, color);
                a
            }
            New::Comment { at, text, color } => {
                if !is_finite(&at) {
                    return Err(invalid());
                }
                let mut a = edit.base("Text", color);
                a.0.insert("Name".into(), name("Comment"));
                a.0.insert("Contents".into(), string(text));
                edit.comment_icon(&mut a, at, color);
                a
            }
            New::Text { shape, text, faces, size, color, grows } => {
                let mut a = edit.base("FreeText", color);
                // That would be its background.
                a.0.remove("C");
                if !shape.is_valid() || !(1.0..1000.0).contains(&size) {
                    return Err(invalid());
                }
                if grows {
                    a.0.insert(GROWS.into(), Object::Bool(true));
                }
                edit.text(&mut a, shape, text, faces, size, color);
                a
            }
            New::Drawing { strokes, width, color } | New::Marker { strokes, width, color } => {
                if !can_draw(strokes, width) {
                    return Err(invalid());
                }
                let mut a = edit.base("Ink", color);
                if matches!(new, New::Marker { .. }) {
                    a.0.insert("BM".into(), name("Multiply"));
                }
                edit.drawing(&mut a, strokes, width, color);
                a
            }
            New::Figure { figure, shape, width, color, fill, fill_opacity, round, dash, ends } => {
                if !shape.is_valid() || !(0.0..1000.0).contains(&width) || !(0.0..1e5).contains(&round) {
                    return Err(invalid());
                }
                let subtype = match figure {
                    Figure::Box => "Square",
                    Figure::Oval => "Circle",
                    Figure::Triangle => "Polygon",
                    Figure::Line | Figure::Arrow => "Line",
                };
                let figure = if figure.is_line() { Figure::with_ends(ends) } else { figure };
                let mut a = edit.base(subtype, color);
                if fill.is_some() && !figure.is_line() {
                    set_opacities(&mut a, 1.0, fill_opacity);
                }
                edit.figure(&mut a, figure, shape, FigureLook { width, color, fill, round, dash, ends });
                a
            }
            New::Picture { shape, picture } => {
                if !shape.is_valid() {
                    return Err(invalid());
                }
                let mut a = edit.base("Stamp", [0; 3]);
                let image = edit.add_picture(picture);
                edit.boxed(&mut a, image, [0.0, 0.0, 1.0, 1.0], &shape);
                a
            }
            New::Stamp { stamp, center, scale } => {
                let (form, (w, h)) = edit.stamp(&stamp);
                let half = (w * scale / 2.0, h * scale / 2.0);
                let shape = Shape::new([center.0 - half.0, center.1 - half.1, center.0 + half.0, center.1 + half.1]);
                if !shape.is_valid() {
                    return Err(invalid());
                }
                let mut a = edit.base("Stamp", stamp.color);
                // What other programs call it.
                a.0.insert("Name".into(), name(&stamp.name.split(' ').map(capital).collect::<String>()));
                edit.boxed(&mut a, form, [0.0, 0.0, w, h], &shape);
                a
            }
        };
        let id = edit.put(None, annotation);
        Ok((edit.done(), id))
    }

    /// A version in which something on a page is different.
    pub fn change_annotation(&self, page: usize, id: usize, change: Change) -> Result<Document, Error> {
        let mut edit = Edit::new(self, page)?;
        let missing = || Error("it is not there any more".into());
        let object = self.file.resolve(edit.annotations.get(id).ok_or_else(missing)?);
        let mut a = object.dict().ok_or_else(missing)?.clone();
        let now = self.annotation(edit.page, id, &a).ok_or_else(missing)?;
        // The text of a box is also how it looks.
        let text_only = matches!(change, Change::Text(_) | Change::Styled(..)) && now.kind != Kind::Text;
        if if text_only { now.fixed_text } else { now.locked } {
            return Err(Error("the file does not allow it".into()));
        }
        // Boxes of other programs can be a little too narrow for this font and margin.
        let roomy = || {
            let mut shape = now.shape;
            if now.grows {
                return shape;
            }
            for _ in 0..20 {
                let lines = lay_out_faces(self, &now.faces, &now.text, now.text_size, shape.size.0 - 2.0 * PADDING);
                if lines.len() as f32 * now.text_size <= now.shape.size.1 {
                    return shape;
                }
                let more = now.shape.size.0 * 0.02;
                shape.center = shape.to_page((more / 2.0, 0.0));
                shape.size.0 += more;
            }
            now.shape
        };
        match change {
            Change::Text(text) if now.kind == Kind::Text => {
                edit.text(&mut a, roomy(), text, &[(0, Face::at(&now.faces, 0))], now.text_size, now.color)
            }
            Change::Styled(text, faces) if now.kind == Kind::Text => edit.text(&mut a, roomy(), text, faces, now.text_size, now.color),
            Change::Text(text) => {
                a.0.insert("Contents".into(), string(text));
                // The same with formatting, which would win over the new text.
                a.0.remove("RC");
            }
            Change::Grows(grows) if now.kind == Kind::Text => {
                if grows { a.0.insert(GROWS.into(), Object::Bool(true)) } else { a.0.remove(GROWS) };
                edit.text(&mut a, now.shape, &now.text, &now.faces, now.text_size, now.color)
            }
            Change::TextSize(size) if now.kind == Kind::Text && (1.0..1000.0).contains(&size) => {
                edit.text(&mut a, roomy(), &now.text, &now.faces, size, now.color)
            }
            Change::Width(width) if now.kind == Kind::Drawing => {
                let strokes = self.strokes(edit.page, &a).0;
                if !can_draw(&strokes, width) {
                    return Err(Error("part of it is missing in the file".into()));
                }
                edit.drawing(&mut a, &strokes, width, now.color);
            }
            Change::Width(_) | Change::Fill(_) | Change::FillOpacity(_) | Change::Round(_) | Change::Color(_) | Change::Opacity(_) | Change::Shape(_) | Change::Dash(_) | Change::Ends(_)
                if let Kind::Figure(mut figure) = now.kind =>
            {
                let (mut look, mut shape) = (now.figure_look(), now.shape);
                match change {
                    Change::Width(v) if (0.0..1000.0).contains(&v) => look.width = v,
                    Change::Fill(fill) => look.fill = fill,
                    Change::Round(v) if (0.0..1e5).contains(&v) => look.round = v,
                    Change::Color(color) => look.color = color,
                    Change::Dash(dash) => look.dash = dash,
                    Change::Ends(ends) if figure.is_line() => {
                        look.ends = ends;
                        figure = Figure::with_ends(ends);
                    }
                    Change::Opacity(v) if figure.is_line() => set_opacity(&mut a, v),
                    Change::Opacity(v) => set_opacities(&mut a, v, now.fill_opacity),
                    Change::FillOpacity(v) if !figure.is_line() => set_opacities(&mut a, now.opacity, v),
                    Change::Shape(new) if new.is_valid() => shape = new,
                    _ => return Err(Error("it has no size".into())),
                }
                edit.figure(&mut a, figure, shape, look);
            }
            Change::Color(_) | Change::Opacity(_) => {
                let color = if let Change::Color(color) = change { color } else { now.color };
                if let Change::Opacity(v) = change {
                    set_opacity(&mut a, v);
                } else if now.kind != Kind::Text {
                    a.0.insert("C".into(), numbers(fraction(color)));
                }
                match now.kind {
                    Kind::Text => edit.text(&mut a, roomy(), &now.text, &now.faces, now.text_size, color),
                    Kind::Mark(mark) => {
                        // As they are, since they can be slanted.
                        let quads = self.file.numbers(a.raw("QuadPoints"));
                        let quads: Vec<_> = quads
                            .chunks_exact(8)
                            .map(|q| [0, 2, 4, 6].map(|i| (q[i] as f32, q[i + 1] as f32)))
                            .filter(|q| q.iter().all(is_finite))
                            .map(|q| {
                                // Some programs go around instead, from the bottom left.
                                let around = (q[1].0 - q[0].0) * (q[3].0 - q[2].0) + (q[1].1 - q[0].1) * (q[3].1 - q[2].1) < 0.0;
                                if around { [q[3], q[2], q[0], q[1]] } else { q }
                            })
                            .collect();
                        if quads.is_empty() {
                            // Some leave them out.
                            edit.mark(&mut a, mark, &[now.rect], 0, color)
                        } else {
                            edit.mark_quads(&mut a, mark, &quads, color)
                        }
                    }
                    Kind::Comment => edit.comment_icon(&mut a, (now.rect[0], now.rect[1]), color),
                    Kind::Picture if matches!(change, Change::Opacity(_)) => {
                        let (mut inner, unit) = self.inner(edit.page, &a, now.rect).ok_or_else(missing)?;
                        if !matches!(inner, Object::Ref(..)) {
                            inner = edit.add(inner);
                        }
                        edit.boxed(&mut a, inner, unit, &now.shape);
                    }
                    Kind::Drawing => {
                        let (strokes, width) = self.strokes(edit.page, &a);
                        if !can_draw(&strokes, width) {
                            return Err(Error("part of it is missing in the file".into()));
                        }
                        edit.drawing(&mut a, &strokes, width, color);
                    }
                    _ => return Err(Error("its colour can't be changed".into())),
                }
            }
            Change::Move(x, y) => {
                if !is_finite(&(x, y)) {
                    return Err(Error("it can't go there".into()));
                }
                let (from, to) = (edit.to_page((0.0, 0.0)), edit.to_page((x, y)));
                let by = [to.0 - from.0, to.1 - from.1];
                edit.shift(&mut a, by);
                edit.shift_group(id, by);
            }
            Change::Shape(shape) => {
                if !shape.is_valid() {
                    return Err(Error("it has no size".into()));
                }
                match now.kind {
                    Kind::Text => edit.text(&mut a, shape, &now.text, &now.faces, now.text_size, now.color),
                    Kind::Drawing => {
                        let (mut strokes, width) = self.strokes(edit.page, &a);
                        if !can_draw(&strokes, width) {
                            return Err(Error("part of it is missing in the file".into()));
                        }
                        let from = bounds(strokes.iter().flatten().copied());
                        let scale = |new: f32, old: f32| if old > 0.01 { ((new - 2.0 * width).max(0.01)) / old } else { 1.0 };
                        let grow = (scale(shape.size.0, from[2] - from[0]), scale(shape.size.1, from[3] - from[1]));
                        let middle = ((from[0] + from[2]) / 2.0, (from[1] + from[3]) / 2.0);
                        // Its lines are turned themselves, as the format has no angle for them.
                        let (sin, cos) = shape.angle.to_radians().sin_cos();
                        for p in strokes.iter_mut().flatten() {
                            let (x, y) = ((p.0 - middle.0) * grow.0, (p.1 - middle.1) * grow.1);
                            *p = (shape.center.0 + x * cos - y * sin, shape.center.1 + x * sin + y * cos);
                        }
                        edit.drawing(&mut a, &strokes, width, now.color);
                    }
                    Kind::Picture => {
                        let (mut inner, unit) = self.inner(edit.page, &a, now.rect).ok_or_else(missing)?;
                        if !matches!(inner, Object::Ref(..)) {
                            inner = edit.add(inner);
                        }
                        edit.boxed(&mut a, inner, unit, &shape);
                    }
                    _ => return Err(Error("its shape can not change".into())),
                }
            }
            _ => return Err(Error("it can't be changed like this".into())),
        }
        edit.put(Some(id), a);
        Ok(edit.done())
    }

    /// A version in which highlights and the like turn together with the text below them, as that goes from one shape to another.
    pub fn turn_marks(&self, page: usize, ids: &[usize], from: &Shape, to: &Shape) -> Result<Document, Error> {
        let mut edit = Edit::new(self, page)?;
        let place = |s: &Shape| s.transform().pre_scale(s.size.0, s.size.1);
        let effect = place(from).invert().map(|back| place(to).pre_concat(back));
        // As the page itself sees it.
        let by = effect.and_then(|e| Some(edit.shown.invert()?.pre_concat(e).pre_concat(edit.shown)));
        let by = by.ok_or(Error("it has no size".into()))?;
        for id in ids {
            let Some(mut a) = edit.annotations.get(*id).and_then(|o| self.file.resolve(o).dict().cloned()) else { continue };
            let corners: Vec<(f32, f32)> = self.file.numbers(a.raw("QuadPoints")).chunks_exact(2).map(|p| apply(by, (p[0] as f32, p[1] as f32))).collect();
            if corners.is_empty() {
                continue;
            }
            a.0.insert("QuadPoints".into(), numbers(corners.iter().flat_map(|p| [p.0, p.1])));
            let mut rect = bounds(corners);
            if let Some((form, fit)) = crate::interpret::look(&self.file, &a) {
                let own: Option<[f32; 6]> = self.numbers(&form.dict, "Matrix");
                let own = own.map_or(Transform::identity(), |m| Transform::from_row(m[0], m[1], m[2], m[3], m[4], m[5]));
                let t = by.pre_concat(fit).pre_concat(own);
                if let Some([l, b, r, top]) = self.numbers::<4>(&form.dict, "BBox") {
                    // With the outer edges of that as its rectangle, nothing is stretched.
                    rect = bounds([(l, b), (r, b), (r, top), (l, top)].map(|p| apply(t, p)));
                }
                let mut form = (*form).clone();
                // Not rounded, as it is for numbers of any size.
                let matrix: Vec<Object> = [t.sx, t.ky, t.kx, t.sy, t.tx, t.ty].map(|v| Object::Real(v as f64)).to_vec();
                form.dict.0.insert("Matrix".into(), Object::Array(matrix.into()));
                let form = edit.add(Object::Stream(form.into()));
                a.0.insert("AP".into(), Object::Dict(Dict([("N".into(), form)].into_iter().collect()).into()));
                a.0.remove("AS");
            }
            a.0.insert("Rect".into(), numbers(rect));
            edit.put(Some(*id), a);
        }
        Ok(edit.done())
    }

    /// A version in which a drawing has other lines.
    pub(crate) fn redraw(&self, page: usize, id: usize, strokes: &[Vec<(f32, f32)>]) -> Result<Document, Error> {
        let mut edit = Edit::new(self, page)?;
        let missing = || Error("it is not there any more".into());
        let object = self.file.resolve(edit.annotations.get(id).ok_or_else(missing)?);
        let mut a = object.dict().ok_or_else(missing)?.clone();
        let now = self.annotation(edit.page, id, &a).ok_or_else(missing)?;
        if !can_draw(strokes, now.width) {
            return Err(Error("part of it is missing in the file".into()));
        }
        edit.drawing(&mut a, strokes, now.width, now.color);
        edit.put(Some(id), a);
        Ok(edit.done())
    }

    /// A version in which a highlight or the like is on other parts of the page, as its text moved. `turn` is which way that runs.
    pub(crate) fn remark(&self, page: usize, id: usize, parts: &[[f32; 4]], turn: u8) -> Result<Document, Error> {
        let mut edit = Edit::new(self, page)?;
        let missing = || Error("it is not there any more".into());
        let object = self.file.resolve(edit.annotations.get(id).ok_or_else(missing)?);
        let mut a = object.dict().ok_or_else(missing)?.clone();
        let now = self.annotation(edit.page, id, &a).ok_or_else(missing)?;
        let Kind::Mark(mark) = now.kind else { return Err(missing()) };
        edit.mark(&mut a, mark, parts, turn, now.color);
        edit.put(Some(id), a);
        Ok(edit.done())
    }

    /// A version without something on a page, nor what belongs to it.
    pub fn remove_annotation(&self, page: usize, id: usize) -> Result<Document, Error> {
        let mut edit = Edit::new(self, page)?;
        if id >= edit.annotations.len() {
            return Err(Error("it is not there any more".into()));
        }
        let first = edit.annotations.remove(id);
        if let Object::Dict(a) = &first
            && let Object::Ref(popup, _) = a.raw("Popup")
        {
            edit.annotations.retain(|o| !matches!(o, Object::Ref(n, _) if n == popup));
        }
        let mut gone = vec![first];
        // Its pop-up and answers, and theirs.
        while let Some(removed) = gone.pop() {
            let Object::Ref(num, _) = removed else { continue };
            let own = self.file.object(num);
            let popup = own.dict().map(|d| d.raw("Popup").clone());
            let belongs = |a: &Object| {
                // Some files list one twice.
                if let Object::Ref(n, _) = a
                    && (*n == num || matches!(popup, Some(Object::Ref(p, _)) if p == *n))
                {
                    return true;
                }
                let a = self.file.resolve(a);
                let refers = |key: &str| a.dict().is_some_and(|d| matches!(d.raw(key), Object::Ref(n, _) if *n == num));
                refers("IRT") || refers("Parent") && a.dict().is_some_and(|d| self.file.get(d, "Subtype").name() == Some("Popup"))
            };
            let (more, kept) = edit.annotations.into_iter().partition(belongs);
            edit.annotations = kept;
            gone.extend::<Vec<Object>>(more);
        }
        Ok(edit.done())
    }

    /// A version without several things on a page, nor what belongs to them.
    pub fn remove_several(&self, page: usize, ids: &[usize]) -> Result<Document, Error> {
        let numbers = |d: &Document| -> Result<Vec<Option<u32>>, Error> {
            let list = Edit::new(d, page)?.annotations;
            Ok(list.iter().map(|a| if let Object::Ref(n, _) = a { Some(*n) } else { None }).collect())
        };
        let all = numbers(self)?;
        let mut ids = ids.to_vec();
        // The last first, as that changes the places of the others least.
        ids.sort_by(|a, b| b.cmp(a));
        let mut new: Option<Document> = None;
        for id in ids {
            let now = new.as_ref().unwrap_or(self);
            // It can be gone already, with something that it belonged to.
            let place = match all.get(id).copied().flatten() {
                Some(number) => numbers(now)?.iter().position(|n| *n == Some(number)),
                None => Some(id),
            };
            if let Some(place) = place {
                new = Some(now.remove_annotation(page, place)?);
            }
        }
        new.ok_or(Error("they are not there any more".into()))
    }

    /// A version without anything that was added to its pages, and how many things that were. Links, form fields and attached
    /// files stay, and so does what the file asks not to change.
    pub fn remove_annotations(&self) -> Result<(Document, usize), Error> {
        let (new, count, _) = self.stripped()?.ok_or(Error("there are none".into()))?;
        Ok((new, count))
    }

    /// The same, or `None` if there is nothing to remove. Also the numbers of the objects that are on no page any more.
    fn stripped(&self) -> Result<Option<(Document, usize, Vec<u32>)>, Error> {
        const KINDS: [&str; 14] = [
            "Highlight", "Underline", "Squiggly", "StrikeOut", "Text", "FreeText", "Ink", "Stamp", "Square", "Circle", "Line",
            "Polygon", "PolyLine", "Caret",
        ];
        let mut version: Option<Document> = None;
        let mut count = 0;
        let mut gone = vec![];
        let number = |o: &Object| if let Object::Ref(num, _) = o { Some(*num) } else { None };
        for page in 0..self.page_count() {
            let now = version.as_ref().unwrap_or(self);
            let list = now.file.get(&now.page(page)?.dict, "Annots").array().unwrap_or_default().to_vec();
            let shown = now.annotations(page);
            let mut kept: HashSet<usize> = shown.iter().filter(|a| a.locked).map(|a| a.id).collect();
            let locked = kept.len();
            // Pop-ups and answers go with what they belong to, and answers can have answers.
            loop {
                let owners: HashSet<u32> = kept.iter().filter_map(|id| number(list.get(*id)?)).collect();
                let belongs = |a: &Object| {
                    let a = now.file.resolve(a);
                    a.dict().is_some_and(|d| ["Parent", "IRT"].iter().any(|k| number(d.raw(k)).is_some_and(|n| owners.contains(&n))))
                };
                let more: Vec<usize> = (0..list.len()).filter(|id| !kept.contains(id) && belongs(&list[*id])).collect();
                if more.is_empty() {
                    break;
                }
                kept.extend(more);
            }
            let goes = |(id, a): (usize, &Object)| {
                let a = now.file.resolve(a);
                let kind = a.dict().map(|d| now.file.get(d, "Subtype")).unwrap_or_default();
                !kept.contains(&id) && kind.name().is_some_and(|k| KINDS.contains(&k) || k == "Popup")
            };
            let leaving: HashSet<usize> = list.iter().enumerate().filter(|a| goes(*a)).map(|(id, _)| id).collect();
            if leaving.is_empty() {
                continue;
            }
            let mut edit = Edit::new(now, page)?;
            gone.extend(leaving.iter().filter_map(|id| number(&list[*id])));
            edit.annotations = list.into_iter().enumerate().filter(|(id, _)| !leaving.contains(id)).map(|(_, a)| a).collect();
            count += shown.len() - locked;
            let new = edit.done();
            version = Some(new);
        }
        Ok(version.map(|v| (v, count, gone)))
    }

    /// A version in which something lies higher or lower, and its new id. None if it is there already.
    pub fn restack(&self, page: usize, id: usize, to: Stack) -> Result<Option<(Document, usize)>, Error> {
        let mut edit = Edit::new(self, page)?;
        let shown = self.annotations(page);
        let own = shown.iter().find(|a| a.id == id).ok_or(Error("it is not there any more".into()))?;
        let touches = |a: &&Annotation| {
            a.rect[0] < own.rect[2] && a.rect[2] > own.rect[0] && a.rect[1] < own.rect[3] && a.rect[3] > own.rect[1]
        };
        let new = match to {
            Stack::Front => shown.last().map(|a| a.id),
            Stack::Forward => shown.iter().filter(|a| a.id > id).find(touches).map(|a| a.id),
            Stack::Backward => shown.iter().rev().filter(|a| a.id < id).find(touches).map(|a| a.id),
            Stack::Back => shown.first().map(|a| a.id),
        };
        let Some(new) = new.filter(|new| *new != id) else { return Ok(None) };
        // After taking it out, what was above it is one lower, so that this puts it above or below the other.
        let moved = edit.annotations.remove(id);
        edit.annotations.insert(new, moved);
        Ok(Some((edit.done(), new)))
    }

    /// A version in which something is on another page, with its middle at a point there, and its id on that page.
    pub fn transfer(&self, page: usize, id: usize, to: usize, middle: (f32, f32)) -> Result<(Document, usize), Error> {
        let missing = || Error("it is not there any more".into());
        let now = self.annotations(page).into_iter().find(|a| a.id == id).ok_or_else(missing)?;
        if now.locked {
            return Err(Error("the file does not allow it".into()));
        }
        let object = self.file.resolve(Edit::new(self, page)?.annotations.get(id).ok_or_else(missing)?);
        let mut own = object.dict().ok_or_else(missing)?.clone();
        let old = Edit::new(self, page)?;
        let (number, followers) = (if let Object::Ref(num, _) = old.annotations[id] { Some(num) } else { None }, old.followers(id));
        let without = self.remove_annotation(page, id)?;
        let mut edit = Edit::new(&without, to)?;
        own.0.insert("P".into(), Object::Ref(edit.num, without.file.generation(edit.num)));
        // Its pop-up was for the other page. What it says can be in there.
        if !own.has("Contents") && !now.text.is_empty() {
            own.0.insert("Contents".into(), string(&now.text));
        }
        own.0.remove("Popup");
        let id = edit.put(None, own);
        edit.put_followers(followers, number, id);
        let there = edit.done();
        let now_there = there.annotations(to).into_iter().find(|a| a.id == id).ok_or_else(missing)?;
        let change = match now.kind {
            // These know how they are turned, also if the pages are not turned alike.
            Kind::Text | Kind::Picture | Kind::Figure(_) => Change::Shape(Shape { center: middle, ..now.shape }),
            _ => {
                let r = now_there.rect;
                Change::Move(middle.0 - (r[0] + r[2]) / 2.0, middle.1 - (r[1] + r[3]) / 2.0)
            }
        };
        Ok((there.change_annotation(to, id, change)?, id))
    }

    /// A version in which each stroke of a drawing is a drawing of its own, and their ids.
    pub fn split_drawing(&self, page: usize, id: usize) -> Result<(Document, Vec<usize>), Error> {
        let missing = || Error("it is not there any more".into());
        let now = self.annotations(page).into_iter().find(|a| a.id == id && a.kind == Kind::Drawing && !a.locked).ok_or_else(missing)?;
        let mut edit = Edit::new(self, page)?;
        let mut like = self.file.resolve(&edit.annotations[id]).dict().ok_or_else(missing)?.clone();
        // What was said about it stays with the first.
        for key in ["NM", "Popup", "Contents", "RC"] {
            like.0.remove(key);
        }
        let mut ids = vec![id];
        ids.extend(now.strokes.iter().skip(1).map(|_| edit.put(None, like.clone())));
        let mut new = edit.done();
        for (id, stroke) in ids.iter().zip(now.strokes.iter()) {
            new = new.redraw(page, *id, std::slice::from_ref(stroke))?;
        }
        Ok((new, ids))
    }

    /// Whether these are drawings that can be one: they have the same colour and thickness, as a drawing has only one of each.
    pub fn can_join(drawings: &[Annotation]) -> bool {
        let same = |a: &Annotation, b: &Annotation| a.color == b.color && (a.width - b.width).abs() < 0.01 && (a.opacity - b.opacity).abs() < 0.01;
        drawings.len() > 1 && drawings.iter().all(|a| a.kind == Kind::Drawing && !a.locked && same(a, &drawings[0]))
    }

    /// A version in which several drawings are one, and its id.
    pub fn join_drawings(&self, page: usize, ids: &[usize]) -> Result<(Document, usize), Error> {
        let all: Vec<Annotation> = self.annotations(page).into_iter().filter(|a| ids.contains(&a.id)).collect();
        if !Self::can_join(&all) {
            return Err(Error("they have different colours or thicknesses".into()));
        }
        let strokes: Vec<Vec<(f32, f32)>> = all.iter().flat_map(|a| a.strokes.iter().cloned()).collect();
        let rest: Vec<usize> = all[1..].iter().map(|a| a.id).collect();
        // Those after the first one go, so that its id stays.
        Ok((self.redraw(page, all[0].id, &strokes)?.remove_several(page, &rest)?, all[0].id))
    }

    /// A version with something like this on a page, with its middle at a point there, and its id.
    pub(crate) fn placed_again(&self, a: &Dict, page: usize, middle: (f32, f32)) -> Result<(Document, usize), Error> {
        let mut edit = Edit::new(self, page)?;
        let mut own = a.clone();
        own.0.insert("P".into(), Object::Ref(edit.num, self.file.generation(edit.num)));
        let id = edit.put(None, own);
        let there = edit.done();
        let now = there.annotations(page).into_iter().find(|a| a.id == id).ok_or_else(|| Error("it is not there any more".into()))?;
        let r = now.rect;
        let by = Change::Move(middle.0 - (r[0] + r[2]) / 2.0, middle.1 - (r[1] + r[3]) / 2.0);
        Ok((there.change_annotation(page, id, by)?, id))
    }

    /// A version in which text boxes made here are drawn again after their pages were scaled, by how much each was. The margin
    /// around their text always has the same width, so that their lines would break elsewhere once they are changed.
    pub(crate) fn with_texts_redrawn(&self, pages: &[(usize, f32)]) -> Result<Document, Error> {
        let mut changes = vec![];
        for (page, scale) in pages {
            let boxes = self.annotations(*page).into_iter().filter(|a| a.kind == Kind::Text);
            let mut edit = Edit::new(self, *page)?;
            for now in boxes {
                let object = self.file.resolve(&edit.annotations[now.id]);
                let Some(mut a) = object.dict().cloned() else { continue };
                if !self.normal_appearance(&a).is_some_and(|f| f.dict.has("PdfrondFull")) {
                    continue;
                }
                // What is inside of the margin was scaled, and a little more keeps rounding from breaking a line.
                let more = 2.0 * PADDING * (1.0 - scale);
                let shape = Shape { size: (now.shape.size.0 + more + 0.05, now.shape.size.1 + more), ..now.shape };
                if !shape.is_valid() {
                    continue;
                }
                // It keeps its lines for now, even if there is more room beside it.
                let grows = a.0.remove(GROWS);
                edit.text(&mut a, shape, &now.text, &now.faces, now.text_size, now.color);
                a.0.extend(grows.map(|g| (GROWS.into(), g)));
                edit.put(Some(now.id), a);
            }
            changes.append(&mut edit.changes);
        }
        Ok(self.with(changes))
    }

    /// A copy without annotations, of which nothing is left in its file either.
    pub fn without_annotations(&self) -> Result<Document, Error> {
        let data = match self.stripped()? {
            // Other parts of the file can still refer to them, such as what it says about its structure.
            Some((new, _, gone)) => new.with(gone.into_iter().map(|num| (num, Object::Null))).file.save_anew(),
            None => self.file.save_anew(),
        };
        self.reopen(data)
    }

    /// The strokes of a drawing on the displayed page, and their width.
    fn strokes(&self, page: &Page, a: &Dict) -> (Vec<Vec<(f32, f32)>>, f32) {
        let shown = page_transform(page, 1.0);
        let list = self.file.get(a, "InkList");
        let points = |s: &Object| self.file.numbers(s).chunks_exact(2).map(|p| apply(shown, (p[0] as f32, p[1] as f32))).collect();
        let style = self.file.get(a, "BS");
        let border = self.file.numbers(a.raw("Border"));
        let width = style.dict().and_then(|s| self.file.get(s, "W").num()).or(border.get(2).copied()).unwrap_or(1.0) as f32;
        (list.array().unwrap_or_default().iter().map(points).collect(), width)
    }

    /// What is shown inside a picture's box, and its extent in its own coordinates.
    fn inner(&self, page: &Page, a: &Dict, rect: [f32; 4]) -> Option<(Object, [f32; 4])> {
        let form = self.normal_appearance(a)?;
        if let Some(unit) = self.numbers(&form.dict, "PdfrondUnit") {
            let resources = self.file.get(&form.dict, "Resources");
            let objects = self.file.get(resources.dict()?, "XObject");
            return Some((objects.dict()?.raw("X").clone(), unit));
        }
        // From another program: wrap its appearance as it is, but without its turn, which the box has now.
        let appearance = self.file.get(a, "AP");
        let unit: [f32; 4] = self.numbers(&form.dict, "BBox")?;
        if !self.only_turned(page, &form.dict, rect) {
            let m: [f32; 6] = self.numbers(&form.dict, "Matrix")?;
            let unit = bounds(corners(unit).map(|p| apply(Transform::from_row(m[0], m[1], m[2], m[3], m[4], m[5]), p)));
            return Some((appearance.dict()?.raw("N").clone(), unit));
        }
        let mut plain = (*form).clone();
        let turned = plain.dict.0.remove("Matrix").is_some();
        let original = appearance.dict()?.raw("N").clone();
        let unit = bounds([(unit[0], unit[1]), (unit[2], unit[3])]);
        Some((if turned { Object::Stream(plain.into()) } else { original }, unit))
    }

    /// A new document with a picture on a page of its size.
    /// A document with one empty page.
    pub fn blank(width: f32, height: f32) -> Result<Document, Error> {
        let plain = format!(
            "%PDF-1.7\n1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj 2 0 obj <</Type/Pages/Count 1/Kids[3 0 R]>> endobj\n\
             3 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 {width:.2} {height:.2}]/Resources<<>>>> endobj\ntrailer <</Root 1 0 R/Size 4>>"
        );
        // Written again, as files are, with a table of where everything is.
        Document::open(Document::open(plain.into_bytes())?.save())
    }

    pub fn from_picture(picture: &Picture) -> Result<Document, Error> {
        // As large as on a screen at 100%, but photos no larger than a sheet of A4.
        let (w, h) = (picture.width as f32 * 0.75, picture.height as f32 * 0.75);
        let scale = (842.0 / w.max(h)).min(1.0);
        let (w, h) = ((w * scale).max(3.0), (h * scale).max(3.0));
        let plain = format!(
            "%PDF-1.7\n1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj 2 0 obj <</Type/Pages/Count 1/Kids[3 0 R]>> endobj\n\
             3 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 {w:.2} {h:.2}]>> endobj\ntrailer <</Root 1 0 R/Size 4>>"
        );
        let empty = Document::open(plain.into_bytes())?;
        let mut edit = Edit::new(&empty, 0)?;
        let image = edit.add_picture(picture);
        let content = edit.add(stream(Dict::default(), format!("q {w:.2} 0 0 {h:.2} 0 0 cm /Im Do Q").into_bytes()));
        let objects = Object::Dict(Arc::new(dict([("Im", image)])));
        let mut page = (*edit.page.dict).clone();
        page.0.insert("Contents".into(), content);
        page.0.insert("Resources".into(), Object::Dict(Arc::new(dict([("XObject", objects)]))));
        edit.changes.push((edit.num, Object::Dict(page.into())));
        Document::open(empty.with(edit.changes).save())
    }
}

impl Edit<'_> {
    /// A form with a stamp, and its size.
    fn stamp(&mut self, stamp: &RubberStamp) -> (Object, (f32, f32)) {
        let (rows, (w, h)) = self.document.stamp_rows(stamp);
        let [r, g, b] = fraction(stamp.color);
        let line = STAMP_LINE;
        let frame = round_box([line / 2.0, line / 2.0, w - line / 2.0, h - line / 2.0], 6.0);
        let mut content = format!("{r:.3} {g:.3} {b:.3} RG {r:.3} {g:.3} {b:.3} rg {line} w {frame}S\n");
        for (i, (runs, size, base)) in rows.iter().enumerate() {
            let mut x = (w - runs.iter().map(Run::width).sum::<f32>()) / 2.0;
            for run in runs {
                match run {
                    Run::Text(bytes, ..) => {
                        let _ = write!(content, "BT /F{i} {size:.3} Tf {x:.3} {base:.3} Td <");
                        bytes.iter().for_each(|b| {
                            let _ = write!(content, "{b:02X}");
                        });
                        content.push_str("> Tj ET\n");
                    }
                    Run::Outline(path, ..) => draw_outline(&mut content, path, size / 1000.0, x, *base),
                }
                x += run.width();
            }
        }
        let fonts = [("F0", STAMP_FACE), ("F1", Face::default())].map(|(n, f)| (n, self.add(Object::Dict(standard_font(f).into()))));
        let resources = dict([("Font", Object::Dict(dict(fonts).into()))]);
        let form = dict([
            ("Type", name("XObject")),
            ("Subtype", name("Form")),
            ("BBox", numbers([0.0, 0.0, w, h])),
            ("Resources", Object::Dict(resources.into())),
        ]);
        (self.add(compressed(form, content.as_bytes())), (w, h))
    }

    fn add_picture(&mut self, picture: &Picture) -> Object {
        picture_object(picture, &mut |object| self.add(object))
    }
}

const STAMP_LINE: f32 = 2.0;
const STAMP_FACE: Face = Face { family: Family::Sans, bold: true, italic: false, color: None };

fn capital(word: &str) -> String {
    let mut chars = word.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

/// A path around a box with round corners.
fn round_box([l, b, r, t]: [f32; 4], round: f32) -> String {
    let k = round * 0.4477;
    let mut out = format!("{:.3} {b:.3} m {:.3} {b:.3} l ", l + round, r - round);
    let _ = write!(out, "{:.3} {b:.3} {r:.3} {:.3} {r:.3} {:.3} c {r:.3} {:.3} l ", r - k, b + k, b + round, t - round);
    let _ = write!(out, "{r:.3} {:.3} {:.3} {t:.3} {:.3} {t:.3} c {:.3} {t:.3} l ", t - k, r - k, r - round, l + round);
    let _ = write!(out, "{:.3} {t:.3} {l:.3} {:.3} {l:.3} {:.3} c {l:.3} {:.3} l ", l + k, t - k, t - round, b + round);
    let _ = write!(out, "{l:.3} {:.3} {:.3} {b:.3} {:.3} {b:.3} c h ", b + k, l + k, l + round);
    out
}

impl Document {
    /// How large a stamp is, in points.
    pub fn stamp_size(&self, stamp: &RubberStamp) -> (f32, f32) {
        self.stamp_rows(stamp).1
    }

    /// The lines of a stamp with their size and height above its bottom, and how large it is.
    fn stamp_rows(&self, stamp: &RubberStamp) -> (Vec<(Vec<Run>, f32, f32)>, (f32, f32)) {
        let row = |face: Face, text: &str, size: f32| lay_out(self, &standard_font(face), text, size, f32::MAX).into_iter().flatten().collect::<Vec<Run>>();
        let title = row(STAMP_FACE, &stamp.name.to_uppercase(), 24.0);
        let (rows, high) = if stamp.details.is_empty() {
            (vec![(title, 24.0, 10.4)], 38.0)
        } else {
            (vec![(title, 24.0, 21.0), (row(Face::default(), stamp.details, 9.0), 9.0, 8.5)], 48.0)
        };
        let wide = rows.iter().map(|r| r.0.iter().map(Run::width).sum::<f32>()).fold(0.0, f32::max);
        (rows, (wide + 24.0, high))
    }
}

/// Puts a picture in a file with `add`, which returns a reference to what it gets.
pub(crate) fn picture_object(picture: &Picture, add: &mut dyn FnMut(Object) -> Object) -> Object {
    let mut dict = picture.dict.clone();
    if let Some(mask) = &picture.mask {
        let mut about = Picture::base(picture.width, picture.height, "DeviceGray");
        about.0.insert("Filter".into(), name("FlateDecode"));
        about.0.insert("DecodeParms".into(), Picture::predictor(picture.width, 1));
        let mask = add(stream(about, mask.clone()));
        dict.0.insert("SMask".into(), mask);
    }
    let image = add(stream(dict, picture.data.clone()));
    let Some(m) = picture.turn else { return image };
    let objects = Object::Dict(Arc::new(self::dict([("I", image)])));
    let form = self::dict([
        ("Type", name("XObject")),
        ("Subtype", name("Form")),
        ("BBox", numbers([0.0, 0.0, 1.0, 1.0])),
        ("Resources", Object::Dict(Arc::new(self::dict([("XObject", objects)])))),
    ]);
    add(stream(form, format!("q {} {} {} {} {} {} cm /I Do Q", m[0], m[1], m[2], m[3], m[4], m[5]).into_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Show;

    const RED: Rgb = [220, 30, 30];

    fn blank(rotate: i32) -> Document {
        let file = format!(
            "%PDF-1.7\n1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj 2 0 obj <</Type/Pages/Count 1/Kids[3 0 R]>> endobj\n\
             3 0 obj <</Type/Page/Parent 2 0 R/MediaBox[10 20 310 220]/Rotate {rotate}>> endobj\ntrailer <</Root 1 0 R/Size 4>>"
        );
        Document::open(file.into_bytes()).unwrap()
    }

    fn near(a: Shape, b: Shape) -> bool {
        let list = |s: Shape| [&[s.center.0, s.center.1, s.size.0, s.size.1, s.angle][..], &s.crop].concat();
        list(a).iter().zip(list(b)).all(|(a, b)| (a - b).abs() < 0.05)
    }

    fn pixel(document: &Document, x: f32, y: f32) -> [u8; 3] {
        let page = document.render(0, 2.0).unwrap();
        let at = ((y * 2.0) as usize * page.width as usize + (x * 2.0) as usize) * 4;
        page.rgba[at..at + 3].try_into().unwrap()
    }

    /// Red on the left and green on the right, with a blue bottom half.
    fn picture() -> Picture {
        let pixel = |i: usize| match (i % 40, i / 40) {
            (_, 10..) => [0, 0, 255, 255],
            (0..20, _) => [255, 0, 0, 255],
            _ => [0, 255, 0, 255],
        };
        Picture::from_rgba(40, 20, &(0..800).flat_map(pixel).collect::<Vec<_>>()).unwrap()
    }

    #[test]
    fn comments_stay_upright_on_turned_pages() {
        for rotate in [0, 90, 180, 270] {
            let (page, id) = blank(rotate).annotate(0, New::Comment { at: (50.0, 60.0), text: "Hello", color: RED }).unwrap();
            let rect = page.annotations(0)[id].rect;
            assert!(near(Shape::new(rect), Shape::new([50.0, 60.0, 70.0, 80.0])), "{rotate}: {rect:?}");
            // The body of the bubble is at the top, and its tip at the bottom left.
            assert_eq!(pixel(&page, 67.0, 63.0), RED, "{rotate}");
            assert_eq!(pixel(&page, 56.0, 75.5), RED, "{rotate}");
            assert_eq!(pixel(&page, 67.0, 77.0), [255; 3], "{rotate}");
        }
    }

    #[test]
    fn keeps_the_look_of_other_programs() {
        let file = "%PDF-1.7\n1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj 2 0 obj <</Type/Pages/Count 2/Kids[3 0 R 4 0 R]>> endobj\n\
             3 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 200 200]/Annots[5 0 R 5 0 R 6 0 R 7 0 R 8 0 R 9 0 R]>> endobj\n\
             4 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 200 200]/Annots[7 0 R]>> endobj\n\
             5 0 obj <</Type/Annot/Subtype/Text/Rect[0 0 20 20]/Popup 6 0 R>> endobj 6 0 obj <</Type/Annot/Subtype/Popup/Rect[0 0 9 9]>> endobj\n\
             7 0 obj <</Type/Annot/Subtype/FreeText/Rect[20 150 120 180]/C[0 0 1]/DA(1 g /Helv 12 Tf)/DS(color:#FFFF00)/Contents(Hi)>> endobj\n\
             8 0 obj <</Type/Annot/Subtype/Ink/Rect[10 10 90 90]/InkList[]>> endobj\n\
             9 0 obj <</Type/Annot/Subtype/Highlight/Rect[100 20 180 100]/C[1 1 0]/QuadPoints[100 40 160 100 120 20 180 80]>> endobj\n\
             trailer <</Root 1 0 R/Size 4294967295>>";
        let page = Document::open(file.as_bytes().to_vec()).unwrap();
        let kinds: Vec<Kind> = page.annotations(0).iter().map(|a| a.kind).collect();
        assert_eq!(kinds, [Kind::Comment, Kind::Comment, Kind::Text, Kind::Drawing, Kind::Mark(Mark::Highlight)]);
        assert_eq!(page.remove_annotation(0, 0).unwrap().annotations(0).len(), 3);
        // A text box keeps its background, and the same one on the other page stays as it is.
        assert_eq!(page.annotations(0)[2].color, [255, 255, 0]);
        let changed = page.change_annotation(0, 3, Change::Color(RED)).unwrap();
        assert_eq!(pixel(&changed, 110.0, 30.0), [0, 0, 255]);
        assert_eq!((changed.annotations(0)[2].color, changed.annotations(1)[0].color), (RED, [255, 255, 0]));
        assert!(page.change_annotation(0, 4, Change::Color(RED)).is_err());
        // A slanted highlight stays slanted.
        let changed = page.change_annotation(0, 5, Change::Color([0, 255, 0])).unwrap();
        assert_eq!(pixel(&changed, 140.0, 140.0), [0, 255, 0]);
        assert_eq!(pixel(&changed, 105.0, 105.0), [255; 3]);
    }

    #[test]
    fn resizing_a_mirrored_stamp_keeps_it_mirrored() {
        for (rotate, matrix) in [(0, "-1 0 0 1 0 0"), (90, "-1 0 0 1 0 0"), (90, "1 0 0 1 0 0"), (0, "0 1 -1 0 0 0"), (270, "0 1 -1 0 0 0")] {
            let content = "1 0 0 rg 0 0 10 10 re f 0 0 1 rg 10 0 10 10 re f 0 1 0 rg 0 10 20 10 re f";
            let file = format!(
                "%PDF-1.7\n1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj 2 0 obj <</Type/Pages/Count 1/Kids[3 0 R]>> endobj\n\
                 3 0 obj <</Type/Page/Parent 2 0 R/Rotate {rotate}/MediaBox[0 0 200 200]/Annots[4 0 R]>> endobj\n\
                 4 0 obj <</Type/Annot/Subtype/Stamp/Rect[60 80 140 120]/AP<</N 5 0 R>>>> endobj\n\
                 5 0 obj <</Type/XObject/Subtype/Form/BBox[0 0 20 20]/Matrix[{matrix}]/Length {}>> stream\n{content}\nendstream endobj\n\
                 trailer <</Root 1 0 R/Size 6>>",
                content.len()
            );
            let page = Document::open(file.into_bytes()).unwrap();
            let stamp = page.annotations(0)[0].clone();
            let same = page.change_annotation(0, 0, Change::Shape(stamp.shape)).unwrap();
            assert!(near(Shape::new(stamp.rect), Shape::new(same.annotations(0)[0].rect)));
            let [l, t, r, b] = stamp.rect;
            for (x, y) in [(0.2, 0.2), (0.8, 0.2), (0.2, 0.8), (0.8, 0.8)] {
                let at = (l + (r - l) * x, t + (b - t) * y);
                assert_eq!(pixel(&page, at.0, at.1), pixel(&same, at.0, at.1), "{rotate} {matrix} {x} {y}");
            }
        }
    }

    #[test]
    fn faces_stay_with_their_text() {
        let bold = Face { bold: true, ..Face::default() };
        let mono = Face { family: Family::Mono, italic: true, color: Some([1, 0, 254]), ..Face::default() };
        assert_eq!(Face::tidy(&[(0, Face::default()), (3, bold), (3, mono), (5, mono), (9, bold)], 9), [(3, mono)]);
        let faces = Face::set(&[], 2..5, 9, |f| Face { bold: true, ..f });
        assert_eq!(faces, [(2, bold), (5, Face::default())]);
        assert_eq!(Face::set(&faces, 0..9, 9, |f| Face { bold: false, ..f }), []);
        for n in 0..Face::COUNT {
            let face = Face { color: (n % 2 == 0).then_some([n as u8, 255, 0]), ..Face::from_number(n) };
            assert_eq!((Face::from_number(n).number(), Face::from_code(face.code())), (n, face));
        }

        let shape = Shape { center: (100.0, 50.0), size: (160.0, 10.0), ..Shape::new([0.0; 4]) };
        let text = "Some bold and mono words that need lines";
        let faces = [(5, bold), (9, Face::default()), (14, mono)];
        let (page, id) = blank(0).annotate(0, New::Text { shape, text, faces: &faces, size: 10.0, color: RED, grows: false }).unwrap();
        let added = page.annotations(0).remove(id);
        assert_eq!((added.text.as_str(), added.faces.as_slice()), (text, &faces[..]));
        assert_eq!(page.page_text(0).slice(0..usize::MAX).split_whitespace().collect::<Vec<_>>().join(" "), text);
        // Bold is wider, and a cursor has to know.
        let places = |p: &Document| p.text_rows(0, id, text)[0].places[9].1;
        let plain = page.change_annotation(0, id, Change::Styled(text, &[])).unwrap();
        assert!(places(&page) > places(&plain) + 1.0);
        // They survive other changes and saving, but not another program changing the text.
        let page = page.change_annotation(0, id, Change::TextSize(12.0)).unwrap();
        let page = Document::open(page.save()).unwrap();
        assert_eq!(page.annotations(0)[id].faces, faces);
    }

    #[test]
    fn round_corners_are_where_they_are_drawn() {
        let look = |round, fill| New::Figure { figure: Figure::Box, shape: Shape::new([20.0, 20.0, 180.0, 120.0]), width: 3.0, color: RED, fill, fill_opacity: 1.0, round, dash: Default::default(), ends: Default::default() };
        let (page, _) = blank(0).annotate(0, look(40.0, None)).unwrap();
        let a = page.annotations(0).remove(0);
        // The middle of the round corner, which is far from the sharp one.
        let corner = 20.0 + 40.0 * (1.0 - std::f32::consts::FRAC_1_SQRT_2) + 1.0;
        assert_eq!(pixel(&page, corner, corner), RED);
        assert!(a.contains((corner, corner)) && a.contains((100.0, 21.0)) && !a.contains((22.0, 22.0)) && !a.contains((100.0, 70.0)));
        assert!(a.surrounds((100.0, 70.0)) && !a.surrounds((22.0, 22.0)));
        let sharp = blank(0).annotate(0, look(0.0, Some(RED))).unwrap().0.annotations(0).remove(0);
        assert!(sharp.contains((22.0, 22.0)) && sharp.contains((100.0, 70.0)));
    }

    #[test]
    fn figures() {
        let (blue, white) = ([0, 0, 255], [255; 3]);
        let shape = Shape { center: (100.0, 50.0), size: (80.0, 40.0), ..Shape::new([0.0; 4]) };
        for figure in [Figure::Box, Figure::Oval] {
            let new = New::Figure { figure, shape, width: 4.0, color: RED, fill: Some(blue), fill_opacity: 1.0, round: 10.0, dash: Default::default(), ends: Default::default() };
            let (page, id) = blank(0).annotate(0, new).unwrap();
            // The line, the inside and a corner, which is round in both.
            let at = |p: &Document| [(61.0, 50.0), (100.0, 50.0), (61.0, 31.0)].map(|(x, y)| pixel(p, x, y));
            assert_eq!(at(&page), [RED, blue, white], "{figure:?}");
            let page = Document::open(page.save()).unwrap();
            let a = page.annotations(0).remove(id);
            assert_eq!((a.kind, a.fill, a.width, a.round, a.color), (Kind::Figure(figure), Some(blue), 4.0, 10.0, RED));
            assert!(a.contains((100.0, 50.0)) && !a.contains((100.0, 90.0)));
            let empty = page.change_annotation(0, id, Change::Fill(None)).unwrap();
            assert_eq!(at(&empty), [RED, white, white]);
            // What is inside can be reached now.
            let a = empty.annotations(0).remove(id);
            assert!(!a.contains((100.0, 50.0)) && a.contains((61.0, 50.0)));
            let turned = page.change_annotation(0, id, Change::Shape(Shape { angle: 90.0, ..shape })).unwrap();
            assert_eq!([pixel(&turned, 100.0, 12.0), pixel(&turned, 61.0, 50.0)], [RED, white]);
            let plain = page.change_annotation(0, id, Change::Width(0.0)).unwrap();
            assert_eq!(pixel(&plain, 61.5, 50.0), blue);
        }
    }

    #[test]
    fn lines_have_ends_and_dashes() {
        let white = [255; 3];
        let shape = Figure::Line.between((20.0, 50.0), (180.0, 50.0), 4.0);
        let new = |ends, dash| {
            let new = New::Figure { figure: Figure::Line, shape, width: 4.0, color: RED, fill: None, fill_opacity: 1.0, round: 0.0, dash, ends };
            let (page, id) = blank(0).annotate(0, new).unwrap();
            (Document::open(page.save()).unwrap(), id)
        };
        for from in End::ALL {
            for to in End::ALL {
                let (page, id) = new([from, to], Dash::Solid);
                let a = page.annotations(0).remove(id);
                assert_eq!((a.kind, a.ends), (Kind::Figure(Figure::with_ends([from, to])), [from, to]));
                assert!((a.rect[0] - 20.0).abs() < 1.0 && (a.rect[2] - 180.0).abs() < 1.0, "{:?}", a.rect);
                assert_eq!(pixel(&page, 100.0, 50.0), RED);
                // Beside the line there is only something at its ends.
                let beside = |at: &[f32]| at.iter().any(|x| pixel(&page, *x, 45.0) != white);
                assert_eq!([beside(&[21.0, 27.0, 36.0]), beside(&[100.0]), beside(&[179.0, 173.0, 164.0])], [from != End::None, false, to != End::None], "{from:?} {to:?}");
            }
        }
        for dash in Dash::ALL {
            let (page, id) = new([End::None; 2], dash);
            assert_eq!(page.annotations(0)[id].dash, dash);
            let gaps = (30..170).filter(|x| pixel(&page, *x as f32, 50.0) == white).count();
            assert_eq!(gaps > 20, dash != Dash::Solid, "{dash:?} {gaps}");
            // It stays with other changes, and can become another one.
            let blue = page.change_annotation(0, id, Change::Color([0, 0, 255])).unwrap();
            assert_eq!(blue.annotations(0)[id].dash, dash);
            let arrow = blue.change_annotation(0, id, Change::Ends([End::Circle, End::Open])).unwrap();
            assert_eq!((arrow.annotations(0)[id].kind, arrow.annotations(0)[id].dash), (Kind::Figure(Figure::Arrow), dash));
            let again = arrow.change_annotation(0, id, Change::Ends([End::None; 2])).unwrap().change_annotation(0, id, Change::Dash(Dash::Solid)).unwrap();
            assert_eq!((again.annotations(0)[id].kind, again.annotations(0)[id].dash), (Kind::Figure(Figure::Line), Dash::Solid));
        }
        let shape = Shape::new([20.0, 20.0, 180.0, 80.0]);
        for figure in [Figure::Box, Figure::Oval, Figure::Triangle] {
            let new = New::Figure { figure, shape, width: 3.0, color: RED, fill: None, fill_opacity: 1.0, round: 0.0, dash: Dash::Dotted, ends: Default::default() };
            let (page, id) = blank(0).annotate(0, new).unwrap();
            assert_eq!(Document::open(page.save()).unwrap().annotations(0)[id].dash, Dash::Dotted);
        }
    }

    #[test]
    fn lines_arrows_and_triangles() {
        let white = [255; 3];
        for (turned, figure) in [(0, Figure::Line), (90, Figure::Line), (0, Figure::Arrow), (180, Figure::Arrow)] {
            let shape = figure.between((40.0, 30.0), (120.0, 90.0), 4.0);
            let ends = if figure == Figure::Arrow { [End::None, End::Arrow] } else { Default::default() };
            let new = New::Figure { figure, shape, width: 4.0, color: RED, fill: None, fill_opacity: 1.0, round: 0.0, dash: Dash::Solid, ends };
            let (page, id) = blank(turned).annotate(0, new).unwrap();
            let page = Document::open(page.save()).unwrap();
            let a = page.annotations(0).remove(id);
            assert_eq!((a.kind, a.width), (Kind::Figure(figure), 4.0), "{turned}");
            assert!((a.shape.angle - shape.angle).abs() < 0.1 && (a.shape.size.0 - 100.0).abs() < 0.1, "{:?}", a.shape);
            assert_eq!([pixel(&page, 80.0, 60.0), pixel(&page, 80.0, 40.0)], [RED, white]);
            assert!(a.contains((80.0, 60.0)) && !a.contains((80.0, 40.0)));
            // Only an arrow is that wide close to its end.
            let beside = pixel(&page, 111.0, 75.0) != white;
            assert_eq!(beside, figure == Figure::Arrow, "{turned}");
        }
        let shape = Shape { center: (100.0, 50.0), size: (80.0, 60.0), ..Shape::new([0.0; 4]) };
        let new = New::Figure { figure: Figure::Triangle, shape, width: 2.0, color: RED, fill: Some([0, 0, 255]), fill_opacity: 1.0, round: 0.0, dash: Default::default(), ends: Default::default() };
        let (page, id) = blank(0).annotate(0, new).unwrap();
        assert_eq!([pixel(&page, 100.0, 60.0), pixel(&page, 100.0, 79.0), pixel(&page, 64.0, 25.0)], [[0, 0, 255], RED, white]);
        let a = page.annotations(0).remove(id);
        assert_eq!(a.kind, Kind::Figure(Figure::Triangle));
        assert!(a.contains((100.0, 60.0)) && !a.contains((66.0, 25.0)));
    }

    #[test]
    fn order_of_what_lies_on_top() {
        let blue = [0, 0, 255];
        let across = |y: f32| [vec![(20.0, y), (100.0, y)]];
        let sloping = [vec![(20.0, 20.0), (180.0, 90.0)]];
        let (thin, _) = blank(0).annotate(0, New::Drawing { strokes: &sloping, width: 2.0, color: RED }).unwrap();
        let thin = &thin.annotations(0)[0];
        assert!(thin.contains((100.0, 55.0)) && thin.contains((20.0, 20.0)) && !thin.contains((100.0, 35.0)) && !thin.contains((40.0, 80.0)));
        let (page, a) = blank(0).annotate(0, New::Drawing { strokes: &across(50.0), width: 10.0, color: RED }).unwrap();
        let (page, _) = page.annotate(0, New::Drawing { strokes: &across(90.0), width: 4.0, color: RED }).unwrap();
        let (page, c) = page.annotate(0, New::Drawing { strokes: &across(50.0), width: 10.0, color: blue }).unwrap();
        assert_eq!(pixel(&page, 60.0, 50.0), blue);
        // The one that it does not touch does not count.
        let (forward, id) = page.restack(0, a, Stack::Forward).unwrap().unwrap();
        assert_eq!((id, pixel(&forward, 60.0, 50.0), forward.annotations(0)[id].color), (2, RED, RED));
        assert!(forward.restack(0, id, Stack::Forward).unwrap().is_none() && forward.restack(0, id, Stack::Front).unwrap().is_none());
        let (back, id) = page.restack(0, c, Stack::Back).unwrap().unwrap();
        assert_eq!((id, pixel(&back, 60.0, 50.0)), (0, RED));
        let (backward, id) = page.restack(0, c, Stack::Backward).unwrap().unwrap();
        assert_eq!((id, pixel(&backward, 60.0, 50.0)), (0, RED));
    }

    #[test]
    fn things_go_to_other_pages() {
        for turned in [0, 90] {
            let two = blank(0).insert_pages(&blank(turned), 1).unwrap();
            let shape = Shape { center: (100.0, 50.0), size: (60.0, 20.0), ..Shape::new([0.0; 4]) };
            let (from, id) = two.annotate(0, New::Text { shape, text: "Moved", faces: &[], size: 10.0, color: RED, grows: false }).unwrap();
            let (there, id) = from.transfer(0, id, 1, (80.0, 60.0)).unwrap();
            let now = there.annotations(1).remove(id);
            assert!(there.annotations(0).is_empty() && now.text == "Moved" && now.shape.angle.abs() < 0.1, "{turned}");
            assert!((now.shape.center.0 - 80.0).abs() < 0.1 && (now.shape.center.1 - 60.0).abs() < 0.1, "{:?}", now.shape);
            assert_eq!(Document::open(there.save()).unwrap().annotations(1).len(), 1);
        }
        let two = blank(0).insert_pages(&blank(0), 1).unwrap();
        let strokes = [vec![(20.0, 50.0), (100.0, 50.0)]];
        let (from, id) = two.annotate(0, New::Drawing { strokes: &strokes, width: 10.0, color: RED }).unwrap();
        let (there, _) = from.transfer(0, id, 1, (70.0, 80.0)).unwrap();
        let r = there.render_some(1, 1.0, [70, 80, 1, 1], crate::Show::All).unwrap();
        assert_eq!(r.rgba[..3], RED);
    }

    #[test]
    fn fills_have_their_own_opacity() {
        let shape = Shape { center: (100.0, 50.0), size: (80.0, 40.0), ..Shape::new([0.0; 4]) };
        let look = |p: &Document, id: usize| {
            let a = p.annotations(0).remove(id);
            (a.opacity, a.fill_opacity)
        };
        // The line and the inside, as green, which neither of the colours has.
        let green = |p: &Document| [(61.0, 50.0), (100.0, 50.0)].map(|(x, y)| pixel(p, x, y)[1]);
        let half = 120..136;
        let new = New::Figure { figure: Figure::Box, shape, width: 4.0, color: RED, fill: Some([0, 0, 255]), fill_opacity: 0.5, round: 0.0, dash: Dash::Solid, ends: Default::default() };
        let (page, id) = blank(0).annotate(0, new).unwrap();
        let page = Document::open(page.save()).unwrap();
        assert_eq!(look(&page, id), (1.0, 0.5));
        let red = pixel(&page, 61.0, 50.0)[1];
        assert!(red == RED[1] && half.contains(&green(&page)[1]), "{:?}", green(&page));
        // Each stays as it is while the other changes.
        let whole = page.change_annotation(0, id, Change::FillOpacity(1.0)).unwrap();
        assert_eq!((look(&whole, id), green(&whole)[1]), ((1.0, 1.0), 0));
        let line = whole.change_annotation(0, id, Change::Opacity(0.5)).unwrap();
        assert_eq!((look(&line, id), green(&line)[1]), ((0.5, 1.0), 0));
        assert!(green(&line)[0] > RED[1] + 80, "{:?}", green(&line));
        let wider = page.change_annotation(0, id, Change::Width(6.0)).unwrap();
        assert_eq!(look(&wider, id), (1.0, 0.5));
        let both = page.change_annotation(0, id, Change::Opacity(0.5)).unwrap();
        assert_eq!(look(&both, id), (0.5, 0.5));
        // A line has nothing to fill.
        let new = New::Figure { figure: Figure::Line, shape, width: 4.0, color: RED, fill: None, fill_opacity: 0.5, round: 0.0, dash: Dash::Solid, ends: Default::default() };
        let (page, id) = blank(0).annotate(0, new).unwrap();
        assert_eq!(look(&page, id), (1.0, 1.0));
        assert!(page.change_annotation(0, id, Change::FillOpacity(0.5)).is_err());
    }

    #[test]
    fn opacity_and_markers() {
        let strokes = [vec![(20.0, 50.0), (100.0, 50.0)]];
        let yellow = [255, 255, 0];
        let (page, id) = blank(0).annotate(0, New::Drawing { strokes: &strokes, width: 10.0, color: RED }).unwrap();
        assert_eq!((page.annotations(0)[id].opacity, pixel(&page, 60.0, 50.0)), (1.0, RED));
        let half = page.change_annotation(0, id, Change::Opacity(0.5)).unwrap();
        let [r, g, _] = pixel(&half, 60.0, 50.0);
        assert!(half.annotations(0)[id].opacity == 0.5 && r > 230 && (135..150).contains(&g), "{r} {g}");
        // It stays with other changes, and can go again.
        let blue = half.change_annotation(0, id, Change::Color([0, 0, 255])).unwrap();
        assert!((120..136).contains(&pixel(&blue, 60.0, 50.0)[0]));
        let whole = blue.change_annotation(0, id, Change::Opacity(1.0)).unwrap();
        assert_eq!(pixel(&whole, 60.0, 50.0), [0, 0, 255]);
        // What is below a marker shows through.
        let (page, id) = whole.annotate(0, New::Marker { strokes: &strokes, width: 10.0, color: yellow }).unwrap();
        assert_eq!(pixel(&page, 60.0, 50.0), [0, 0, 0]);
        let page = page.change_annotation(0, id, Change::Width(20.0)).unwrap();
        assert_eq!((pixel(&page, 60.0, 50.0), pixel(&page, 60.0, 58.0)), ([0, 0, 0], yellow));
    }

    #[test]
    fn marks_turn_with_their_text() {
        for rotate in [0, 90] {
            let yellow = [255, 255, 0];
            let mark = New::Mark { mark: Mark::Highlight, parts: &[[20.0, 40.0, 60.0, 50.0]], turn: 0, color: yellow };
            let (page, id) = blank(rotate).annotate(0, mark).unwrap();
            let from = Shape::new([20.0, 40.0, 60.0, 50.0]);
            let new = page.turn_marks(0, &[id], &from, &Shape { angle: 90.0, ..from }).unwrap();
            let new = Document::open(new.save()).unwrap();
            assert_eq!(pixel(&new, 40.0, 60.0), yellow, "{rotate}");
            assert_eq!(pixel(&new, 25.0, 45.0), [255; 3], "{rotate}");
            let r = new.annotations(0)[id].parts[0];
            assert!((r[0] - 35.0).abs() < 0.1 && (r[1] - 25.0).abs() < 0.1 && (r[3] - 65.0).abs() < 0.1, "{r:?}");
        }
    }

    #[test]
    fn new_documents_can_be_changed() {
        let page = Document::blank(595.28, 841.89).unwrap();
        let shape = Shape { center: (100.0, 50.0), size: (160.0, 10.0), ..Shape::new([0.0; 4]) };
        let (page, _) = page.annotate(0, New::Text { shape, text: "one", faces: &[], size: 10.0, color: RED, grows: false }).unwrap();
        let page = Document::open(page.insert_pages(&Document::blank(100.0, 100.0).unwrap(), 1).unwrap().save()).unwrap();
        assert_eq!((page.page_count(), page.annotations(0).len(), page.page_size(1)), (2, 1, (100.0, 100.0)));
        assert!((page.page_size(0).0 - 595.28).abs() < 0.01);
    }

    #[test]
    fn text_boxes_grow() {
        let shape = Shape { center: (45.0, 50.0), size: (10.0, 20.0), ..Shape::new([0.0; 4]) };
        let new = New::Text { shape, text: "Hi", faces: &[], size: 10.0, color: RED, grows: true };
        let (page, id) = blank(0).annotate(0, new).unwrap();
        let at = |p: &Document| p.annotations(0)[id].clone();
        let left = |a: &Annotation| a.shape.center.0 - a.shape.size.0 / 2.0;
        let short = at(&page);
        assert!(short.grows && (left(&short) - 40.0).abs() < 0.01 && short.shape.size.0 < 30.0, "{:?}", short.shape);
        let page = page.change_annotation(0, id, Change::Styled("Hi there, more", &[])).unwrap();
        let long = at(&page);
        assert!((left(&long) - 40.0).abs() < 0.01 && long.shape.size.0 > short.shape.size.0 + 20.0);
        assert_eq!(page.text_rows(0, id, &long.text).len(), 1);
        // At the edge of the page it goes on in more lines.
        let text = "More words than there is room for on this page, so that they need lines";
        let page = page.change_annotation(0, id, Change::Styled(text, &[])).unwrap();
        let wide = page.page_size(0).0;
        assert!((left(&at(&page)) - 40.0).abs() < 0.01 && at(&page).rect[2] <= wide + 0.01 && page.text_rows(0, id, text).len() > 1);
        // With a fixed width it stays as it is, also after saving.
        let page = Document::open(page.change_annotation(0, id, Change::Grows(false)).unwrap().save()).unwrap();
        let fixed = page.change_annotation(0, id, Change::Styled("Hi", &[])).unwrap();
        assert!(!at(&fixed).grows && (at(&fixed).shape.size.0 - at(&page).shape.size.0).abs() < 0.01);
    }

    #[test]
    fn pages_can_be_copied() {
        let shape = Shape { center: (100.0, 50.0), size: (160.0, 10.0), ..Shape::new([0.0; 4]) };
        let two = blank(0).insert_pages(&blank(0), 1).unwrap();
        // The change is not in any file yet.
        let (two, _) = two.annotate(1, New::Text { shape, text: "copied", faces: &[], size: 10.0, color: RED, grows: false }).unwrap();
        let copied = two.delete_pages(&[0]).unwrap();
        for into in [&two, &blank(0)] {
            // Twice, as the same pages can be pasted again.
            let new = into.insert_pages(&copied, 0).unwrap().insert_pages(&copied, 0).unwrap();
            let new = Document::open(new.save()).unwrap();
            assert_eq!(new.page_count(), into.page_count() + 2);
            assert!((0..2).all(|p| new.annotations(p).len() == 1 && new.annotations(p)[0].text == "copied"));
        }
    }

    #[test]
    fn all_annotations_go_at_once() {
        let shape = Shape { center: (100.0, 50.0), size: (160.0, 10.0), ..Shape::new([0.0; 4]) };
        let empty = blank(0);
        assert!(empty.remove_annotations().is_err());
        let (page, _) = empty.annotate(0, New::Text { shape, text: "one", faces: &[], size: 10.0, color: RED, grows: false }).unwrap();
        let (page, _) = page.annotate(0, New::Comment { at: (50.0, 60.0), text: "two", color: RED }).unwrap();
        assert_eq!(page.remove_several(0, &[0, 1]).unwrap().annotations(0).len(), 0);
        assert_eq!(page.remove_several(0, &[0]).unwrap().annotations(0)[0].text, "two");
        let has = |d: &Document| d.save().windows(5).any(|w| w == b"(two)");
        let saved = Document::open(page.save()).unwrap();
        // Saving as usual only adds to the file.
        assert!(has(&saved) && has(&saved.remove_annotations().unwrap().0));
        let copy = saved.without_annotations().unwrap();
        assert!(!has(&copy) && copy.annotations(0).is_empty() && copy.page_count() == 1);
        let (cleared, count) = page.remove_annotations().unwrap();
        assert_eq!((count, cleared.annotations(0).len(), page.annotations(0).len()), (2, 0, 2));
        assert!(Document::open(cleared.save()).unwrap().annotations(0).is_empty());
    }

    fn page_with(annotations: &str, more: &str) -> Document {
        let file = format!(
            "%PDF-1.7\n1 0 obj <</Type/Catalog/Pages 2 0 R/StructTreeRoot 9 0 R>> endobj 2 0 obj <</Type/Pages/Count 1/Kids[3 0 R]>> endobj\n\
             3 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 300 200]/Annots[{annotations}]>> endobj\n{more}\ntrailer <</Root 1 0 R/Size 12>>"
        );
        Document::open(file.into_bytes()).unwrap()
    }

    #[test]
    fn nothing_is_left_of_what_was_deleted() {
        let holds = |d: &Document, text: &str| d.save().windows(text.len()).any(|w| w == text.as_bytes());
        // The pop-up and the structure of the document still refer to it, and a locked one with its answer stays.
        let page = page_with(
            "4 0 R 5 0 R 6 0 R 7 0 R",
            "4 0 obj <</Type/Annot/Subtype/Text/Rect[10 10 30 30]/Contents(Secret)/Popup 5 0 R>> endobj\n\
             5 0 obj <</Type/Annot/Subtype/Popup/Rect[10 10 30 30]/Parent 4 0 R>> endobj\n\
             6 0 obj <</Type/Annot/Subtype/Text/Rect[50 10 70 30]/F 64/Contents(Locked)>> endobj\n\
             7 0 obj <</Type/Annot/Subtype/Text/Rect[50 10 70 30]/IRT 6 0 R/Contents(Answer)>> endobj\n\
             9 0 obj <</Type/StructTreeRoot/K<</S/Annot/K<</Type/OBJR/Obj 4 0 R>>>>>> endobj",
        );
        let clean = page.without_annotations().unwrap();
        assert!(holds(&page, "Secret") && !holds(&clean, "Secret"));
        assert!(holds(&clean, "Locked") && holds(&clean, "Answer"));
    }

    #[test]
    fn a_copy_that_would_keep_annotations_is_refused() {
        let comment = "<</Type/Annot/Subtype/Text/Rect[10 10 30 30]/Contents(Secret)>>";
        let with = |annotations: &str| {
            let file = format!(
                "%PDF-1.7\n1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj\n\
                 2 0 obj <</Type/Pages/Count 2/Kids[3 0 R <</Type/Page/Parent 2 0 R/MediaBox[0 0 9 9]{annotations}>>]>> endobj\n\
                 3 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 300 200]/Annots[{comment}]>> endobj\ntrailer <</Root 1 0 R/Size 4>>"
            );
            Document::open(file.into_bytes()).unwrap()
        };
        // The second page can not be changed. That only matters if there is something on it.
        assert!(with("").without_annotations().unwrap().annotations(0).is_empty());
        assert!(with(&format!("/Annots[{comment}]")).without_annotations().is_err());
    }

    #[test]
    fn right_to_left_text_is_reordered() {
        // Without fonts, every other letter shows as a question mark.
        let line = |text: &str| -> String {
            let chars: Vec<(char, usize)> = text.chars().map(|c| (c, 0)).collect();
            let runs = visual_line(&chars, first_direction(text), 10.0, &|_, _| 5.0);
            runs.iter().flat_map(|r| if let Run::Text(bytes, ..) = r { bytes.clone() } else { vec![] }).map(|b| b as char).collect()
        };
        assert_eq!(line("\u{5d0}\u{5d1} (test) 12"), "12 (test) ??");
        assert_eq!(line("ab \u{5d0}\u{5d1}\u{5d2}!"), "ab ???!");
        assert!(is_right_to_left("1. \u{5d0}") && !is_right_to_left("a \u{5d0}"));
    }

    #[test]
    fn a_drawing_keeps_its_shape_on_turned_pages() {
        for rotate in [0, 90, 180, 270] {
            let strokes = [vec![(50.0, 50.0), (150.0, 50.0), (150.0, 70.0)]];
            let (page, id) = blank(rotate).annotate(0, New::Drawing { strokes: &strokes, width: 2.0, color: RED }).unwrap();
            let before = page.annotations(0)[id].clone();
            let after = page.change_annotation(0, id, Change::Shape(before.shape)).unwrap().annotations(0)[id].clone();
            assert!(near(Shape::new(before.rect), Shape::new(after.rect)), "{rotate}: {:?} {:?}", before.rect, after.rect);
        }
    }

    #[test]
    fn turns_photos() {
        // Where the red left and the green right part of the top, and the blue bottom, end up.
        let [r, g, b] = [[255, 0, 0], [0, 255, 0], [0, 0, 255]];
        let all = [[r, g, b, b], [g, r, b, b], [b, b, g, r], [b, b, r, g], [r, b, g, b], [b, r, b, g], [b, g, b, r], [g, b, r, b]];
        for (i, want) in all.into_iter().enumerate() {
            let document = Document::from_picture(&picture().oriented(i as u8 + 1)).unwrap();
            let (w, h) = document.page_size(0);
            assert_eq!(w > h, i < 4);
            let got = [(0.2, 0.2), (0.8, 0.2), (0.2, 0.8), (0.8, 0.8)].map(|(x, y)| pixel(&document, w * x, h * y));
            assert_eq!(got, want, "orientation {}", i + 1);
        }
    }

    #[test]
    fn deleted_pictures_are_not_saved() {
        let page = blank(0);
        let noise: Vec<u8> = (0..40_000u32).flat_map(|i| {
            let v = i.wrapping_mul(2_654_435_761);
            let v = (v ^ v >> 15).wrapping_mul(0x85EB_CA6B);
            [(v >> 24) as u8, (v >> 16) as u8, (v >> 8) as u8, 255]
        }).collect();
        let picture = Picture::from_rgba(200, 200, &noise).unwrap();
        let (with, id) = page.annotate(0, New::Picture { shape: Shape::new([10.0, 10.0, 90.0, 90.0]), picture: &picture }).unwrap();
        assert!(with.save().len() > 50_000);
        // What is still there is saved with all it needs.
        let again = Document::open(with.save()).unwrap();
        let (a, b) = (with.render(0, 1.0).unwrap(), again.render(0, 1.0).unwrap());
        assert!(a.rgba == b.rgba && a.rgba != page.render(0, 1.0).unwrap().rgba);
        let without = with.remove_annotation(0, id).unwrap();
        assert!(without.save().len() < 5_000);
    }

    #[test]
    fn stamps_are_like_pictures() {
        for rotate in [0, 90] {
            let page = blank(rotate);
            let stamp = RubberStamp { name: "Not approved", details: "Zoë Łuc, 1 May 2026", color: RED };
            let (w, h) = page.stamp_size(&stamp);
            let scale = 180.0 / w;
            let (page, id) = page.annotate(0, New::Stamp { stamp, center: (100.0, 60.0), scale }).unwrap();
            let page = Document::open(page.save()).unwrap();
            let a = page.annotations(0).remove(id);
            assert_eq!(a.kind, Kind::Picture);
            assert!((a.shape.size.0 - 180.0).abs() < 0.1 && (a.shape.size.1 - h * scale).abs() < 0.1, "{:?}", a.shape);
            // The middle of its left edge.
            let [r, g, _] = pixel(&page, 10.5, 60.0);
            assert!(r > 200 && g < 120, "{r} {g}");
            let turned = page.change_annotation(0, id, Change::Shape(Shape { angle: 30.0, ..a.shape })).unwrap();
            assert!((turned.annotations(0)[id].shape.angle - 30.0).abs() < 0.1);
        }
    }

    #[test]
    fn respects_what_other_programs_wrote() {
        let file = "%PDF-1.7\n1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj 2 0 obj <</Type/Pages/Count 1/Kids[3 0 R]>> endobj\n\
             3 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 200 200]/Annots[\
             <</Type/Annot/Subtype/Ink/Rect[10 10 90 90]/CA 0.5/C[1 0 0]/BS<</W 20>>/InkList[[20 50 80 50]]>>\
             <</Type/Annot/Subtype/Highlight/Rect[100 100 150 120]/C[1 1 0]>>\
             <</Type/Annot/Subtype/Text/F 64/Rect[150 150 170 170]/Contents(old)>>]>> endobj\ntrailer <</Root 1 0 R/Size 4>>";
        let page = Document::open(file.as_bytes().to_vec()).unwrap();
        let changed = page.change_annotation(0, 0, Change::Color([0, 0, 255])).unwrap();
        let [r, _, b] = pixel(&changed, 50.0, 150.0);
        assert!((120..136).contains(&r) && b == 255, "still see-through");
        let changed = page.change_annotation(0, 1, Change::Color([0, 255, 0])).unwrap();
        assert_eq!(pixel(&changed, 125.0, 90.0), [0, 255, 0]);
        assert!(page.change_annotation(0, 2, Change::Text("new")).is_err());
    }

    #[test]
    fn pictures_turn_and_crop_on_any_page() {
        for rotate in [0, 90, 180, 270] {
            let page = blank(rotate);
            let shape = Shape::new([40.0, 50.0, 120.0, 90.0]);
            let (one, id) = page.annotate(0, New::Picture { shape, picture: &picture() }).unwrap();
            assert!(near(one.annotations(0)[id].shape, shape), "{rotate}: {:?}", one.annotations(0)[id].shape);
            assert_eq!(pixel(&one, 50.0, 60.0), [255, 0, 0], "{rotate}");
            assert_eq!(pixel(&one, 110.0, 60.0), [0, 255, 0], "{rotate}");
            assert_eq!(pixel(&one, 80.0, 85.0), [0, 0, 255], "{rotate}");
            assert_eq!(pixel(&page, 80.0, 85.0), [255; 3], "the old version stays");

            // A quarter turn clockwise: the red corner is at the top right, and the blue half on the left.
            let turned = Shape { angle: 90.0, ..shape };
            let two = one.change_annotation(0, id, Change::Shape(turned)).unwrap();
            assert!(near(two.annotations(0)[id].shape, turned), "{rotate}: {:?}", two.annotations(0)[id].shape);
            assert_eq!(pixel(&two, 65.0, 50.0), [0, 0, 255], "{rotate}");
            assert_eq!(pixel(&two, 95.0, 40.0), [255, 0, 0], "{rotate}");
            assert_eq!(pixel(&two, 95.0, 100.0), [0, 255, 0], "{rotate}");

            // Only the green quarter, turned back again, then moved and saved.
            let cropped = Shape { crop: [0.5, 0.0, 1.0, 0.5], ..Shape::new([40.0, 50.0, 80.0, 70.0]) };
            let three = two.change_annotation(0, id, Change::Shape(cropped)).unwrap();
            let three = three.change_annotation(0, id, Change::Move(10.0, 5.0)).unwrap();
            let three = Document::open(three.save()).unwrap();
            let expected = Shape { center: (70.0, 65.0), ..cropped };
            assert!(near(three.annotations(0)[id].shape, expected), "{rotate}: {:?}", three.annotations(0)[id].shape);
            for (x, y) in [(52.0, 57.0), (88.0, 73.0)] {
                assert_eq!(pixel(&three, x, y), [0, 255, 0], "{rotate}");
            }
            assert_eq!(pixel(&three, 48.0, 60.0), [255; 3], "{rotate}");
        }
    }

    #[test]
    fn text_boxes_wrap_and_can_change() {
        for rotate in [0, 90] {
            let shape = Shape::new([20.0, 30.0, 100.0, 40.0]);
            let new = New::Text { shape, text: "Several words that need more lines\nl\u{e9}t \u{20ac}5", faces: &[], size: 10.0, color: RED, grows: false };
            let (page, id) = blank(rotate).annotate(0, new).unwrap();
            let page = Document::open(page.save()).unwrap();
            let added = page.annotations(0).remove(id);
            assert_eq!((added.kind, added.color, added.text_size), (Kind::Text, RED, 10.0));
            assert_eq!(added.text, "Several words that need more lines\nl\u{e9}t \u{20ac}5");
            assert!((added.rect[1] - 30.0).abs() < 0.1 && added.rect[3] - added.rect[1] > 40.0, "{:?}", added.rect);
            let shown = page.page_text(0);
            assert_eq!(shown.find("l\u{e9}t \u{20ac}5").len(), 1, "it is on the page");
            assert_eq!(shown.find("words that").len(), 1);

            let page = page.change_annotation(0, id, Change::Text("Short")).unwrap();
            let page = page.change_annotation(0, id, Change::TextSize(20.0)).unwrap();
            let changed = page.annotations(0).remove(id);
            assert_eq!((changed.text.as_str(), changed.text_size, changed.color), ("Short", 20.0, RED));
            assert!((changed.rect[1] - 30.0).abs() < 0.1, "the top stays: {:?}", changed.rect);
        }
    }

    #[test]
    fn knows_where_characters_are() {
        let shape = Shape { angle: 30.0, ..Shape::new([20.0, 30.0, 100.0, 40.0]) };
        let text = "Several words that\n\nl\u{e9}t ";
        let (page, id) = blank(0).annotate(0, New::Text { shape, text, faces: &[], size: 10.0, color: RED, grows: false }).unwrap();
        let rows = page.text_rows(0, id, text);
        // As many as there are lines on the page.
        let high = page.annotations(0)[id].shape.size.1;
        assert!((high - 2.0 * PADDING - rows.len() as f32 * 10.0 * LINE).abs() < 0.1, "{rows:?}");
        let starts: Vec<usize> = rows.iter().map(|r| r.places[0].0).collect();
        assert_eq!(starts, [0, 14, 19, 20]);
        assert!(rows.iter().all(|r| r.places[0].1 == 0.0 && r.places.is_sorted_by_key(|p| p.1)));
        assert_eq!(rows[3].places.last().unwrap().0, text.len());
        assert_eq!(page.text_rows(0, id, "").len(), 1);
    }

    #[test]
    fn renders_one_thing_or_the_rest() {
        let strokes = [vec![(50.0, 50.0), (60.0, 50.0)]];
        let line = New::Drawing { strokes: &strokes, width: 8.0, color: RED };
        let (page, a) = blank(0).annotate(0, line).unwrap();
        let strokes = [vec![(50.0, 100.0), (60.0, 100.0)]];
        let (page, _) = page.annotate(0, New::Drawing { strokes: &strokes, width: 8.0, color: RED }).unwrap();
        let at = |show: Show, y: usize| {
            let r = page.render_some(0, 1.0, [0, 0, 200, 200], show).unwrap();
            let i = (y * 200 + 55) * 4;
            [r.rgba[i], r.rgba[i + 1], r.rgba[i + 2], r.rgba[i + 3]]
        };
        let red = [RED[0], RED[1], RED[2], 255];
        assert_eq!([50, 100, 10].map(|y| at(Show::Only(vec![a]), y)), [red, [0; 4], [0; 4]]);
        assert_eq!([50, 100].map(|y| at(Show::Without(vec![a]), y)), [[255; 4], red]);
    }

    #[test]
    fn marks_comments_and_drawings() {
        for rotate in [0, 90, 180, 270] {
            let parts = [[20.0, 30.0, 100.0, 40.0], [20.0, 45.0, 60.0, 55.0]];
            let yellow = [255, 220, 0];
            let (page, a) = blank(rotate).annotate(0, New::Mark { mark: Mark::Highlight, parts: &parts, turn: 0, color: yellow }).unwrap();
            let (page, b) = page.annotate(0, New::Comment { at: (150.0, 20.0), text: "", color: yellow }).unwrap();
            let strokes = [vec![(100.0, 100.0), (150.0, 100.0), (150.0, 140.0)], vec![(20.0, 100.0)]];
            let (page, c) = page.annotate(0, New::Drawing { strokes: &strokes, width: 4.0, color: RED }).unwrap();
            let page = page.change_annotation(0, b, Change::Text("To \u{4f60}\nyou")).unwrap();
            let page = Document::open(page.save()).unwrap();
            let all = page.annotations(0);
            assert_eq!([all[a].kind, all[b].kind, all[c].kind], [Kind::Mark(Mark::Highlight), Kind::Comment, Kind::Drawing]);
            assert_eq!(all[b].text, "To \u{4f60}\nyou");
            assert!(all[a].contains((50.0, 50.0)) && !all[a].contains((90.0, 50.0)));
            assert_eq!(pixel(&page, 50.0, 50.0), yellow, "{rotate}");
            assert_eq!(pixel(&page, 90.0, 50.0), [255; 3]);
            assert_eq!(pixel(&page, 20.0, 100.0), RED, "a dot");
            // Rounded around the corner.
            assert_eq!(pixel(&page, 151.0, 120.0), RED);

            assert_eq!(all[c].width, 4.0);
            let thick = page.change_annotation(0, c, Change::Width(12.0)).unwrap();
            assert_eq!((thick.annotations(0)[c].width, pixel(&thick, 155.0, 120.0)), (12.0, RED));
            assert_eq!(pixel(&page, 154.0, 120.0), [255; 3]);

            let bigger = Shape::new([90.0, 90.0, 194.0, 174.0]);
            let page = page.change_annotation(0, c, Change::Shape(bigger)).unwrap();
            let rect = page.annotations(0)[c].rect;
            assert!(rect.iter().zip([90.0, 90.0, 194.0, 174.0]).all(|(a, b)| (a - b).abs() < 4.5), "{rect:?}");

            let page = page.remove_annotation(0, a).unwrap();
            assert_eq!(page.annotations(0).len(), 2);
            assert_eq!(pixel(&page, 50.0, 50.0), [255; 3]);
        }
    }

    #[test]
    fn versions_do_not_share_numbers() {
        let page = blank(0);
        let shape = Shape::new([10.0, 10.0, 50.0, 50.0]);
        let solid = |c: [u8; 4]| Picture::from_rgba(4, 4, &c.repeat(16)).unwrap();
        let (one, _) = page.annotate(0, New::Picture { shape, picture: &solid([255, 0, 0, 255]) }).unwrap();
        assert_eq!(pixel(&one, 30.0, 30.0), [255, 0, 0]);
        // As after undoing. The bitmap of the first must not show.
        let (two, _) = page.annotate(0, New::Picture { shape, picture: &solid([0, 0, 255, 128]) }).unwrap();
        assert_eq!(pixel(&two, 30.0, 30.0)[2], 255);
        assert!(pixel(&two, 30.0, 30.0)[0].abs_diff(127) < 3);
    }

    #[test]
    fn pictures_become_documents() {
        let document = Document::from_picture(&picture()).unwrap();
        assert_eq!((document.page_count(), document.page_size(0)), (1, (30.0, 15.0)));
        assert_eq!(pixel(&document, 5.0, 3.0), [255, 0, 0]);
    }
}
