//! Pictures, shapes and text boxes, both as DrawingML and in the older VML.
use super::pieces::{Drawing, Float, From, Part, Place};
use super::read::{Around, Element, Reader, Wrap, choose};
use crate::chart;
use crate::drawing::{self, Frame, Group, Paint, Picture, Shape, Source, geometry::Geometry};
use crate::package::{Xml, emu};
use crate::table::{Anchor, Content};
use crate::text::{Align, Look, Run, Spacing};
use crate::theme::{Rgb, hex};
use krilla::geom::Transform;
use std::collections::HashMap;
use std::rc::Rc;

/// The sides of the largest drawing, in points.
const LARGEST: f32 = 4000.0;

/// How shapes in groups can be in each other.
const DEEPEST: usize = 12;

impl<'a> Reader<'a> {
    /// What an `inline` or `anchor` element shows, and where, if it is not in the text.
    pub fn drawing(&mut self, node: Element<'a>, around: &Around<'a>) -> Option<(Drawing, Option<(Float, Wrap)>)> {
        let extent = node.child("extent")?;
        let [w, h] = ["cx", "cy"].map(|n| emu(extent.num(n).unwrap_or(0.0)).clamp(0.0, LARGEST));
        let data = node.child("graphic")?.child("graphicData")?;
        let mut drawing = Drawing { size: [w, h], parts: vec![] };
        let hidden = node.child("docPr").is_some_and(|p| matches!(p.attr("hidden"), Some("1" | "true")));
        if !hidden && around.depth <= DEEPEST {
            for child in data.children().filter(|n| n.is_element()) {
                self.shape(child, None, Some([w, h]), None, around, 0, &mut drawing);
            }
        }
        let float = node.is("anchor").then(|| anchor(node));
        Some((drawing, float))
    }

    /// Adds a shape, a picture or a group. `size` is that of the whole drawing, for what is not in a group.
    #[allow(clippy::too_many_arguments)]
    fn shape(
        &mut self,
        node: Element<'a>,
        group: Option<&dyn Fn(Frame) -> Frame>,
        size: Option<[f32; 2]>,
        fill: Option<&Paint>,
        around: &Around<'a>,
        depth: usize,
        to: &mut Drawing,
    ) {
        if depth > DEEPEST {
            return;
        }
        let colors = self.colors;
        let map = |name: &str| colors.name(name);
        let source = Source { package: self.package, relations: &around.part.relations, theme: colors.theme, map: &map, pictures: self.pictures };
        // The place of the outermost shape says nothing, but it can be turned.
        let place = |own: Option<Frame>| match (size, group) {
            (Some([w, h]), _) => Frame { x: 0.0, y: 0.0, w, h, ..own.unwrap_or_default() },
            (_, Some(group)) => group(own.unwrap_or_default()),
            _ => own.unwrap_or_default(),
        };
        match node.tag_name().name() {
            "pic" => {
                let frame = place(node.child("spPr").and_then(|p| p.child("xfrm")).and_then(Frame::read));
                to.parts.extend(drawing::picture(&source, node, frame).map(|s| Part::Shape(Box::new(s))));
            }
            "wsp" => {
                let Some(properties) = node.child("spPr") else { return };
                let frame = place(properties.child("xfrm").and_then(Frame::read));
                let shape = drawing::shape(&source, properties, node.child("style"), frame, fill);
                let area = shape.geometry.text;
                let behind = if let Paint::Solid(color, alpha) = shape.paint { Some(color).filter(|_| alpha > 0.5) } else { None };
                let color = node.child("style").and_then(|s| s.child("fontRef")).and_then(|f| source.color(f)).map(|c| c.0);
                to.parts.push(Part::Shape(Box::new(shape)));
                if let Some(content) = node.child("txbx").and_then(|t| t.child("txbxContent")) {
                    let body = node.child("bodyPr");
                    let inset = |name, usual| body.and_then(|b| b.num(name)).map_or(usual, emu).clamp(-LARGEST, LARGEST);
                    let insets = [inset("lIns", 7.2), inset("tIns", 3.6), inset("rIns", 7.2), inset("bIns", 3.6)];
                    let anchor = match body.and_then(|b| b.attr("anchor")) {
                        Some("ctr") => Anchor::Middle,
                        Some("b") => Anchor::Bottom,
                        _ => Anchor::Top,
                    };
                    let turned = match body.and_then(|b| b.attr("vert")) {
                        Some("vert" | "eaVert") => 1,
                        Some("vert270") => -1,
                        _ => 0,
                    };
                    let part = self.boxed(content, around, frame.text_transform(), area, insets, anchor, turned, (behind, color));
                    to.parts.push(part);
                }
            }
            "wgp" | "grpSp" | "wpc" => {
                let properties = node.child("grpSpPr");
                let own = properties.and_then(|p| p.child("xfrm")).and_then(Group::read);
                let inner = own.map(|own| Group { frame: place(Some(own.frame)), ..own });
                let paint = properties.and_then(|p| source.paint(p));
                let paint = if let Some(Paint::Group) | None = paint { fill.cloned() } else { paint };
                let place = |frame: Frame| inner.map_or(frame, |g| g.place(frame));
                for child in node.children().filter(|n| n.is_element()) {
                    let child = if child.is("AlternateContent") { choose(child).and_then(|c| c.first_element_child()) } else { Some(child) };
                    if let Some(child) = child {
                        self.shape(child, Some(&place), None, paint.as_ref(), around, depth + 1, to);
                    }
                }
            }
            name => {
                let Some(size) = size else { return };
                let part = node.attr("id").and_then(|id| around.part.relations.get(id)).filter(|r| !r.external);
                let chart = part.filter(|_| name == "chart").and_then(|r| chart::read(self.writer, &source, &r.target, size));
                let name = if name == "relIds" { "Diagram" } else { "Drawing" };
                let chart = chart.unwrap_or_else(|| chart::empty(self.writer, &source, name, size));
                to.parts.push(Part::Chart(Rc::new(chart)));
            }
        }
    }

    /// The text in a box. `turned` is 1 for text that goes down, and -1 for text that goes up.
    #[allow(clippy::too_many_arguments)]
    fn boxed(
        &mut self,
        content: Element<'a>,
        around: &Around<'a>,
        transform: Transform,
        [left, top, right, bottom]: [f32; 4],
        insets: [f32; 4],
        anchor: Anchor,
        turned: i8,
        (behind, color): (Option<Rgb>, Option<Rgb>),
    ) -> Part {
        let (x, y) = (left + insets[0], top + insets[1]);
        let (w, h) = ((right - insets[2] - x).max(1.0), (bottom - insets[3] - y).max(1.0));
        let (width, height) = if turned == 0 { (w, h) } else { (h, w) };
        let run = super::styles::RunProps { color: color.map(Some), ..Default::default() };
        let inner = Around { width, para: Rc::default(), run: Rc::new(run), behind, body: false, depth: around.depth + 1, ..around.clone() };
        let stack = self.stack(content, &inner);
        let free = (height - stack.height()).max(0.0);
        let down = match anchor {
            Anchor::Top => 0.0,
            Anchor::Middle => free / 2.0,
            Anchor::Bottom => free,
        };
        let (a, b, c, d, e, f) = (transform.sx(), transform.ky(), transform.kx(), transform.sy(), transform.tx(), transform.ty());
        // From the text to the box, and from there to where the box is.
        let [ia, ib, ic, id, ie, jf] = match turned {
            0 => [1.0, 0.0, 0.0, 1.0, x, y + down],
            1 => [0.0, 1.0, -1.0, 0.0, x + w - down, y],
            _ => [0.0, -1.0, 1.0, 0.0, x + down, y + h],
        };
        let along = |x: f32, y: f32| (a * x + c * y, b * x + d * y);
        let ((ma, mb), (mc, md), (me, mf)) = (along(ia, ib), along(ic, id), along(ie, jf));
        Part::Text(Transform::from_row(ma, mb, mc, md, me + e, mf + f), stack, width)
    }

    /// Everything that a `pict` or `object` element shows.
    pub fn vml(&mut self, node: Element<'a>, around: &Around<'a>) -> Vec<(Drawing, Option<(Float, Wrap)>)> {
        let mut all = vec![];
        for child in node.children().filter(|n| n.is_element()) {
            all.extend(self.vml_shape(child, around, 0));
        }
        all
    }

    fn vml_shape(&mut self, node: Element<'a>, around: &Around<'a>, depth: usize) -> Vec<(Drawing, Option<(Float, Wrap)>)> {
        let name = node.tag_name().name();
        if depth > DEEPEST || around.depth > DEEPEST || !matches!(name, "shape" | "rect" | "roundrect" | "oval" | "line" | "group") {
            return vec![];
        }
        let style: HashMap<&str, &str> = node.attr("style").unwrap_or_default().split(';').filter_map(|p| p.split_once(':')).map(|(a, b)| (a.trim(), b.trim())).collect();
        if style.get("visibility") == Some(&"hidden") {
            return vec![];
        }
        let size = |name| style.get(name).and_then(|v| css(v)).unwrap_or(0.0).clamp(0.0, LARGEST);
        let (mut w, h) = (size("width"), size("height"));
        if name == "group" {
            // What is in it goes below each other, which at least shows it all.
            return node.children().filter(|n| n.is_element()).flat_map(|c| self.vml_in_group(c, [w, h], around, depth + 1)).collect();
        }
        let yes = |name: &str| !matches!(node.attr(name), Some("f" | "false" | "0"));
        let color = |text: &str| hex(text.trim_start_matches('#')).or(named(text));
        let rule = matches!(node.attr("hr"), Some("t" | "true"));
        if rule && w == 0.0 {
            w = around.width;
        }
        let mut drawing = Drawing { size: [w, h], parts: vec![] };
        let frame = Frame { w, h, turn: style.get("rotation").and_then(|v| v.parse().ok()).filter(|v: &f32| v.is_finite()).unwrap_or(0.0), ..Default::default() };
        let image = node.child("imagedata");
        if let Some(words) = node.child("textpath").and_then(|t| t.attr("string")).filter(|_| w > 0.0 && h > 0.0) {
            let color = node.attr("fillcolor").and_then(color).unwrap_or([192; 3]);
            drawing.parts.extend(self.mark(words, node, color, &frame));
        } else if let Some(image) = image {
            let relation = image.attr("id").and_then(|id| around.part.relations.get(id)).filter(|r| !r.external);
            let part = |name| image.attr(name).and_then(fraction).unwrap_or(0.0).clamp(0.0, 0.95);
            let crop = [part("cropleft"), part("croptop"), part("cropright"), part("cropbottom")];
            if let Some(image) = relation.and_then(|r| self.pictures.get(self.package, &r.target)) {
                let paint = Paint::Picture(Picture { image, crop, inset: [0.0; 4], opacity: 1.0, tile: None });
                drawing.parts.push(Part::Shape(Box::new(Shape { frame, geometry: Geometry::rectangle(w, h), paint, line: None })));
            }
        } else if name != "line" && !(name == "shape" && node.child("textbox").is_none()) {
            let filled = yes("filled") && !(name == "shape" && node.attr("fillcolor").is_none());
            let paint = Some(node.attr("fillcolor").and_then(color).unwrap_or([255; 3])).filter(|_| filled);
            let outlined = yes("stroked") && !rule;
            let line = outlined.then(|| drawing::Line {
                paint: Paint::Solid(node.attr("strokecolor").and_then(color).unwrap_or([0; 3]), 1.0),
                width: node.attr("strokeweight").and_then(css).unwrap_or(0.75).clamp(0.1, 100.0),
                dash: vec![],
                cap: Default::default(),
                join: Default::default(),
                start: None,
                end: None,
            });
            let paint = paint.map_or(Paint::Nothing, |c| Paint::Solid(c, 1.0));
            drawing.parts.push(Part::Shape(Box::new(Shape { frame, geometry: Geometry::rectangle(w, h), paint, line })));
        }
        if let Some((text, content)) = node.child("textbox").and_then(|t| Some((t, t.child("txbxContent")?))) {
            let mut insets = [7.2, 3.6, 7.2, 3.6];
            for (to, from) in insets.iter_mut().zip(text.attr("inset").unwrap_or_default().split(',')) {
                *to = css(from.trim()).unwrap_or(*to).clamp(0.0, 500.0);
            }
            let wide = if w > 0.0 { w } else { around.width };
            let part = self.boxed(content, around, frame.text_transform(), [0.0, 0.0, wide, h], insets, Anchor::Top, 0, (None, None));
            if let Part::Text(_, stack, _) = &part {
                // Boxes that fit their text often have no height of their own.
                if h < 1.0 {
                    drawing.size = [wide, stack.height() + insets[1] + insets[3]];
                }
            }
            drawing.parts.push(part);
        }
        if drawing.parts.is_empty() {
            return vec![];
        }
        let float = (style.get("position") == Some(&"absolute")).then(|| {
            let place = |axis: &str, margin: &str| {
                let from = match style.get(format!("mso-position-{axis}-relative").as_str()) {
                    Some(&"page") => From::Page,
                    Some(&"margin") => From::Margin,
                    _ => From::Text,
                };
                match style.get(format!("mso-position-{axis}").as_str()) {
                    Some(&"center") => Place::Aligned(from, 0.5),
                    Some(&("right" | "bottom" | "outside")) => Place::Aligned(from, 1.0),
                    Some(&("left" | "top" | "inside")) => Place::Aligned(from, 0.0),
                    _ => Place::At(from, style.get(margin).and_then(|v| css(v)).unwrap_or(0.0).clamp(-LARGEST, LARGEST)),
                }
            };
            let behind = style.get("z-index").is_some_and(|z| z.starts_with('-'));
            let wrap = match node.child("wrap").and_then(|w| w.attr("type")) {
                Some("square" | "tight" | "through") => Wrap::Beside([9.0, 0.0, 9.0, 0.0]),
                Some("topAndBottom") => Wrap::Apart([0.0; 4]),
                _ => Wrap::None,
            };
            let (x, y) = (place("horizontal", "margin-left"), place("vertical", "margin-top"));
            (Float { drawing: Rc::default(), x, y, behind, alone: false }, wrap)
        });
        vec![(drawing, float)]
    }

    /// The sizes in a group are not in points, so pictures and boxes in it are made as wide as fits.
    fn vml_in_group(&mut self, node: Element<'a>, [w, h]: [f32; 2], around: &Around<'a>, depth: usize) -> Vec<(Drawing, Option<(Float, Wrap)>)> {
        let mut all = self.vml_shape(node, around, depth);
        for (drawing, float) in &mut all {
            *float = None;
            let [dw, dh] = drawing.size;
            let scale = (w / dw.max(1.0)).min(h / dh.max(1.0)).min(1.0);
            drawing.size = [dw * scale, dh * scale];
            for part in &mut drawing.parts {
                if let Part::Shape(shape) = part {
                    (shape.frame.w, shape.frame.h) = (shape.frame.w * scale, shape.frame.h * scale);
                    shape.geometry = Geometry::rectangle(shape.frame.w, shape.frame.h);
                }
            }
        }
        all
    }

    /// Words behind the text of a page, such as "Draft".
    fn mark(&mut self, words: &str, node: Element<'a>, color: Rgb, frame: &Frame) -> Option<Part> {
        let style = node.child("textpath")?.attr("style").unwrap_or_default();
        let font = style.split("font-family:").nth(1)?.split(';').next()?.trim_matches(['"', ' ', '\'']).to_string();
        // They are see-through as a rule, and lighter does the same on a white page.
        let much = node.child("fill").and_then(|f| f.attr("opacity")).and_then(fraction).unwrap_or(1.0).clamp(0.0, 1.0);
        let color = color.map(|c| (c as f32 * much + 255.0 * (1.0 - much)).round() as u8);
        let look = Look { font, size: 100.0, color, bold: style.contains("bold"), ..Default::default() };
        let laid = self.writer.lay_out(&[Run { text: words.chars().take(200).collect(), look }], None, Align::Left, Spacing::Lines(1.0));
        let line = laid.lines.first()?;
        let (sx, sy) = (frame.w / line.width.max(1.0), frame.h / line.height.max(1.0));
        let t = frame.text_transform();
        let transform = Transform::from_row(t.sx() * sx, t.ky() * sx, t.kx() * sy, t.sy() * sy, t.tx(), t.ty());
        Some(Part::Mark(Rc::new(laid), transform))
    }
}

/// Where an `anchor` puts something.
fn anchor(node: Element) -> (Float, Wrap) {
    let place = |name: &str| {
        let Some(position) = node.child(name) else { return Place::At(From::Text, 0.0) };
        let from = match position.attr("relativeFrom") {
            Some("page") => From::Page,
            Some("margin") => From::Margin,
            Some("leftMargin" | "topMargin" | "insideMargin") => From::Before,
            Some("rightMargin" | "bottomMargin" | "outsideMargin") => From::After,
            _ => From::Text,
        };
        let text = |name: &str| position.child(name).and_then(|n| n.text()).map(str::trim);
        match text("align") {
            Some("center") => Place::Aligned(from, 0.5),
            Some("right" | "bottom" | "outside") => Place::Aligned(from, 1.0),
            Some(_) => Place::Aligned(from, 0.0),
            None => Place::At(from, emu(text("posOffset").and_then(|t| t.parse().ok()).unwrap_or(0.0)).clamp(-LARGEST, LARGEST)),
        }
    };
    let gap = ["distL", "distT", "distR", "distB"].map(|n| emu(node.num(n).unwrap_or(0.0)).clamp(0.0, 500.0));
    let wrap = match () {
        _ if node.child("wrapTopAndBottom").is_some() => Wrap::Apart(gap),
        _ if ["wrapSquare", "wrapTight", "wrapThrough"].iter().any(|n| node.child(n).is_some()) => Wrap::Beside(gap),
        _ => Wrap::None,
    };
    let behind = matches!(node.attr("behindDoc"), Some("1" | "true"));
    (Float { drawing: Rc::default(), x: place("positionH"), y: place("positionV"), behind, alone: false }, wrap)
}

/// A length as in style sheets.
fn css(text: &str) -> Option<f32> {
    let units = [("pt", 1.0), ("in", 72.0), ("cm", 72.0 / 2.54), ("mm", 72.0 / 25.4), ("px", 0.75), ("pc", 12.0)];
    let found = units.iter().find_map(|(unit, points)| Some(text.strip_suffix(unit)?.trim().parse::<f32>().ok()? * points));
    found.or_else(|| text.parse::<f32>().ok().map(emu)).filter(|v| v.is_finite())
}

/// A part of something, which VML also writes in 65,536ths with an f.
fn fraction(text: &str) -> Option<f32> {
    let v = match text.strip_suffix('f') {
        Some(v) => v.parse::<f32>().ok()? / 65536.0,
        None => text.parse().ok()?,
    };
    Some(v).filter(|v| v.is_finite())
}

fn named(color: &str) -> Option<Rgb> {
    Some(match color.split_whitespace().next()? {
        "black" => [0; 3],
        "white" | "window" => [255; 3],
        "silver" => [192; 3],
        "gray" => [128; 3],
        "red" => [255, 0, 0],
        "green" => [0, 128, 0],
        "blue" => [0, 0, 255],
        "yellow" => [255, 255, 0],
        "navy" => [0, 0, 128],
        "maroon" => [128, 0, 0],
        _ => return None,
    })
}
