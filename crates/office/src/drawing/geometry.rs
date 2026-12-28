//! The outlines of shapes: those that Office knows by name, and those that a file describes itself.
use crate::package::{Xml, emu};
use roxmltree::Node;
use std::collections::HashMap;

pub type Point = (f32, f32);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Step {
    Move(Point),
    Line(Point),
    Cubic(Point, Point, Point),
    Close,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Outline {
    pub steps: Vec<Step>,
    /// How much lighter, or darker if below 0, the fill is than that of the shape. `None` for outlines without a fill.
    pub tone: Option<f32>,
    pub stroked: bool,
}

/// In points from the top left of the shape.
#[derive(Clone, Debug, PartialEq)]
pub struct Geometry {
    pub outlines: Vec<Outline>,
    /// Where text goes: left, top, right and bottom.
    pub text: [f32; 4],
}

impl Geometry {
    pub fn rectangle(w: f32, h: f32) -> Geometry {
        Geometry { outlines: vec![outline(polygon(&[(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)]))], text: [0.0, 0.0, w, h] }
    }
}

/// The geometry that the properties of a shape name or describe. Without any it is a rectangle.
pub fn read(properties: Node, w: f32, h: f32) -> Geometry {
    if let Some(own) = properties.child("custGeom") {
        return custom(own, w, h);
    }
    let Some(preset) = properties.child("prstGeom") else { return Geometry::rectangle(w, h) };
    let mut adjusted = [None; 8];
    for guide in preset.child("avLst").iter().flat_map(|l| l.all("gd")) {
        let number = guide.attr("name").and_then(|n| n.strip_prefix("adj"));
        let index = number.map(|n| n.parse::<usize>().unwrap_or(1).saturating_sub(1));
        let value = guide.attr("fmla").and_then(|f| f.strip_prefix("val")).and_then(|v| v.trim().parse::<f32>().ok());
        if let Some(slot) = index.and_then(|i| adjusted.get_mut(i)) {
            *slot = value.filter(|v| v.is_finite());
        }
    }
    named(preset.attr("prst").unwrap_or_default(), w, h, &adjusted)
}

fn outline(steps: Vec<Step>) -> Outline {
    Outline { steps, tone: Some(0.0), stroked: true }
}

/// Only filled, for shapes where not all edges get a line.
fn filled(steps: Vec<Step>, tone: f32) -> Outline {
    Outline { steps, tone: Some(tone), stroked: false }
}

fn stroked(steps: Vec<Step>) -> Outline {
    Outline { steps, tone: None, stroked: true }
}

fn open(points: &[Point]) -> Vec<Step> {
    points.iter().enumerate().map(|(i, p)| if i == 0 { Step::Move(*p) } else { Step::Line(*p) }).collect()
}

fn polygon(points: &[Point]) -> Vec<Step> {
    let mut steps = open(points);
    steps.push(Step::Close);
    steps
}

/// An ellipse around a rectangle, by its top left and its two radii.
pub fn ellipse(x: f32, y: f32, rx: f32, ry: f32) -> Vec<Step> {
    Pen::at(x, y + ry).arc(rx, ry, 180.0, 360.0).close()
}

/// The point of an ellipse that is seen from its middle at an angle, in degrees clockwise from the right.
fn on(cx: f32, cy: f32, rx: f32, ry: f32, angle: f32) -> Point {
    let t = parameter(rx, ry, angle);
    (cx + rx * t.cos(), cy + ry * t.sin())
}

/// What to put into sine and cosine for a point of an ellipse at an angle. It differs unless it is a circle.
fn parameter(rx: f32, ry: f32, angle: f32) -> f32 {
    let angle = angle.to_radians();
    if rx < 0.001 || ry < 0.001 {
        return angle;
    }
    let t = (rx * angle.sin()).atan2(ry * angle.cos());
    let turns = ((angle - t) / std::f32::consts::TAU).round();
    t + turns * std::f32::consts::TAU
}

/// Draws an outline step by step.
struct Pen {
    steps: Vec<Step>,
    at: Point,
}

impl Pen {
    fn at(x: f32, y: f32) -> Pen {
        Pen { steps: vec![Step::Move((x, y))], at: (x, y) }
    }
    fn go(mut self, x: f32, y: f32) -> Pen {
        self.at = (x, y);
        self.steps.push(Step::Move(self.at));
        self
    }
    fn line(mut self, x: f32, y: f32) -> Pen {
        self.at = (x, y);
        self.steps.push(Step::Line(self.at));
        self
    }
    fn cubic(mut self, a: Point, b: Point, c: Point) -> Pen {
        self.at = c;
        self.steps.push(Step::Cubic(a, b, c));
        self
    }
    fn quad(self, a: Point, c: Point) -> Pen {
        let from = self.at;
        let near = |p: Point| (p.0 + (a.0 - p.0) * 2.0 / 3.0, p.1 + (a.1 - p.1) * 2.0 / 3.0);
        self.cubic(near(from), near(c), c)
    }
    /// Goes along an ellipse from where the pen is, which is at the angle `start` of it, by `sweep` degrees.
    fn arc(mut self, rx: f32, ry: f32, start: f32, sweep: f32) -> Pen {
        let sweep = sweep.clamp(-360.0, 360.0);
        let (from, to) = (parameter(rx, ry, start), parameter(rx, ry, start + sweep));
        let (cx, cy) = (self.at.0 - rx * from.cos(), self.at.1 - ry * from.sin());
        let pieces = (sweep.abs() / 90.0 - 0.001).ceil().max(1.0);
        let step = (to - from) / pieces;
        let reach = 4.0 / 3.0 * (step / 4.0).tan();
        for i in 0..pieces as usize {
            let (a, b) = (from + step * i as f32, from + step * (i + 1) as f32);
            let ((sa, ca), (sb, cb)) = (a.sin_cos(), b.sin_cos());
            let first = (cx + rx * (ca - reach * sa), cy + ry * (sa + reach * ca));
            let second = (cx + rx * (cb + reach * sb), cy + ry * (sb - reach * cb));
            self = self.cubic(first, second, (cx + rx * cb, cy + ry * sb));
        }
        self
    }
    fn close(mut self) -> Vec<Step> {
        self.steps.push(Step::Close);
        self.steps
    }
}

/// Changes all points of an outline, such as to mirror it.
fn mapped(steps: Vec<Step>, to: impl Fn(Point) -> Point) -> Vec<Step> {
    let one = |step| match step {
        Step::Move(p) => Step::Move(to(p)),
        Step::Line(p) => Step::Line(to(p)),
        Step::Cubic(a, b, c) => Step::Cubic(to(a), to(b), to(c)),
        Step::Close => Step::Close,
    };
    steps.into_iter().map(one).collect()
}

fn joined(parts: impl IntoIterator<Item = Vec<Step>>) -> Vec<Step> {
    parts.into_iter().flatten().collect()
}

/// Points at even angles of an ellipse. With `inner`, each second one is that much nearer to the middle, for stars.
fn ring(count: usize, start: f32, (cx, cy): Point, (rx, ry): Point, inner: Option<f32>) -> Vec<Step> {
    let count = if inner.is_some() { count * 2 } else { count };
    let point = |i: usize| {
        let (sin, cos) = (start + 360.0 * i as f32 / count as f32).to_radians().sin_cos();
        let near = if i % 2 == 1 { inner.unwrap_or(1.0) } else { 1.0 };
        (cx + rx * near * cos, cy + ry * near * sin)
    };
    polygon(&(0..count).map(point).collect::<Vec<_>>())
}

/// A rectangle whose corners, from the top left and clockwise, are round (above 0) or cut off (below 0) by a length.
fn cornered(w: f32, h: f32, corners: [f32; 4]) -> Vec<Step> {
    let [a, b, c, d] = corners;
    let corner = |pen: Pen, size: f32, start: f32, to: Point| {
        if size > 0.0 { pen.arc(size, size, start, 90.0) } else { pen.line(to.0, to.1) }
    };
    let pen = Pen::at(0.0, a.abs());
    let pen = corner(pen, a, 180.0, (a.abs(), 0.0)).line(w - b.abs(), 0.0);
    let pen = corner(pen, b, 270.0, (w, b.abs())).line(w, h - c.abs());
    let pen = corner(pen, c, 0.0, (w - c.abs(), h)).line(d.abs(), h);
    corner(pen, d, 90.0, (0.0, h - d.abs())).close()
}

/// An arrow to the right, with how thick its shaft is and how long its head is.
fn arrow(w: f32, h: f32, thick: f32, long: f32) -> Vec<Point> {
    let (middle, half, x) = (h / 2.0, thick / 2.0, (w - long).max(0.0));
    let (top, bottom) = (middle - half, middle + half);
    vec![(0.0, top), (x, top), (x, 0.0), (w, middle), (x, h), (x, bottom), (0.0, bottom)]
}

/// The outline of a cloud, as Office has it: the radii of each arc, and where it starts and how far it goes.
fn cloud(w: f32, h: f32) -> Vec<Step> {
    const ARCS: [[f32; 4]; 11] = [
        [6753.0, 9190.0, -11429249.0, 7426832.0],
        [5333.0, 7265.0, -8646143.0, 5396714.0],
        [4365.0, 5945.0, -8748475.0, 5983381.0],
        [4857.0, 6595.0, -7859164.0, 7034504.0],
        [5333.0, 7273.0, -4722533.0, 6541615.0],
        [6775.0, 9220.0, -2776035.0, 7816140.0],
        [5785.0, 7867.0, 37501.0, 6842000.0],
        [6752.0, 9215.0, 1347096.0, 6910353.0],
        [7720.0, 10543.0, 3974558.0, 4542661.0],
        [4360.0, 5918.0, -16496525.0, 8804134.0],
        [4345.0, 5945.0, -14809710.0, 9151131.0],
    ];
    let start = Pen::at(3900.0, 14370.0);
    let steps = ARCS.iter().fold(start, |pen, [rx, ry, from, by]| pen.arc(*rx, *ry, from / 60_000.0, by / 60_000.0)).close();
    mapped(steps, |(x, y)| (x / 43200.0 * w, y / 43200.0 * h))
}

fn named(name: &str, w: f32, h: f32, adjusted: &[Option<f32>; 8]) -> Geometry {
    // The adjustments are in thousandths of a percent, mostly of the shorter side.
    let raw = |i: usize, or: f32| adjusted[i].unwrap_or(or);
    let adj = |i: usize, or: f32| raw(i, or) / 100_000.0;
    let s = w.min(h);
    let short = |i: usize, or: f32, most: f32| (s * adj(i, or)).clamp(0.0, most.max(0.0));
    let (cx, cy) = (w / 2.0, h / 2.0);
    let all = [0.0, 0.0, w, h];
    let one = |steps: Vec<Step>, text: [f32; 4]| Geometry { outlines: vec![outline(steps)], text };
    let many = |outlines: Vec<Outline>, text: [f32; 4]| Geometry { outlines, text };
    // For shapes that are drawn on a grid.
    let grid = |columns: f32, rows: f32, points: &[Point]| {
        polygon(&points.iter().map(|(x, y)| (x / columns * w, y / rows * h)).collect::<Vec<_>>())
    };
    // Inside an ellipse that fills the shape.
    let round = {
        let (x, y) = (cx * (1.0 - 0.5f32.sqrt()), cy * (1.0 - 0.5f32.sqrt()));
        [x, y, w - x, h - y]
    };
    let inset = |by: f32| [by, by, w - by, h - by];
    let rect = polygon(&[(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)]);
    match name {
        "line" | "straightConnector1" => many(vec![stroked(open(&[(0.0, 0.0), (w, h)]))], all),
        "lineInv" => many(vec![stroked(open(&[(0.0, h), (w, 0.0)]))], all),
        "bentConnector2" => many(vec![stroked(open(&[(0.0, 0.0), (w, 0.0), (w, h)]))], all),
        "bentConnector3" => {
            let x = w * adj(0, 50_000.0);
            many(vec![stroked(open(&[(0.0, 0.0), (x, 0.0), (x, h), (w, h)]))], all)
        }
        "bentConnector4" | "curvedConnector4" => {
            let (x, y) = (w * adj(0, 50_000.0), h * adj(1, 50_000.0));
            many(vec![stroked(open(&[(0.0, 0.0), (x, 0.0), (x, y), (w, y), (w, h)]))], all)
        }
        "bentConnector5" | "curvedConnector5" => {
            let (x, y, x2) = (w * adj(0, 50_000.0), h * adj(1, 50_000.0), w * adj(2, 50_000.0));
            many(vec![stroked(open(&[(0.0, 0.0), (x, 0.0), (x, y), (x2, y), (x2, h), (w, h)]))], all)
        }
        "curvedConnector2" => many(vec![stroked(Pen::at(0.0, 0.0).cubic((cx, 0.0), (w, cy), (w, h)).steps)], all),
        "curvedConnector3" => {
            let x = w * adj(0, 50_000.0);
            let first = Pen::at(0.0, 0.0).cubic((x / 2.0, 0.0), (x, h / 4.0), (x, cy));
            many(vec![stroked(first.cubic((x, h * 0.75), ((w + x) / 2.0, h), (w, h)).steps)], all)
        }
        "roundRect" | "flowChartAlternateProcess" => {
            let r = short(0, 16_667.0, s / 2.0);
            one(cornered(w, h, [r; 4]), inset(r * 0.29289))
        }
        "round1Rect" => one(cornered(w, h, [0.0, short(0, 16_667.0, s / 2.0), 0.0, 0.0]), all),
        "round2SameRect" => {
            let (a, b) = (short(0, 16_667.0, s / 2.0), short(1, 0.0, s / 2.0));
            let (side, top, bottom) = (a.max(b) * 0.29289, a * 0.29289, b * 0.29289);
            one(cornered(w, h, [a, a, b, b]), [side, top, w - side, h - bottom])
        }
        "round2DiagRect" => {
            let (a, b) = (short(0, 16_667.0, s / 2.0), short(1, 0.0, s / 2.0));
            one(cornered(w, h, [a, b, a, b]), inset(a.max(b) * 0.29289))
        }
        "snip1Rect" => one(cornered(w, h, [0.0, -short(0, 16_667.0, s / 2.0), 0.0, 0.0]), all),
        "snip2SameRect" => {
            let (a, b) = (short(0, 16_667.0, s / 2.0), short(1, 0.0, s / 2.0));
            one(cornered(w, h, [-a, -a, -b, -b]), inset(a.max(b) / 2.0))
        }
        "snip2DiagRect" => {
            let (a, b) = (short(0, 0.0, s / 2.0), short(1, 16_667.0, s / 2.0));
            one(cornered(w, h, [-a, -b, -a, -b]), inset(a.max(b) / 2.0))
        }
        "snipRoundRect" => {
            let (a, b) = (short(0, 16_667.0, s / 2.0), short(1, 16_667.0, s / 2.0));
            one(cornered(w, h, [a, -b, 0.0, 0.0]), [a * 0.29289, a * 0.29289, w - b / 2.0, h])
        }
        "ellipse" | "flowChartConnector" => one(ellipse(0.0, 0.0, cx, cy), round),
        "triangle" | "isosTriangle" | "flowChartExtract" => {
            let x = w * adj(0, 50_000.0).clamp(0.0, 1.0);
            one(polygon(&[(0.0, h), (x, 0.0), (w, h)]), [x / 2.0, cy, (x + w) / 2.0, h])
        }
        "flowChartMerge" => one(grid(2.0, 2.0, &[(0.0, 0.0), (2.0, 0.0), (1.0, 2.0)]), [w / 4.0, 0.0, w * 0.75, cy]),
        "rtTriangle" => one(polygon(&[(0.0, h), (0.0, 0.0), (w, h)]), [w / 12.0, h * 7.0 / 12.0, w * 7.0 / 12.0, h * 11.0 / 12.0]),
        "diamond" | "flowChartDecision" => {
            one(polygon(&[(0.0, cy), (cx, 0.0), (w, cy), (cx, h)]), [w / 4.0, h / 4.0, w * 0.75, h * 0.75])
        }
        "parallelogram" => {
            let x = short(0, 25_000.0, w);
            let inner = (x / w.max(0.01) * 0.5 + 0.08).min(0.5);
            one(polygon(&[(0.0, h), (x, 0.0), (w, 0.0), (w - x, h)]), [w * inner, h * inner, w * (1.0 - inner), h * (1.0 - inner)])
        }
        "flowChartInputOutput" => one(grid(5.0, 5.0, &[(0.0, 5.0), (1.0, 0.0), (5.0, 0.0), (4.0, 5.0)]), [w / 5.0, 0.0, w * 0.8, h]),
        "trapezoid" => {
            let x = short(0, 25_000.0, cx);
            let inner = x / w.max(0.01) / 1.5;
            one(polygon(&[(0.0, h), (x, 0.0), (w - x, 0.0), (w, h)]), [w * inner, h * inner, w * (1.0 - inner), h])
        }
        "nonIsoscelesTrapezoid" => {
            let (a, b) = (short(0, 25_000.0, cx), short(1, 25_000.0, cx));
            one(polygon(&[(0.0, h), (a, 0.0), (w - b, 0.0), (w, h)]), [a / 1.5, 0.0, w - b / 1.5, h])
        }
        "pentagon" => {
            let steps = ring(5, -90.0, (cx, cy * 1.10557), (cx * 1.05146, cy * 1.10557), None);
            one(steps, [w * 0.19, h * 0.23, w * 0.81, h])
        }
        "hexagon" => {
            let x = short(0, 25_000.0, cx);
            let inner = (x / w.max(0.01) * 0.5 + 0.04).min(0.4);
            let steps = polygon(&[(0.0, cy), (x, 0.0), (w - x, 0.0), (w, cy), (w - x, h), (x, h)]);
            one(steps, [w * inner, h * inner, w * (1.0 - inner), h * (1.0 - inner)])
        }
        "heptagon" => one(ring(7, -90.0, (cx, cy * 1.0521), (cx * 1.02572, cy * 1.0521), None), inset(s * 0.12)),
        "octagon" => {
            let x = short(0, 29_289.0, s / 2.0);
            one(cornered(w, h, [-x; 4]), inset(x / 2.0))
        }
        "decagon" => one(ring(10, 0.0, (cx, cy), (cx, cy * 1.05146), None), inset(s * 0.12)),
        "dodecagon" => one(ring(12, 15.0, (cx, cy), (cx * 1.03528, cy * 1.03528), None), inset(s * 0.12)),
        "star4" => one(ring(4, -90.0, (cx, cy), (cx, cy), Some(adj(0, 12_500.0).clamp(0.0, 0.5) * 2.0)), inset(s * 0.35)),
        "star5" => {
            let inner = adj(0, 19_098.0).clamp(0.0, 0.5) * 2.0;
            let steps = ring(5, -90.0, (cx, cy * 1.10557), (cx * 1.05146, cy * 1.10557), Some(inner));
            one(steps, [w * 0.31, h * 0.38, w * 0.69, h * 0.76])
        }
        "star6" => {
            let inner = adj(0, 28_868.0).clamp(0.0, 0.5) * 2.0;
            one(ring(6, -90.0, (cx, cy), (cx * 1.1547, cy), Some(inner)), inset(s * 0.25))
        }
        "star7" => {
            let inner = adj(0, 34_601.0).clamp(0.0, 0.5) * 2.0;
            one(ring(7, -90.0, (cx, cy * 1.0521), (cx * 1.02572, cy * 1.0521), Some(inner)), inset(s * 0.22))
        }
        "star8" | "star10" | "star12" | "star16" | "star24" | "star32" => {
            let count = name[4..].parse().unwrap_or(8);
            let inner = adj(0, if count == 10 { 42_533.0 } else { 37_500.0 }).clamp(0.0, 0.5) * 2.0;
            let wide = if count == 10 { 1.05146 } else { 1.0 };
            one(ring(count, -90.0, (cx, cy), (cx * wide, cy), Some(inner)), inset(s * 0.18))
        }
        "homePlate" => {
            let x = short(0, 50_000.0, w);
            one(polygon(&[(0.0, 0.0), (w - x, 0.0), (w, cy), (w - x, h), (0.0, h)]), [0.0, 0.0, w - x / 2.0, h])
        }
        "chevron" => {
            let x = short(0, 50_000.0, w);
            let steps = polygon(&[(0.0, 0.0), (w - x, 0.0), (w, cy), (w - x, h), (0.0, h), (x, cy)]);
            one(steps, if w > 2.0 * x { [x, 0.0, w - x, h] } else { all })
        }
        "rightArrow" | "leftArrow" => {
            let (thick, long) = (h * adj(0, 50_000.0).clamp(0.0, 1.0), short(1, 50_000.0, w));
            let points = arrow(w, h, thick, long);
            let (top, reach) = ((h - thick) / 2.0, w - long + long * thick / h.max(0.01));
            if name == "rightArrow" {
                return one(polygon(&points), [0.0, top, reach, h - top]);
            }
            one(mapped(polygon(&points), |(x, y)| (w - x, y)), [w - reach, top, w, h - top])
        }
        "downArrow" | "upArrow" => {
            let (thick, long) = (w * adj(0, 50_000.0).clamp(0.0, 1.0), short(1, 50_000.0, h));
            let points = arrow(h, w, thick, long);
            let (left, reach) = ((w - thick) / 2.0, h - long + long * thick / w.max(0.01));
            if name == "downArrow" {
                return one(mapped(polygon(&points), |(x, y)| (y, x)), [left, 0.0, w - left, reach]);
            }
            one(mapped(polygon(&points), |(x, y)| (y, h - x)), [left, h - reach, w - left, h])
        }
        "notchedRightArrow" | "stripedRightArrow" => {
            let striped = name == "stripedRightArrow";
            let (thick, long) = (h * adj(0, 50_000.0).clamp(0.0, 1.0), short(1, 50_000.0, w));
            let mut points = arrow(w, h, thick, long);
            let (top, bottom) = ((h - thick) / 2.0, (h + thick) / 2.0);
            if !striped {
                points.push((long * thick / h.max(0.01), cy));
                return one(polygon(&points), [0.0, top, w - long / 2.0, bottom]);
            }
            let unit = s / 32.0;
            points[0].0 = unit * 5.0;
            points[6].0 = unit * 5.0;
            let bar = |from: f32, to: f32| polygon(&[(from, top), (to, top), (to, bottom), (from, bottom)]);
            one(joined([bar(0.0, unit), bar(unit * 2.0, unit * 4.0), polygon(&points)]), [unit * 5.0, top, w - long / 2.0, bottom])
        }
        "leftRightArrow" | "upDownArrow" => {
            let lying = name == "leftRightArrow";
            let (w, h) = if lying { (w, h) } else { (h, w) };
            // The shaft is the first adjustment, whichever way the arrow goes.
            let (thick, long) = (h * adj(0, 50_000.0).clamp(0.0, 1.0), short(1, 50_000.0, w / 2.0));
            let (top, bottom, m) = ((h - thick) / 2.0, (h + thick) / 2.0, h / 2.0);
            let half = [(0.0, m), (long, 0.0), (long, top), (w - long, top), (w - long, 0.0)];
            let back = [(w, m), (w - long, h), (w - long, bottom), (long, bottom), (long, h)];
            let steps = polygon(&[half, back].concat());
            if lying {
                return one(steps, [long / 2.0, top, w - long / 2.0, bottom]);
            }
            one(mapped(steps, |(x, y)| (y, x)), [top, long / 2.0, bottom, w - long / 2.0])
        }
        "quadArrow" => {
            let (half, wide) = (short(0, 22_500.0, s) / 2.0, short(1, 22_500.0, s / 2.0));
            let long = short(2, 22_500.0, s / 2.0);
            let arm = |to: &dyn Fn(f32, f32) -> Point, reach: f32| {
                [(-half, half), (-half, reach - long), (-wide, reach - long), (0.0, reach), (wide, reach - long), (half, reach - long)]
                    .map(|(side, out)| to(side, out))
            };
            let points = [
                arm(&|a, b| (cx + a, cy - b), cy),
                arm(&|a, b| (cx + b, cy + a), cx),
                arm(&|a, b| (cx - a, cy + b), cy),
                arm(&|a, b| (cx - b, cy - a), cx),
            ];
            one(polygon(&points.concat()), [long, cy - half, w - long, cy + half])
        }
        "bentArrow" => {
            let (thick, wide, long) = (short(0, 25_000.0, s / 2.0), short(1, 25_000.0, s / 2.0), short(2, 25_000.0, s / 2.0));
            let side = (wide - thick / 2.0).max(0.0);
            let bend = short(3, 43_750.0, (w - long).min(h - side).max(0.0));
            let inner = (bend - thick).max(0.0);
            let pen = Pen::at(0.0, h).line(0.0, side + bend).arc(bend, bend, 180.0, 90.0).line(w - long, side).line(w - long, 0.0);
            let pen = pen.line(w, wide).line(w - long, wide * 2.0).line(w - long, side + thick).line(thick + inner, side + thick);
            one(pen.arc(inner, inner, 270.0, -90.0).line(thick, h).close(), all)
        }
        "bentUpArrow" => {
            let (thick, wide, long) = (short(0, 25_000.0, s / 2.0), short(1, 25_000.0, s / 2.0), short(2, 25_000.0, s / 2.0));
            let (x, half) = (w - wide, thick / 2.0);
            let points = [(0.0, h - thick), (x - half, h - thick), (x - half, long), (x - wide, long), (x, 0.0)];
            let back = [(w, long), (x + half, long), (x + half, h), (0.0, h)];
            one(polygon(&[&points[..], &back].concat()), [0.0, h - thick, x + half, h])
        }
        "uturnArrow" => {
            let (thick, wide, long) = (short(0, 25_000.0, s / 2.0), short(1, 25_000.0, s / 2.0), short(2, 25_000.0, h));
            let side = (wide - thick / 2.0).max(0.0);
            let (tip, right) = (h * adj(4, 75_000.0).clamp(0.0, 1.0), w - side);
            let bend = short(3, 43_750.0, right / 2.0);
            let inner = (bend - thick).max(0.0);
            let pen = Pen::at(0.0, h).line(0.0, bend).arc(bend, bend, 180.0, 90.0).line(right - bend, 0.0).arc(bend, bend, 270.0, 90.0);
            let pen = pen.line(right, tip - long).line(w, tip - long).line(w - wide, tip).line(w - wide * 2.0, tip - long);
            let pen = pen.line(right - thick, tip - long).line(right - thick, thick + inner).arc(inner, inner, 0.0, -90.0);
            one(pen.line(thick + inner, thick).arc(inner, inner, 270.0, -90.0).line(thick, h).close(), all)
        }
        "circularArrow" => {
            let (thick, wide) = (short(0, 12_500.0, s / 2.0), short(4, 12_500.0, s / 4.0));
            let (head, end) = (raw(1, 1_142_319.0) / 60_000.0, raw(2, 20_457_681.0) / 60_000.0);
            let start = raw(3, 10_800_000.0) / 60_000.0;
            let sweep = (end - start).rem_euclid(360.0);
            let (rx, ry) = (cx - wide, cy - wide);
            let at = |out: f32, angle: f32| on(cx, cy, (rx + out).max(0.0), (ry + out).max(0.0), angle);
            let half = thick / 2.0;
            let (from, outer, tip, inner) = (at(half, start), at(wide, end), at(0.0, end + head), at(-wide, end));
            let back = at(-half, end);
            let pen = Pen::at(from.0, from.1).arc(rx + half, ry + half, start, sweep).line(outer.0, outer.1).line(tip.0, tip.1);
            let pen = pen.line(inner.0, inner.1).line(back.0, back.1);
            one(pen.arc((rx - half).max(0.0), (ry - half).max(0.0), end, -sweep).close(), round)
        }
        "plus" => {
            let x = short(0, 25_000.0, s / 2.0);
            let top = [(0.0, x), (x, x), (x, 0.0), (w - x, 0.0), (w - x, x), (w, x)];
            let bottom = [(w, h - x), (w - x, h - x), (w - x, h), (x, h), (x, h - x), (0.0, h - x)];
            one(polygon(&[top, bottom].concat()), if w > h { [0.0, x, w, h - x] } else { [x, 0.0, w - x, h] })
        }
        "mathPlus" => {
            let (half, x, y) = (short(0, 23_520.0, s) / 2.0, w * 0.13255, h * 0.13255);
            let (l, r, t, b) = (cx - half, cx + half, cy - half, cy + half);
            let top = [(x, t), (l, t), (l, y), (r, y), (r, t), (w - x, t)];
            let bottom = [(w - x, b), (r, b), (r, h - y), (l, h - y), (l, b), (x, b)];
            one(polygon(&[top, bottom].concat()), [x, t, w - x, b])
        }
        "mathMinus" | "mathEqual" | "mathNotEqual" | "mathDivide" => {
            let x = w * 0.13255;
            let bar = |y: f32, thick: f32| polygon(&[(x, y - thick / 2.0), (w - x, y - thick / 2.0), (w - x, y + thick / 2.0), (x, y + thick / 2.0)]);
            let thick = h * adj(0, 23_520.0).clamp(0.0, 1.0);
            let mut parts = vec![];
            if name == "mathMinus" {
                parts.push(bar(cy, thick));
            } else if name == "mathDivide" {
                let (gap, r) = (h * adj(1, 5_880.0).clamp(0.0, 0.5), h * adj(2, 11_760.0).clamp(0.0, 0.5));
                parts.push(bar(cy, thick));
                let away = thick / 2.0 + gap + r;
                parts.extend([cy - away, cy + away].map(|y| ellipse(cx - r, y - r, r, r)));
            } else {
                let gap = h * adj(if name == "mathEqual" { 1 } else { 2 }, 11_760.0).clamp(0.0, 1.0);
                parts.extend([-1.0, 1.0].map(|way| bar(cy + way * (gap + thick) / 2.0, thick)));
                if name == "mathNotEqual" {
                    let (sin, cos) = (raw(1, 6_600_000.0) / 60_000.0).to_radians().sin_cos();
                    let (long, half) = (h * 0.42, thick / 2.0);
                    let at = |along: f32, side: f32| (cx + cos * along - sin * side, cy + sin * along + cos * side);
                    parts.push(polygon(&[at(-long, -half), at(long, -half), at(long, half), at(-long, half)]));
                }
            }
            one(joined(parts), all)
        }
        "mathMultiply" => {
            let (half, long) = (short(0, 23_520.0, s) / 2.0, w.hypot(h) * 0.26);
            let length = w.hypot(h).max(0.01);
            let bar = |way: f32| {
                let (dx, dy) = (w / length, h / length * way);
                let at = |along: f32, side: f32| (cx + dx * along - dy * side, cy + dy * along + dx * side);
                polygon(&[at(-long, -half), at(long, -half), at(long, half), at(-long, half)])
            };
            one(joined([bar(1.0), bar(-1.0)]), all)
        }
        "wedgeRectCallout" | "wedgeRoundRectCallout" => {
            let (dx, dy) = (w * adj(0, -20_833.0), h * adj(1, 62_500.0));
            let tip = (cx + dx, cy + dy);
            let r = if name == "wedgeRectCallout" { 0.0 } else { short(2, 16_667.0, s / 2.0) };
            // It comes out of the side that it points to, nearer to one of the ends.
            let upright = dy.abs() * w > dx.abs() * h;
            let (near, far) = if (upright && dx > 0.0) || (!upright && dy > 0.0) { (7.0 / 12.0, 10.0 / 12.0) } else { (2.0 / 12.0, 5.0 / 12.0) };
            let corner = |pen: Pen, start| if r > 0.0 { pen.arc(r, r, start, 90.0) } else { pen };
            let mut pen = corner(Pen::at(0.0, r), 180.0);
            if upright && dy < 0.0 {
                pen = pen.line(w * near, 0.0).line(tip.0, tip.1).line(w * far, 0.0);
            }
            pen = corner(pen.line(w - r, 0.0), 270.0);
            if !upright && dx > 0.0 {
                pen = pen.line(w, h * near).line(tip.0, tip.1).line(w, h * far);
            }
            pen = corner(pen.line(w, h - r), 0.0);
            if upright && dy >= 0.0 {
                pen = pen.line(w * far, h).line(tip.0, tip.1).line(w * near, h);
            }
            pen = corner(pen.line(r, h), 90.0);
            if !upright && dx <= 0.0 {
                pen = pen.line(0.0, h * far).line(tip.0, tip.1).line(0.0, h * near);
            }
            one(pen.close(), inset(r * 0.29289))
        }
        "wedgeEllipseCallout" => {
            let (dx, dy) = (w * adj(0, -20_833.0), h * adj(1, 62_500.0));
            let angle = (dy * w).atan2(dx * h).to_degrees();
            // On the ellipse as if it were a circle, so that the opening looks the same all around.
            let at = |angle: f32| (cx + cx * angle.to_radians().cos(), cy + cy * angle.to_radians().sin());
            let seen = |angle: f32| {
                let (x, y) = at(angle);
                (y - cy).atan2(x - cx).to_degrees()
            };
            let (from, to) = (seen(angle + 11.0), seen(angle - 11.0));
            let start = at(angle + 11.0);
            let pen = Pen::at(start.0, start.1).arc(cx, cy, from, (to - from).rem_euclid(360.0));
            one(pen.line(cx + dx, cy + dy).close(), round)
        }
        "cloud" => one(cloud(w, h), [w * 0.14, h * 0.15, w * 0.8, h * 0.8]),
        "cloudCallout" => {
            let tip = (w * adj(0, -20_833.0), h * adj(1, 62_500.0));
            let puffs = [(0.62, 0.075), (0.8, 0.05), (0.97, 0.025)].map(|(along, size)| {
                let r = s * size;
                ellipse(cx + tip.0 * along - r, cy + tip.1 * along - r, r, r)
            });
            one(joined([cloud(w, h)].into_iter().chain(puffs)), [w * 0.14, h * 0.15, w * 0.8, h * 0.8])
        }
        "borderCallout1" | "accentBorderCallout1" | "callout1" | "accentCallout1" => {
            let from = (w * adj(1, -8_333.0), h * adj(0, 18_750.0));
            let to = (w * adj(3, -38_333.0), h * adj(2, 112_500.0));
            let mut outlines = vec![if name.contains("order") { outline(rect) } else { filled(rect, 0.0) }, stroked(open(&[from, to]))];
            if name.starts_with("accent") {
                outlines.push(stroked(open(&[(from.0, 0.0), (from.0, h)])));
            }
            many(outlines, all)
        }
        "can" | "flowChartMagneticDisk" => {
            let y = if name == "can" { short(0, 25_000.0, h) / 2.0 } else { h / 6.0 };
            let body = Pen::at(0.0, y).arc(cx, y, 180.0, -180.0).line(w, h - y).arc(cx, y, 0.0, 180.0).close();
            let edge = Pen::at(0.0, y).arc(cx, y, 180.0, 180.0).line(w, h - y).arc(cx, y, 0.0, 180.0).close();
            let front = Pen::at(w, y).arc(cx, y, 0.0, 180.0).steps;
            let top = filled(ellipse(0.0, 0.0, cx, y), if name == "can" { 0.4 } else { 0.0 });
            many(vec![filled(body, 0.0), top, stroked(edge), stroked(front)], [0.0, y * 2.0, w, h - y])
        }
        "flowChartMagneticDrum" => {
            let x = w / 6.0;
            let edge = Pen::at(x, 0.0).line(w - x, 0.0).arc(x, cy, 270.0, 180.0).line(x, h).arc(x, cy, 90.0, 180.0).close();
            let back = Pen::at(w - x, h).arc(x, cy, 90.0, 180.0).steps;
            many(vec![outline(edge), stroked(back)], [x, 0.0, w - 2.0 * x, h])
        }
        "cube" => {
            let d = short(0, 25_000.0, s);
            let front = polygon(&[(0.0, d), (w - d, d), (w - d, h), (0.0, h)]);
            let top = polygon(&[(0.0, d), (d, 0.0), (w, 0.0), (w - d, d)]);
            let side = polygon(&[(w - d, d), (w, 0.0), (w, h - d), (w - d, h)]);
            let toned = |steps, tone| Outline { steps, tone: Some(tone), stroked: true };
            many(vec![outline(front), toned(top, 0.2), toned(side, -0.2)], [0.0, d, w - d, h])
        }
        "bevel" => {
            let d = short(0, 12_500.0, s / 2.0);
            let (a, b, c, e) = ((d, d), (w - d, d), (w - d, h - d), (d, h - d));
            let toned = |points: &[Point], tone| Outline { steps: polygon(points), tone: Some(tone), stroked: true };
            let sides = vec![
                toned(&[(0.0, 0.0), (w, 0.0), b, a], 0.2),
                toned(&[(w, 0.0), (w, h), c, b], -0.4),
                toned(&[(w, h), (0.0, h), e, c], -0.2),
                toned(&[(0.0, h), (0.0, 0.0), a, e], 0.4),
                toned(&[a, b, c, e], 0.0),
            ];
            many(sides, inset(d))
        }
        "donut" => {
            let d = short(0, 25_000.0, s / 2.0);
            let hole = Pen::at(d, cy).arc(cx - d, cy - d, 180.0, -360.0).close();
            one(joined([ellipse(0.0, 0.0, cx, cy), hole]), round)
        }
        "noSmoking" => {
            let d = short(0, 18_750.0, s / 2.0);
            let (rx, ry) = (cx - d, cy - d);
            let slash = h.atan2(w).to_degrees();
            let half = (d / 2.0 / rx.min(ry).max(0.01)).clamp(0.0, 1.0).acos().to_degrees();
            let gap = |middle: f32| {
                let start = on(cx, cy, rx, ry, middle + half);
                Pen::at(start.0, start.1).arc(rx, ry, middle + half, -2.0 * half).close()
            };
            one(joined([ellipse(0.0, 0.0, cx, cy), gap(slash - 90.0), gap(slash + 90.0)]), round)
        }
        "blockArc" => {
            let (start, end) = (raw(0, 10_800_000.0) / 60_000.0, raw(1, 0.0) / 60_000.0);
            let d = short(2, 25_000.0, s / 2.0);
            let sweep = if start == end { 360.0 } else { (end - start).rem_euclid(360.0) };
            let (from, back) = (on(cx, cy, cx, cy, start), on(cx, cy, cx - d, cy - d, start + sweep));
            let pen = Pen::at(from.0, from.1).arc(cx, cy, start, sweep).line(back.0, back.1);
            one(pen.arc(cx - d, cy - d, start + sweep, -sweep).close(), all)
        }
        "pie" | "chord" | "arc" => {
            let or = match name {
                "pie" => (0.0, 16_200_000.0),
                "chord" => (2_700_000.0, 16_200_000.0),
                _ => (16_200_000.0, 0.0),
            };
            let (start, end) = (raw(0, or.0) / 60_000.0, raw(1, or.1) / 60_000.0);
            let from = on(cx, cy, cx, cy, start);
            let along = Pen::at(from.0, from.1).arc(cx, cy, start, (end - start).rem_euclid(360.0));
            if name == "chord" {
                return one(along.close(), round);
            }
            let edge = along.steps.clone();
            let whole = along.line(cx, cy).close();
            if name == "pie" { one(whole, round) } else { many(vec![filled(whole, 0.0), stroked(edge)], all) }
        }
        "teardrop" => {
            let reach = adj(0, 100_000.0).clamp(0.0, 2.0);
            let tip = (cx + cx * reach, cy - cy * reach);
            let pen = Pen::at(0.0, cy).arc(cx, cy, 180.0, 90.0).quad((cx + cx * reach / 2.0, 0.0), tip);
            one(pen.quad((w, cy - cy * reach / 2.0), (w, cy)).arc(cx, cy, 0.0, 180.0).close(), round)
        }
        "frame" => {
            let d = short(0, 12_500.0, s / 2.0);
            let hole = polygon(&[(d, d), (d, h - d), (w - d, h - d), (w - d, d)]);
            one(joined([rect, hole]), inset(d))
        }
        "halfFrame" => {
            let (y, x) = (short(0, 33_333.0, h), short(1, 33_333.0, w));
            let (right, bottom) = (w - y * w / h.max(0.01), h - x * h / w.max(0.01));
            one(polygon(&[(0.0, 0.0), (w, 0.0), (right, y), (x, y), (x, bottom), (0.0, h)]), all)
        }
        "corner" => {
            let (up, x) = (short(0, 50_000.0, h), short(1, 50_000.0, w));
            one(polygon(&[(0.0, 0.0), (x, 0.0), (x, h - up), (w, h - up), (w, h), (0.0, h)]), [0.0, h - up, w, h])
        }
        "diagStripe" => {
            let a = adj(0, 50_000.0).clamp(0.0, 1.0);
            one(polygon(&[(0.0, h * a), (w * a, 0.0), (w, 0.0), (0.0, h)]), [0.0, 0.0, w * (1.0 + a) / 2.0, h * (1.0 + a) / 2.0])
        }
        "foldedCorner" => {
            let d = short(0, 16_667.0, s / 2.0);
            let (x, y) = (w - d, h - d);
            let page = polygon(&[(0.0, 0.0), (w, 0.0), (w, y), (x, h), (0.0, h)]);
            let fold = polygon(&[(x, h), (x + d / 5.0, y + d / 5.0), (w, y)]);
            many(vec![outline(page), Outline { steps: fold, tone: Some(-0.2), stroked: true }], [0.0, 0.0, w, y])
        }
        "plaque" => {
            let r = short(0, 16_667.0, s / 2.0);
            let pen = Pen::at(0.0, r).arc(r, r, 90.0, -90.0).line(w - r, 0.0).arc(r, r, 180.0, -90.0).line(w, h - r);
            one(pen.arc(r, r, 270.0, -90.0).line(r, h).arc(r, r, 0.0, -90.0).close(), inset(r * 0.70711))
        }
        "heart" => {
            let (far, near) = (w * 49.0 / 48.0, w * 10.0 / 48.0);
            let pen = Pen::at(cx, h / 4.0).cubic((cx + near, -h / 3.0), (cx + far, h / 4.0), (cx, h));
            one(pen.cubic((cx - far, h / 4.0), (cx - near, -h / 3.0), (cx, h / 4.0)).close(), [w / 6.0, h / 4.0, w * 5.0 / 6.0, h * 2.0 / 3.0])
        }
        "lightningBolt" => {
            let points = [
                (8472.0, 0.0),
                (12860.0, 6080.0),
                (11050.0, 6797.0),
                (16577.0, 12007.0),
                (14767.0, 12877.0),
                (21600.0, 21600.0),
                (10012.0, 14915.0),
                (12222.0, 13987.0),
                (5022.0, 9705.0),
                (7602.0, 8382.0),
                (0.0, 3890.0),
            ];
            one(grid(21600.0, 21600.0, &points), [w * 0.4, h * 0.35, w * 0.65, h * 0.65])
        }
        "sun" => {
            let inner = 1.0 - 2.0 * adj(0, 25_000.0).clamp(0.125, 0.46875);
            let ray = |i: usize| {
                let at = |out: f32, turn: f32| {
                    let (sin, cos) = (45.0 * i as f32 + turn).to_radians().sin_cos();
                    (cx + cx * out * cos, cy + cy * out * sin)
                };
                let base = (inner + 1.0) / 2.0 * 0.95;
                polygon(&[at(1.0, 0.0), at(base, 12.0), at(base, -12.0)])
            };
            let disc = ellipse(cx - cx * inner, cy - cy * inner, cx * inner, cy * inner);
            one(joined((0..8).map(ray).chain([disc])), inset(s * 0.29))
        }
        "moon" => {
            let x = w * adj(0, 50_000.0).clamp(0.0, 0.875);
            one(Pen::at(w, h).arc(w, cy, 90.0, 180.0).arc(w - x, cy, 270.0, -180.0).close(), [w * 0.2, h * 0.2, x, h * 0.8])
        }
        "smileyFace" => {
            let (ex, ey) = (w * 0.052, h * 0.052);
            let eye = |x: f32| Outline { steps: ellipse(w * x - ex, h * 0.35 - ey, ex, ey), tone: Some(-0.2), stroked: true };
            let bend = h * adj(0, 4_653.0).clamp(-0.05, 0.05);
            let mouth = Pen::at(w * 0.23, h * 0.765 - bend).quad((cx, h * 0.765 + bend * 3.0), (w * 0.77, h * 0.765 - bend));
            many(vec![outline(ellipse(0.0, 0.0, cx, cy)), eye(0.342), eye(0.658), stroked(mouth.steps)], round)
        }
        "wave" | "flowChartPunchedTape" => {
            let y = h * if name == "wave" { adj(0, 12_500.0).clamp(0.0, 0.2) } else { 0.1 };
            let by = y * 10.0 / 3.0;
            let pen = Pen::at(0.0, y).cubic((w / 3.0, y - by), (w * 2.0 / 3.0, y + by), (w, y)).line(w, h - y);
            one(pen.cubic((w * 2.0 / 3.0, h - y + by), (w / 3.0, h - y - by), (0.0, h - y)).close(), [0.0, y * 2.0, w, h - y * 2.0])
        }
        "leftBracket" | "rightBracket" | "leftBrace" | "rightBrace" => {
            let r = short(0, 8_333.0, cy);
            let edge = if name.ends_with("Bracket") {
                Pen::at(w, h).arc(w, r, 90.0, 90.0).line(0.0, r).arc(w, r, 180.0, 90.0).steps
            } else {
                let y = (h * adj(1, 50_000.0)).clamp(r.min(cy), h - r.min(cy));
                let r = r.min(y / 2.0).min((h - y) / 2.0);
                let pen = Pen::at(w, h).arc(cx, r, 90.0, 90.0).line(cx, y + r).arc(cx, r, 0.0, -90.0).arc(cx, r, 90.0, -90.0);
                pen.line(cx, r).arc(cx, r, 180.0, 90.0).steps
            };
            let right = name.starts_with("right");
            let edge = if right { mapped(edge, |(x, y)| (w - x, y)) } else { edge };
            let text = if right { [0.0, r * 0.3, w * 0.7, h - r * 0.3] } else { [w * 0.3, r * 0.3, w, h - r * 0.3] };
            many(vec![filled(edge.clone(), 0.0), stroked(edge)], text)
        }
        "bracketPair" => {
            let r = short(0, 16_667.0, s / 2.0);
            let left = Pen::at(r, h).arc(r, r, 90.0, 90.0).line(0.0, r).arc(r, r, 180.0, 90.0).steps;
            let right = mapped(left.clone(), |(x, y)| (w - x, y));
            many(vec![filled(cornered(w, h, [r; 4]), 0.0), stroked(left), stroked(right)], inset(r * 0.29289))
        }
        "bracePair" => {
            let r = short(0, 8_333.0, s / 4.0);
            let pen = Pen::at(r * 2.0, h).arc(r, r, 90.0, 90.0).line(r, cy + r).arc(r, r, 0.0, -90.0).arc(r, r, 90.0, -90.0);
            let left = pen.line(r, r).arc(r, r, 180.0, 90.0).steps;
            let right = mapped(left.clone(), |(x, y)| (w - x, y));
            many(vec![stroked(left), stroked(right)], [r * 1.3, r * 0.3, w - r * 1.3, h - r * 0.3])
        }
        "flowChartDocument" | "flowChartMultidocument" => {
            let sheet = |x: f32, y: f32, w: f32, h: f32| {
                let at = |a: f32, b: f32| (x + a / 21600.0 * w, y + b / 21600.0 * h);
                let pen = Pen::at(x, y).line(x + w, y).line(at(21600.0, 17322.0).0, at(0.0, 17322.0).1);
                pen.cubic(at(10800.0, 17322.0), at(10800.0, 23922.0), at(0.0, 20172.0)).close()
            };
            if name == "flowChartDocument" {
                return one(sheet(0.0, 0.0, w, h), [0.0, 0.0, w, h * 0.8]);
            }
            let behind = [2.0, 1.0, 0.0].map(|i| outline(sheet(w * 0.07 * i, h * 0.085 * (2.0 - i), w * 0.86, h * 0.83)));
            many(behind.into(), [0.0, h * 0.17, w * 0.86, h * 0.83])
        }
        "flowChartManualOperation" => one(grid(5.0, 5.0, &[(0.0, 0.0), (5.0, 0.0), (4.0, 5.0), (1.0, 5.0)]), [w / 5.0, 0.0, w * 0.8, h]),
        "flowChartManualInput" => one(grid(5.0, 5.0, &[(0.0, 1.0), (5.0, 0.0), (5.0, 5.0), (0.0, 5.0)]), [0.0, h / 5.0, w, h]),
        "flowChartPreparation" => {
            let steps = grid(10.0, 10.0, &[(0.0, 5.0), (2.0, 0.0), (8.0, 0.0), (10.0, 5.0), (8.0, 10.0), (2.0, 10.0)]);
            one(steps, [w / 5.0, 0.0, w * 0.8, h])
        }
        "flowChartOffpageConnector" => {
            one(grid(10.0, 10.0, &[(0.0, 0.0), (10.0, 0.0), (10.0, 8.0), (5.0, 10.0), (0.0, 8.0)]), [0.0, 0.0, w, h * 0.8])
        }
        "flowChartPunchedCard" => {
            one(grid(5.0, 5.0, &[(0.0, 1.0), (1.0, 0.0), (5.0, 0.0), (5.0, 5.0), (0.0, 5.0)]), [0.0, h / 5.0, w, h])
        }
        "flowChartCollate" => one(grid(2.0, 2.0, &[(0.0, 0.0), (2.0, 0.0), (0.0, 2.0), (2.0, 2.0)]), [w / 4.0, h / 4.0, w * 0.75, h * 0.75]),
        "flowChartSort" => {
            let edge = polygon(&[(0.0, cy), (cx, 0.0), (w, cy), (cx, h)]);
            many(vec![outline(edge), stroked(open(&[(0.0, cy), (w, cy)]))], [w / 4.0, h / 4.0, w * 0.75, h * 0.75])
        }
        "flowChartOr" | "flowChartSummingJunction" => {
            let lines = if name == "flowChartOr" {
                [[(cx, 0.0), (cx, h)], [(0.0, cy), (w, cy)]]
            } else {
                [[(round[0], round[1]), (round[2], round[3])], [(round[2], round[1]), (round[0], round[3])]]
            };
            many(vec![outline(ellipse(0.0, 0.0, cx, cy)), stroked(open(&lines[0])), stroked(open(&lines[1]))], round)
        }
        "flowChartTerminator" => {
            let r = w * 3475.0 / 21600.0;
            let steps = Pen::at(r, 0.0).line(w - r, 0.0).arc(r, cy, 270.0, 180.0).line(r, h).arc(r, cy, 90.0, 180.0).close();
            one(steps, [w * 0.047, h * 0.146, w * 0.953, h * 0.854])
        }
        "flowChartDelay" => {
            let steps = Pen::at(0.0, 0.0).line(cx, 0.0).arc(cx, cy, 270.0, 180.0).line(0.0, h).close();
            one(steps, [0.0, round[1], round[2], round[3]])
        }
        "flowChartDisplay" => {
            let x = w / 6.0;
            one(Pen::at(0.0, cy).line(x, 0.0).line(w - x, 0.0).arc(x, cy, 270.0, 180.0).line(x, h).close(), [x, 0.0, w - x, h])
        }
        "flowChartOnlineStorage" => {
            let x = w / 6.0;
            one(Pen::at(x, 0.0).line(w, 0.0).arc(x, cy, 270.0, -180.0).line(x, h).arc(x, cy, 90.0, 180.0).close(), [x, 0.0, w - x, h])
        }
        "flowChartPredefinedProcess" | "flowChartInternalStorage" => {
            let (x, y) = (w / 8.0, h / 8.0);
            let first = stroked(open(&[(x, 0.0), (x, h)]));
            if name == "flowChartInternalStorage" {
                return many(vec![outline(rect), first, stroked(open(&[(0.0, y), (w, y)]))], [x, y, w, h]);
            }
            many(vec![outline(rect), first, stroked(open(&[(w - x, 0.0), (w - x, h)]))], [x, 0.0, w - x, h])
        }
        _ => Geometry::rectangle(w, h),
    }
}

/// The values that names and formulas of a file stand for, in the units of the file.
struct Guides<'a>(HashMap<&'a str, f64>);

impl<'a> Guides<'a> {
    fn new(w: f64, h: f64) -> Guides<'a> {
        let s = w.min(h);
        let mut all: HashMap<&str, f64> = [("l", 0.0), ("t", 0.0), ("w", w), ("r", w), ("h", h), ("b", h), ("ss", s), ("ls", w.max(h))].into();
        all.extend([("hc", w / 2.0), ("vc", h / 2.0)]);
        for (names, whole) in [
            (["wd2", "wd3", "wd4", "wd5", "wd6", "wd8", "wd10", "wd12", "wd32"], w),
            (["hd2", "hd3", "hd4", "hd5", "hd6", "hd8", "hd10", "hd12", "hd32"], h),
            (["ssd2", "ssd3", "ssd4", "ssd5", "ssd6", "ssd8", "ssd10", "ssd12", "ssd32"], s),
        ] {
            all.extend(names.into_iter().zip([2.0, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0, 12.0, 32.0]).map(|(n, by)| (n, whole / by)));
        }
        let turns = [("cd2", 4.0), ("cd4", 2.0), ("cd8", 1.0), ("3cd4", 6.0), ("3cd8", 3.0), ("5cd8", 5.0), ("7cd8", 7.0)];
        all.extend(turns.map(|(n, eighths)| (n, eighths * 2_700_000.0)));
        Guides(all)
    }

    fn value(&self, name: &str) -> f64 {
        self.0.get(name).copied().or_else(|| name.parse().ok()).filter(|v| v.is_finite()).unwrap_or(0.0)
    }

    fn formula(&self, text: &str) -> f64 {
        let mut words = text.split_whitespace();
        let what = words.next().unwrap_or_default();
        let mut next = || words.next().map_or(0.0, |w| self.value(w));
        let (x, y, z) = (next(), next(), next());
        // Angles are in 60,000ths of a degree.
        let angle = |v: f64| (v / 60_000.0).to_radians();
        let over = |a: f64, b: f64| if b == 0.0 { 0.0 } else { a / b };
        let result = match what {
            "val" => x,
            "*/" => over(x * y, z),
            "+-" => x + y - z,
            "+/" => over(x + y, z),
            "?:" => if x > 0.0 { y } else { z },
            "abs" => x.abs(),
            "at2" => y.atan2(x).to_degrees() * 60_000.0,
            "cat2" => x * z.atan2(y).cos(),
            "sat2" => x * z.atan2(y).sin(),
            "cos" => x * angle(y).cos(),
            "sin" => x * angle(y).sin(),
            "tan" => x * angle(y).tan(),
            "max" => x.max(y),
            "min" => x.min(y),
            "mod" => (x * x + y * y + z * z).sqrt(),
            "pin" => if y < x { x } else if y > z { z } else { y },
            "sqrt" => x.max(0.0).sqrt(),
            _ => 0.0,
        };
        if result.is_finite() { result } else { 0.0 }
    }
}

/// More steps than this are not drawn by anyone.
const MOST_STEPS: usize = 200_000;

fn custom(node: Node, w: f32, h: f32) -> Geometry {
    // Guides are in the units of the file, of which a point has 12,700.
    let (wide, high) = (w as f64 * 12_700.0, h as f64 * 12_700.0);
    let mut guides = Guides::new(wide, high);
    for guide in ["avLst", "gdLst"].iter().filter_map(|l| node.child(l)).flat_map(|l| l.children().filter(|n| n.is("gd"))) {
        if let (Some(name), Some(formula)) = (guide.attr("name"), guide.attr("fmla")) {
            let value = guides.formula(formula);
            guides.0.insert(name, value);
        }
    }
    let side = |name, or: f32| node.child("rect").and_then(|r| r.attr(name)).map_or(or, |v| emu(guides.value(v) as f32));
    let text = [side("l", 0.0), side("t", 0.0), side("r", w), side("b", h)];
    let text = if text[2] > text[0] && text[3] > text[1] { text } else { [0.0, 0.0, w, h] };
    let mut left = MOST_STEPS;
    let mut outlines = vec![];
    for path in node.child("pathLst").iter().flat_map(|l| l.all("path")) {
        // A path can have a size of its own, which is stretched to that of the shape.
        let scale = |name, whole: f64| match path.num(name) {
            Some(own) if own > 0.0 => whole / own as f64 / 12_700.0,
            _ => 1.0 / 12_700.0,
        };
        let (sx, sy) = (scale("w", wide), scale("h", high));
        let point = |n: Node| {
            let get = |name| n.attr(name).map_or(0.0, |v| guides.value(v));
            ((get("x") * sx) as f32, (get("y") * sy) as f32)
        };
        let mut pen = Pen { steps: vec![], at: (0.0, 0.0) };
        let mut start = (0.0, 0.0);
        for step in path.children().filter(|n| n.is_element()) {
            if pen.steps.len() >= left {
                break;
            }
            let points: Vec<Point> = step.all("pt").take(3).map(point).collect();
            // After closing, or at the start, lines go on from the last start.
            if !step.is("moveTo") && !step.is("close") && matches!(pen.steps.last(), None | Some(Step::Close)) {
                pen = pen.go(start.0, start.1);
            }
            pen = match (step.tag_name().name(), &points[..]) {
                ("moveTo", [p, ..]) => {
                    start = *p;
                    pen.go(p.0, p.1)
                }
                ("lnTo", [p, ..]) => pen.line(p.0, p.1),
                ("cubicBezTo", [a, b, c]) => pen.cubic(*a, *b, *c),
                ("quadBezTo", [a, b, ..]) => pen.quad(*a, *b),
                ("arcTo", _) => {
                    let get = |name| step.attr(name).map_or(0.0, |v| guides.value(v));
                    let (rx, ry) = ((get("wR") * sx).abs() as f32, (get("hR") * sy).abs() as f32);
                    let (from, by) = ((get("stAng") / 60_000.0) % 360.0, (get("swAng") / 60_000.0).clamp(-360.0, 360.0));
                    pen.arc(rx, ry, from as f32, by as f32)
                }
                ("close", _) if !pen.steps.is_empty() => {
                    pen.steps.push(Step::Close);
                    pen.at = start;
                    pen
                }
                _ => pen,
            };
        }
        left = left.saturating_sub(pen.steps.len());
        let tone = match path.attr("fill") {
            Some("none") => None,
            Some("lighten") => Some(0.4),
            Some("lightenLess") => Some(0.2),
            Some("darken") => Some(-0.4),
            Some("darkenLess") => Some(-0.2),
            _ => Some(0.0),
        };
        outlines.push(Outline { steps: pen.steps, tone, stroked: !matches!(path.attr("stroke"), Some("0" | "false")) });
    }
    Geometry { outlines, text }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::package::parse;

    fn end(steps: &[Step]) -> Point {
        match steps.iter().rev().find(|s| **s != Step::Close) {
            Some(Step::Move(p) | Step::Line(p) | Step::Cubic(_, _, p)) => *p,
            _ => panic!("no steps"),
        }
    }

    fn near(a: Point, b: Point) -> bool {
        (a.0 - b.0).abs() < 0.02 && (a.1 - b.1).abs() < 0.02
    }

    #[test]
    fn known_shapes_stay_in_place() {
        // All names that the code knows, and one that it does not.
        let names = include_str!("geometry.rs").split('"').filter(|n| n.len() < 40 && n.chars().all(|c| c.is_alphanumeric()));
        for name in names.chain(["gear6"]) {
            for (w, h) in [(100.0, 60.0), (30.0, 90.0), (0.0, 0.0), (50.0, 0.0)] {
                let shape = named(name, w, h, &[None; 8]);
                assert!(!shape.outlines.is_empty(), "{name}");
                for step in shape.outlines.iter().flat_map(|o| &o.steps) {
                    let points = match *step {
                        Step::Move(p) | Step::Line(p) => vec![p],
                        Step::Cubic(_, _, p) => vec![p],
                        Step::Close => vec![],
                    };
                    // Callouts point at something else, and a slash may be longer than what it crosses out.
                    let callout = name.to_lowercase().contains("callout") || name == "mathNotEqual";
                    for (x, y) in points {
                        assert!(x.is_finite() && y.is_finite(), "{name} {w} {h}");
                        assert!(callout || (x > -0.5 && y > -0.5 && x < w + 0.5 && y < h + 0.5), "{name} {w} {h}: {x} {y}");
                    }
                }
            }
        }
    }

    #[test]
    fn arcs_end_where_they_should() {
        assert!(near(end(&Pen::at(0.0, 10.0).arc(20.0, 10.0, 180.0, 90.0).steps), (20.0, 0.0)));
        assert!(near(end(&Pen::at(40.0, 10.0).arc(20.0, 10.0, 0.0, -270.0).steps), (20.0, 20.0)));
        assert!(near(end(&ellipse(5.0, 5.0, 20.0, 10.0)), (5.0, 15.0)));
        // A cloud comes back to where it began, which shows that angles are those that are seen.
        let around = cloud(43200.0, 43200.0);
        let (x, y) = end(&around);
        assert!((x - 3900.0).abs() < 200.0 && (y - 14370.0).abs() < 200.0, "{x} {y}");
    }

    #[test]
    fn own_shapes_are_read() {
        let text = r#"<spPr><custGeom><avLst><gd name="a" fmla="val 25000"/></avLst>
            <gdLst><gd name="x1" fmla="*/ w a 100000"/><gd name="bad" fmla="*/ 1 1 0"/></gdLst>
            <rect l="x1" t="t" r="r" b="b"/>
            <pathLst><path><moveTo><pt x="x1" y="t"/></moveTo><lnTo><pt x="r" y="vc"/></lnTo>
            <arcTo wR="wd4" hR="hd4" stAng="0" swAng="5400000"/><close/></path>
            <path w="10" h="10" fill="none"><moveTo><pt x="0" y="0"/></moveTo><lnTo><pt x="10" y="5"/></lnTo><lnTo/></path></pathLst>
            </custGeom></spPr>"#;
        let shape = read(parse(text).unwrap().root_element(), 100.0, 60.0);
        assert_eq!(shape.text, [25.0, 0.0, 100.0, 60.0]);
        assert_eq!(shape.outlines[0].steps[..2], [Step::Move((25.0, 0.0)), Step::Line((100.0, 30.0))]);
        assert!(near(end(&shape.outlines[0].steps), (75.0, 45.0)));
        assert_eq!((shape.outlines[1].tone, end(&shape.outlines[1].steps)), (None, (100.0, 30.0)));
    }
}
