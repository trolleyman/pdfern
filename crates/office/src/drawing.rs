//! DrawingML, the drawings that Word and PowerPoint share: fills, lines, shapes, pictures, and where they are.
//!
//! A shape is read into a `Shape` first and drawn later, since text has to be laid out before a page is begun.
pub mod geometry;

use crate::metafile::{self, Metafile};
use crate::package::{Package, Relation, Xml, emu, parse};
use crate::text::{self, Page};
use crate::theme::{Rgb, Theme};
use geometry::{Geometry, Point, Step};
use krilla::color::rgb;
use krilla::geom::{Path, PathBuilder, Transform};
use krilla::image::Image;
use krilla::num::NormalizedF32;
use krilla::paint::{FillRule, LineCap, LineJoin, LinearGradient, RadialGradient, SpreadMethod, Stop, StrokeDash};
use roxmltree::Node;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// Nothing is further away or larger than this, in points. Office stops at 4,032.
const FAR: f32 = 100_000.0;

/// Pictures with more pixels than this are left out, as unpacking them could take all memory.
const MOST_PIXELS: u64 = 1 << 27;

/// The pictures of a file that were read already, by the name of their part. Those that can not be shown are `None`.
#[derive(Default)]
pub struct Pictures(RefCell<HashMap<String, Option<Art>>>);

impl Pictures {
    pub fn get(&self, package: &Package, part: &str) -> Option<Art> {
        if let Some(known) = self.0.borrow().get(part) {
            return known.clone();
        }
        let image = package.part(part).and_then(read_art);
        self.0.borrow_mut().insert(part.to_string(), image.clone());
        image
    }
}

/// What a picture shows: pixels, or drawings and text as in WMF and EMF.
#[derive(Clone, Debug)]
pub enum Art {
    Image(Image),
    Metafile(Rc<Metafile>),
}

impl Art {
    /// The width and height in pixels, of which an inch has 96.
    fn size(&self) -> (f32, f32) {
        match self {
            Art::Image(image) => (image.size().0 as f32, image.size().1 as f32),
            Art::Metafile(file) => (file.size[0] / 0.75, file.size[1] / 0.75),
        }
    }

    fn draw(&self, page: &mut Page, x: f32, y: f32, w: f32, h: f32) {
        match self {
            Art::Image(image) => page.image(image.clone(), x, y, w, h),
            Art::Metafile(file) => file.draw(page, [x, y, w, h]),
        }
    }
}

/// A picture, going by what is in it rather than by its name. Nothing for kinds that are not known, and for damaged ones.
fn read_art(data: &[u8]) -> Option<Art> {
    read_image(data).map(Art::Image).or_else(|| metafile::read(data).map(|file| Art::Metafile(Rc::new(file))))
}

/// The width and height of a picture in pixels, if it can be shown.
pub fn picture_size(data: &[u8]) -> Option<(f32, f32)> {
    read_art(data).map(|art| art.size())
}

/// A picture that is made of pixels.
fn read_image(data: &[u8]) -> Option<Image> {
    let copy = || data.to_vec().into();
    let image = match data {
        [0x89, b'P', b'N', b'G', ..] => Image::from_png(copy(), true),
        [0xFF, 0xD8, ..] => Image::from_jpeg(copy(), true),
        [b'G', b'I', b'F', ..] => Image::from_gif(copy(), true),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Image::from_webp(copy(), true),
        [b'B', b'M', ..] => metafile::bitmap(data).ok_or_else(String::new),
        _ => return None,
    };
    let image = image.ok()?;
    let (w, h) = image.size();
    if w == 0 || h == 0 || w as u64 * h as u64 > MOST_PIXELS {
        return None;
    }
    // Damage only shows once the picture is unpacked, and would then fail the whole PDF. What was unpacked is kept for the real one.
    let mut trial = krilla::Document::new();
    let mut page = trial.start_page();
    let mut surface = page.surface();
    surface.draw_image(image.clone(), krilla::geom::Size::from_wh(1.0, 1.0)?);
    surface.finish();
    page.finish();
    trial.finish().ok()?;
    Some(image)
}

/// Where a drawing comes from, which says what its colours and pictures are.
#[derive(Clone, Copy)]
pub struct Source<'a> {
    pub package: &'a Package,
    /// Those of the part that the drawing is in.
    pub relations: &'a HashMap<String, Relation>,
    pub theme: &'a Theme,
    /// Gives the theme's name of a colour for names like `tx1`.
    pub map: &'a dyn Fn(&str) -> String,
    pub pictures: &'a Pictures,
}

/// What an area is filled with.
#[derive(Clone, Debug)]
pub enum Paint {
    Nothing,
    /// That of the group around it.
    Group,
    Solid(Rgb, f32),
    Gradient(Gradient),
    Picture(Picture),
}

#[derive(Clone, Debug)]
pub struct Gradient {
    /// Where, the colour and how opaque it is. At least two, in order.
    pub stops: Vec<(f32, Rgb, f32)>,
    /// In degrees, clockwise from the right.
    pub angle: f32,
    /// Whether the angle is for a square that is then stretched to the shape.
    pub scaled: bool,
    /// For those that go outwards, where from, in parts of the width and height.
    pub center: Option<(f32, f32)>,
}

#[derive(Clone, Debug)]
pub struct Picture {
    pub image: Art,
    /// How much of the picture is cut off at the left, top, right and bottom, in parts of its size. Less than 0 adds a margin.
    pub crop: [f32; 4],
    /// How far from the edges of the shape it is, in parts of the shape's size.
    pub inset: [f32; 4],
    pub opacity: f32,
    /// For pictures that repeat: where the first is and how large, in points.
    pub tile: Option<[f32; 4]>,
}

#[derive(Clone, Debug)]
pub struct Line {
    pub paint: Paint,
    pub width: f32,
    /// How long dashes and the gaps between them are, in points.
    pub dash: Vec<f32>,
    pub cap: LineCap,
    pub join: LineJoin,
    pub start: Option<Head>,
    pub end: Option<Head>,
}

/// The arrow at an end of a line.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Head {
    pub kind: HeadKind,
    /// In multiples of the width of the line.
    pub width: f32,
    pub length: f32,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum HeadKind {
    Triangle,
    Stealth,
    Diamond,
    Oval,
    Open,
}

impl Source<'_> {
    /// The colour in an element such as `solidFill`, and how opaque it is.
    pub fn color(&self, parent: Node) -> Option<(Rgb, f32)> {
        self.theme.color(parent, self.map, None)
    }

    /// What the properties of a shape, a table cell or a background say about the fill, or nothing if they leave it open.
    pub fn paint(&self, properties: Node) -> Option<Paint> {
        self.paint_with(properties, None)
    }

    /// The same, where `placeholder` is the colour that the reference to a style of the theme gives.
    pub fn paint_with(&self, properties: Node, placeholder: Option<Rgb>) -> Option<Paint> {
        properties.children().filter(|n| n.is_element()).find_map(|n| self.fill(n, placeholder))
    }

    /// The fill that an element such as `solidFill` is.
    fn fill(&self, node: Node, placeholder: Option<Rgb>) -> Option<Paint> {
        let color = |n: Node| self.theme.color(n, self.map, placeholder);
        Some(match node.tag_name().name() {
            "noFill" => Paint::Nothing,
            "grpFill" => Paint::Group,
            "solidFill" => color(node).map_or(Paint::Nothing, |(c, a)| Paint::Solid(c, a)),
            "gradFill" => {
                let stop = |n: Node| color(n).map(|(c, a)| ((n.num("pos").unwrap_or(0.0) / 100_000.0).clamp(0.0, 1.0), c, a));
                let mut stops: Vec<_> = node.child("gsLst")?.all("gs").take(256).filter_map(stop).collect();
                stops.sort_by(|a, b| a.0.total_cmp(&b.0));
                match stops[..] {
                    [] => return None,
                    [(_, c, a)] => return Some(Paint::Solid(c, a)),
                    _ => {}
                }
                let line = node.child("lin");
                let center = node.child("path").map(|p| {
                    let to = p.child("fillToRect").map_or([0.5; 4], sides);
                    // The middle of the rectangle where the gradient begins.
                    (((to[0] + 1.0 - to[2]) / 2.0).clamp(0.0, 1.0), ((to[1] + 1.0 - to[3]) / 2.0).clamp(0.0, 1.0))
                });
                let angle = line.and_then(|l| l.num("ang")).unwrap_or(0.0) / 60_000.0;
                Paint::Gradient(Gradient { stops, angle, scaled: line.is_some_and(|l| l.attr("scaled") == Some("1")), center })
            }
            "pattFill" => {
                let part = |name: &str| node.child(name).and_then(color);
                let (front, back) = (part("fgClr").unwrap_or(([0; 3], 1.0)), part("bgClr").unwrap_or(([255; 3], 1.0)));
                let much = pattern(node.attr("prst").unwrap_or_default());
                let mix = |a: f32, b: f32| a * much + b * (1.0 - much);
                let rgb = std::array::from_fn(|i| mix(front.0[i] as f32, back.0[i] as f32).round() as u8);
                Paint::Solid(rgb, mix(front.1, back.1))
            }
            "blipFill" => self.picture(node).map_or(Paint::Nothing, Paint::Picture),
            _ => return None,
        })
    }

    /// The picture in a `blipFill`, unless it can not be shown.
    pub fn picture(&self, fill: Node) -> Option<Picture> {
        let blip = fill.child("blip")?;
        let relation = self.relations.get(blip.attr("embed")?).filter(|r| !r.external)?;
        let image = self.pictures.get(self.package, &relation.target)?;
        let crop = fill.child("srcRect").map_or([0.0; 4], sides);
        // Cutting off everything leaves nothing to show.
        if crop[0] + crop[2] > 0.999 || crop[1] + crop[3] > 0.999 {
            return None;
        }
        let inset = fill.child("stretch").and_then(|s| s.child("fillRect")).map_or([0.0; 4], sides);
        let tile = fill.child("tile").map(|t| {
            let (w, h) = image.size();
            let scale = |name| (t.num(name).unwrap_or(100_000.0) / 100_000.0).abs();
            // Pictures have 96 pixels in an inch unless they say otherwise.
            let size = |pixels: f32, scale: f32| (pixels * 0.75 * scale).clamp(1.0, FAR);
            [points(t, "tx"), points(t, "ty"), size(w, scale("sx")), size(h, scale("sy"))]
        });
        let opacity = blip.child("alphaModFix").and_then(|a| a.num("amt")).unwrap_or(100_000.0) / 100_000.0;
        Some(Picture { image, crop, inset, opacity: opacity.clamp(0.0, 1.0), tile })
    }

    /// The fill that a `fillRef` or `bgRef` names, which is one of the theme with a colour of its own.
    pub fn styled(&self, reference: Node) -> Option<Paint> {
        let index = reference.num("idx")? as usize;
        let text = match index {
            0 | 1000 => return Some(Paint::Nothing),
            1..1000 => self.theme.fills.get(index - 1)?,
            _ => self.theme.backgrounds.get(index - 1001)?,
        };
        let xml = parse(text).ok()?;
        // Its pictures are named in the theme, not here.
        let relations = if text.contains("blipFill") { self.package.relations(&self.theme.part) } else { HashMap::new() };
        let source = Source { relations: &relations, ..*self };
        source.paint_with(xml.root_element(), self.color(reference).map(|c| c.0))
    }

    /// A line from its `ln` elements, where the first that says something counts, and the `lnRef` it falls back to.
    pub fn line(&self, own: &[Node], reference: Option<Node>) -> Option<Line> {
        let text = reference.and_then(|r| self.theme.lines.get((r.num("idx")? as usize).checked_sub(1)?));
        let xml = text.and_then(|t| parse(t).ok());
        let styled = xml.as_ref().and_then(|x| x.root_element().child("ln"));
        let first = |get: &dyn Fn(Node) -> Option<f32>| own.iter().find_map(|n| get(*n)).or_else(|| styled.and_then(get));
        let own_paint = own.iter().find_map(|n| self.paint(*n));
        let paint = own_paint.or_else(|| self.paint_with(styled?, self.color(reference?).map(|c| c.0)))?;
        if let Paint::Nothing = paint {
            return None;
        }
        let width = emu(first(&|n| n.num("w")).unwrap_or(9525.0)).clamp(0.2, 1584.0);
        let nodes = || own.iter().copied().map(Some).chain([None]);
        // From the nearest element that has it. Those of the theme live shorter than ours, so they come last and apart.
        let dash = nodes().flatten().find_map(|n| dashes(n, width)).or_else(|| dashes(styled?, width)).unwrap_or_default();
        let cap = match nodes().flatten().find_map(|n| n.attr("cap")).or_else(|| styled?.attr("cap")) {
            Some("rnd") => LineCap::Round,
            Some("sq") => LineCap::Square,
            _ => LineCap::Butt,
        };
        let join = |n: Node| match () {
            _ if n.child("miter").is_some() => Some(LineJoin::Miter),
            _ if n.child("bevel").is_some() => Some(LineJoin::Bevel),
            _ if n.child("round").is_some() => Some(LineJoin::Round),
            _ => None,
        };
        let join = nodes().flatten().find_map(join).or_else(|| join(styled?)).unwrap_or(LineJoin::Round);
        let end = |name: &str| nodes().flatten().find_map(|n| n.child(name)).and_then(head);
        Some(Line { paint, width, dash, cap, join, start: end("headEnd"), end: end("tailEnd") })
    }
}

/// The left, top, right and bottom of a rectangle such as `srcRect`, in parts of the whole.
fn sides(node: Node) -> [f32; 4] {
    ["l", "t", "r", "b"].map(|n| (node.num(n).unwrap_or(0.0) / 100_000.0).clamp(-100.0, 1.0))
}

/// An attribute with a length.
fn points(node: Node, name: &str) -> f32 {
    emu(node.num(name).unwrap_or(0.0)).clamp(-FAR, FAR)
}

/// About how much of a pattern is in the front colour.
fn pattern(name: &str) -> f32 {
    if let Some(v) = name.strip_prefix("pct").and_then(|v| v.parse::<f32>().ok()) {
        return (v / 100.0).clamp(0.0, 1.0);
    }
    match name {
        _ if name.starts_with("dk") => 0.5,
        _ if name.starts_with("wd") => 0.4,
        _ if name.starts_with("lt") || name.starts_with("dash") => 0.25,
        "smGrid" | "smCheck" | "lgCheck" | "solidDmnd" | "trellis" | "sphere" | "horz" | "vert" | "weave" => 0.5,
        _ => 0.25,
    }
}

fn dashes(line: Node, width: f32) -> Option<Vec<f32>> {
    if let Some(own) = line.child("custDash") {
        let part = |n: Node, name| (n.num(name).unwrap_or(100_000.0) / 100_000.0 * width).clamp(0.05, FAR);
        return Some(own.all("ds").take(32).flat_map(|n| [part(n, "d"), part(n, "sp")]).collect());
    }
    let dash: &[f32] = match line.val("prstDash")? {
        "dot" => &[1.0, 3.0],
        "sysDot" => &[1.0, 1.0],
        "sysDash" => &[3.0, 1.0],
        "dash" => &[4.0, 3.0],
        "lgDash" => &[8.0, 3.0],
        "dashDot" => &[4.0, 3.0, 1.0, 3.0],
        "lgDashDot" => &[8.0, 3.0, 1.0, 3.0],
        "lgDashDotDot" => &[8.0, 3.0, 1.0, 3.0, 1.0, 3.0],
        "sysDashDot" => &[3.0, 1.0, 1.0, 1.0],
        "sysDashDotDot" => &[3.0, 1.0, 1.0, 1.0, 1.0, 1.0],
        _ => &[],
    };
    Some(dash.iter().map(|d| d * width).collect())
}

fn head(node: Node) -> Option<Head> {
    let kind = match node.attr("type")? {
        "triangle" => HeadKind::Triangle,
        "stealth" => HeadKind::Stealth,
        "diamond" => HeadKind::Diamond,
        "oval" => HeadKind::Oval,
        "arrow" => HeadKind::Open,
        _ => return None,
    };
    let size = |name| match node.attr(name) {
        Some("sm") => 2.0,
        Some("lg") => 5.0,
        _ => 3.0,
    };
    Some(Head { kind, width: size("w"), length: size("len") })
}

/// Where a shape is: its place before it is flipped and then turned around its middle.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Frame {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// In degrees, clockwise.
    pub turn: f32,
    pub flip_h: bool,
    pub flip_v: bool,
}

impl Frame {
    /// From an `xfrm` element.
    pub fn read(node: Node) -> Option<Frame> {
        let (at, size) = (node.child("off"), node.child("ext")?);
        let place = |name| at.map_or(0.0, |n| points(n, name));
        let yes = |name| matches!(node.attr(name), Some("1" | "true"));
        Some(Frame {
            x: place("x"),
            y: place("y"),
            w: points(size, "cx").max(0.0),
            h: points(size, "cy").max(0.0),
            turn: (node.num("rot").unwrap_or(0.0) / 60_000.0) % 360.0,
            flip_h: yes("flipH"),
            flip_v: yes("flipV"),
        })
    }

    pub fn center(&self) -> (f32, f32) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    /// From points in the shape, whose top left is 0, 0, to those of the page.
    pub fn transform(&self) -> Transform {
        let flip = |yes| if yes { -1.0 } else { 1.0 };
        let (fx, fy) = (flip(self.flip_h), flip(self.flip_v));
        self.around(Transform::from_row(fx, 0.0, 0.0, fy, if self.flip_h { self.w } else { 0.0 }, if self.flip_v { self.h } else { 0.0 }))
    }

    /// The same for text, which is turned with its shape but never mirrored. One flipped upside down is turned by half.
    pub fn text_transform(&self) -> Transform {
        let turn = if self.flip_v { Transform::from_rotate_at(180.0, self.w / 2.0, self.h / 2.0) } else { Transform::identity() };
        self.around(turn)
    }

    fn around(&self, inner: Transform) -> Transform {
        // Moving first keeps the usual case, without any turn, exact.
        let (sin, cos) = if self.turn == 0.0 { (0.0, 1.0) } else { self.turn.to_radians().sin_cos() };
        let (cx, cy) = (self.w / 2.0, self.h / 2.0);
        let outer = [cos, sin, -sin, cos, self.x + cx - cos * cx + sin * cy, self.y + cy - sin * cx - cos * cy];
        let [a, b, c, d, e, f] = [inner.sx(), inner.ky(), inner.kx(), inner.sy(), inner.tx(), inner.ty()];
        let along = |x: f32, y: f32| (outer[0] * x + outer[2] * y, outer[1] * x + outer[3] * y);
        let ((a, b), (c, d), (e, f)) = (along(a, b), along(c, d), along(e, f));
        Transform::from_row(a, b, c, d, e + outer[4], f + outer[5])
    }
}

/// A group of shapes: where it is, and the area that it stands for in the places of those inside.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Group {
    pub frame: Frame,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Group {
    /// From the `xfrm` of a group.
    pub fn read(node: Node) -> Option<Group> {
        let frame = Frame::read(node)?;
        let (at, size) = (node.child("chOff"), node.child("chExt"));
        let place = |n: Option<Node>, name, or| n.map_or(or, |n| points(n, name));
        Some(Group {
            frame,
            x: place(at, "x", frame.x),
            y: place(at, "y", frame.y),
            w: place(size, "cx", frame.w),
            h: place(size, "cy", frame.h),
        })
    }

    /// Where a shape of the group is outside of it. Its size, turn and flips take in those of the group.
    pub fn place(&self, child: Frame) -> Frame {
        let scale = |to: f32, from: f32| if from > 0.0 { (to / from).clamp(0.0, 10_000.0) } else { 1.0 };
        let (sx, sy) = (scale(self.frame.w, self.w), scale(self.frame.h, self.h));
        let (cx, cy) = child.center();
        // From the middle of the group to that of the child.
        let mut dx = (cx - self.x) * sx - self.frame.w / 2.0;
        let mut dy = (cy - self.y) * sy - self.frame.h / 2.0;
        // One that lies on its side is stretched the other way.
        let on_side = (45.0..135.0).contains(&child.turn.rem_euclid(180.0));
        let (sx, sy) = if on_side { (sy, sx) } else { (sx, sy) };
        let (w, h) = ((child.w * sx).min(FAR), (child.h * sy).min(FAR));
        if self.frame.flip_h {
            dx = -dx;
        }
        if self.frame.flip_v {
            dy = -dy;
        }
        let (sin, cos) = self.frame.turn.to_radians().sin_cos();
        let (gx, gy) = self.frame.center();
        let (cx, cy) = (gx + dx * cos - dy * sin, gy + dx * sin + dy * cos);
        // Seen in a mirror, things turn the other way.
        let turn = if self.frame.flip_h != self.frame.flip_v { -child.turn } else { child.turn };
        Frame {
            x: (cx - w / 2.0).clamp(-FAR, FAR),
            y: (cy - h / 2.0).clamp(-FAR, FAR),
            w,
            h,
            turn: (turn + self.frame.turn) % 360.0,
            flip_h: child.flip_h != self.frame.flip_h,
            flip_v: child.flip_v != self.frame.flip_v,
        }
    }
}

/// A shape that is ready to be drawn, without its text.
#[derive(Clone, Debug)]
pub struct Shape {
    pub frame: Frame,
    pub geometry: Geometry,
    pub paint: Paint,
    pub line: Option<Line>,
}

/// Reads a shape from its properties (`spPr`) and `style`. `group` is the fill of the group that it is in, if any.
pub fn shape(source: &Source, properties: Node, style: Option<Node>, frame: Frame, group: Option<&Paint>) -> Shape {
    let reference = |name| style.and_then(|s| s.child(name));
    let paint = source.paint(properties).or_else(|| source.styled(reference("fillRef")?)).unwrap_or(Paint::Nothing);
    let paint = if let Paint::Group = paint { group.cloned().unwrap_or(Paint::Nothing) } else { paint };
    let own: Vec<Node> = properties.child("ln").into_iter().collect();
    let line = source.line(&own, reference("lnRef"));
    Shape { frame, geometry: geometry::read(properties, frame.w, frame.h), paint, line }
}

/// Reads a picture (`pic`), which is a shape that is filled with it. Nothing is left of one that can not be shown but its line.
pub fn picture(source: &Source, pic: Node, frame: Frame) -> Option<Shape> {
    let properties = pic.child("spPr")?;
    let mut shape = shape(source, properties, pic.child("style"), frame, None);
    if let Some(picture) = pic.child("blipFill").and_then(|f| source.picture(f)) {
        // A fill of its own shows through a see-through picture, but that is rare, and needs a second shape.
        shape.paint = Paint::Picture(picture);
    }
    Some(shape)
}

impl Shape {
    pub fn draw(&self, page: &mut Page) {
        page.surface.push_transform(&self.frame.transform());
        draw(page, &self.geometry, [self.frame.w, self.frame.h], &self.paint, self.line.as_ref());
        page.surface.pop();
    }
}

/// Draws outlines at the top left of the surface. `size` is that of the shape, which gradients and pictures go by.
pub fn draw(page: &mut Page, geometry: &Geometry, size: [f32; 2], paint: &Paint, line: Option<&Line>) {
    for outline in &geometry.outlines {
        let Some(tone) = outline.tone else { continue };
        let Some(path) = path(&outline.steps) else { continue };
        match paint {
            Paint::Nothing | Paint::Group => {}
            Paint::Picture(picture) => draw_picture(page, picture, &outline.steps, &path, size),
            Paint::Solid(..) | Paint::Gradient(_) => {
                let Some((paint, alpha)) = to_krilla(paint, size, tone) else { continue };
                page.surface.set_stroke(None);
                page.surface.set_fill(Some(krilla::paint::Fill { paint, opacity: part(alpha), rule: FillRule::NonZero }));
                page.surface.draw_path(&path);
            }
        }
    }
    let Some(line) = line else { return };
    let Some((paint, alpha)) = to_krilla(&line.paint, size, 0.0) else { return };
    for outline in geometry.outlines.iter().filter(|o| o.stroked) {
        let mut steps = outline.steps.clone();
        let mut heads = vec![];
        if !steps.contains(&Step::Close) {
            heads.extend(line.end.and_then(|h| put_head(&mut steps, h, line.width)));
            turn_round(&mut steps);
            heads.extend(line.start.and_then(|h| put_head(&mut steps, h, line.width)));
            turn_round(&mut steps);
        }
        let dash = (!line.dash.is_empty()).then(|| StrokeDash { array: line.dash.clone(), offset: 0.0 });
        let mut stroke = krilla::paint::Stroke {
            paint: paint.clone(),
            width: line.width,
            line_cap: line.cap,
            line_join: line.join,
            opacity: part(alpha),
            dash,
            ..Default::default()
        };
        if let Some(path) = path(&steps) {
            page.surface.set_fill(None);
            page.surface.set_stroke(Some(stroke.clone()));
            page.surface.draw_path(&path);
        }
        stroke.dash = None;
        for (steps, filled) in heads {
            let Some(path) = path(&steps) else { continue };
            let fill = krilla::paint::Fill { paint: paint.clone(), opacity: part(alpha), rule: FillRule::NonZero };
            page.surface.set_fill(filled.then_some(fill));
            page.surface.set_stroke((!filled).then(|| stroke.clone()));
            page.surface.draw_path(&path);
        }
    }
    page.surface.set_stroke(None);
}

fn part(v: f32) -> NormalizedF32 {
    NormalizedF32::new(v.clamp(0.0, 1.0)).unwrap_or(NormalizedF32::ONE)
}

/// Lighter if `tone` is above 0, and darker if it is below. Some shapes have sides that look so, such as cubes.
fn toned(color: Rgb, tone: f32) -> Rgb {
    let to = if tone > 0.0 { 255.0 } else { 0.0 };
    color.map(|c| (c as f32 + (to - c as f32) * tone.abs()).round() as u8)
}

fn to_krilla(paint: &Paint, [w, h]: [f32; 2], tone: f32) -> Option<(krilla::paint::Paint, f32)> {
    let gradient = match paint {
        Paint::Solid(color, alpha) => return Some((text::fill(toned(*color, tone), 1.0).paint, *alpha)),
        Paint::Gradient(gradient) => gradient,
        _ => return None,
    };
    // A straight line has no area for a gradient.
    if w < 0.1 || h < 0.1 {
        let (_, color, alpha) = gradient.stops.first()?;
        return Some((text::fill(*color, 1.0).paint, *alpha));
    }
    let stop = |(at, color, alpha): &(f32, Rgb, f32)| {
        let [r, g, b] = toned(*color, tone);
        Stop { offset: part(*at), color: rgb::Color::new(r, g, b).into(), opacity: part(*alpha) }
    };
    let stops: Vec<Stop> = gradient.stops.iter().map(stop).collect();
    let spread_method = SpreadMethod::Pad;
    if let Some((x, y)) = gradient.center {
        // An ellipse through the corner that is furthest away.
        let (rx, ry) = (w * x.max(1.0 - x) * 2f32.sqrt(), h * y.max(1.0 - y) * 2f32.sqrt());
        let transform = Transform::from_row(rx / 100.0, 0.0, 0.0, ry / 100.0, x * w, y * h);
        let radial = RadialGradient { fx: 0.0, fy: 0.0, fr: 0.0, cx: 0.0, cy: 0.0, cr: 100.0, transform, spread_method, stops, anti_alias: false };
        return Some((radial.into(), 1.0));
    }
    let (sin, cos) = gradient.angle.to_radians().sin_cos();
    let (mut dx, mut dy) = (cos, sin);
    if gradient.scaled {
        (dx, dy) = (cos * w, sin * h);
        let length = dx.hypot(dy).max(0.001);
        (dx, dy) = (dx / length, dy / length);
    }
    let half = ((w * dx).abs() + (h * dy).abs()) / 2.0;
    let (cx, cy) = (w / 2.0, h / 2.0);
    let linear = LinearGradient {
        x1: cx - dx * half,
        y1: cy - dy * half,
        x2: cx + dx * half,
        y2: cy + dy * half,
        transform: Transform::identity(),
        spread_method,
        stops,
        anti_alias: false,
    };
    Some((linear.into(), 1.0))
}

fn draw_picture(page: &mut Page, picture: &Picture, steps: &[Step], path: &Path, [w, h]: [f32; 2]) {
    if w < 0.01 || h < 0.01 {
        return;
    }
    let [l, t, r, b] = picture.inset;
    let (x, y, w, h) = (l * w, t * h, w * (1.0 - l - r), h * (1.0 - t - b));
    let [l, t, r, b] = picture.crop;
    // How large all of the picture is when what is left of it fills the shape.
    let (all_w, all_h) = ((w / (1.0 - l - r)).min(FAR), (h / (1.0 - t - b)).min(FAR));
    let whole = picture.crop.iter().chain(&picture.inset).all(|v| v.abs() < 1e-4);
    let plain = whole && picture.tile.is_none() && is_rectangle(steps);
    if !plain {
        page.surface.push_clip_path(path, &FillRule::NonZero);
    }
    if picture.opacity < 1.0 {
        page.surface.push_opacity(part(picture.opacity));
    }
    let most = match &picture.image {
        Art::Image(_) => 2500.0,
        Art::Metafile(file) => file.repeats(),
    };
    match picture.tile {
        Some([left, top, tw, th]) if w / tw * h / th < most => {
            let (columns, rows) = ((w / tw).ceil() as i32 + 1, (h / th).ceil() as i32 + 1);
            let (left, top) = (left.rem_euclid(tw) - tw, top.rem_euclid(th) - th);
            for (row, column) in (0..rows).flat_map(|r| (0..columns).map(move |c| (r, c))) {
                picture.image.draw(page, left + column as f32 * tw, top + row as f32 * th, tw, th);
            }
        }
        _ => picture.image.draw(page, x - l * all_w, y - t * all_h, all_w, all_h),
    }
    if picture.opacity < 1.0 {
        page.surface.pop();
    }
    if !plain {
        page.surface.pop();
    }
}

fn is_rectangle(steps: &[Step]) -> bool {
    let straight = |a: &Step, b: &Step| match (a, b) {
        (Step::Move(a) | Step::Line(a), Step::Line(b)) => a.0 == b.0 || a.1 == b.1,
        (_, Step::Close) => true,
        _ => false,
    };
    steps.len() == 5 && steps.windows(2).all(|s| straight(&s[0], &s[1]))
}

/// A path of krilla, unless there is nothing in it.
pub fn path(steps: &[Step]) -> Option<Path> {
    let mut path = PathBuilder::new();
    let near = |v: f32| if v.is_finite() { v.clamp(-FAR, FAR) } else { 0.0 };
    let safe = |p: Point| (near(p.0), near(p.1));
    for step in steps {
        match *step {
            Step::Move(p) => {
                let (x, y) = safe(p);
                path.move_to(x, y);
            }
            Step::Line(p) => {
                let (x, y) = safe(p);
                path.line_to(x, y);
            }
            Step::Cubic(a, b, c) => {
                let ((ax, ay), (bx, by), (cx, cy)) = (safe(a), safe(b), safe(c));
                path.cubic_to(ax, ay, bx, by, cx, cy);
            }
            Step::Close => path.close(),
        }
    }
    path.finish()
}

/// Goes through an open line the other way.
fn turn_round(steps: &mut Vec<Step>) {
    let end = |s: &Step| match *s {
        Step::Move(p) | Step::Line(p) | Step::Cubic(_, _, p) => p,
        Step::Close => (0.0, 0.0),
    };
    // Only lines that are in one piece have ends.
    if steps.iter().skip(1).any(|s| matches!(s, Step::Move(_) | Step::Close)) {
        return;
    }
    let Some(last) = steps.last() else { return };
    let mut back = vec![Step::Move(end(last))];
    for i in (1..steps.len()).rev() {
        let to = end(&steps[i - 1]);
        back.push(match steps[i] {
            Step::Cubic(a, b, _) => Step::Cubic(b, a, to),
            _ => Step::Line(to),
        });
    }
    *steps = back;
}

/// The outline of an arrow at the end of a line and whether it is filled. The line is made shorter so that it does not stick out.
fn put_head(steps: &mut [Step], head: Head, width: f32) -> Option<(Vec<Step>, bool)> {
    if steps.iter().skip(1).any(|s| matches!(s, Step::Move(_) | Step::Close)) {
        return None;
    }
    let count = steps.len();
    let before = match *steps.get(count.checked_sub(2)?)? {
        Step::Move(p) | Step::Line(p) | Step::Cubic(_, _, p) => p,
        Step::Close => return None,
    };
    let (from, tip) = match *steps.last()? {
        Step::Line(p) => (before, p),
        Step::Cubic(_, b, p) => (if b == p { before } else { b }, p),
        _ => return None,
    };
    let far = (tip.0 - from.0).hypot(tip.1 - from.1);
    if !far.is_finite() || far < 0.01 {
        return None;
    }
    let (dx, dy) = ((tip.0 - from.0) / far, (tip.1 - from.1) / far);
    // Thin lines still get arrows that can be seen.
    let unit = width.max(2.0);
    let (long, wide) = (head.length * unit, head.width * unit / 2.0);
    let at = |back: f32, side: f32| (tip.0 - dx * back - dy * side, tip.1 - dy * back + dx * side);
    let around = |points: &[Point]| {
        let mut steps: Vec<Step> = points.iter().map(|p| Step::Line(*p)).collect();
        steps[0] = Step::Move(points[0]);
        steps.push(Step::Close);
        steps
    };
    let (outline, shorter) = match head.kind {
        HeadKind::Triangle => (around(&[tip, at(long, wide), at(long, -wide)]), long * 0.8),
        HeadKind::Stealth => (around(&[tip, at(long, wide), at(long * 0.65, 0.0), at(long, -wide)]), long * 0.6),
        HeadKind::Diamond => (around(&[at(-long / 2.0, 0.0), at(0.0, wide), at(long / 2.0, 0.0), at(0.0, -wide)]), 0.0),
        HeadKind::Oval => (geometry::ellipse(tip.0 - wide, tip.1 - wide, wide, wide), 0.0),
        HeadKind::Open => return Some((vec![Step::Move(at(long, wide)), Step::Line(tip), Step::Line(at(long, -wide))], false)),
    };
    let shorter = shorter.min(far * 0.9);
    let end = (tip.0 - dx * shorter, tip.1 - dy * shorter);
    match steps.last_mut()? {
        Step::Line(p) | Step::Cubic(_, _, p) => *p = end,
        _ => {}
    }
    Some((outline, true))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::package::tests::zipped;

    fn near(a: (f32, f32), b: (f32, f32)) {
        assert!((a.0 - b.0).abs() < 0.01 && (a.1 - b.1).abs() < 0.01, "{a:?} is not {b:?}");
    }

    fn on(frame: &Frame, x: f32, y: f32) -> (f32, f32) {
        let t = frame.transform();
        (t.sx() * x + t.kx() * y + t.tx(), t.ky() * x + t.sy() * y + t.ty())
    }

    #[test]
    fn frames_turn_and_flip() {
        let frame = Frame { x: 10.0, y: 20.0, w: 40.0, h: 20.0, turn: 90.0, ..Default::default() };
        near(on(&frame, 0.0, 0.0), (40.0, 10.0));
        near(on(&Frame { flip_h: true, ..frame }, 40.0, 0.0), (40.0, 10.0));
        near(on(&Frame { turn: 0.0, flip_v: true, ..frame }, 0.0, 0.0), (10.0, 40.0));
    }

    #[test]
    fn groups_place_what_is_inside() {
        let frame = Frame { x: 100.0, y: 100.0, w: 200.0, h: 100.0, ..Default::default() };
        let group = Group { frame, x: 0.0, y: 0.0, w: 100.0, h: 100.0 };
        let child = Frame { x: 10.0, y: 10.0, w: 20.0, h: 20.0, ..Default::default() };
        assert_eq!(group.place(child), Frame { x: 120.0, y: 110.0, w: 40.0, h: 20.0, ..Default::default() });
        // Turning and flipping a group is the same as doing so with all of it after it was put together.
        for (turn, flip_h, flip_v, inner) in [(30.0, false, false, 20.0), (70.0, true, false, 40.0), (200.0, false, true, 0.0), (5.0, true, true, 10.0)] {
            let frame = Frame { turn, flip_h, flip_v, w: 100.0, ..frame };
            let group = Group { frame, ..group };
            let child = Frame { turn: inner, flip_h: true, ..child };
            let (x, y) = on(&child, 3.0, 5.0);
            near(on(&group.place(child), 3.0, 5.0), on(&frame, x, y));
        }
    }

    #[test]
    fn fills_and_lines_are_read() {
        let theme = r#"<a:theme xmlns:a="urn:a"><a:themeElements><a:clrScheme><a:accent1><a:srgbClr val="FF0000"/></a:accent1></a:clrScheme>
            <a:fmtScheme><a:fillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:fillStyleLst>
            <a:lnStyleLst><a:ln w="25400"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:prstDash val="dash"/></a:ln></a:lnStyleLst>
            <a:bgFillStyleLst><a:noFill/></a:bgFillStyleLst></a:fmtScheme></a:themeElements></a:theme>"#;
        let package = Package::open(&zipped(&[("theme.xml", theme)])).unwrap();
        let theme = Theme::read(&package, "theme.xml");
        let pictures = Pictures::default();
        let source = Source { package: &package, relations: &HashMap::new(), theme: &theme, map: &|n| n.into(), pictures: &pictures };
        let text = r#"<s><spPr><ln><headEnd type="triangle"/></ln></spPr>
            <style><lnRef idx="1"><srgbClr val="00FF00"/></lnRef><fillRef idx="1"><schemeClr val="accent1"/></fillRef></style>
            <spPr><gradFill><gsLst><gs pos="100000"><srgbClr val="000000"/></gs><gs pos="0"><srgbClr val="FFFFFF"/></gs></gsLst><lin ang="5400000"/></gradFill></spPr>
            <spPr><blipFill><blip embed="none"/></blipFill><ln><noFill/></ln></spPr></s>"#;
        let xml = parse(text).unwrap();
        let root = xml.root_element();
        let all: Vec<Node> = root.all("spPr").collect();
        let frame = Frame { w: 10.0, h: 10.0, ..Default::default() };
        let styled = shape(&source, all[0], root.child("style"), frame, None);
        assert!(matches!(styled.paint, Paint::Solid([255, 0, 0], 1.0)));
        let line = styled.line.unwrap();
        assert!(matches!(line.paint, Paint::Solid([0, 255, 0], 1.0)));
        assert_eq!((line.width, line.dash, line.start.unwrap().kind, line.end), (2.0, vec![8.0, 6.0], HeadKind::Triangle, None));
        let Some(Paint::Gradient(gradient)) = source.paint(all[1]) else { panic!("no gradient") };
        assert_eq!((gradient.angle, gradient.stops[0].1), (90.0, [255; 3]));
        let without = shape(&source, all[2], root.child("style"), frame, None);
        assert!(matches!(without.paint, Paint::Nothing) && without.line.is_none());
    }

    #[test]
    fn damaged_pictures_are_left_out() {
        assert!(read_image(b"").is_none() && read_image(b"\x01\x00\x00\x00 EMF").is_none());
        assert!(read_image(b"\x89PNG\r\n\x1a\n nothing").is_none() && read_image(b"\xFF\xD8\xFF").is_none());
    }
}
