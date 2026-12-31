//! What the tools make things with: their colours, sizes and so on. It is part of the settings, so all documents share it.
use pdfrond::{Dash, End, Face, Family, Figure, Rgb};

/// Colours to choose from, in the order of the rainbow. As many of each kind, so that the bar keeps its width.
pub type Palette = [Rgb; 8];
/// For highlights and comments, over text: red, pink, orange, yellow, green, turquoise, blue and purple.
pub const LIGHT: Palette =
    [[255, 150, 140], [255, 176, 200], [255, 192, 120], [255, 214, 10], [155, 226, 138], [140, 226, 216], [156, 208, 255], [208, 184, 255]];
/// For text and lines: black, white, red, orange, yellow, green, blue and purple.
pub const STRONG: Palette =
    [[26, 26, 26], [255, 255, 255], [211, 48, 47], [232, 116, 20], [240, 190, 0], [46, 125, 79], [31, 95, 191], [122, 63, 160]];

/// The colour that a tool uses, and how opaque it is.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Paint {
    pub color: Rgb,
    pub opacity: f32,
    /// The last one that is not among the ready-made ones, which are always opaque. It stays while one of those is used.
    pub custom: Option<(Rgb, f32)>,
}

impl Paint {
    fn new(color: Rgb) -> Paint {
        Paint { color, opacity: 1.0, custom: None }
    }

    /// Such as `1f5fbf 100`, and then the custom one in the same way if there is one.
    fn read(text: &str) -> Option<Paint> {
        let parts: Vec<&str> = text.split_whitespace().collect();
        let one = |at: usize| Some((read_color(parts.get(at)?)?, read_percent(parts.get(at + 1)?)?));
        let (color, opacity) = one(0)?;
        Some(Paint { color, opacity, custom: one(2) })
    }

    fn text(&self) -> String {
        let one = |(c, opacity): (Rgb, f32)| format!("{:02x}{:02x}{:02x} {}", c[0], c[1], c[2], (opacity * 100.0).round());
        let custom = self.custom.map(|c| format!(" {}", one(c))).unwrap_or_default();
        one((self.color, self.opacity)) + &custom
    }
}

pub fn read_color(text: &str) -> Option<Rgb> {
    let [_, r, g, b] = u32::from_str_radix(text, 16).ok().filter(|_| text.len() == 6)?.to_be_bytes();
    Some([r, g, b])
}

fn read_percent(text: &str) -> Option<f32> {
    text.parse::<u8>().ok().filter(|p| (1..=100).contains(p)).map(|p| p as f32 / 100.0)
}

#[derive(Clone, PartialEq, Debug)]
pub struct ToolOptions {
    /// Each tool has its own, in the order of `PAINTS`.
    pub paints: [Paint; 9],
    pub text_size: f32,
    /// The size of headers and footers.
    pub header: f32,
    /// Of watermarks: how much of the page they take up and how opaque they are, in percent, and their angle.
    pub mark_size: f32,
    pub mark_opacity: f32,
    pub mark_angle: f32,
    pub face: Face,
    pub pen: f32,
    pub marker: f32,
    /// Whether the highlighter draws freely also where there is text.
    pub freehand: bool,
    pub eraser: f32,
    /// For figures: the last one, its line and corners, and what is inside.
    pub figure: Figure,
    pub edge: f32,
    /// The last thickness that was not none.
    pub last_edge: f32,
    pub round: f32,
    pub dash: Dash,
    /// Of an arrow.
    pub ends: [End; 2],
    /// Whether figures are filled, and with what.
    pub filled: bool,
    pub inside: Paint,
}

/// What the colours are stored as.
const PAINTS: [&str; 9] = ["highlight", "underline", "strikethrough", "comment", "text", "pen", "shape", "header", "watermark"];
const FAMILIES: [(Family, &str); 3] = [(Family::Sans, "sans"), (Family::Serif, "serif"), (Family::Mono, "mono")];
const FIGURES: [(Figure, &str); 5] =
    [(Figure::Box, "box"), (Figure::Oval, "oval"), (Figure::Triangle, "triangle"), (Figure::Line, "line"), (Figure::Arrow, "arrow")];
const DASHES: [(Dash, &str); 3] = [(Dash::Solid, "solid"), (Dash::Dashed, "dashed"), (Dash::Dotted, "dotted")];
const ENDS: [(End, &str); 6] =
    [(End::None, "none"), (End::Arrow, "arrow"), (End::Open, "open"), (End::Circle, "circle"), (End::Square, "square"), (End::Bar, "bar")];

fn named<T: Copy>(all: &[(T, &str)], name: &str) -> Option<T> {
    all.iter().find(|a| a.1 == name).map(|a| a.0)
}

fn name_of<T: Copy + PartialEq>(all: &[(T, &'static str)], one: T) -> &'static str {
    all.iter().find(|a| a.0 == one).map_or("", |a| a.1)
}

impl Default for ToolOptions {
    fn default() -> ToolOptions {
        let (yellow, red, blue) = (LIGHT[3], STRONG[2], STRONG[6]);
        ToolOptions {
            paints: [yellow, red, red, yellow, blue, blue, red, STRONG[0], STRONG[0]].map(Paint::new),
            text_size: 12.0,
            header: 10.0,
            mark_size: 70.0,
            mark_opacity: 25.0,
            mark_angle: 45.0,
            face: Face::default(),
            pen: 2.0,
            marker: 14.0,
            freehand: false,
            eraser: 12.0,
            figure: Figure::Box,
            edge: 2.0,
            last_edge: 2.0,
            round: 0.0,
            dash: Dash::Solid,
            ends: [End::None, End::Arrow],
            filled: false,
            inside: Paint::new(red),
        }
    }
}

impl ToolOptions {
    /// What is missing or makes no sense is as at first.
    pub fn read(text: &str) -> ToolOptions {
        let mut options = ToolOptions::default();
        let get = |key: &str| text.lines().rev().find_map(|l| l.trim().strip_prefix("tool-")?.strip_prefix(key)?.strip_prefix('='));
        for (paint, name) in options.paints.iter_mut().zip(PAINTS) {
            *paint = get(name).and_then(Paint::read).unwrap_or(*paint);
        }
        options.inside = get("fill").and_then(Paint::read).unwrap_or(options.inside);
        for (key, size, least) in options.sizes() {
            let stored = get(key).and_then(|v| v.parse::<f32>().ok());
            *size = stored.filter(|v| (least..=200.0).contains(v)).unwrap_or(*size);
        }
        let on = |key: &str| get(key) == Some("on");
        (options.freehand, options.filled) = (on("freehand"), on("filled"));
        options.face = Face {
            family: get("font").and_then(|n| named(&FAMILIES, n)).unwrap_or_default(),
            bold: on("bold"),
            italic: on("italic"),
            color: None,
        };
        options.figure = get("figure").and_then(|n| named(&FIGURES, n)).unwrap_or(options.figure);
        options.dash = get("dash").and_then(|n| named(&DASHES, n)).unwrap_or(options.dash);
        if let Some((from, to)) = get("ends").and_then(|v| v.split_once(' '))
            && let (Some(from), Some(to)) = (named(&ENDS, from), named(&ENDS, to))
        {
            options.ends = [from, to];
        }
        options
    }

    /// What a new figure is filled with, if with anything.
    pub fn fill(&self) -> Option<Rgb> {
        self.filled.then_some(self.inside.color)
    }

    /// The sizes with what they are stored as, and the least that each can be.
    fn sizes(&mut self) -> [(&'static str, &mut f32, f32); 11] {
        [
            ("text-size", &mut self.text_size, 1.0),
            ("header-size", &mut self.header, 1.0),
            ("watermark-size", &mut self.mark_size, 1.0),
            ("watermark-opacity", &mut self.mark_opacity, 1.0),
            ("watermark-angle", &mut self.mark_angle, -180.0),
            ("pen-size", &mut self.pen, 0.1),
            ("marker-size", &mut self.marker, 0.1),
            ("eraser-size", &mut self.eraser, 0.1),
            ("edge", &mut self.edge, 0.0),
            ("last-edge", &mut self.last_edge, 0.1),
            ("round", &mut self.round, 0.0),
        ]
    }

    pub fn text(&self) -> String {
        let mut options = self.clone();
        let mut lines: Vec<(&str, String)> = PAINTS.into_iter().zip(&self.paints).map(|(name, p)| (name, p.text())).collect();
        lines.push(("fill", self.inside.text()));
        lines.extend(options.sizes().map(|(key, size, _)| (key, size.to_string())));
        let ends = self.ends.map(|e| name_of(&ENDS, e)).join(" ");
        lines.extend([("font", name_of(&FAMILIES, self.face.family)), ("figure", name_of(&FIGURES, self.figure)), ("dash", name_of(&DASHES, self.dash)), ("ends", &ends)].map(|(k, v)| (k, v.to_string())));
        let switches = [("freehand", self.freehand), ("filled", self.filled), ("bold", self.face.bold), ("italic", self.face.italic)];
        lines.extend(switches.into_iter().filter(|s| s.1).map(|s| (s.0, "on".into())));
        lines.into_iter().map(|(key, value)| format!("tool-{key}={value}\n")).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_it_writes() {
        let mut options = ToolOptions::default();
        assert_eq!(ToolOptions::read(&options.text()), options);
        options.paints[4] = Paint { color: [1, 2, 3], opacity: 0.6, custom: Some(([1, 2, 3], 0.6)) };
        options.face = Face { family: Family::Mono, bold: true, italic: false, color: None };
        (options.pen, options.freehand, options.filled, options.figure, options.dash) = (4.5, true, true, Figure::Arrow, Dash::Dotted);
        options.ends = [End::Bar, End::Open];
        assert_eq!(ToolOptions::read(&options.text()), options);
        assert_eq!(ToolOptions::read("tool-pen=red\ntool-pen-size=NaN\ntool-ends=arrow\ntool-text-size=1e9"), ToolOptions::default());
    }
}
