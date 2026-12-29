//! What paragraphs, text and tables look like: the properties, and the styles that they come from.
use super::lists::Lists;
use crate::lines::{Stop, Tab};
use crate::package::{Package, Xml, parse};
use crate::table::{BOTTOM, Edge, LEFT, Pattern, RIGHT, TOP};
use crate::text::{Align, Look, Spacing};
use crate::theme::{Rgb, Theme, hex, lighter};
use roxmltree::Node;
use std::collections::HashMap;

/// Points from twentieths of a point.
pub fn dxa(v: f32) -> f32 {
    (v / 20.0).clamp(-5000.0, 5000.0)
}

/// A length attribute, which is in twentieths of a point unless it names its unit.
pub fn length(node: Node, name: &str) -> Option<f32> {
    let text = node.attr(name)?.trim();
    let units = [("pt", 1.0), ("in", 72.0), ("cm", 72.0 / 2.54), ("mm", 72.0 / 25.4), ("pc", 12.0), ("pi", 12.0)];
    for (unit, points) in units {
        if let Some(v) = text.strip_suffix(unit).and_then(|t| t.trim().parse::<f32>().ok()).filter(|v| v.is_finite()) {
            return Some((v * points).clamp(-5000.0, 5000.0));
        }
    }
    node.num(name).map(dxa)
}

/// Turns colours into those of the theme.
pub struct Colors<'a> {
    pub theme: &'a Theme,
    /// What the names in the document stand for in the theme, such as `lt1` for `background1`, if the settings change them.
    pub map: HashMap<String, String>,
}

impl Colors<'_> {
    /// The theme's own name for one that a document uses.
    pub fn name(&self, name: &str) -> String {
        let short = |name: &str| match name {
            "dark1" | "text1" | "tx1" => "dk1",
            "light1" | "background1" | "bg1" => "lt1",
            "dark2" | "text2" | "tx2" => "dk2",
            "light2" | "background2" | "bg2" => "lt2",
            "hyperlink" => "hlink",
            "followedHyperlink" => "folHlink",
            _ => "",
        };
        let key = match name {
            "background1" => "bg1",
            "text1" => "t1",
            "background2" => "bg2",
            "text2" => "t2",
            "tx1" => "t1",
            "tx2" => "t2",
            _ => name,
        };
        let to = self.map.get(key).map_or(name, String::as_str);
        if short(to).is_empty() { to.to_string() } else { short(to).to_string() }
    }

    /// The colour that an element has in its attributes. `None` if it has none, and `Some(None)` for the automatic one.
    fn read(&self, node: Node, value: &str, theme: &str) -> Option<Option<Rgb>> {
        let part = |name: &str| node.attr(&format!("{theme}{name}")).and_then(|v| u8::from_str_radix(v, 16).ok()).map(|v| v as f32 / 255.0);
        let name = if theme == "theme" { "themeColor" } else { theme };
        if let Some(color) = node.attr(name).and_then(|n| self.theme.colors.get(&self.name(n))) {
            let color = part("Shade").map_or(*color, |v| lighter(*color, v, 0.0));
            return Some(Some(part("Tint").map_or(color, |v| lighter(color, v, 1.0 - v))));
        }
        match node.attr(value)? {
            "auto" => Some(None),
            text => hex(text).map(Some),
        }
    }

    pub fn color(&self, node: Node) -> Option<Option<Rgb>> {
        self.read(node, "val", "theme")
    }

    /// The colour of a `shd`, which can be a pattern of two colours. `Some(None)` takes away that of a style.
    pub fn shade(&self, node: Node) -> Option<Option<Rgb>> {
        let shd = node.child("shd")?;
        let back = self.read(shd, "fill", "themeFill").flatten();
        let much = match shd.attr("val").unwrap_or("clear") {
            "nil" => return Some(None),
            "clear" => 0.0,
            "solid" => 1.0,
            v if v.starts_with("pct") => v[3..].parse::<f32>().unwrap_or(0.0) / 100.0,
            v if v.starts_with("thin") => 0.25,
            _ => 0.5,
        };
        if much == 0.0 {
            return Some(back);
        }
        let front = self.read(shd, "color", "theme").flatten().unwrap_or([0; 3]);
        let back = back.unwrap_or([255; 3]);
        Some(Some(std::array::from_fn(|i| (front[i] as f32 * much + back[i] as f32 * (1.0 - much)).round() as u8)))
    }

    /// A border, with its distance from the text. `Some(None)` takes away that of a style.
    pub fn border(&self, parent: Node, names: &[&str]) -> Option<Option<(Edge, f32)>> {
        let node = names.iter().find_map(|n| parent.child(n))?;
        let pattern = match node.attr("val")? {
            "nil" | "none" => return Some(None),
            "dotted" => Pattern::Dotted,
            "double" | "triple" | "doubleWave" => Pattern::Double,
            v if v.starts_with("dash") || v.starts_with("dot") => Pattern::Dashed,
            v if v.starts_with("thin") || v.starts_with("thick") && v != "thick" => Pattern::Double,
            _ => Pattern::Solid,
        };
        let width = (node.num("sz").unwrap_or(4.0) / 8.0).clamp(0.25, 12.0);
        // The width of a double border is that of each line, but that of the others with two lines is in all.
        let width = if pattern == Pattern::Double && node.attr("val") != Some("double") { width / 3.0 } else { width };
        let color = self.read(node, "color", "theme").flatten().unwrap_or([0; 3]);
        Some(Some((Edge { width, color, alpha: 1.0, pattern }, node.num("space").unwrap_or(0.0).clamp(0.0, 31.0))))
    }

    fn borders(&self, parent: Option<Node>) -> Borders {
        let Some(parent) = parent else { return Borders::default() };
        let one = |names: &[&str]| self.border(parent, names).map(|b| b.map(|b| b.0));
        Borders {
            sides: [one(&["left", "start"]), one(&["top"]), one(&["right", "end"]), one(&["bottom"])],
            across: one(&["insideH"]),
            down: one(&["insideV"]),
        }
    }
}

/// Takes over what the other one says.
macro_rules! merge {
    ($to:expr, $from:expr, $($field:ident),*) => { $(if $from.$field.is_some() { $to.$field = $from.$field.clone(); })* };
}

#[derive(Clone, Default, Debug)]
pub struct RunProps {
    pub font: Option<String>,
    pub size: Option<f32>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub strike: Option<bool>,
    pub caps: Option<bool>,
    pub small_caps: Option<bool>,
    pub hidden: Option<bool>,
    /// `Some(None)` is black or white, whatever can be read.
    pub color: Option<Option<Rgb>>,
    pub highlight: Option<Option<Rgb>>,
    pub shade: Option<Option<Rgb>>,
    /// 1 for superscript, -1 for subscript.
    pub script: Option<i8>,
    pub rise: Option<f32>,
    pub spacing: Option<f32>,
}

impl RunProps {
    pub fn read(node: Option<Node>, colors: &Colors) -> RunProps {
        let Some(node) = node else { return RunProps::default() };
        let theme = colors.theme;
        let font = node.child("rFonts").and_then(|f| {
            let named = |name: &str| if name.starts_with("major") { &theme.major } else { &theme.minor };
            let of_theme = f.attr("asciiTheme").or(f.attr("hAnsiTheme")).map(named).filter(|n| !n.is_empty()).cloned();
            of_theme.or_else(|| f.attr("ascii").or(f.attr("hAnsi")).map(str::to_string)).filter(|n| !n.is_empty())
        });
        let highlight = node.val("highlight").map(|name| match name {
            "yellow" => Some([255, 255, 0]),
            "green" => Some([0, 255, 0]),
            "cyan" => Some([0, 255, 255]),
            "magenta" => Some([255, 0, 255]),
            "blue" => Some([0, 0, 255]),
            "red" => Some([255, 0, 0]),
            "darkBlue" => Some([0, 0, 128]),
            "darkCyan" => Some([0, 128, 128]),
            "darkGreen" => Some([0, 128, 0]),
            "darkMagenta" => Some([128, 0, 128]),
            "darkRed" => Some([128, 0, 0]),
            "darkYellow" => Some([128, 128, 0]),
            "darkGray" => Some([128; 3]),
            "lightGray" => Some([192; 3]),
            "black" => Some([0; 3]),
            "white" => Some([255; 3]),
            _ => None,
        });
        let half_points = |name| node.child(name).and_then(|n| n.num("val")).map(|v| v / 2.0);
        RunProps {
            font,
            size: half_points("sz").map(|v| v.clamp(1.0, 1638.0)),
            bold: node.flag("b"),
            italic: node.flag("i"),
            underline: node.child("u").map(|u| !matches!(u.attr("val"), Some("none") | None)),
            strike: node.flag("strike").or(node.flag("dstrike")),
            caps: node.flag("caps"),
            small_caps: node.flag("smallCaps"),
            hidden: node.flag("vanish"),
            color: node.child("color").and_then(|c| colors.color(c)),
            highlight,
            shade: colors.shade(node),
            script: node.val("vertAlign").map(|v| match v {
                "superscript" => 1,
                "subscript" => -1,
                _ => 0,
            }),
            rise: half_points("position").map(|v| v.clamp(-500.0, 500.0)),
            spacing: node.child("spacing").and_then(|n| length(n, "val")).map(|v| v.clamp(-50.0, 500.0)),
        }
    }

    pub fn merge(&mut self, over: &RunProps) {
        merge!(self, over, font, size, bold, italic, underline, strike, caps, small_caps, hidden);
        merge!(self, over, color, highlight, shade, script, rise, spacing);
    }

    /// Takes over a style of another kind, where yes on top of yes is no, so that emphasis still shows in bold text.
    fn merge_toggling(&mut self, over: &RunProps) {
        let was = self.clone();
        self.merge(over);
        let toggle = |was: Option<bool>, over: Option<bool>, now: &mut Option<bool>| {
            if was == Some(true) && over == Some(true) {
                *now = Some(false);
            }
        };
        toggle(was.bold, over.bold, &mut self.bold);
        toggle(was.italic, over.italic, &mut self.italic);
        toggle(was.strike, over.strike, &mut self.strike);
        toggle(was.caps, over.caps, &mut self.caps);
        toggle(was.small_caps, over.small_caps, &mut self.small_caps);
    }

    /// How the text looks on a background, if that is not white.
    pub fn look(&self, behind: Option<Rgb>, link: Option<String>) -> Look {
        let background = self.highlight.flatten().or(self.shade.flatten());
        let mut size = self.size.unwrap_or(10.0);
        let mut rise = self.rise.unwrap_or(0.0);
        match self.script {
            Some(1) => rise += size * 0.35,
            Some(-1) => rise -= size * 0.14,
            _ => {}
        }
        if matches!(self.script, Some(1 | -1)) {
            size *= 0.65;
        }
        let dark = |c: Rgb| 0.299 * c[0] as f32 + 0.587 * c[1] as f32 + 0.114 * (c[2] as f32) < 100.0;
        let automatic = if background.or(behind).is_some_and(dark) { [255; 3] } else { [0; 3] };
        Look {
            font: self.font.clone().unwrap_or_else(|| "Times New Roman".into()),
            size,
            bold: self.bold == Some(true),
            italic: self.italic == Some(true),
            underline: self.underline == Some(true),
            strike: self.strike == Some(true),
            color: self.color.flatten().unwrap_or(automatic),
            background,
            spacing: self.spacing.unwrap_or(0.0),
            rise,
            link,
            alpha: 1.0,
        }
    }
}

#[derive(Clone, Default, Debug)]
pub struct ParaProps {
    pub align: Option<Align>,
    pub left: Option<f32>,
    pub right: Option<f32>,
    pub first: Option<f32>,
    pub before: Option<f32>,
    pub after: Option<f32>,
    /// Space as web pages have it, whatever `before` and `after` say.
    pub before_auto: Option<bool>,
    pub after_auto: Option<bool>,
    pub line: Option<Spacing>,
    pub contextual: Option<bool>,
    pub keep_next: Option<bool>,
    pub keep_lines: Option<bool>,
    pub widow: Option<bool>,
    pub page_break: Option<bool>,
    pub shade: Option<Option<Rgb>>,
    /// On the left, top, right and bottom, with how far they are from the text, and between paragraphs that have the same.
    pub borders: [Option<Option<(Edge, f32)>>; 5],
    /// Those that are `None` take one of a style away.
    pub tabs: Vec<(f32, Option<Tab>)>,
    /// The list, and the level in it.
    pub list: Option<String>,
    pub level: Option<usize>,
    pub rtl: Option<bool>,
}

impl ParaProps {
    pub fn read(node: Option<Node>, colors: &Colors) -> ParaProps {
        let Some(node) = node else { return ParaProps::default() };
        let indent = |names: &[&str]| names.iter().find_map(|n| length(node.child("ind")?, n));
        let space = |name| length(node.child("spacing")?, name);
        let auto = |name| Some(!matches!(node.child("spacing")?.attr(name)?, "0" | "false" | "off"));
        let line = node.child("spacing").and_then(|s| {
            Some(match s.attr("lineRule") {
                Some("exact") => Spacing::Exactly(length(s, "line")?.abs().max(1.0)),
                Some("atLeast") => Spacing::AtLeast(length(s, "line")?.max(0.0)),
                _ => Spacing::Lines((s.num("line")? / 240.0).clamp(0.06, 132.0)),
            })
        });
        let tab = |n: Node| {
            let at = length(n, "pos")?;
            let stop = match n.attr("val")? {
                "clear" | "bar" => return Some((at, None)),
                "center" => Stop::Center,
                "right" | "end" => Stop::Right,
                "decimal" => Stop::Decimal,
                _ => Stop::Left,
            };
            let leader = match n.attr("leader") {
                Some("dot" | "middleDot") => Some('.'),
                Some("hyphen") => Some('-'),
                Some("underscore" | "heavy") => Some('_'),
                _ => None,
            };
            Some((at, Some(Tab { at, stop, leader })))
        };
        let borders = node.child("pBdr");
        let border = |names: &[&str]| borders.and_then(|b| colors.border(b, names));
        let list = node.child("numPr");
        let align = node.val("jc").map(|v| match v {
            "center" => Align::Center,
            "right" | "end" => Align::Right,
            "both" | "distribute" | "lowKashida" | "mediumKashida" | "highKashida" | "thaiDistribute" => Align::Justify,
            _ => Align::Left,
        });
        ParaProps {
            align,
            left: indent(&["left", "start"]),
            right: indent(&["right", "end"]),
            first: indent(&["hanging"]).map(|v| -v).or_else(|| indent(&["firstLine"])),
            before: space("before").map(|v| v.max(0.0)),
            after: space("after").map(|v| v.max(0.0)),
            before_auto: auto("beforeAutospacing"),
            after_auto: auto("afterAutospacing"),
            line,
            contextual: node.flag("contextualSpacing"),
            keep_next: node.flag("keepNext"),
            keep_lines: node.flag("keepLines"),
            widow: node.flag("widowControl"),
            page_break: node.flag("pageBreakBefore"),
            shade: colors.shade(node),
            borders: [border(&["left", "start"]), border(&["top"]), border(&["right", "end"]), border(&["bottom"]), border(&["between"])],
            tabs: node.child("tabs").iter().flat_map(|t| t.all("tab")).take(200).filter_map(tab).collect(),
            list: list.and_then(|n| n.val("numId")).map(str::to_string),
            level: list.and_then(|n| n.child("ilvl")?.num("val")).map(|v| v.clamp(0.0, 8.0) as usize),
            rtl: node.flag("bidi"),
        }
    }

    pub fn merge(&mut self, over: &ParaProps) {
        merge!(self, over, align, left, right, first, before, after, before_auto, after_auto, line, contextual);
        merge!(self, over, keep_next, keep_lines, widow, page_break, shade, list, level, rtl);
        for (to, from) in self.borders.iter_mut().zip(&over.borders) {
            if from.is_some() {
                *to = *from;
            }
        }
        for tab in &over.tabs {
            self.tabs.retain(|t| (t.0 - tab.0).abs() > 0.5);
            self.tabs.push(*tab);
        }
    }

    /// The stops that are left, in order.
    pub fn stops(&self) -> Vec<Tab> {
        let mut all: Vec<Tab> = self.tabs.iter().filter_map(|t| t.1).collect();
        all.sort_by(|a, b| a.at.total_cmp(&b.at));
        all
    }
}

/// `Some(None)` for a side that has no border on purpose.
#[derive(Clone, Copy, Default, Debug)]
pub struct Borders {
    pub sides: [Option<Option<Edge>>; 4],
    /// Between rows, and between columns.
    pub across: Option<Option<Edge>>,
    pub down: Option<Option<Edge>>,
}

impl Borders {
    pub fn merge(&mut self, over: &Borders) {
        for (to, from) in self.sides.iter_mut().zip(&over.sides) {
            *to = from.or(*to);
        }
        self.across = over.across.or(self.across);
        self.down = over.down.or(self.down);
    }

    /// The border of a cell on one side, given whether that is also a side of the area that this is for.
    pub fn at(&self, side: usize, outside: bool) -> Option<Option<Edge>> {
        match side {
            _ if outside => self.sides[side],
            LEFT | RIGHT => self.down,
            _ => self.across,
        }
    }
}

/// What a cell looks like.
#[derive(Clone, Default, Debug)]
pub struct CellProps {
    pub shade: Option<Option<Rgb>>,
    pub borders: Borders,
    pub margins: [Option<f32>; 4],
    pub anchor: Option<crate::table::Anchor>,
}

fn margins(node: Option<Node>) -> [Option<f32>; 4] {
    let one = |names: &[&str]| names.iter().find_map(|n| length(node?.child(n)?, "w")).map(|v| v.max(0.0));
    let mut all = [None; 4];
    all[LEFT] = one(&["left", "start"]);
    all[TOP] = one(&["top"]);
    all[RIGHT] = one(&["right", "end"]);
    all[BOTTOM] = one(&["bottom"]);
    all
}

impl CellProps {
    pub fn read(node: Option<Node>, colors: &Colors) -> CellProps {
        let Some(node) = node else { return CellProps::default() };
        let anchor = node.val("vAlign").map(|v| match v {
            "center" | "both" => crate::table::Anchor::Middle,
            "bottom" => crate::table::Anchor::Bottom,
            _ => crate::table::Anchor::Top,
        });
        let borders = colors.borders(node.child("tcBorders"));
        CellProps { shade: colors.shade(node), borders, margins: margins(node.child("tcMar")), anchor }
    }
}

/// A width that is given in one of several ways.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Width {
    Auto,
    Points(f32),
    /// Of what there is, where 1 is all.
    Part(f32),
}

pub fn width(node: Option<Node>) -> Option<Width> {
    let node = node?;
    let text = node.attr("w").unwrap_or("0").trim();
    Some(match node.attr("type") {
        Some("nil" | "auto") => Width::Auto,
        _ if text.ends_with('%') => Width::Part(text[..text.len() - 1].parse::<f32>().ok()?.clamp(0.0, 1000.0) / 100.0),
        Some("pct") => Width::Part(node.num("w")?.clamp(0.0, 50_000.0) / 5000.0),
        _ => match length(node, "w")? {
            v if v > 0.0 => Width::Points(v),
            _ => Width::Auto,
        },
    })
}

#[derive(Clone, Default, Debug)]
pub struct TableProps {
    pub width: Option<Width>,
    pub indent: Option<f32>,
    pub align: Option<Align>,
    pub borders: Borders,
    pub margins: [Option<f32>; 4],
    pub shade: Option<Option<Rgb>>,
    pub fixed: Option<bool>,
    /// How many rows and columns a stripe has.
    pub stripes: [Option<usize>; 2],
    pub rtl: Option<bool>,
}

impl TableProps {
    pub fn read(node: Option<Node>, colors: &Colors) -> TableProps {
        let Some(node) = node else { return TableProps::default() };
        let align = |v: &str| match v {
            "center" => Align::Center,
            "right" | "end" => Align::Right,
            _ => Align::Left,
        };
        let stripe = |name| Some((node.child(name)?.num("val")?.clamp(0.0, 1000.0) as usize).max(1));
        TableProps {
            width: width(node.child("tblW")),
            indent: node.child("tblInd").filter(|n| n.attr("type") != Some("pct")).and_then(|n| length(n, "w")),
            // Tables that float are put where the text is, but at least on the right side of the page.
            align: node.child("tblpPr").and_then(|p| p.attr("tblpXSpec")).or(node.val("jc")).map(align),
            borders: colors.borders(node.child("tblBorders")),
            margins: margins(node.child("tblCellMar")),
            shade: colors.shade(node),
            fixed: node.child("tblLayout").map(|n| n.attr("type") == Some("fixed")),
            stripes: [stripe("tblStyleRowBandSize"), stripe("tblStyleColBandSize")],
            rtl: node.flag("bidiVisual"),
        }
    }

    pub fn merge(&mut self, over: &TableProps) {
        merge!(self, over, width, indent, align, shade, fixed, rtl);
        self.borders.merge(&over.borders);
        for (to, from) in self.margins.iter_mut().zip(&over.margins) {
            *to = from.or(*to);
        }
        for (to, from) in self.stripes.iter_mut().zip(&over.stripes) {
            *to = from.or(*to);
        }
    }
}

/// What a table style says about some of the cells, such as those in the first row.
#[derive(Clone, Default, Debug)]
pub struct Part {
    pub para: ParaProps,
    pub run: RunProps,
    pub cell: CellProps,
}

#[derive(Default, Debug)]
pub struct Style {
    based: Option<String>,
    pub para: ParaProps,
    pub run: RunProps,
    pub table: TableProps,
    pub cell: CellProps,
    /// By name, such as `firstRow` and `band1Horz`.
    pub parts: HashMap<String, Part>,
}

#[derive(Default)]
pub struct Styles {
    all: HashMap<String, Style>,
    /// For what has no style, by kind.
    usual: HashMap<String, String>,
    para: ParaProps,
    run: RunProps,
}

impl Styles {
    pub fn read(package: &Package, part: &str, colors: &Colors) -> Styles {
        let mut styles = Styles::default();
        let Some(text) = package.text(part) else { return styles };
        let Ok(xml) = parse(&text) else { return styles };
        let root = xml.root_element();
        let defaults = root.child("docDefaults");
        styles.para = ParaProps::read(defaults.and_then(|d| d.child("pPrDefault")?.child("pPr")), colors);
        styles.run = RunProps::read(defaults.and_then(|d| d.child("rPrDefault")?.child("rPr")), colors);
        for node in root.all("style") {
            let Some(id) = node.attr("styleId") else { continue };
            let kind = node.attr("type").unwrap_or("paragraph").to_string();
            if matches!(node.attr("default"), Some("1" | "true" | "on")) {
                styles.usual.insert(kind, id.into());
            }
            let part = |n: Node| Part {
                para: ParaProps::read(n.child("pPr"), colors),
                run: RunProps::read(n.child("rPr"), colors),
                cell: CellProps::read(n.child("tcPr"), colors),
            };
            let Part { para, run, cell } = part(node);
            let parts = node.all("tblStylePr").filter_map(|n| Some((n.attr("type")?.to_string(), part(n)))).collect();
            let table = TableProps::read(node.child("tblPr"), colors);
            styles.all.insert(id.into(), Style { based: node.val("basedOn").map(str::to_string), para, run, table, cell, parts });
        }
        styles
    }

    pub fn usual(&self, kind: &str) -> Option<&str> {
        self.usual.get(kind).map(String::as_str)
    }

    /// A style and all that it is based on, the most general first.
    pub fn chain(&self, id: Option<&str>) -> Vec<&Style> {
        let mut all = vec![];
        let mut next = id.and_then(|id| self.all.get(id));
        // A damaged file can have styles that are based on each other.
        while let Some(style) = next.filter(|_| all.len() < 64) {
            all.push(style);
            next = style.based.as_ref().and_then(|id| self.all.get(id));
        }
        all.reverse();
        all
    }

    /// Everything that is said about a paragraph. `around` comes from the table that it is in.
    pub fn paragraph(&self, around: &ParaProps, style: Option<&str>, own: &ParaProps, lists: &Lists) -> ParaProps {
        let mut all = self.para.clone();
        all.merge(around);
        let chain = self.chain(style);
        let mut without = (None, None);
        for over in chain.iter().map(|s| &s.para).chain([own]) {
            // 0 takes the paragraph out of the list of its style, and then its indents go as well.
            if over.list.as_deref() == Some("0") && all.list.is_some() {
                (all.left, all.first) = without;
            }
            // The indents of a list count more than those of what is below, but less than those next to the list.
            let list = over.list.as_ref().or(if over.level.is_some() { all.list.as_ref() } else { None });
            if let Some(level) = list.and_then(|l| lists.level(l, over.level.or(all.level), style)) {
                without = (all.left, all.first);
                all.merge(&level.para);
            }
            all.merge(over);
        }
        all
    }

    /// How the text of a paragraph looks before anything is said about single words.
    pub fn text(&self, around: &RunProps, style: Option<&str>) -> RunProps {
        let mut all = self.run.clone();
        all.merge(around);
        let mut of_style = RunProps::default();
        self.chain(style).iter().for_each(|s| of_style.merge(&s.run));
        all.merge_toggling(&of_style);
        all
    }

    /// Puts a character style on top.
    pub fn with(&self, text: &RunProps, style: Option<&str>) -> RunProps {
        let mut of_style = RunProps::default();
        self.chain(style).iter().for_each(|s| of_style.merge(&s.run));
        let mut all = text.clone();
        all.merge_toggling(&of_style);
        all
    }
}
