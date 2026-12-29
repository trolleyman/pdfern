//! Reads what is in a document, and turns it into pieces for pages.
use super::lists::Lists;
use super::pieces::{Boxed, Break, Drawing, Float, Paragraph, Part as Bit, Piece, Place, Sheet, Stack, What};
use super::styles::{Colors, ParaProps, RunProps, Styles};
use crate::drawing::Pictures;
use crate::lines::{self, Beside, Format, JOINER, OBJECT, Stop, Tab};
use crate::numbering::{Numeral, symbols};
use crate::package::{Package, Relation, Xml};
use crate::table::{BOTTOM, LEFT, RIGHT, TOP};
use crate::text::{Align, Look, Run, Spacing, Writer};
use crate::theme::Rgb;
use krilla::geom::Transform;
use roxmltree::Node;
use std::collections::HashMap;
use std::rc::Rc;

pub type Element<'a> = Node<'a, 'a>;

/// How deep tables and text boxes can be in each other.
const DEEPEST: usize = 12;

/// One XML part, such as the document or a header.
pub struct Part<'a> {
    pub root: Element<'a>,
    pub relations: HashMap<String, Relation>,
}

/// Where a text is.
#[derive(Clone)]
pub struct Around<'a> {
    pub part: &'a Part<'a>,
    pub width: f32,
    /// How far the column is from the left of the page.
    pub left: f32,
    pub sheet: Sheet,
    /// What the table around it says.
    pub para: Rc<ParaProps>,
    pub run: Rc<RunProps>,
    pub behind: Option<Rgb>,
    /// In the text of the document itself, not in a cell, a header or a note.
    pub body: bool,
    pub depth: usize,
    /// The number of the page and how many there are, for headers and footers.
    pub page: Option<(String, String)>,
}

#[derive(Default)]
pub struct Settings {
    pub even_and_odd: bool,
    pub default_tab: f32,
    pub loose_breaks: bool,
    /// 15 for files of Word 2013 and later.
    pub version: f32,
    /// How footnotes and endnotes are numbered.
    pub numerals: [Numeral; 2],
}

struct Field {
    code: String,
    /// Whether the code has ended, and what comes now is the result.
    result: bool,
    /// The result is not shown, as there is something better.
    skip: bool,
    link: Option<String>,
    /// For a box to tick.
    ticked: Option<bool>,
}

pub struct Reader<'a> {
    pub writer: &'a mut Writer,
    pub package: &'a Package,
    pub colors: &'a Colors<'a>,
    pub styles: &'a Styles,
    pub lists: Lists,
    pub pictures: &'a Pictures,
    pub settings: Settings,
    /// By id.
    pub notes: [HashMap<String, Element<'a>>; 2],
    pub note_parts: [Option<&'a Part<'a>>; 2],
    pub counted: [i32; 2],
    /// Endnotes that were mentioned, with their numbers.
    pub ends: Vec<(String, String)>,
    /// The number of the note that is being read.
    note: Option<String>,
    fields: Vec<Field>,
}

/// Text that is being collected.
#[derive(Default)]
struct Text {
    start: Break,
    runs: Vec<Run>,
    length: usize,
    drawings: Vec<Rc<Drawing>>,
    floats: Vec<(Float, Wrap)>,
    notes: Vec<(usize, Stack)>,
    places: Vec<String>,
    /// Stops that single tabs bring along.
    tabs: Vec<Tab>,
}

/// How text goes around something.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Wrap {
    None,
    /// On one side of it, with this distance from the left, top, right and bottom.
    Beside([f32; 4]),
    /// Above and below.
    Apart([f32; 4]),
}

/// Blocks that go below each other.
#[derive(Default)]
pub struct Flow {
    pub pieces: Vec<Piece>,
    last: Option<Last>,
    /// Lines there are shorter, as something is next to them.
    beside: Vec<Beside>,
    start: Break,
    /// For the next piece.
    floats: Vec<Float>,
    places: Vec<String>,
}

/// The paragraph before.
struct Last {
    style: Option<String>,
    contextual: bool,
    /// Space as on web pages, which does not add up.
    auto: bool,
    props: ParaProps,
}

impl Flow {
    pub fn push(&mut self, mut piece: Piece) {
        piece.start = piece.start.max(std::mem::take(&mut self.start));
        piece.floats.append(&mut self.floats);
        piece.places.append(&mut self.places);
        for beside in &mut self.beside {
            beside.until -= piece.before + piece.height + piece.after;
        }
        self.beside.retain(|b| b.until > 0.0);
        self.pieces.push(piece);
    }

    /// Goes below everything that is on the left or right.
    pub fn clear(&mut self) -> f32 {
        self.last = None;
        self.beside.drain(..).map(|b| b.until).fold(0.0, f32::max)
    }
}

impl PartialOrd for Break {
    fn partial_cmp(&self, other: &Break) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Break {
    fn cmp(&self, other: &Break) -> std::cmp::Ordering {
        (*self as u8).cmp(&(*other as u8))
    }
}

/// The one version of something that is to be read, of those that are there for different programs.
pub fn choose<'a>(node: Element<'a>) -> Option<Element<'a>> {
    let known = |c: &Element| {
        let needs = c.attr("Requires").unwrap_or_default();
        needs.split_whitespace().all(|n| matches!(n, "wps" | "wpg" | "wpc" | "wp14" | "w14" | "w15" | "w16se" | "w16cid" | "a14" | "pic14"))
    };
    node.all("Choice").find(known).or_else(|| node.child("Fallback"))
}

/// The paragraphs and tables in something, out of all that can be around them.
pub fn flatten<'a>(node: Element<'a>, depth: usize, all: &mut Vec<Element<'a>>) {
    if depth > 60 {
        return;
    }
    for child in node.children().filter(|n| n.is_element()) {
        match child.tag_name().name() {
            "p" | "tbl" | "sectPr" => all.push(child),
            "sdt" => child.child("sdtContent").into_iter().for_each(|c| flatten(c, depth + 1, all)),
            "customXml" | "ins" | "moveTo" | "smartTag" => flatten(child, depth + 1, all),
            "AlternateContent" => choose(child).into_iter().for_each(|c| flatten(c, depth + 1, all)),
            // Formulas can stand alone.
            "oMathPara" | "oMath" => all.push(child),
            _ => {}
        }
    }
}

impl<'a> Reader<'a> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(writer: &'a mut Writer, package: &'a Package, colors: &'a Colors<'a>, styles: &'a Styles, lists: Lists, pictures: &'a Pictures, settings: Settings) -> Reader<'a> {
        let (notes, note_parts) = (Default::default(), [None; 2]);
        let counted = [0; 2];
        Reader { writer, package, colors, styles, lists, pictures, settings, notes, note_parts, counted, ends: vec![], note: None, fields: vec![] }
    }

    /// Everything in a cell, a header, a text box or the like.
    pub fn stack(&mut self, node: Element<'a>, around: &Around<'a>) -> Stack {
        let mut all = vec![];
        flatten(node, 0, &mut all);
        let mut flow = Flow::default();
        // A field that begins in here ends in here, whatever the file says.
        let outside = std::mem::take(&mut self.fields);
        self.blocks(&all, around, &mut flow);
        self.fields = outside;
        let more = flow.beside.iter().map(|b| b.until).fold(0.0, f32::max);
        if let Some(last) = flow.pieces.last_mut() {
            last.after += more;
        }
        Stack(flow.pieces.into())
    }

    pub fn blocks(&mut self, nodes: &[Element<'a>], around: &Around<'a>, flow: &mut Flow) {
        if around.depth > DEEPEST {
            return;
        }
        for node in nodes {
            match node.tag_name().name() {
                "tbl" => self.table(*node, around, flow),
                "p" | "oMathPara" | "oMath" => self.paragraph(*node, around, flow),
                _ => {}
            }
        }
    }

    /// The text of a paragraph with its looks, and what is said about it.
    fn read(&mut self, node: Element<'a>, around: &Around<'a>) -> (Vec<Text>, ParaProps, Option<&'a str>, RunProps) {
        let own = node.child("pPr");
        let style = own.and_then(|p| p.val("pStyle"));
        let style = style.or(self.styles.usual("paragraph"));
        let colors = self.colors;
        let mut props = self.styles.paragraph(&around.para, style, &ParaProps::read(own, colors), &self.lists);
        let base = self.styles.text(&around.run, style);
        let mark = own.and_then(|p| p.child("rPr"));
        let mut marked = self.styles.with(&base, mark.and_then(|m| m.val("rStyle")));
        marked.merge(&RunProps::read(mark, colors));

        let behind = props.shade.flatten().or(around.behind);
        let mut texts = vec![Text::default()];
        let number = props.list.clone().filter(|l| l != "0").and_then(|l| self.lists.next(&l, props.level, style));
        if let Some((level, text)) = number {
            let mut run = marked.clone();
            // Underlining the text of a line does not underline its number.
            run.underline = None;
            run.merge(&level.run);
            let look = run.look(behind, None);
            self.say(&mut texts, &text, &look, &run);
            if level.align != Align::Left {
                let format = Format::default();
                let wide = lines::widths(self.writer, &texts[0].runs, &format).0;
                let part = if level.align == Align::Right { 1.0 } else { 0.5 };
                props.first = Some(props.first.unwrap_or(0.0) - wide * part);
            }
            let plain = Look { underline: false, strike: false, background: None, ..look };
            if !text.is_empty() || level.gap == "\t" {
                texts[0].push(level.gap, &plain);
            }
        }
        let context = Inline { around, base: &base, behind, link: None };
        self.inline(node, &context, 0, &mut texts);
        // For the height of a paragraph without text.
        let look = marked.look(behind, None);
        for text in texts.iter_mut().filter(|t| t.runs.is_empty()) {
            text.runs.push(Run { text: String::new(), look: Look { background: None, underline: false, ..look.clone() } });
        }
        (texts, props, style, marked)
    }

    /// How wide the paragraphs in a cell are, without any breaks, and the widest word.
    pub fn measure(&mut self, node: Element<'a>, around: &Around<'a>) -> (f32, f32) {
        let mut all = vec![];
        flatten(node, 0, &mut all);
        let (mut most, mut least) = (0.0f32, 0.0f32);
        for block in all {
            if block.is("tbl") {
                let wide = self.table_width(block, around);
                (most, least) = (most.max(wide), least.max(wide));
                continue;
            }
            let (texts, props, ..) = self.read(block, around);
            for text in texts {
                let format = Format { left: props.left.unwrap_or(0.0), right: props.right.unwrap_or(0.0), ..self.format(around, &props, &text) };
                let (a, b) = lines::widths(self.writer, &text.runs, &format);
                (most, least) = (most.max(a), least.max(b));
            }
        }
        (most, least)
    }

    fn format(&self, around: &Around, props: &ParaProps, text: &Text) -> Format {
        let mut tabs = props.stops();
        tabs.extend(&text.tabs);
        Format {
            width: around.width,
            left: props.left.unwrap_or(0.0),
            right: props.right.unwrap_or(0.0),
            first: props.first.unwrap_or(0.0),
            tabs,
            default_tab: self.settings.default_tab,
            align: props.align.unwrap_or_default(),
            spacing: props.line.unwrap_or(Spacing::Lines(1.0)),
            rtl: props.rtl == Some(true),
            loose_breaks: self.settings.loose_breaks,
            objects: text.drawings.iter().map(|d| d.size).collect(),
            beside: vec![],
        }
    }

    fn paragraph(&mut self, node: Element<'a>, around: &Around<'a>, flow: &mut Flow) {
        let outside = self.fields.len();
        let (mut texts, mut props, style, marked) = self.read(node, around);
        let empty = |t: &Text| t.length == 0 && t.floats.is_empty();
        let deleted = || node.child("pPr").and_then(|p| p.child("rPr")).is_some_and(|r| r.child("del").is_some() || r.child("moveFrom").is_some());
        if texts.len() == 1 && empty(&texts[0]) && (marked.hidden == Some(true) || deleted()) {
            flow.places.append(&mut texts[0].places);
            return;
        }
        // Damaged files can begin fields without end.
        self.fields.truncate(outside.max(1000));

        // A page break at the end is for the next paragraph, whose place it takes.
        let mut after = Break::None;
        while texts.len() > 1 && texts.last().is_some_and(empty) {
            after = after.max(texts.pop().map_or(Break::None, |t| t.start));
        }
        if let Some(frame) = node.child("pPr").and_then(|p| p.child("framePr")).filter(|f| matches!(f.attr("dropCap"), Some("drop" | "margin"))) {
            return self.drop_cap(texts, &props, around, flow, frame.attr("dropCap") == Some("margin"));
        }

        let mut before = if props.before_auto == Some(true) { 14.0 } else { props.before.unwrap_or(0.0) };
        let mut below = if props.after_auto == Some(true) { 14.0 } else { props.after.unwrap_or(0.0) };
        let contextual = props.contextual == Some(true);
        let mut joined = false;
        if let (Some(last), Some(piece)) = (&flow.last, flow.pieces.last_mut()) {
            let same = last.style.as_deref() == style;
            if last.contextual && same {
                piece.after = 0.0;
            }
            if contextual && same {
                before = 0.0;
            }
            if last.auto && props.before_auto == Some(true) {
                before = (before - piece.after).max(0.0);
            }
            joined = boxed_alike(&last.props, &props) && texts[0].start == Break::None && props.page_break != Some(true);
            // Between paragraphs in one box, the space belongs to the box.
            if let (true, Some(old)) = (joined, &mut piece.boxed) {
                piece.height += piece.after;
                piece.after = 0.0;
                old.edges[BOTTOM] = props.borders[4].flatten().map(|b| b.0);
            }
        } else if flow.pieces.is_empty() && props.before_auto == Some(true) {
            before = 0.0;
        }
        if props.page_break == Some(true) {
            flow.start = Break::Page;
        }

        let count = texts.len();
        let space = |i: usize| props.borders[i].flatten().map_or(0.0, |b| b.1 + b.0.width / 2.0);
        let boxed = (props.shade.flatten().is_some() || props.borders[..4].iter().any(|b| b.flatten().is_some())).then(|| {
            let (start, end) = (props.left.unwrap_or(0.0) + props.first.unwrap_or(0.0).min(0.0), props.right.unwrap_or(0.0));
            let (left, right) = if props.rtl == Some(true) { (end, start) } else { (start, end) };
            let mut edges = [LEFT, TOP, RIGHT, BOTTOM].map(|i| props.borders[i].flatten().map(|b| b.0));
            (edges[TOP], edges[BOTTOM]) = (None, None);
            Boxed { left: left - space(LEFT), right: around.width - right + space(RIGHT), fill: props.shade.flatten(), edges }
        });
        for (i, mut text) in texts.into_iter().enumerate() {
            let (first_text, last_text) = (i == 0, i + 1 == count);
            flow.start = flow.start.max(text.start);
            if !first_text {
                props.first = Some(0.0);
            }
            let mut format = self.format(around, &props, &text);
            for (float, wrap) in std::mem::take(&mut text.floats) {
                self.float(float, wrap, around, flow);
            }
            format.beside = flow.beside.iter().map(|b| Beside { until: b.until - if first_text { before } else { 0.0 }, ..*b }).collect();
            let laid = lines::lay_out(self.writer, &text.runs, &format);
            let paragraph = Rc::new(Paragraph { lines: laid, drawings: text.drawings });
            let n = paragraph.lines.lines.len();
            let mut notes = std::mem::take(&mut text.notes);
            flow.places.append(&mut text.places);
            for (j, line) in paragraph.lines.lines.iter().enumerate() {
                let (first, last) = (first_text && j == 0, last_text && j + 1 == n);
                let lines_stay = props.keep_lines == Some(true) || (props.widow != Some(false) && (j == 0 || j + 2 == n));
                let next = last && props.keep_next == Some(true);
                let mut piece = Piece { height: line.height, keep: (j + 1 < n && lines_stay) || next, next, ..Default::default() };
                piece.what = What::Line(paragraph.clone(), j);
                if j + 1 == n {
                    piece.notes = notes.drain(..).map(|n| n.1).collect();
                } else {
                    let here = notes.iter().take_while(|n| n.0 < line.text.end).count();
                    piece.notes = notes.drain(..here).map(|n| n.1).collect();
                }
                if first {
                    piece.before = before;
                }
                if last {
                    piece.after = std::mem::take(&mut below);
                }
                piece.boxed = boxed;
                if let Some(boxed) = &mut piece.boxed {
                    if first && !joined {
                        boxed.edges[TOP] = props.borders[TOP].flatten().map(|b| b.0);
                    }
                    if last {
                        boxed.edges[BOTTOM] = props.borders[BOTTOM].flatten().map(|b| b.0);
                    }
                    // Room between the borders and the text.
                    let room = if first && !joined { space(TOP) } else { 0.0 };
                    if room > 0.0 || (first && joined && piece.before > 0.0) {
                        let more = if joined { std::mem::take(&mut piece.before) } else { room };
                        let mut gap = Piece { before: std::mem::take(&mut piece.before), height: more, keep: true, boxed: Some(*boxed), ..Default::default() };
                        boxed.edges[TOP] = None;
                        if let Some(b) = &mut gap.boxed {
                            b.edges[BOTTOM] = None;
                        }
                        flow.push(gap);
                    }
                    if last && space(BOTTOM) > 0.0 {
                        let bottom = Piece { height: space(BOTTOM), after: std::mem::take(&mut piece.after), next: piece.next, ..Default::default() };
                        let gap = Piece { keep: piece.next, boxed: Some(*boxed), ..bottom };
                        boxed.edges[BOTTOM] = None;
                        (piece.keep, piece.next) = (true, false);
                        flow.push(piece);
                        flow.push(gap);
                        continue;
                    }
                }
                flow.push(piece);
            }
        }
        flow.start = flow.start.max(after);
        let auto = props.after_auto == Some(true);
        flow.last = (after == Break::None).then(|| Last { style: style.map(str::to_string), contextual, auto, props });
    }

    /// A large first letter, with the next paragraph next to it.
    fn drop_cap(&mut self, texts: Vec<Text>, props: &ParaProps, around: &Around<'a>, flow: &mut Flow, margin: bool) {
        for text in texts {
            let format = self.format(around, props, &text);
            let lines = lines::lay_out(self.writer, &text.runs, &format);
            let wide = lines.lines.iter().map(|l| l.left + l.width).fold(0.0, f32::max);
            let height = lines.height();
            let count = lines.lines.len();
            let paragraph = Rc::new(Paragraph { lines, drawings: text.drawings });
            let line = |i: usize| Piece { height: paragraph.lines.lines[i].height, what: What::Line(paragraph.clone(), i), ..Default::default() };
            let stack = Stack((0..count).map(line).collect());
            let drawing = Drawing { size: [wide, height], parts: vec![Bit::Text(Transform::identity(), stack, around.width)] };
            let from = super::pieces::From::Text;
            let x = if margin { -wide - 3.0 } else { 0.0 };
            flow.floats.push(Float { drawing: Rc::new(drawing), x: Place::At(from, x), y: Place::At(from, 0.0), behind: false, alone: false });
            if !margin {
                flow.beside.push(Beside { until: height - 4.0, left: wide + 3.0, right: 0.0 });
            }
        }
    }

    /// Makes room for something that is not in a line.
    fn float(&mut self, mut float: Float, wrap: Wrap, around: &Around<'a>, flow: &mut Flow) {
        use super::pieces::From;
        let (Wrap::Beside(gap) | Wrap::Apart(gap)) = wrap else {
            flow.floats.push(float);
            return;
        };
        let [w, h] = float.drawing.size;
        let at = float.at(&around.sheet, around.left, 0.0, around.width)[0] - around.left;
        let (left, right) = (at - gap[LEFT], around.width - at - w - gap[RIGHT]);
        // Next to it there must be enough room for some words.
        let beside = matches!(wrap, Wrap::Beside(_)) && left.max(right) > 72.0;
        let Place::At(From::Text, down) = float.y else {
            // It has a place on the page, which only what comes after it can go around.
            float.alone = around.body;
            flow.floats.push(float);
            return;
        };
        if beside {
            let until = down + h + gap[BOTTOM];
            let (left, right) = if right >= left { (around.width - right, 0.0) } else { (0.0, around.width - left) };
            flow.beside.push(Beside { until, left: left.max(0.0), right: right.max(0.0) });
            flow.floats.push(float);
        } else {
            float.y = Place::At(From::Text, gap[TOP]);
            let piece = Piece { height: h + gap[TOP] + gap[BOTTOM], floats: vec![float], keep: true, ..Default::default() };
            flow.push(piece);
        }
    }

    /// Adds text with everything that its look asks for.
    fn say(&mut self, texts: &mut [Text], text: &str, look: &Look, props: &RunProps) {
        let Some(last) = texts.last_mut() else { return };
        if let Some(signs) = symbols(&look.font, text) {
            return last.push(&signs, look);
        }
        if props.caps == Some(true) {
            last.push(&text.to_uppercase(), look);
        } else if props.small_caps == Some(true) {
            lines::small_caps(&Run { text: text.into(), look: look.clone() }).iter().for_each(|r| last.push(&r.text, &r.look));
        } else {
            last.push(text, look);
        }
    }

    /// What is in a paragraph, or in something in it.
    fn inline(&mut self, node: Element<'a>, context: &Inline<'_, 'a>, depth: usize, texts: &mut Vec<Text>) {
        if depth > 60 {
            return;
        }
        if matches!(node.tag_name().name(), "oMathPara" | "oMath") {
            return self.formula(node, context, 0, depth, texts);
        }
        for child in node.children().filter(|n| n.is_element()) {
            match child.tag_name().name() {
                "r" => self.run(child, context, depth, texts),
                "ins" | "moveTo" | "smartTag" | "customXml" | "dir" | "bdo" => self.inline(child, context, depth + 1, texts),
                "sdt" => child.child("sdtContent").into_iter().for_each(|c| self.inline(c, context, depth + 1, texts)),
                "hyperlink" => {
                    let place = child.attr("anchor").map(|a| format!("#{a}"));
                    let address = child.attr("id").and_then(|id| context.around.part.relations.get(id)).map(|r| r.target.clone());
                    let link = address.map(|a| a + place.as_deref().unwrap_or_default()).or(place);
                    self.inline(child, &Inline { link, ..context.clone() }, depth + 1, texts);
                }
                "fldSimple" => {
                    self.begin_field(child.attr("instr").unwrap_or_default().into(), None);
                    self.separate_field(context, None, texts);
                    self.inline(child, context, depth + 1, texts);
                    self.fields.pop();
                }
                "bookmarkStart" => {
                    if let (Some(name), Some(text)) = (child.attr("name"), texts.last_mut()) {
                        text.places.push(name.into());
                    }
                }
                "AlternateContent" => choose(child).into_iter().for_each(|c| self.inline(c, context, depth + 1, texts)),
                "oMathPara" | "oMath" => self.formula(child, context, 0, depth + 1, texts),
                _ => {}
            }
        }
    }

    /// Formulas are written on one line, with what is above and below a fraction next to each other.
    fn formula(&mut self, node: Element<'a>, context: &Inline<'_, 'a>, script: i8, depth: usize, texts: &mut Vec<Text>) {
        if depth > 60 {
            return;
        }
        let base = RunProps { script: Some(script).filter(|s| *s != 0).or(context.base.script), ..context.base.clone() };
        let props = RunProps { font: Some("Cambria Math".into()), italic: Some(true), ..base };
        let look = props.look(context.behind, None);
        let upright = Look { italic: false, ..look.clone() };
        let several = |n: Option<Element>| n.is_some_and(|n| n.descendants().filter(|d| d.is("t")).filter_map(|d| d.text()).map(|t| t.chars().count()).sum::<usize>() > 1);
        for child in node.children().filter(|n| n.is_element()) {
            let mut go = |reader: &mut Self, name: &str, script: i8, sides: [&str; 2]| {
                if let Some(part) = child.child(name) {
                    reader.say(texts, sides[0], &upright, &props);
                    reader.formula(part, context, script, depth + 1, texts);
                    reader.say(texts, sides[1], &upright, &props);
                }
            };
            match child.tag_name().name() {
                "r" => {
                    for text in child.all("t").filter_map(|t| t.text()) {
                        // Numbers and signs stand upright.
                        let letters = text.chars().any(char::is_alphabetic);
                        self.say(texts, text, if letters { &look } else { &upright }, &props);
                    }
                }
                "f" => {
                    let around = |name| if several(child.child(name)) { ["(", ")"] } else { ["", ""] };
                    let (above, below) = (around("num"), around("den"));
                    go(self, "num", script, above);
                    go(self, "den", script, [if below[0].is_empty() { "/" } else { "/(" }, below[1]]);
                }
                "sSup" | "sSub" | "sSubSup" => {
                    go(self, "e", script, ["", ""]);
                    go(self, "sub", -1, ["", ""]);
                    go(self, "sup", 1, ["", ""]);
                }
                "rad" => {
                    go(self, "deg", 1, ["", ""]);
                    go(self, "e", script, if several(child.child("e")) { ["\u{221a}(", ")"] } else { ["\u{221a}", ""] });
                }
                "nary" => {
                    let sign = child.child("naryPr").and_then(|p| p.val("chr")).unwrap_or("\u{222b}");
                    self.say(texts, sign, &upright, &props);
                    let mut go = |reader: &mut Self, name: &str, script: i8| {
                        child.child(name).into_iter().for_each(|part| reader.formula(part, context, script, depth + 1, texts));
                    };
                    go(self, "sub", -1);
                    go(self, "sup", 1);
                    go(self, "e", script);
                }
                "d" => {
                    let sign = |name| child.child("dPr").and_then(|p| p.val(name));
                    self.say(texts, sign("begChr").unwrap_or("("), &upright, &props);
                    for (i, part) in child.all("e").enumerate() {
                        if i > 0 {
                            self.say(texts, sign("sepChr").unwrap_or("|"), &upright, &props);
                        }
                        self.formula(part, context, script, depth + 1, texts);
                    }
                    self.say(texts, sign("endChr").unwrap_or(")"), &upright, &props);
                }
                name if name.ends_with("Pr") => {}
                _ => self.formula(child, context, script, depth + 1, texts),
            }
        }
    }

    fn run(&mut self, node: Element<'a>, context: &Inline<'_, 'a>, depth: usize, texts: &mut Vec<Text>) {
        let own = node.child("rPr");
        let mut props = self.styles.with(context.base, own.and_then(|o| o.val("rStyle")));
        props.merge(&RunProps::read(own, self.colors));
        self.run_content(node, context, &props, depth, texts);
    }

    fn run_content(&mut self, node: Element<'a>, context: &Inline<'_, 'a>, props: &RunProps, depth: usize, texts: &mut Vec<Text>) {
        if depth > 60 {
            return;
        }
        let hidden = props.hidden == Some(true);
        for child in node.children().filter(|n| n.is_element()) {
            let name = child.tag_name().name();
            // Fields also count when they are hidden, since their ends could be shown.
            match name {
                "fldChar" => {
                    match child.attr("fldCharType") {
                        Some("begin") => {
                            let tick = child.child("ffData").and_then(|f| f.child("checkBox"));
                            self.begin_field(String::new(), tick.map(|t| t.flag("checked").or(t.flag("default")).unwrap_or(false)));
                        }
                        Some("separate") => self.separate_field(context, Some(props), texts),
                        Some("end") => {
                            if self.fields.last().is_some_and(|f| !f.result) {
                                self.separate_field(context, Some(props), texts);
                            }
                            self.fields.pop();
                        }
                        _ => {}
                    }
                    continue;
                }
                "instrText" => {
                    if let Some(field) = self.fields.last_mut().filter(|f| !f.result && f.code.len() < 10_000) {
                        field.code += child.text().unwrap_or_default();
                    }
                    continue;
                }
                _ => {}
            }
            if hidden || self.fields.iter().any(|f| !f.result || f.skip) {
                continue;
            }
            let look = props.look(context.behind, context.link.clone().or_else(|| self.fields.iter().rev().find_map(|f| f.link.clone())));
            let Some(last) = texts.last_mut() else { return };
            match name {
                "t" => {
                    let text = child.text().unwrap_or_default();
                    let keeps = child.attr("space") == Some("preserve");
                    let text = if keeps { text } else { text.trim_matches([' ', '\t', '\n', '\r']) };
                    self.say(texts, &text.replace(['\n', '\r'], " "), &look, props);
                }
                "tab" => last.push("\t", &look),
                "ptab" => {
                    let (at, stop) = match child.attr("alignment") {
                        Some("center") => (context.around.width / 2.0, Stop::Center),
                        Some("right") => (context.around.width, Stop::Right),
                        _ => continue,
                    };
                    let leader = match child.attr("leader") {
                        Some("dot" | "middleDot") => Some('.'),
                        Some("hyphen") => Some('-'),
                        Some("underscore") => Some('_'),
                        _ => None,
                    };
                    last.tabs.push(Tab { at, stop, leader });
                    last.push("\t", &look);
                }
                "br" => match child.attr("type") {
                    // Only the text of the document itself can go to another page.
                    Some("page") if context.around.body => texts.push(Text { start: Break::Page, ..Default::default() }),
                    Some("column") if context.around.body => texts.push(Text { start: Break::Column, ..Default::default() }),
                    Some("page" | "column") => {}
                    _ => last.push("\n", &look),
                },
                "cr" => last.push("\n", &look),
                "noBreakHyphen" => last.push(&format!("{JOINER}-{JOINER}"), &look),
                "softHyphen" => last.push("\u{ad}", &look),
                "sym" => {
                    let sign = child.attr("char").and_then(|c| char::from_u32(u32::from_str_radix(c, 16).ok()?));
                    if let Some(sign) = sign {
                        let font = child.attr("font").map_or(look.font.clone(), str::to_string);
                        self.say(texts, &sign.to_string(), &Look { font, ..look }, props);
                    }
                }
                "pgNum" => {
                    if let Some((number, _)) = &context.around.page {
                        last.push(number, &look);
                    }
                }
                "footnoteReference" | "endnoteReference" => self.mention(child, (name == "endnoteReference") as usize, context.around, &look, texts),
                "footnoteRef" | "endnoteRef" => {
                    if let Some(number) = &self.note {
                        last.push(number, &look);
                    }
                }
                "drawing" => {
                    for node in child.children().filter(|n| n.is_element()) {
                        if let Some((drawing, float)) = self.drawing(node, context.around) {
                            place(texts, drawing, float, &look);
                        }
                    }
                }
                "pict" | "object" => {
                    for (drawing, float) in self.vml(child, context.around) {
                        place(texts, drawing, float, &look);
                    }
                }
                "AlternateContent" => choose(child).into_iter().for_each(|c| self.run_content(c, context, props, depth + 1, texts)),
                "ruby" => {
                    // The small signs above, which say how to read a word, are left out.
                    child.child("rubyBase").into_iter().for_each(|c| self.inline(c, context, depth + 1, texts));
                }
                _ => {}
            }
        }
    }

    fn begin_field(&mut self, code: String, ticked: Option<bool>) {
        self.fields.push(Field { code, result: false, skip: false, link: None, ticked });
    }

    /// The code of a field has ended. Shows what is better than the result that was stored.
    fn separate_field(&mut self, context: &Inline<'_, 'a>, props: Option<&RunProps>, texts: &mut [Text]) {
        let Some(field) = self.fields.last_mut() else { return };
        field.result = true;
        let code = std::mem::take(&mut field.code);
        let mut words = code.split_whitespace();
        let page = context.around.page.as_ref();
        let shown = match words.next().map(str::to_ascii_uppercase).as_deref() {
            Some("PAGE") => page.map(|p| p.0.clone()),
            Some("NUMPAGES") => page.map(|p| p.1.clone()),
            Some("FORMCHECKBOX") => field.ticked.map(|t| if t { "\u{2612}" } else { "\u{2610}" }.to_string()),
            Some("HYPERLINK") => {
                field.link = link_of(&code);
                None
            }
            _ => None,
        };
        field.skip = shown.is_some();
        // Within something that is not shown, this is not either.
        let outside = &self.fields[..self.fields.len() - 1];
        if let Some(text) = shown.filter(|_| outside.iter().all(|f| f.result && !f.skip)) {
            let props = props.unwrap_or(context.base);
            if props.hidden != Some(true) {
                let look = props.look(context.behind, context.link.clone());
                self.say(texts, &text, &look, props);
            }
        }
    }

    /// The number of a note in the text. `which` is 0 for footnotes and 1 for endnotes.
    fn mention(&mut self, node: Element<'a>, which: usize, around: &Around<'a>, look: &Look, texts: &mut [Text]) {
        let (Some(id), Some(last)) = (node.attr("id"), texts.last_mut()) else { return };
        // Its own sign follows in the text.
        let own = matches!(node.attr("customMarkFollows"), Some("1" | "true" | "on"));
        let number = if own {
            String::new()
        } else {
            self.counted[which] = self.counted[which].saturating_add(1);
            self.settings.numerals[which].write(self.counted[which])
        };
        last.push(&number, look);
        let at = last.length.saturating_sub(1);
        if which == 1 {
            self.ends.push((id.into(), number));
        } else if around.body || around.depth > 0 {
            let stack = self.note(0, id, number, around.sheet, around.width);
            last.notes.push((at, stack));
        }
    }

    /// What a note says.
    pub fn note(&mut self, which: usize, id: &str, number: String, sheet: Sheet, width: f32) -> Stack {
        let (Some(node), Some(part)) = (self.notes[which].get(id).copied(), self.note_parts[which]) else { return Stack::default() };
        // A note in a note, which only damaged files have, would never end.
        if self.note.is_some() {
            return Stack::default();
        }
        self.note = Some(number);
        let around = Around { part, width, left: 0.0, sheet, para: Rc::default(), run: Rc::default(), behind: None, body: false, depth: 0, page: None };
        let stack = self.stack(node, &around);
        self.note = None;
        stack
    }
}

/// Puts a drawing into the text or next to it.
fn place(texts: &mut [Text], drawing: Drawing, float: Option<(Float, Wrap)>, look: &Look) {
    let Some(last) = texts.last_mut() else { return };
    match float {
        Some((float, wrap)) => last.floats.push((Float { drawing: Rc::new(drawing), ..float }, wrap)),
        None => {
            last.drawings.push(Rc::new(drawing));
            last.push(&OBJECT.to_string(), &Look { background: None, underline: false, strike: false, ..look.clone() });
        }
    }
}

/// The address in the code of a field such as `HYPERLINK "https://example.org" \l "place"`.
fn link_of(code: &str) -> Option<String> {
    let mut address = String::new();
    let mut place = None;
    let mut parts = code.split('"');
    let mut before = parts.next()?;
    while let Some(text) = parts.next() {
        match before.split_whitespace().last() {
            Some("\\l") => place = Some(text),
            Some("\\o" | "\\t" | "\\m" | "\\n") => {}
            _ => address = text.into(),
        }
        before = parts.next().unwrap_or_default();
    }
    if address.is_empty() && place.is_none() {
        address = code.split_whitespace().nth(1).filter(|a| !a.starts_with('\\'))?.into();
    }
    Some(place.map_or(address.clone(), |p| format!("{address}#{p}")))
}

/// Whether two paragraphs share one box, so that nothing is between them.
fn boxed_alike(a: &ParaProps, b: &ParaProps) -> bool {
    let borders = |p: &ParaProps| p.borders.map(|b| b.flatten());
    let indents = |p: &ParaProps| [p.left.unwrap_or(0.0) + p.first.unwrap_or(0.0).min(0.0), p.right.unwrap_or(0.0)];
    let any = b.shade.flatten().is_some() || borders(b).iter().any(Option::is_some);
    any && borders(a) == borders(b) && a.shade.flatten() == b.shade.flatten() && indents(a) == indents(b)
}

#[derive(Clone)]
struct Inline<'c, 'a> {
    around: &'c Around<'a>,
    base: &'c RunProps,
    behind: Option<Rgb>,
    link: Option<String>,
}

impl Text {
    fn push(&mut self, text: &str, look: &Look) {
        if text.is_empty() {
            return;
        }
        self.length += text.len();
        match self.runs.last_mut() {
            Some(last) if last.look == *look => last.text += text,
            _ => self.runs.push(Run { text: text.into(), look: look.clone() }),
        }
    }
}
