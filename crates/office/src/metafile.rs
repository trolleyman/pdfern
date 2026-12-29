//! WMF and EMF, the pictures of Windows that are lists of drawing commands. They become drawings in the PDF too, not pixels.
//!
//! A file is played once into a list of what it shows, with all commands turned into outlines, pictures and words. The list is
//! drawn later, wherever the picture is used. EMF+ is not read, but the files that have it nearly always say the same as EMF too.
mod dib;
mod emf;
mod player;
#[cfg(test)]
mod tests;
mod wmf;

use crate::drawing::geometry::{Point, Step};
use crate::drawing::path;
use crate::text::{Look, Page, Run, fill};
use crate::theme::Rgb;
use krilla::blend::BlendMode;
use krilla::color::rgb;
use krilla::geom::{PathBuilder, Size, Transform};
use krilla::image::Image;
use krilla::num::NormalizedF32;
use krilla::paint::{Fill, FillRule, LineCap, LineJoin, LinearGradient, Pattern, SpreadMethod, Stop, Stroke, StrokeDash};
use krilla::text::{GlyphId, KrillaGlyph};
use std::io::Read;
use std::rc::Rc;

/// Pictures that unpack to more than this are left out.
const MOST_BYTES: u64 = 1 << 27;

/// How many points and letters one picture can have. What comes after them is left out.
const MOST_POINTS: usize = 3_000_000;

/// How wide the thinnest lines are, in points.
const THINNEST: f32 = 0.4;

/// How large a pixel is in points, for what is measured in those of the screen.
const PIXEL: f32 = 0.75;

/// Reads a WMF or EMF file, which can be packed (WMZ and EMZ). Nothing for other files, and if there is nothing to see in it.
pub fn read(data: &[u8]) -> Option<Metafile> {
    if data.starts_with(&[0x1f, 0x8b]) {
        let mut unpacked = vec![];
        // A file that was cut off still has its first part.
        let _ = flate2::read::GzDecoder::new(data).take(MOST_BYTES).read_to_end(&mut unpacked);
        return read_plain(&unpacked);
    }
    read_plain(data)
}

fn read_plain(data: &[u8]) -> Option<Metafile> {
    if data.get(40..44) == Some(b" EMF") { emf::read(data) } else { wmf::read(data) }
}

/// Reads a BMP file, which is a picture as metafiles have them, after a short header.
pub fn bitmap(data: &[u8]) -> Option<Image> {
    let bits = Bytes(data).u32(10)? as usize;
    let read = dib::read(data.get(14..)?, data.get(bits..), &[], &mut { dib::MOST_PIXELS })?;
    Some(read.pixels.image())
}

/// What a file shows, in the order in which it was drawn.
#[derive(Debug)]
pub struct Metafile {
    /// The width and height it wants to have, in points.
    pub size: [f32; 2],
    /// The left, top, width and height of the area that fills the place of the picture, in the units of the list.
    frame: [f64; 4],
    items: Vec<Placed>,
    /// How much work it is to draw it.
    points: usize,
}

#[derive(Debug)]
struct Placed {
    item: Item,
    mix: Mix,
    clip: Clip,
}

/// Only what is in all of these areas is shown.
type Clip = Rc<Vec<Rc<Area>>>;

#[derive(Debug)]
struct Area {
    steps: Vec<Step>,
    even_odd: bool,
    /// Its left, top, right and bottom, if it is an upright rectangle.
    rect: Option<[f32; 4]>,
}

/// How something goes together with what is below it.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Mix {
    Over,
    And,
    Or,
    Xor,
}

#[derive(Debug)]
enum Item {
    Path { steps: Vec<Step>, even_odd: bool, fill: Option<Filling>, line: Option<Line> },
    /// The matrix goes from a square with sides of 1.
    Image(Image, Matrix),
    Words(Box<Words>),
}

#[derive(Clone, PartialEq, Debug)]
enum Filling {
    Solid(Rgb),
    /// Its number, the colour of the lines, and what is between them.
    Hatch(u32, Rgb, Option<Rgb>),
    Tiles(Image),
    /// From one place to another.
    Gradient(Point, Point, [Rgb; 2]),
}

#[derive(Clone, PartialEq, Debug)]
struct Line {
    color: Rgb,
    /// 0 for the thinnest that can be seen.
    width: f32,
    dash: Dash,
    cap: LineCap,
    join: LineJoin,
    miter: f32,
}

#[derive(Clone, PartialEq, Debug)]
enum Dash {
    /// In multiples of the width of the line. None is a line without gaps.
    Usual(&'static [f32]),
    Own(Rc<Vec<f32>>),
}

/// One line of text.
#[derive(Debug)]
struct Words {
    text: String,
    font: Rc<Font>,
    color: Rgb,
    behind: Option<Rgb>,
    /// As in the file: 2 for right and 6 for centred, 8 for bottom and 24 for on the baseline.
    align: u32,
    /// How far it is from each character to the next, if the file says so.
    advances: Option<Vec<f32>>,
    /// From the place that the text is at, to the right and down, in units of the font's height.
    to: Matrix,
}

#[derive(Clone, PartialEq, Debug)]
struct Font {
    name: String,
    /// Of the letters if below 0, or of the whole line if above.
    height: f64,
    /// Against the clock, in tenths of a degree.
    turn: f64,
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    charset: u8,
}

/// Turns (x, y) into (a x + c y + e, b x + d y + f).
#[derive(Clone, Copy, PartialEq, Debug)]
struct Matrix([f64; 6]);

impl Matrix {
    const SAME: Matrix = Matrix([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

    fn apply(&self, (x, y): (f64, f64)) -> (f64, f64) {
        let [a, b, c, d, e, f] = self.0;
        (a * x + c * y + e, b * x + d * y + f)
    }

    /// First this one, and then the other.
    fn then(&self, next: &Matrix) -> Matrix {
        let [a, b, c, d, e, f] = self.0;
        let [na, nb, nc, nd, ..] = next.0;
        let (e, f) = next.apply((e, f));
        Matrix([a * na + b * nc, a * nb + b * nd, c * na + d * nc, c * nb + d * nd, e, f])
    }

    fn scale(x: f64, y: f64) -> Matrix {
        Matrix([x, 0.0, 0.0, y, 0.0, 0.0])
    }

    /// The same without moving.
    fn straight(&self) -> Matrix {
        let [a, b, c, d, ..] = self.0;
        Matrix([a, b, c, d, 0.0, 0.0])
    }

    /// How much larger areas get, which is below 0 if it flips them.
    fn area(&self) -> f64 {
        let [a, b, c, d, ..] = self.0;
        a * d - b * c
    }

    /// Nothing if it makes everything flat, or is damaged.
    fn krilla(&self) -> Option<Transform> {
        let good = self.0.iter().all(|v| v.is_finite() && v.abs() < 1e6) && self.area().abs() > 1e-9;
        let [a, b, c, d, e, f] = self.0.map(|v| v as f32);
        good.then(|| Transform::from_row(a, b, c, d, e, f))
    }
}

/// Numbers in a file, lowest byte first. Nothing is read beyond the end.
#[derive(Clone, Copy)]
struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn get<const N: usize>(&self, at: usize) -> Option<[u8; N]> {
        self.0.get(at..at.checked_add(N)?)?.try_into().ok()
    }
    fn u8(&self, at: usize) -> Option<u8> {
        self.0.get(at).copied()
    }
    fn u16(&self, at: usize) -> Option<u16> {
        self.get(at).map(u16::from_le_bytes)
    }
    fn i16(&self, at: usize) -> Option<f64> {
        self.get(at).map(|b| i16::from_le_bytes(b) as f64)
    }
    fn u32(&self, at: usize) -> Option<u32> {
        self.get(at).map(u32::from_le_bytes)
    }
    fn i32(&self, at: usize) -> Option<f64> {
        self.get(at).map(|b| i32::from_le_bytes(b) as f64)
    }
    fn f32(&self, at: usize) -> Option<f64> {
        self.get(at).map(|b| f32::from_le_bytes(b) as f64).filter(|v| v.is_finite())
    }
    /// A part of the file, as long as all of it is there.
    fn part(&self, at: usize, length: usize) -> Option<&'a [u8]> {
        self.0.get(at..at.checked_add(length)?)
    }
}

impl Metafile {
    /// Takes the list of a player. Without a `frame`, everything that is in it is just inside.
    fn new(mut items: Vec<Placed>, frame: Option<[f64; 4]>, size: Option<[f64; 2]>) -> Option<Metafile> {
        let mut points = 0;
        let mut clip: Option<&Clip> = None;
        let fits = items.iter().take_while(|placed| {
            if clip.is_none_or(|c| !Rc::ptr_eq(c, &placed.clip)) {
                points += placed.clip.iter().map(|a| a.steps.len() + 1).sum::<usize>();
                clip = Some(&placed.clip);
            }
            points += match &placed.item {
                Item::Path { steps, .. } => steps.len(),
                Item::Image(..) => 1,
                Item::Words(words) => words.text.len(),
            };
            points <= MOST_POINTS
        });
        let fits = fits.count();
        items.truncate(fits);
        let frame = frame.or_else(|| around(&items))?;
        let good = frame.iter().all(|v| v.is_finite()) && frame[2] > 0.0 && frame[3] > 0.0;
        if items.is_empty() || !good {
            return None;
        }
        let size = size.unwrap_or([frame[2] * PIXEL as f64, frame[3] * PIXEL as f64]).map(|v| (v as f32).clamp(1.0, 10_000.0));
        Some(Metafile { size, frame, items, points })
    }

    /// How often it can be drawn next to each other without making the PDF too large.
    pub fn repeats(&self) -> f32 {
        (MOST_POINTS / 10 / self.points.max(1)).clamp(1, 2500) as f32
    }

    /// Draws it into a rectangle, given by its left, top, width and height.
    pub fn draw(&self, page: &mut Page, [x, y, w, h]: [f32; 4]) {
        let [left, top, width, height] = self.frame;
        let (sx, sy) = (w as f64 / width, h as f64 / height);
        let to = Matrix([sx, 0.0, 0.0, sy, x as f64 - left * sx, y as f64 - top * sy]);
        // Lines at the edges stick out a little. Nothing else should be outside.
        let edge = [(x - 1.0, y - 1.0), (x + w + 1.0, y - 1.0), (x + w + 1.0, y + h + 1.0), (x - 1.0, y + h + 1.0)];
        let edge = [Step::Move(edge[0]), Step::Line(edge[1]), Step::Line(edge[2]), Step::Line(edge[3]), Step::Close];
        let (Some(_), Some(edge)) = (to.krilla(), path(&edge)) else { return };
        page.surface.push_clip_path(&edge, &FillRule::NonZero);
        let mut clip: Option<&Clip> = None;
        let (mut pushed, mut hidden) = (0, false);
        for placed in &self.items {
            if clip.is_none_or(|c| !Rc::ptr_eq(c, &placed.clip)) {
                (0..pushed).for_each(|_| page.surface.pop());
                clip = Some(&placed.clip);
                let areas: Option<Vec<_>> = placed.clip.iter().map(|a| Some((area_path(a, &to)?, rule(a.even_odd)))).collect();
                hidden = areas.is_none();
                pushed = areas.as_ref().map_or(0, Vec::len);
                areas.iter().flatten().for_each(|(path, rule)| page.surface.push_clip_path(path, rule));
            }
            if hidden {
                continue;
            }
            let mode = match placed.mix {
                Mix::Over => None,
                Mix::And => Some(BlendMode::Multiply),
                Mix::Or => Some(BlendMode::Screen),
                Mix::Xor => Some(BlendMode::Difference),
            };
            mode.into_iter().for_each(|m| page.surface.push_blend_mode(m));
            placed.item.draw(page, &to);
            mode.into_iter().for_each(|_| page.surface.pop());
        }
        (0..pushed + 1).for_each(|_| page.surface.pop());
        page.surface.set_stroke(None);
    }
}

/// The left, top, width and height of everything in a list.
fn around(items: &[Placed]) -> Option<[f64; 4]> {
    let mut edges = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    let mut add = |(x, y): (f64, f64)| edges = [edges[0].min(x), edges[1].min(y), edges[2].max(x), edges[3].max(y)];
    for placed in items {
        match &placed.item {
            Item::Path { steps, .. } => steps.iter().for_each(|step| match *step {
                Step::Move(p) | Step::Line(p) | Step::Cubic(_, _, p) => add((p.0 as f64, p.1 as f64)),
                Step::Close => {}
            }),
            Item::Image(_, to) => [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)].iter().for_each(|p| add(to.apply(*p))),
            Item::Words(words) => {
                add(words.to.apply((0.0, 0.0)));
                add(words.to.apply((words.text.chars().count() as f64 * words.font.height.abs() / 2.0, words.font.height.abs())));
            }
        }
    }
    Some([edges[0], edges[1], edges[2] - edges[0], edges[3] - edges[1]])
}

fn rule(even_odd: bool) -> FillRule {
    if even_odd { FillRule::EvenOdd } else { FillRule::NonZero }
}

fn moved(steps: &[Step], to: &Matrix) -> Vec<Step> {
    let at = |p: Point| {
        let (x, y) = to.apply((p.0 as f64, p.1 as f64));
        (x as f32, y as f32)
    };
    let one = |step: &Step| match *step {
        Step::Move(p) => Step::Move(at(p)),
        Step::Line(p) => Step::Line(at(p)),
        Step::Cubic(a, b, c) => Step::Cubic(at(a), at(b), at(c)),
        Step::Close => Step::Close,
    };
    steps.iter().map(one).collect()
}

/// Nothing if there is no room in the area, and so nothing to see.
fn area_path(area: &Area, to: &Matrix) -> Option<krilla::geom::Path> {
    if area.rect.is_some_and(|[l, t, r, b]| l >= r || t >= b) {
        return None;
    }
    path(&moved(&area.steps, to))
}

impl Item {
    fn draw(&self, page: &mut Page, to: &Matrix) {
        match self {
            Item::Path { steps, even_odd, fill, line } => {
                let Some(path) = path(&moved(steps, to)) else { return };
                let fill = fill.as_ref().map(|f| Fill { paint: f.paint(page, to), rule: rule(*even_odd), opacity: NormalizedF32::ONE });
                page.surface.set_fill(fill);
                page.surface.set_stroke(line.as_ref().map(|l| l.stroke(to)));
                page.surface.draw_path(&path);
            }
            Item::Image(image, place) => {
                let (Some(place), Some(size)) = (place.then(to).krilla(), Size::from_wh(1.0, 1.0)) else { return };
                page.surface.push_transform(&place);
                page.surface.draw_image(image.clone(), size);
                page.surface.pop();
            }
            Item::Words(words) => words.draw(page, to),
        }
    }
}

impl Filling {
    fn paint(&self, page: &mut Page, to: &Matrix) -> krilla::paint::Paint {
        let solid = |color: Rgb| fill(color, 1.0).paint;
        let (width, height) = match self {
            Filling::Solid(color) => return solid(*color),
            Filling::Gradient(from, end, colors) => {
                let [(x1, y1), (x2, y2)] = [from, end].map(|p| to.apply((p.0 as f64, p.1 as f64))).map(|p| (p.0 as f32, p.1 as f32));
                let stop = |i: usize| {
                    let [r, g, b] = colors[i];
                    let offset = if i == 0 { NormalizedF32::ZERO } else { NormalizedF32::ONE };
                    Stop { offset, color: rgb::Color::new(r, g, b).into(), opacity: NormalizedF32::ONE }
                };
                let (transform, spread_method) = (Transform::identity(), SpreadMethod::Pad);
                return LinearGradient { x1, y1, x2, y2, transform, spread_method, stops: vec![stop(0), stop(1)], anti_alias: false }.into();
            }
            Filling::Hatch(..) => (8.0 * PIXEL, 8.0 * PIXEL),
            Filling::Tiles(image) => (image.size().0 as f32 * PIXEL, image.size().1 as f32 * PIXEL),
        };
        let mut builder = page.surface.stream_builder();
        let mut surface = builder.surface();
        match self {
            Filling::Hatch(kind, front, back) => {
                let mut lines = PathBuilder::new();
                let mut line = |x1: f32, y1: f32, x2: f32, y2: f32| {
                    lines.move_to(x1, y1);
                    lines.line_to(x2, y2);
                };
                let (w, half) = (width, width / 2.0);
                if matches!(kind, 0 | 4) {
                    line(0.0, half, w, half);
                }
                if matches!(kind, 1 | 4) {
                    line(half, 0.0, half, w);
                }
                // Those that slope also touch two corners, where the next ones go on.
                for shift in [-w, 0.0, w] {
                    if matches!(kind, 2 | 5) {
                        line(shift - w, -w, shift + w, w);
                    }
                    if matches!(kind, 3 | 5) {
                        line(shift - w, w, shift + w, -w);
                    }
                }
                if let Some(back) = back {
                    let all = [Step::Move((0.0, 0.0)), Step::Line((w, 0.0)), Step::Line((w, w)), Step::Line((0.0, w)), Step::Close];
                    surface.set_fill(Some(fill(*back, 1.0)));
                    path(&all).iter().for_each(|all| surface.draw_path(all));
                }
                surface.set_fill(None);
                surface.set_stroke(Some(crate::text::stroke(*front, 1.0, PIXEL)));
                lines.finish().iter().for_each(|lines| surface.draw_path(lines));
            }
            Filling::Tiles(image) => Size::from_wh(width, height).into_iter().for_each(|size| surface.draw_image(image.clone(), size)),
            _ => {}
        }
        surface.finish();
        Pattern { stream: builder.finish(), transform: Transform::identity(), width, height }.into()
    }
}

impl Line {
    fn stroke(&self, to: &Matrix) -> Stroke {
        let scale = to.area().abs().sqrt() as f32;
        let width = (self.width * scale).clamp(THINNEST, 10_000.0);
        let array: Vec<f32> = match &self.dash {
            // The dashes of thin lines are longer, or they could not be told apart.
            Dash::Usual(parts) => parts.iter().map(|v| v * width.max(3.0 * PIXEL)).collect(),
            Dash::Own(parts) => parts.iter().map(|v| (v * scale).clamp(0.1, 10_000.0)).collect(),
        };
        let dash = (!array.is_empty()).then_some(StrokeDash { array, offset: 0.0 });
        Stroke { width, dash, line_cap: self.cap, line_join: self.join, miter_limit: self.miter, ..crate::text::stroke(self.color, 1.0, width) }
    }
}

impl Words {
    fn draw(&self, page: &mut Page, to: &Matrix) {
        let to = self.to.then(to);
        let height = self.font.height.abs();
        // The size in the PDF, going by how high the letters get.
        let size = (height * to.0[2].hypot(to.0[3])) as f32;
        if !(0.01..10_000.0).contains(&size) {
            return;
        }
        let look = Look {
            font: self.font.name.clone(),
            size: size.clamp(1.0, 1000.0),
            bold: self.font.bold,
            italic: self.font.italic,
            underline: self.font.underline,
            strike: self.font.strike,
            color: self.color,
            background: self.behind,
            ..Default::default()
        };
        let laid = page.lay_out(Run { text: self.text.clone(), look: look.clone() });
        let Some(line) = laid.layout.lines().next() else { return };
        let Some((ascent, descent)) = line.runs().next().map(|r| (r.font_metrics().ascent, r.font_metrics().descent)) else { return };
        // How large a unit of the laid out text is in those of the file.
        let whole = if self.font.height > 0.0 { ascent + descent } else { look.size };
        let unit = height / whole.max(0.01) as f64;
        let Some(transform) = Matrix::scale(unit, unit).then(&to).krilla() else { return };
        // How far each byte of the text is from the start, if the file says how far the characters are apart.
        let mut from_start = vec![0.0f32];
        if let Some(advances) = &self.advances {
            for (c, advance) in self.text.chars().zip(advances) {
                let before = from_start.last().copied().unwrap_or(0.0);
                from_start.extend(std::iter::repeat_n(before, c.len_utf8() - 1));
                from_start.push(before + advance / unit as f32);
            }
        }
        let given = from_start.len() == self.text.len() + 1;
        let width = if given { from_start[self.text.len()] } else { line.metrics().advance };
        let mut x = match self.align & 6 {
            2 => -width,
            6 => -width / 2.0,
            _ => 0.0,
        };
        let base = match self.align & 24 {
            0 => ascent,
            8 => -descent,
            _ => 0.0,
        };
        page.surface.push_transform(&transform);
        for run in line.runs() {
            let (font, size, start) = (page.font(run.font()), run.font_size(), x);
            let mut glyphs: Vec<KrillaGlyph> = vec![];
            for cluster in run.visual_clusters() {
                let range = cluster.text_range();
                // Text from right to left has its distances in another order, so it keeps those of the font.
                let own = (given && !run.is_rtl()).then(|| from_start[range.end] - from_start[range.start]);
                let more = if cluster.is_ligature_continuation() {
                    if let Some(glyph) = glyphs.last_mut() {
                        glyph.text_range.end = range.end;
                    }
                    own.unwrap_or(0.0)
                } else {
                    let mut natural = 0.0;
                    for glyph in cluster.glyphs() {
                        let id = GlyphId::new(glyph.id as u32);
                        glyphs.push(KrillaGlyph::new(id, glyph.advance / size, glyph.x / size, glyph.y / size, 0.0, range.clone(), None));
                        natural += glyph.advance;
                    }
                    x += natural;
                    own.map_or(0.0, |own| own - natural)
                };
                if let Some(glyph) = glyphs.last_mut() {
                    glyph.x_advance += more / size;
                    x += more;
                }
            }
            page.part(&self.text, &look, font.as_ref(), size, &glyphs, [start, base - ascent, x, base + descent], base);
        }
        page.surface.pop();
    }
}
