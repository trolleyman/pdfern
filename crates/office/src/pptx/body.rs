//! The text in shapes and table cells: what its paragraphs and runs look like, which comes from many places, and laying it out.
use crate::drawing::{Paint, Source};
use crate::lines::{self, Format, Lines, Stop, Tab};
use crate::numbering::{Numeral, symbols};
use crate::package::{Xml, emu};
use crate::table::{Anchor, Content};
use crate::text::{Align, Look, Page, Run, Spacing, Writer};
use crate::theme::Rgb;
use krilla::geom::Transform;
use roxmltree::Node;

/// More paragraphs than this in one shape are not shown.
const MOST_PARAGRAPHS: usize = 20_000;

/// Where the look of the text in a shape comes from, besides the text itself.
#[derive(Clone, Default)]
pub struct Styles<'a> {
    /// List styles, which have a child for each level. The nearest is first, starting with that of the shape itself.
    pub lists: Vec<Node<'a, 'a>>,
    /// What the style of the shape or the table says, which is stronger than all but the first of the lists.
    pub base: Base,
    /// What stands for the number of the slide.
    pub number: String,
    /// How much smaller the letters and the distance between the lines are, so that everything fits.
    pub shrink: Shrink,
}

#[derive(Clone, Default)]
pub struct Base {
    pub color: Option<(Rgb, f32)>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub font: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Shrink {
    pub font: f32,
    pub lines: f32,
}

impl Default for Shrink {
    fn default() -> Shrink {
        Shrink { font: 1.0, lines: 0.0 }
    }
}

/// How the letters of a run look, before it is made ready for laying out.
#[derive(Clone)]
struct Letters {
    font: String,
    size: f32,
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    caps: Caps,
    spacing: f32,
    /// How far it is raised, in parts of its size.
    raised: f32,
    color: (Rgb, f32),
    highlight: Option<Rgb>,
}

#[derive(Clone, Copy, PartialEq)]
enum Caps {
    None,
    Small,
    All,
}

impl Letters {
    /// Takes over what an `rPr` or `defRPr` says.
    fn apply(&mut self, node: Node, source: &Source) {
        let yes = |name, or| node.attr(name).map_or(or, |v| matches!(v, "1" | "true"));
        if let Some(font) = node.child("latin").and_then(|f| f.attr("typeface")).filter(|f| !f.is_empty()) {
            self.font = source.theme.font(font).to_string();
        }
        if let Some(size) = node.num("sz") {
            self.size = (size / 100.0).clamp(1.0, 4000.0);
        }
        self.bold = yes("b", self.bold);
        self.italic = yes("i", self.italic);
        self.underline = node.attr("u").map_or(self.underline, |v| v != "none");
        self.strike = node.attr("strike").map_or(self.strike, |v| v != "noStrike");
        self.caps = match node.attr("cap") {
            Some("all") => Caps::All,
            Some("small") => Caps::Small,
            Some(_) => Caps::None,
            None => self.caps,
        };
        self.spacing = node.num("spc").map_or(self.spacing, |v| (v / 100.0).clamp(-100.0, 1000.0));
        self.raised = node.num("baseline").map_or(self.raised, |v| (v / 100_000.0).clamp(-2.0, 2.0));
        self.color = match source.paint(node) {
            Some(Paint::Solid(color, alpha)) => (color, alpha),
            // Letters have one colour here, so that of the middle has to do.
            Some(Paint::Gradient(g)) => g.stops.get(g.stops.len() / 2).map_or(self.color, |s| (s.1, s.2)),
            Some(Paint::Nothing) if node.child("noFill").is_some() => (self.color.0, 0.0),
            _ => self.color,
        };
        self.highlight = node.child("highlight").and_then(|h| source.color(h)).map(|c| c.0).or(self.highlight);
    }

    fn look(&self, shrink: f32) -> Look {
        let size = self.size * shrink;
        Look {
            font: if self.font.is_empty() { "Arial".into() } else { self.font.clone() },
            // Raised and lowered letters are smaller.
            size: if self.raised == 0.0 { size } else { size * 2.0 / 3.0 },
            bold: self.bold,
            italic: self.italic,
            underline: self.underline,
            strike: self.strike,
            color: self.color.0,
            alpha: self.color.1,
            background: self.highlight,
            spacing: self.spacing * shrink,
            rise: size * self.raised,
            link: None,
        }
    }

    /// The runs for a text. Those with small capitals become several.
    fn runs(&self, text: &str, shrink: f32, link: Option<String>) -> Vec<Run> {
        let look = Look { link, ..self.look(shrink) };
        // Fonts with signs in the place of letters are rarely there.
        let text = symbols(&look.font, text).unwrap_or_else(|| text.to_string());
        match self.caps {
            Caps::None => vec![Run { text, look }],
            Caps::All => vec![Run { text: text.to_uppercase(), look }],
            Caps::Small => lines::small_caps(&Run { text, look }),
        }
    }
}

#[derive(Clone, Copy)]
enum Distance {
    /// In multiples of a line.
    Lines(f32),
    Points(f32),
}

#[derive(Clone)]
enum Bullet {
    None,
    Sign(String),
    /// The kind of numbers, by the name that the file has for it, and the first one.
    Number(String, i32),
}

#[derive(Clone)]
struct Paragraph {
    left: f32,
    right: f32,
    first: f32,
    align: Align,
    spacing: Distance,
    before: Distance,
    after: Distance,
    rtl: bool,
    tabs: Vec<Tab>,
    default_tab: f32,
    bullet: Bullet,
    /// These follow the text if they are `None`.
    bullet_color: Option<(Rgb, f32)>,
    bullet_size: Option<Distance>,
    bullet_font: Option<String>,
}

impl Paragraph {
    /// Takes over what a `pPr` or a level of a list style says.
    fn apply(&mut self, node: Node, source: &Source) {
        let length = |name, or| node.num(name).map_or(or, |v| emu(v).clamp(-4000.0, 4000.0));
        self.left = length("marL", self.left).max(0.0);
        self.right = length("marR", self.right).max(0.0);
        self.first = length("indent", self.first);
        self.default_tab = length("defTabSz", self.default_tab);
        self.align = match node.attr("algn") {
            Some("ctr") => Align::Center,
            Some("r") => Align::Right,
            Some("just" | "justLow" | "dist" | "thaiDist") => Align::Justify,
            Some(_) => Align::Left,
            None => self.align,
        };
        self.rtl = node.attr("rtl").map_or(self.rtl, |v| matches!(v, "1" | "true"));
        let distance = |name| {
            let node = node.child(name)?;
            let share = node.child("spcPct").and_then(|p| p.attr("val")).and_then(|v| match v.strip_suffix('%') {
                Some(v) => v.parse::<f32>().ok().map(|v| v / 100.0),
                None => v.parse::<f32>().ok().map(|v| v / 100_000.0),
            });
            let points = node.child("spcPts").and_then(|p| p.num("val")).map(|v| Distance::Points((v / 100.0).clamp(0.0, 2000.0)));
            share.filter(|v| v.is_finite()).map(|v| Distance::Lines(v.clamp(0.0, 100.0))).or(points)
        };
        self.spacing = distance("lnSpc").unwrap_or(self.spacing);
        self.before = distance("spcBef").unwrap_or(self.before);
        self.after = distance("spcAft").unwrap_or(self.after);
        if let Some(tabs) = node.child("tabLst") {
            let tab = |n: Node| {
                let stop = match n.attr("algn") {
                    Some("ctr") => Stop::Center,
                    Some("r") => Stop::Right,
                    Some("dec") => Stop::Decimal,
                    _ => Stop::Left,
                };
                Some(Tab { at: emu(n.num("pos")?).clamp(0.0, 4000.0), stop, leader: None })
            };
            self.tabs = tabs.all("tab").take(64).filter_map(tab).collect();
            self.tabs.sort_by(|a, b| a.at.total_cmp(&b.at));
        }
        for part in node.children().filter(|n| n.is_element()) {
            match part.tag_name().name() {
                "buNone" => self.bullet = Bullet::None,
                "buChar" => self.bullet = Bullet::Sign(part.attr("char").unwrap_or_default().chars().take(8).collect()),
                // Pictures as bullets are rare, and small enough that a dot does.
                "buBlip" => self.bullet = Bullet::Sign("\u{2022}".into()),
                "buAutoNum" => {
                    let start = part.num("startAt").unwrap_or(1.0).clamp(1.0, 32_767.0) as i32;
                    self.bullet = Bullet::Number(part.attr("type").unwrap_or("arabicPeriod").to_string(), start);
                }
                "buClr" => self.bullet_color = source.color(part),
                "buClrTx" => self.bullet_color = None,
                "buSzPct" => self.bullet_size = part.num("val").map(|v| Distance::Lines((v / 100_000.0).clamp(0.25, 4.0))),
                "buSzPts" => self.bullet_size = part.num("val").map(|v| Distance::Points((v / 100.0).clamp(1.0, 4000.0))),
                "buSzTx" => self.bullet_size = None,
                "buFont" => self.bullet_font = part.attr("typeface").map(|f| source.theme.font(f).to_string()),
                "buFontTx" => self.bullet_font = None,
                _ => {}
            }
        }
    }
}

impl Styles<'_> {
    /// What the paragraphs of a level look like if they say nothing themselves.
    fn level(&self, level: usize, source: &Source) -> (Paragraph, Letters) {
        let mut paragraph = Paragraph {
            left: 0.0,
            right: 0.0,
            first: 0.0,
            align: Align::Left,
            spacing: Distance::Lines(1.0),
            before: Distance::Points(0.0),
            after: Distance::Points(0.0),
            rtl: false,
            tabs: vec![],
            default_tab: 72.0,
            bullet: Bullet::None,
            bullet_color: None,
            bullet_size: None,
            bullet_font: None,
        };
        let color = source.theme.colors.get(&(source.map)("tx1")).copied().unwrap_or_default();
        let mut letters = Letters {
            font: source.theme.minor.clone(),
            size: 18.0,
            bold: false,
            italic: false,
            underline: false,
            strike: false,
            caps: Caps::None,
            spacing: 0.0,
            raised: 0.0,
            color: (color, 1.0),
            highlight: None,
        };
        let name = format!("lvl{}pPr", level + 1);
        // From the furthest to the nearest, each of which can change what the others said.
        for (i, list) in self.lists.iter().enumerate().rev() {
            if i == 0 {
                self.base.apply(&mut letters);
            }
            for node in ["defPPr", &name].iter().filter_map(|n| list.child(n)) {
                paragraph.apply(node, source);
                if let Some(run) = node.child("defRPr") {
                    letters.apply(run, source);
                }
            }
        }
        if self.lists.is_empty() {
            self.base.apply(&mut letters);
        }
        (paragraph, letters)
    }
}

impl Base {
    fn apply(&self, letters: &mut Letters) {
        letters.color = self.color.unwrap_or(letters.color);
        letters.bold = self.bold.unwrap_or(letters.bold);
        letters.italic = self.italic.unwrap_or(letters.italic);
        if let Some(font) = self.font.as_ref().filter(|f| !f.is_empty()) {
            letters.font = font.clone();
        }
    }
}

/// Paragraphs that were laid out, each with the gap above it.
#[derive(Clone, Default)]
pub struct Block {
    pub paragraphs: Vec<(f32, Lines)>,
    /// How far everything is moved, for text that is wider than its shape.
    shift: f32,
}

impl Content for Block {
    fn height(&self) -> f32 {
        self.paragraphs.iter().map(|(gap, lines)| gap + lines.height()).sum()
    }
}

impl Block {
    pub fn draw(&self, page: &mut Page, x: f32, y: f32) {
        let mut top = y;
        for (gap, lines) in &self.paragraphs {
            top += gap;
            lines.draw(page, x + self.shift, top);
            top += lines.height();
        }
    }

    /// The same in columns of a width and a height. The last one takes everything that is left.
    fn draw_columns(&self, page: &mut Page, y: f32, height: f32, columns: usize, step: f32) {
        let (mut top, mut column) = (0.0, 0);
        for (gap, lines) in &self.paragraphs {
            top += if top == 0.0 { 0.0 } else { *gap };
            for (i, line) in lines.lines.iter().enumerate() {
                if top + line.height > height + 0.5 && top > 0.0 && column + 1 < columns {
                    (top, column) = (0.0, column + 1);
                }
                lines.draw_line(page, i, column as f32 * step, y + top);
                top += line.height;
            }
        }
    }
}

/// How the numbers of a list go on.
#[derive(Default)]
struct Counters([Option<(String, i32, i32)>; 9]);

impl Counters {
    fn next(&mut self, level: usize, bullet: &Bullet) -> Option<i32> {
        // What is further in starts again.
        self.0[level + 1..].fill(None);
        let Bullet::Number(kind, start) = bullet else {
            self.0[level] = None;
            return None;
        };
        let number = match &self.0[level] {
            Some((before, from, number)) if before == kind && from == start => number + 1,
            _ => *start,
        };
        self.0[level] = Some((kind.clone(), *start, number));
        Some(number)
    }
}

/// Lays out the paragraphs of a `txBody`. Without `wrap`, lines only end where the text says so.
pub fn lay_out(writer: &mut Writer, source: &Source, body: Node, styles: &Styles, width: f32, wrap: bool) -> Block {
    let mut levels: [Option<(Paragraph, Letters)>; 9] = Default::default();
    let mut counters = Counters::default();
    let mut all: Vec<(f32, Vec<Run>, Format)> = vec![];
    let mut after = 0.0;
    for node in body.all("p").take(MOST_PARAGRAPHS) {
        let own = node.child("pPr");
        let level = own.and_then(|p| p.num("lvl")).unwrap_or(0.0).clamp(0.0, 8.0) as usize;
        let (mut paragraph, letters) = levels[level].get_or_insert_with(|| styles.level(level, source)).clone();
        if let Some(own) = own {
            paragraph.apply(own, source);
        }
        let mut runs = runs(node, source, styles, &letters, 0);
        let shrink = styles.shrink.font;
        // Line breaks alone show no bullet.
        let empty = runs.iter().all(|r| r.text.chars().all(|c| c == '\n'));
        if empty {
            let mut end = letters.clone();
            if let Some(own) = node.child("endParaRPr") {
                end.apply(own, source);
            }
            runs.iter_mut().for_each(|r| r.look.size = end.size * shrink);
            runs.push(Run { text: String::new(), look: end.look(shrink) });
        } else if let Some(bullet) = bullet(&paragraph, counters.next(level, &paragraph.bullet), &runs[0].look, shrink) {
            let wide = lines::widths(writer, std::slice::from_ref(&bullet), &Format::default()).0;
            // The text begins at the indent, or right after a sign that is wider than that.
            let hangs = paragraph.first < 0.0 && wide < -paragraph.first.max(-paragraph.left);
            let look = Look { underline: false, strike: false, background: None, link: None, ..runs[0].look.clone() };
            let gap = Run { text: if hangs { "\t" } else { " " }.into(), look };
            runs.splice(..0, [bullet, gap]);
        }
        let size = runs.iter().map(|r| r.look.size).fold(0.0, f32::max);
        let spacing = match paragraph.spacing {
            Distance::Lines(v) => Spacing::Lines((v - styles.shrink.lines).max(0.1)),
            Distance::Points(v) => Spacing::Exactly(v * shrink),
        };
        let points = |d| match d {
            // A line is a fifth higher than its letters.
            Distance::Lines(v) => v * size * 1.2 * (1.0 - styles.shrink.lines),
            Distance::Points(v) => v * shrink,
        };
        // The first paragraph starts at the top, whatever it says.
        let gap = if all.is_empty() { 0.0 } else { after + points(paragraph.before) };
        after = points(paragraph.after);
        let format = Format {
            width,
            left: paragraph.left,
            right: paragraph.right,
            first: paragraph.first.max(-paragraph.left),
            tabs: paragraph.tabs,
            default_tab: paragraph.default_tab,
            align: paragraph.align,
            spacing,
            rtl: paragraph.rtl,
            ..Default::default()
        };
        all.push((gap, runs, format));
    }
    let mut shift = 0.0;
    if !wrap {
        let natural = all.iter().map(|(_, runs, format)| lines::widths(writer, runs, format).0).fold(0.0, f32::max) + 0.5;
        if natural > width {
            shift = match all.first().map(|a| a.2.align) {
                Some(Align::Center) => (width - natural) / 2.0,
                Some(Align::Right) => width - natural,
                _ => 0.0,
            };
            all.iter_mut().for_each(|a| a.2.width = natural);
        }
    }
    let paragraphs = all.into_iter().map(|(gap, runs, format)| (gap, lines::lay_out(writer, &runs, &format))).collect();
    Block { paragraphs, shift }
}

/// The sign or number before a paragraph.
fn bullet(paragraph: &Paragraph, number: Option<i32>, text: &Look, shrink: f32) -> Option<Run> {
    let mut look = Look { underline: false, strike: false, background: None, link: None, rise: 0.0, ..text.clone() };
    if let Some(font) = paragraph.bullet_font.as_ref().filter(|f| !f.is_empty()) {
        look.font = font.clone();
    }
    let sign = match (&paragraph.bullet, number) {
        (Bullet::Sign(sign), _) if !sign.is_empty() => symbols(&look.font, sign).unwrap_or_else(|| sign.clone()),
        (Bullet::Number(kind, _), Some(number)) => {
            let (numeral, before, after) = Numeral::drawing(kind);
            format!("{before}{}{after}", numeral.write(number))
        }
        _ => return None,
    };
    if let Some((color, alpha)) = paragraph.bullet_color {
        (look.color, look.alpha) = (color, alpha);
    }
    match paragraph.bullet_size {
        Some(Distance::Lines(v)) => look.size *= v,
        Some(Distance::Points(v)) => look.size = v * shrink,
        None => {}
    }
    Some(Run { text: sign, look })
}

/// The runs of a paragraph.
fn runs(paragraph: Node, source: &Source, styles: &Styles, letters: &Letters, depth: usize) -> Vec<Run> {
    let mut all = vec![];
    for node in paragraph.children().filter(|n| n.is_element()) {
        let mut own = letters.clone();
        let mut link = None;
        if let Some(properties) = node.child("rPr") {
            own.apply(properties, source);
            if let Some(click) = properties.child("hlinkClick") {
                link = click.attr("id").and_then(|id| source.relations.get(id)).filter(|r| r.external).map(|r| r.target.clone());
                if click.attr("id").is_some_and(|id| !id.is_empty()) {
                    own.underline = true;
                    let color = source.theme.colors.get(&(source.map)("hlink"));
                    own.color.0 = color.copied().unwrap_or(own.color.0);
                }
            }
        }
        let shrink = styles.shrink.font;
        let text = || node.child("t").and_then(|t| t.text()).unwrap_or_default();
        match node.tag_name().name() {
            // Line breaks inside of the text itself are nothing but spaces.
            "r" => all.extend(own.runs(&text().replace(['\n', '\r'], " ").replace('\u{b}', "\n"), shrink, link)),
            "br" => all.extend(own.runs("\n", shrink, None)),
            "fld" if node.attr("type") == Some("slidenum") => all.extend(own.runs(&styles.number, shrink, link)),
            "fld" => all.extend(own.runs(text(), shrink, link)),
            // Formulas, for example, with simple text for programs that do not know them.
            "AlternateContent" if depth < 4 => {
                if let Some(inside) = node.child("Fallback").or_else(|| node.child("Choice")) {
                    all.extend(runs(inside, source, styles, letters, depth + 1));
                }
            }
            _ => {}
        }
    }
    all
}

/// How the text sits in its shape, from the `bodyPr` of it and of the placeholders that it fills.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Setting {
    /// Left, top, right and bottom.
    pub inset: [f32; 4],
    pub anchor: Anchor,
    /// Whether the text as a whole is in the middle from left to right.
    pub centered: bool,
    pub wrap: bool,
    /// By how much the text is turned besides the shape, in quarters clockwise.
    pub quarters: u8,
    /// And in degrees.
    pub turn: f32,
    pub columns: usize,
    pub gap: f32,
    pub shrink: Shrink,
}

impl Setting {
    /// The nearest `bodyPr` is first.
    pub fn read(all: &[Node]) -> Setting {
        let attr = |name: &str| all.iter().find_map(|n| n.attr(name));
        let num = |name: &str| all.iter().find_map(|n| n.num(name));
        let inset = |name, or: f32| emu(num(name).unwrap_or(or)).clamp(-4000.0, 4000.0);
        let fit = all.first().and_then(|n| n.child("normAutofit"));
        let share = |name, or: f32| fit.and_then(|f| f.num(name)).unwrap_or(or) / 100_000.0;
        Setting {
            inset: [inset("lIns", 91_440.0), inset("tIns", 45_720.0), inset("rIns", 91_440.0), inset("bIns", 45_720.0)],
            anchor: anchor(attr("anchor")),
            centered: matches!(attr("anchorCtr"), Some("1" | "true")),
            wrap: attr("wrap") != Some("none"),
            quarters: quarters(attr("vert")),
            turn: (num("rot").unwrap_or(0.0) / 60_000.0) % 360.0,
            columns: num("numCol").unwrap_or(1.0).clamp(1.0, 16.0) as usize,
            gap: emu(num("spcCol").unwrap_or(0.0)).clamp(0.0, 1000.0),
            shrink: Shrink { font: share("fontScale", 100_000.0).clamp(0.1, 1.0), lines: share("lnSpcReduction", 0.0).clamp(0.0, 0.9) },
        }
    }
}

/// By how many quarters text that goes up or down is turned clockwise.
pub fn quarters(name: Option<&str>) -> u8 {
    match name {
        Some("vert" | "eaVert" | "wordArtVert" | "mongolianVert" | "wordArtVertRtl") => 1,
        Some("vert270") => 3,
        _ => 0,
    }
}

pub fn anchor(name: Option<&str>) -> Anchor {
    match name {
        Some("ctr") => Anchor::Middle,
        Some("b") => Anchor::Bottom,
        _ => Anchor::Top,
    }
}

/// The text of a shape, and where it goes.
pub struct Text {
    block: Block,
    /// From the top left of the area for the text to the page.
    transform: Transform,
    /// The size of that area as the text sees it.
    size: [f32; 2],
    setting: Setting,
}

impl Text {
    /// `area` is where the text goes in the shape: left, top, right and bottom. `transform` leads from the shape to the page.
    pub fn new(writer: &mut Writer, source: &Source, body: Node, styles: &Styles, setting: Setting, area: [f32; 4], transform: Transform) -> Text {
        let [left, top, right, bottom] = setting.inset;
        let (x, y) = (area[0] + left, area[1] + top);
        let (w, h) = ((area[2] - right - x).max(1.0), (area[3] - bottom - y).max(0.0));
        let inner = match setting.quarters {
            1 => Transform::from_row(0.0, 1.0, -1.0, 0.0, x + w, y),
            3 => Transform::from_row(0.0, -1.0, 1.0, 0.0, x, y + h),
            _ => Transform::from_translate(x, y),
        };
        let mut transforms = vec![transform];
        if setting.turn != 0.0 {
            transforms.push(Transform::from_rotate_at(setting.turn, x + w / 2.0, y + h / 2.0));
        }
        transforms.push(inner);
        let size = if setting.quarters % 2 == 1 { [h.max(1.0), w] } else { [w, h] };
        let columns = setting.columns as f32;
        let width = ((size[0] - setting.gap * (columns - 1.0)) / columns).max(1.0);
        let mut block = lay_out(writer, source, body, styles, width, setting.wrap);
        if setting.centered && setting.columns == 1 {
            // As a whole, by its widest line.
            let lines = || block.paragraphs.iter().flat_map(|(_, p)| &p.lines);
            let from = lines().map(|l| l.left).fold(f32::MAX, f32::min);
            let to = lines().map(|l| l.left + l.width).fold(f32::MIN, f32::max);
            if to > from {
                block.shift = (width - (to - from)) / 2.0 - from;
            }
        }
        Text { block, transform: transforms.into_iter().reduce(joined).unwrap_or_default(), size, setting }
    }

    pub fn draw(&self, page: &mut Page) {
        let free = self.size[1] - self.block.height();
        page.surface.push_transform(&self.transform);
        if self.setting.columns > 1 {
            let step = (self.size[0] + self.setting.gap) / self.setting.columns as f32;
            self.block.draw_columns(page, 0.0, self.size[1], self.setting.columns, step);
        } else {
            let top = match self.setting.anchor {
                Anchor::Top => 0.0,
                Anchor::Middle => free / 2.0,
                Anchor::Bottom => free,
            };
            self.block.draw(page, 0.0, top);
        }
        page.surface.pop();
    }
}

/// First `inner`, then `outer`.
fn joined(outer: Transform, inner: Transform) -> Transform {
    let along = |x: f32, y: f32| (outer.sx() * x + outer.kx() * y, outer.ky() * x + outer.sy() * y);
    let ((a, b), (c, d)) = (along(inner.sx(), inner.ky()), along(inner.kx(), inner.sy()));
    let (e, f) = along(inner.tx(), inner.ty());
    Transform::from_row(a, b, c, d, e + outer.tx(), f + outer.ty())
}
