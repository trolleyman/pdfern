//! Typing in the text that is part of a page. A passage is the paragraph or line that is changed: it knows which operator draws each of its
//! letters, lays out again only the lines that change, and writes only the operators whose letters are others or elsewhere.
use crate::annotate::{Kind, Rgb, apply, bounds, compressed, corners, fraction, numbers};
use crate::content::{Item, ItemKind, Items, refused, union, write_matrix};
use crate::font::Font;
use crate::interpret::{Look, Step, StepKind};
use crate::object::{Dict, Object, Stream};
use crate::stand_in::{Class, StandIn, Style, top};
use crate::{Document, Error};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write;
use std::ops::Range;
use std::sync::Arc;
use tiny_skia::Transform;

/// The gap between two letters that reads as a space, in multiples of the text size. The same as for selecting text.
const GAP: f32 = 0.18;
/// Wider gaps are between the columns of a table.
const COLUMN: f32 = 2.5;
/// No letter of the file.
const NEW: usize = usize::MAX;

/// How a letter is drawn.
#[derive(Clone, PartialEq, Debug)]
enum Ink {
    /// With the font of its operator.
    Own(Vec<u8>),
    /// With another one, by its place in `Passage::others`.
    Other(usize, Vec<u8>),
    /// Not at all, as for a space that is only a gap.
    None,
}

/// What was changed about how a letter looks.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
struct Changed {
    bold: Option<bool>,
    italic: Option<bool>,
    /// In points on the displayed page.
    size: Option<f32>,
    color: Option<Rgb>,
}

/// A letter, several that share a glyph, a space or the end of a line.
#[derive(Clone, Debug)]
struct Cell {
    text: String,
    /// Which one it is in the file, or `NEW`.
    id: usize,
    /// The operator that draws it, or whose look it takes.
    step: usize,
    /// The line of the file that it is on, or beside which it was typed.
    line: usize,
    ink: Ink,
    changed: Changed,
    /// How wide it is, and how much further away the next one of the file is. Along the text, like everything here.
    width: f32,
    kern: f32,
    /// Where it is in the file, and how far it is below its line.
    x: f32,
    dy: f32,
    size: f32,
    /// A hyphen that only divides a word at the end of a line.
    divides: bool,
    /// A space much wider than others, as after the number of a heading. It keeps its width.
    wide: bool,
}

impl Cell {
    fn is_space(&self) -> bool {
        self.text != "\n" && !self.text.is_empty() && self.text.chars().all(char::is_whitespace)
    }

    /// Whether it gets wider or narrower with its line.
    fn stretches(&self) -> bool {
        self.is_space() && !self.wide
    }

    fn is_break(&self) -> bool {
        self.text == "\n"
    }

    fn is_plain(&self) -> bool {
        self.changed == Changed::default()
    }

    /// Whether a line can end after it, and before `next`.
    fn can_break(&self, next: &Cell) -> bool {
        let (last, first) = (self.text.chars().last(), next.text.chars().next());
        let (Some(last), Some(first)) = (last, first) else { return false };
        if self.is_space() {
            return !next.is_space();
        }
        let closes = "\u{3001}\u{3002}\u{FF0C}\u{FF0E}\u{FF09}\u{300D}\u{300F}\u{3011}".contains(first);
        let dash = matches!(last, '-' | '\u{2010}' | '\u{2013}' | '\u{2014}') && first.is_alphabetic();
        dash || (is_east_asian(last) || is_east_asian(first)) && !closes && !next.is_space()
    }
}

fn is_east_asian(c: char) -> bool {
    matches!(c as u32, 0x2E80..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF | 0xFF00..=0xFF60 | 0x20000..=0x3FFFF)
}

fn is_right_to_left(c: char) -> bool {
    matches!(c as u32, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF)
}

/// A line as it is in the file.
#[derive(Clone, Debug)]
struct Line {
    /// Its letters, with the space or line break after it.
    cells: Range<usize>,
    left: f32,
    right: f32,
    y: f32,
    size: f32,
    /// Whether something ends with it, so that the next line does not go on from it.
    ends: bool,
    /// Where the lines after it go if there are more of them.
    next_left: f32,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Align {
    Left,
    Justified,
    Center,
    Right,
}

/// A line as it is now.
#[derive(Clone, Debug)]
struct Row {
    cells: Range<usize>,
    /// Where its letters stand.
    y: f32,
    left: f32,
    right: f32,
    size: f32,
}

/// A line of a passage for showing a cursor, in the coordinates of the passage.
#[derive(Clone, Debug, PartialEq)]
pub struct PassageRow {
    /// Where characters start, as bytes of the text, and how far from the left. The last place is the end of the row.
    pub places: Vec<(usize, f32)>,
    pub top: f32,
    pub height: f32,
}

/// What a passage said at some time, and how it looked.
#[derive(Clone)]
pub struct PassageState {
    text: String,
    cells: Vec<Cell>,
    last: Cell,
    reach: (f32, bool, bool),
}

impl PassageState {
    pub fn text(&self) -> &str {
        &self.text
    }
}

/// Another look for a part of a passage.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Restyle {
    Bold(bool),
    Italic(bool),
    /// In points.
    Size(f32),
    Color(Rgb),
}

/// How a part of a passage looks.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Looks {
    pub bold: bool,
    pub italic: bool,
    pub size: f32,
    /// Not known if it is a pattern.
    pub color: Option<Rgb>,
}

/// A form that the passage is in.
struct Level {
    /// What is around it, and the operator there that draws it.
    items: Arc<Items>,
    step: usize,
    form: Arc<Stream>,
}

/// A highlight or the like on the text.
struct Held {
    id: usize,
    parts: Vec<[f32; 4]>,
    /// Which of its parts are on this text, and the first and last letter below them.
    ours: Vec<usize>,
    letters: (usize, usize),
    /// How far it reaches above and below the line.
    around: (f32, f32),
}

/// Text of a page that is being changed.
pub struct Passage {
    page: usize,
    items: Arc<Items>,
    levels: Vec<Level>,
    resources: Dict,
    /// From its own coordinates, with lines from left to right, to the displayed page.
    frame: Transform,
    back: Transform,
    original: Vec<Cell>,
    lines: Vec<Line>,
    was: String,
    text: String,
    cells: Vec<Cell>,
    /// Where each letter goes.
    places: Vec<f32>,
    rows: Vec<Row>,
    align: Align,
    left: f32,
    right: f32,
    /// From one line to the next.
    pitch: f32,
    /// The width of a space, in multiples of the text size.
    space: f32,
    /// Whether spaces are only gaps.
    gaps: bool,
    wraps: bool,
    /// Whether somebody chose how wide it is.
    sized: bool,
    /// For text that comes when everything else is gone.
    last: Cell,
    /// The same text once more, slightly shifted, as a shadow or to look bold.
    doubles: Vec<(usize, usize, (f32, f32))>,
    held: Vec<Held>,
    /// The codes that the page uses, by the number of the font.
    used: HashMap<(usize, char), Vec<u8>>,
    styles: HashMap<usize, Style>,
    others: Vec<StandIn>,
    /// Which of them to use, for the number of a font and a look.
    known: HashMap<(usize, bool, bool), Vec<usize>>,
    /// Those of the page.
    siblings: Option<Vec<(Style, usize, Arc<Font>)>>,
    borrowed: Vec<char>,
    lacking: Vec<char>,
    /// How far letters are raised above or below where the lines are.
    raised: f32,
    /// Whether it is known which hyphens only divide a word.
    divided: bool,
    /// Writes every operator anew, for testing.
    all_anew: bool,
}

/// A glyph before it becomes a cell.
struct Letter {
    step: usize,
    text: String,
    bytes: Vec<u8>,
    x: f32,
    width: f32,
    y: f32,
    size: f32,
}

/// Which way the text of an operator runs on the displayed page, how long one of its units is, and how high its letters are.
pub(crate) fn direction(ctm: Transform, tm: Transform, look: &Look) -> Option<((f32, f32), f32, f32)> {
    let t = ctm.pre_concat(tm);
    let (x, y) = (t.sx, t.ky);
    let long = x.hypot(y);
    let sign = (look.size * look.scale).signum();
    if !(long * look.size.abs() * look.scale.abs() > 1e-6) || !long.is_finite() {
        return None;
    }
    let along = (x / long * sign, y / long * sign);
    let up = (t.kx * look.size.signum(), t.sy * look.size.signum());
    let height = -(along.0 * up.1 - along.1 * up.0) * look.size.abs();
    let height = height * look.font.em();
    // Mirrored text has no upright letters to go with it.
    (height > 1e-3).then_some((along, long * sign, height))
}

fn show(items: &Items, step: usize) -> Option<(Transform, Transform, Range<usize>, &Arc<Look>)> {
    match &items.steps.get(step)?.kind {
        StepKind::Show { ctm, tm, glyphs, look: Some(look), .. } => Some((*ctm, *tm, glyphs.clone(), look)),
        _ => None,
    }
}

fn median(mut values: Vec<f32>) -> Option<f32> {
    values.retain(|v| v.is_finite());
    values.sort_by(f32::total_cmp);
    values.get(values.len() / 2).copied()
}

fn say(text: &str) -> Error {
    Error(text.into())
}

impl Document {
    /// The paragraph at a point, for typing in it. None if there is no text.
    pub fn passage(&self, page: usize, items: &Arc<Items>, at: (f32, f32)) -> Result<Option<Passage>, Error> {
        let resources = self.page(page)?.resources.dict().cloned().unwrap_or_default();
        self.passage_in(page, items, at, resources, vec![])
    }

    fn passage_in(&self, page: usize, items: &Arc<Items>, at: (f32, f32), resources: Dict, mut levels: Vec<Level>) -> Result<Option<Passage>, Error> {
        let holds = |r: &[f32; 4]| at.0 >= r[0] - 1.0 && at.0 <= r[2] + 1.0 && at.1 >= r[1] - 1.0 && at.1 <= r[3] + 1.0;
        let area = |r: [f32; 4]| (r[2] - r[0]) * (r[3] - r[1]);
        let texts = items.list.iter().filter(|i| i.kind == ItemKind::Text && i.is_at(at, 1.0));
        // One whose line is there comes before one that is only around.
        let on_line = |i: &Item| i.line_at(at, 1.0).is_some();
        let nearest = texts.min_by(|a, b| on_line(b).cmp(&on_line(a)).then(area(a.rect).total_cmp(&area(b.rect))));
        if let Some(item) = nearest {
            let line = item.line_at(at, 1.0).unwrap_or(0);
            return Passage::new(self, page, items.clone(), item, (line, at), resources, levels).map(Some);
        }
        // Forms, the last one first, as that is on top.
        for item in items.list.iter().rev().filter(|i| i.kind == ItemKind::Picture && holds(&i.rect)) {
            let step = item.lines[0].1[0];
            let Some(form) = self.form_at(items, step, &resources) else { continue };
            if levels.len() > 4 {
                break;
            }
            let inner = Arc::new(self.items_of_form(page, items, step, &form, &resources)?);
            let own = self.file.get(&form.dict, "Resources").dict().cloned().unwrap_or(resources.clone());
            levels.push(Level { items: items.clone(), step, form });
            let found = self.passage_in(page, &inner, at, own, std::mem::take(&mut levels))?;
            if found.is_some() {
                return Ok(found);
            }
            // It has nothing there. What is around the form is only looked for on the page itself.
            return Ok(None);
        }
        if items.is_unseen_at(at) {
            return Err(say("it is an invisible text layer over a scanned image"));
        }
        Ok(None)
    }

    /// The text inside of the forms of a page, which `items` has as pictures.
    pub fn texts_in_forms(&self, page: usize, items: &Items) -> Vec<Item> {
        let Ok(own) = self.page(page) else { return vec![] };
        let mut out = vec![];
        self.texts_within(page, items, &own.resources.dict().cloned().unwrap_or_default(), 0, &mut out);
        out
    }

    fn texts_within(&self, page: usize, items: &Items, resources: &Dict, depth: usize, out: &mut Vec<Item>) {
        for item in items.list.iter().filter(|i| i.kind == ItemKind::Picture) {
            let step = item.lines[0].1[0];
            let Some(form) = self.form_at(items, step, resources) else { continue };
            let Ok(inner) = self.items_of_form(page, items, step, &form, resources) else { continue };
            out.extend(inner.list.iter().filter(|i| i.kind == ItemKind::Text).cloned());
            if depth < 4 {
                let own = self.file.get(&form.dict, "Resources").dict().cloned().unwrap_or(resources.clone());
                self.texts_within(page, &inner, &own, depth + 1, out);
            }
        }
    }

    pub(crate) fn form_at(&self, items: &Items, step: usize, resources: &Dict) -> Option<Arc<Stream>> {
        let step = items.steps.get(step).filter(|s| s.op() == b"Do")?;
        let all = self.file.get(resources, "XObject");
        let form = self.file.get(all.dict()?, step.name.as_deref()?);
        form.stream().filter(|s| self.file.get(&s.dict, "Subtype").name() == Some("Form")).cloned()
    }
}

impl Passage {
    fn new(
        document: &Document,
        page: usize,
        items: Arc<Items>,
        item: &Item,
        (line, at): (usize, (f32, f32)),
        resources: Dict,
        levels: Vec<Level>,
    ) -> Result<Passage, Error> {
        let first = *item.lines.get(line).and_then(|l| l.1.first()).ok_or_else(refused)?;
        let (ctm, tm, _, look) = show(&items, first).ok_or_else(refused)?;
        let (along, ..) = direction(ctm, tm, look).ok_or_else(|| say("mirrored text is not supported"))?;
        // The start of the text is the origin.
        let origin = apply(ctm.pre_concat(tm), (0.0, 0.0));
        let frame = Transform::from_row(along.0, along.1, -along.1, along.0, origin.0, origin.1);
        let back = frame.invert().ok_or_else(refused)?;

        let blanks = blanks(&items, back, along);
        let steps_of = |i: usize| with_blanks(&items, &item.lines[i].1, &blanks, back);
        let mut all: Vec<Vec<Letter>> = vec![];
        let mut chosen = 0;
        for i in 0..item.lines.len() {
            match letters(&items, &steps_of(i), back, along) {
                Ok(letters) if !letters.is_empty() => {
                    if i == line {
                        chosen = all.len();
                    }
                    all.push(letters);
                }
                Ok(_) => {}
                Err(e) if i == line => return Err(e),
                Err(_) => {
                    // Only the line itself is sure.
                    all = vec![letters(&items, &steps_of(line), back, along)?];
                    chosen = 0;
                    break;
                }
            }
        }
        if all.is_empty() {
            return Err(refused());
        }
        let text = all.iter().flatten().map(|l| l.text.as_str()).collect::<String>();
        if text.chars().any(is_right_to_left) {
            return Err(say("right-to-left text is not supported yet"));
        }
        let unknown = text.chars().filter(|c| *c == '\u{FFFD}').count();
        if unknown * 2 > text.chars().count() {
            return Err(say("its font has no Unicode mapping"));
        }

        // A line of the column beside it can have got joined to one of these.
        let ends: Vec<f32> = all.iter().map(|l| l.iter().map(|l| l.x + l.width).fold(f32::MIN, f32::max)).collect();
        let usual = median(ends.clone()).unwrap_or(0.0);
        let x = apply(back, at).0;
        for i in 0..all.len() {
            if all.len() < 3 || ends[i] < usual + 4.0 * all[i][0].size {
                continue;
            }
            let gap = |w: &[Letter]| w[1].x - w[0].x - w[0].width;
            let is_cut = |w: &[Letter]| w[1].step != w[0].step && gap(w) > 0.7 * w[0].size && w[1].x > usual - w[0].size;
            let cut = all[i].windows(2).position(is_cut);
            let Some(cut) = cut else { continue };
            let beside = all[i].split_off(cut + 1);
            if i == chosen && x > beside[0].x - 0.3 * beside[0].size {
                (all, chosen) = (vec![beside], 0);
                break;
            }
        }

        // Joined columns and the like would get mixed up.
        let base = |line: &Vec<Letter>| median(line.iter().map(|l| l.y).collect()).unwrap_or(0.0);
        let is_table = |line: &Vec<Letter>| line.windows(2).any(|w| w[1].x - w[0].x - w[0].width > COLUMN * w[0].size);
        let in_order = all.windows(2).all(|w| base(&w[1]) > base(&w[0]) + 0.3 * w[0][0].size);
        let mut wraps = true;
        if !in_order || all.iter().any(is_table) {
            wraps = false;
            all = vec![all.swap_remove(chosen)];
        }
        // At an angle, the frames around lines say little about what belongs together.
        if along.0.abs().max(along.1.abs()) < 0.9998 {
            wraps = false;
            all = vec![all.swap_remove(chosen.min(all.len() - 1))];
        }

        let mut this = Passage {
            page,
            levels,
            resources,
            frame,
            back,
            original: vec![],
            lines: vec![],
            was: String::new(),
            text: String::new(),
            cells: vec![],
            places: vec![],
            rows: vec![],
            align: Align::Left,
            left: 0.0,
            right: 0.0,
            pitch: 0.0,
            space: 0.25,
            gaps: false,
            wraps,
            sized: false,
            last: Cell {
                text: String::new(),
                id: NEW,
                step: first,
                line: 0,
                ink: Ink::None,
                changed: Changed::default(),
                width: 0.0,
                kern: 0.0,
                x: 0.0,
                dy: 0.0,
                size: 0.0,
                divides: false,
                wide: false,
            },
            doubles: vec![],
            held: vec![],
            used: HashMap::new(),
            styles: HashMap::new(),
            others: vec![],
            known: HashMap::new(),
            siblings: None,
            borrowed: vec![],
            lacking: vec![],
            raised: 0.0,
            divided: false,
            all_anew: false,
            items,
        };
        this.raised = this.raise(&all);
        this.build(document, all);
        this.learn();
        this.find_doubles();
        this.hold_marks(document);
        this.show_original();
        Ok(this)
    }

    /// How far the boxes of letters are from their lines.
    fn raise(&self, all: &[Vec<Letter>]) -> f32 {
        let steps: HashSet<usize> = all.iter().flatten().map(|l| l.step).collect();
        let far = |step: usize| -> Option<f32> {
            let (ctm, tm, glyphs, look) = show(&self.items, step)?;
            let c = self.items.chars.get(self.items.shown.get(glyphs.start)?.char)?;
            let y = apply(self.back, apply(ctm.pre_concat(tm), (0.0, 0.0))).1;
            let size = direction(ctm, tm, look)?.2 / look.font.em();
            let [_, top, _, _] = bounds(corners([c.x, c.y, c.x + c.width, c.y + c.height]).map(|p| self.to_local(p)));
            Some((top + 0.8 * size - y).abs()).filter(|v| *v < 10.0 * size)
        };
        steps.into_iter().filter_map(far).fold(0.0, f32::max)
    }

    /// Makes cells and lines out of the letters, and finds out how the paragraph is set.
    fn build(&mut self, document: &Document, all: Vec<Vec<Letter>>) {
        for (at, letters) in all.into_iter().enumerate() {
            let y = median(letters.iter().map(|l| l.y).collect()).unwrap_or(0.0);
            let size = letters.iter().map(|l| l.size).fold(0.0, f32::max);
            let start = self.original.len();
            for letter in letters {
                if let Some(last) = self.original[start..].last_mut() {
                    let gap = letter.x - last.x - last.width;
                    if gap > GAP * last.size.min(letter.size) && !last.is_space() && !letter.text.trim().is_empty() {
                        let (x, size, step, dy) = (last.x + last.width, last.size, last.step, last.dy);
                        let id = self.original.len();
                        let space = Cell {
                            text: " ".into(),
                            id,
                            step,
                            line: at,
                            ink: Ink::None,
                            changed: Changed::default(),
                            width: gap,
                            kern: 0.0,
                            x,
                            dy,
                            size,
                            divides: false,
                            wide: false,
                        };
                        self.original.push(space);
                    } else {
                        last.kern = gap;
                    }
                }
                self.original.push(Cell {
                    text: letter.text,
                    id: self.original.len(),
                    step: letter.step,
                    line: at,
                    ink: Ink::Own(letter.bytes),
                    changed: Changed::default(),
                    width: letter.width,
                    kern: 0.0,
                    x: letter.x,
                    dy: letter.y - y,
                    size: letter.size,
                    divides: false,
                    wide: false,
                });
            }
            let cells = &self.original[start..];
            let seen = |c: &&Cell| !c.is_space();
            let left = cells.iter().find(seen).or(cells.first()).map_or(0.0, |c| c.x);
            let right = cells.iter().rfind(seen).or(cells.last()).map_or(0.0, |c| c.x + c.width);
            self.lines.push(Line { cells: start..self.original.len(), left, right, y, size, ends: true, next_left: left });
        }
        self.measure(document);

        // Now that it is known which lines go on, what is between them.
        let old = std::mem::take(&mut self.original);
        for i in 0..self.lines.len() {
            let line = self.lines[i].clone();
            let start = self.original.len();
            self.original.extend(old[line.cells.clone()].iter().cloned());
            if i + 1 < self.lines.len() {
                let last = self.original[self.original.len() - 1].clone();
                let next = &old[self.lines[i + 1].cells.start];
                let text = if line.ends {
                    Some("\n")
                } else if last.is_space() || last.can_break(next) {
                    None
                } else {
                    Some(" ")
                };
                if let Some(text) = text {
                    let width = if line.ends { 0.0 } else { self.space * last.size };
                    self.original.push(Cell { text: text.into(), ink: Ink::None, x: last.x + last.width, width, kern: 0.0, ..last });
                }
            }
            self.lines[i].cells = start..self.original.len();
        }
        self.original.iter_mut().enumerate().for_each(|(i, c)| c.id = i);
        self.last = Cell { id: NEW, ..self.original[0].clone() };
        self.was = self.original.iter().map(|c| c.text.as_str()).collect();
    }

    /// The width of a word that starts with a cell of the file.
    fn first_word(&self, cells: &Range<usize>) -> f32 {
        let word = self.original[cells.clone()].iter().take_while(|c| !c.is_space());
        let (mut from, mut to) = (f32::MAX, f32::MIN);
        word.for_each(|c| (from, to) = (from.min(c.x), to.max(c.x + c.width)));
        (to - from).max(0.0)
    }

    fn measure(&mut self, document: &Document) {
        let count = self.lines.len();
        let size = median(self.lines.iter().map(|l| l.size).collect()).unwrap_or(1.0);
        let near = |a: f32, b: f32, by: f32| (a - b).abs() < by * size;
        let same = |values: Vec<f32>, by: f32| values.windows(2).all(|w| near(w[0], w[1], by)) && values.iter().all(|v| near(*v, values[0], by));
        self.left = self.lines.iter().map(|l| l.left).fold(f32::MAX, f32::min);
        self.right = self.lines.iter().map(|l| l.right).fold(f32::MIN, f32::max);
        self.pitch = median(self.lines.windows(2).map(|w| w[1].y - w[0].y).collect()).unwrap_or(1.2 * size);

        if count > 1 {
            let lefts: Vec<f32> = self.lines.iter().map(|l| l.left).collect();
            let rights: Vec<f32> = self.lines.iter().map(|l| l.right).collect();
            let middles: Vec<f32> = self.lines.iter().map(|l| (l.left + l.right) / 2.0).collect();
            // First lines can begin further in.
            let at_left = lefts.iter().filter(|l| near(**l, self.left, 0.1)).count();
            let at_right = rights.iter().filter(|r| near(**r, self.right, 0.06)).count();
            self.align = if at_left < count && !same(lefts.clone(), 0.1) && same(middles, 0.1) {
                Align::Center
            } else if at_left * 2 <= count && same(rights.clone(), 0.1) {
                Align::Right
            } else if at_right >= 2 && at_right * 2 >= count {
                Align::Justified
            } else {
                Align::Left
            };
        }

        // Spaces, as they are where nothing stretches them.
        let spaces = |line: &Line, cells: &[Cell]| -> Vec<f32> {
            let inner = cells[line.cells.clone()].windows(2).filter(|w| w[0].is_space() && !w[1].is_space());
            inner.map(|w| (w[1].x - w[0].x) / w[0].size.max(0.01)).filter(|w| (0.1..1.0).contains(w)).collect()
        };
        let own = self.original.iter().find(|c| c.is_space() && c.ink != Ink::None).map(|c| c.width / c.size.max(0.01));
        let all = |test: &dyn Fn(&Line) -> bool| self.lines.iter().filter(|l| test(l)).flat_map(|l| spaces(l, &self.original)).collect::<Vec<_>>();
        let loose = all(&|l| self.align != Align::Justified || !near(l.right, self.right, 0.06));
        self.space = median(loose).or(own).or(median(all(&|_| true))).unwrap_or(0.25).clamp(0.12, 0.8);
        let drawn = self.original.iter().filter(|c| c.is_space() && c.ink != Ink::None).count();
        self.gaps = self.original.iter().filter(|c| c.is_space()).count() > 2 * drawn;

        for line in &self.lines {
            let inner = |i: &usize| self.original[*i].is_space() && *i + 1 < line.cells.end;
            let long = |i: usize| (self.original[i + 1].x - self.original[i].x) / self.original[i].size.max(0.01);
            let spaces: Vec<usize> = line.cells.clone().filter(inner).collect();
            let usual = if spaces.len() > 2 { median(spaces.iter().map(|i| long(*i)).collect()).unwrap_or(self.space) } else { 1.2 * self.space };
            let wide: Vec<usize> = spaces.into_iter().filter(|i| long(*i) > 1.7 * usual.max(self.space)).collect();
            wide.into_iter().for_each(|i| self.original[i].wide = true);
        }
        // Numbers and single words below each other are a list, not a very narrow paragraph.
        let words = |l: &Line| self.original[l.cells.clone()].split(Cell::is_space).filter(|w| !w.is_empty()).count();
        let list = self.lines.iter().filter(|l| words(l) < 2).count() * 2 > count;
        self.widen(document, size, list);

        // Which lines go on below.
        let bullet = |l: &Line| {
            let text: String = self.original[l.cells.clone()].iter().take(5).map(|c| c.text.as_str()).collect();
            let word = text.split(' ').next().unwrap_or_default();
            let first = word.chars().next().unwrap_or(' ');
            let marks = "\u{2022}\u{25E6}\u{25AA}\u{2023}\u{00B7}\u{25CF}\u{25A0}\u{F0B7}*-\u{2013}";
            let number = word.len() < 5 && word.ends_with(['.', ')']) && first.is_ascii_digit();
            text.contains(' ') && (word.chars().count() == 1 && marks.contains(first) || number)
        };
        let mut starts = true;
        for i in 0..count.saturating_sub(1) {
            let (line, next) = (&self.lines[i], &self.lines[i + 1]);
            let after = self.lines.get(i + 2);
            let more = next.left - line.left;
            let sided = matches!(self.align, Align::Left | Align::Justified);
            let room = if self.align == Align::Center { 2.0 * self.right.max(line.right) - line.right - line.right } else { self.right - line.right };
            let room = if self.align == Align::Right { line.left - self.left } else { room };
            let fits = room > self.first_word(&next.cells) + (self.space + 0.1) * size;
            let new = if sided && more > 0.5 * size {
                // Either the first line of the next paragraph, or an item of a list goes on below itself.
                match after {
                    Some(a) if near(a.left, next.left, 0.3) && starts => bullet(next),
                    Some(_) => true,
                    None => !(starts && bullet(line)),
                }
            } else if sided && more < -0.5 * size {
                !starts
            } else {
                bullet(next) && (starts || near(line.left, next.left, 0.3))
            };
            let ends = !self.wraps || list || new || fits;
            self.lines[i].ends = ends;
            starts = ends;
        }
        // Where lines after the first one begin.
        let mut from = 0;
        for i in 0..count {
            if self.lines[i].ends || i + 1 == count {
                let next = if i > from { self.lines[from + 1].left } else { self.lines[from].left };
                // A paragraph of one line begins further in than what is around it.
                let next = if i == from && count > 1 && !bullet(&self.lines[from]) { next.min(self.left.max(next - 4.0 * size)) } else { next };
                self.lines[from..=i].iter_mut().for_each(|l| l.next_left = next);
                from = i + 1;
            }
        }
    }

    /// How far lines can reach: as far as others that begin at the same place, if nothing is in the way.
    fn widen(&mut self, document: &Document, size: f32, list: bool) {
        let local = |r: [f32; 4]| bounds(corners(r).map(|p| apply(self.back, p)));
        let own = [self.left, self.lines[0].y - size, self.right, self.lines[self.lines.len() - 1].y + 0.3 * size];
        let rects: Vec<[f32; 4]> = self.items.list.iter().filter(|i| i.kind != ItemKind::Shape).map(|i| local(i.rect)).collect();
        let is_free = |to: f32| !rects.iter().any(|r| r[1] < own[3] && r[3] > own[1] && r[0] > own[2] - 0.1 * size && r[0] < to);
        // The longest cell of a table would say nothing.
        let texts = self.items.list.iter().filter(|i| i.kind == ItemKind::Text && i.lines.len() > 1).map(|i| local(i.rect));
        let (w, h) = document.page_size(self.page);
        let page = local([0.0, 0.0, w, h]);
        let edge = page[2] - (self.left - page[0]).clamp(9.0, 36.0);
        if matches!(self.align, Align::Left) {
            let wider = texts.filter(|r| (r[0] - self.left).abs() < 0.15 * size && r[2] > self.right && r[2] <= page[2]).map(|r| r[2]);
            let wider = wider.fold(self.right, f32::max);
            if wider > self.right + 0.5 * size && is_free(wider) {
                self.right = wider;
            } else if self.lines.len() == 1 || list {
                self.right = self.right.max(edge);
            }
        }
    }

    /// Which codes the page uses for which letters.
    fn learn(&mut self) {
        for step in &self.items.steps {
            let StepKind::Show { glyphs, look: Some(look), .. } = &step.kind else { continue };
            for shown in &self.items.shown[glyphs.clone()] {
                let Some(text) = self.items.chars.get(shown.char).map(|c| c.text.as_str()) else { continue };
                let mut chars = text.chars();
                if let (Some(c), None) = (chars.next(), chars.next())
                    && c != '\u{FFFD}'
                {
                    self.used.entry((look.font.number, c)).or_insert_with(|| shown.bytes[..shown.count as usize].to_vec());
                }
            }
        }
    }

    /// Finds the hyphens that are only there because a line ends: the document has the same word without one.
    fn find_divided(&mut self, document: &Document) {
        if std::mem::replace(&mut self.divided, true) {
            return;
        }
        let is_letter = |c: &&Cell| c.text.chars().all(char::is_alphabetic);
        let letters = |cells: &mut dyn Iterator<Item = &Cell>| -> Vec<String> { cells.take_while(is_letter).map(|c| c.text.clone()).collect() };
        let mut found: Vec<(usize, String, String)> = vec![];
        for line in &self.lines {
            let at = line.cells.end - 1;
            let next = self.original.get(at + 1).and_then(|c| c.text.chars().next());
            if self.original[at].text != "-" && self.original[at].text != "\u{2010}" || !next.is_some_and(char::is_lowercase) {
                continue;
            }
            let mut before = letters(&mut self.original[..at].iter().rev());
            before.reverse();
            let after = letters(&mut self.original[at + 1..].iter());
            found.push((at, before.concat().to_lowercase(), after.concat().to_lowercase()));
        }
        if found.is_empty() {
            return;
        }
        // The pages around this one are enough, and quick to read.
        let pages = self.page.saturating_sub(4)..(self.page + 5).min(document.page_count());
        let text: String = pages.map(|p| document.page_text(p)).map(|t| t.slice(0..t.len()).to_lowercase() + " ").collect();
        let words: HashSet<&str> = text.split(|c: char| !c.is_alphabetic() && c != '-').filter(|w| !w.is_empty()).collect();
        for (at, before, after) in found {
            let whole = format!("{before}{after}");
            if before.len() > 1 && words.contains(whole.as_str()) && !words.contains(format!("{before}-{after}").as_str()) {
                self.original[at].divides = true;
            }
        }
        for cell in self.cells.iter_mut().filter(|c| c.id != NEW) {
            cell.divides = self.original[cell.id].divides;
        }
    }

    /// Whether a hyphen is not needed, as its word is on one line now.
    fn is_joined(&self, i: usize, row: &Row) -> bool {
        self.cells[i].divides && i + 1 < row.cells.end
    }

    fn find_doubles(&mut self) {
        let ours: HashSet<usize> = self.original.iter().filter(|c| c.ink != Ink::None).map(|c| c.step).collect();
        let codes = |glyphs: Range<usize>| self.items.shown[glyphs].iter().map(|g| (g.bytes, g.count));
        for (i, _) in self.items.steps.iter().enumerate().filter(|(i, _)| !ours.contains(i)) {
            let Some((ctm, tm, glyphs, look)) = show(&self.items, i) else { continue };
            let at = apply(self.back, apply(ctm.pre_concat(tm), (0.0, 0.0)));
            let near = ours.iter().find_map(|s| {
                let (c, t, g, l) = show(&self.items, *s)?;
                let p = apply(self.back, apply(c.pre_concat(t), (0.0, 0.0)));
                let size = direction(c, t, l)?.2;
                let by = (at.0 - p.0, at.1 - p.1);
                let same = g.len() == glyphs.len() && l.font.number == look.font.number && l.size == look.size;
                (by.0.abs().max(by.1.abs()) < 0.15 * size && same && codes(g).eq(codes(glyphs.clone()))).then_some((i, *s, by))
            });
            self.doubles.extend(near);
        }
    }

    // What it says

    pub fn text(&self) -> &str {
        &self.text
    }

    /// How it is set, for looking into problems.
    #[doc(hidden)]
    pub fn describe(&self) -> String {
        let mut out = format!(
            "{:?} from {:.1} to {:.1}, lines {:.1} apart, spaces {:.2}{}{}, {} doubles, {} marks\n",
            self.align,
            self.left,
            self.right,
            self.pitch,
            self.space,
            if self.gaps { " as gaps" } else { "" },
            if self.wraps { "" } else { ", only a line" },
            self.doubles.len(),
            self.held.len()
        );
        for row in &self.rows {
            let text: String = self.cells[row.cells.clone()].iter().map(|c| c.text.as_str()).collect();
            let _ = writeln!(out, "{:7.1} {:7.1} {:7.1} {:5.1} {text:?}", row.left, row.right, row.y, row.size);
        }
        out
    }

    pub fn is_changed(&self) -> bool {
        if self.sized {
            return true;
        }
        // A space at the end that is only a gap does not show, nor does it get into the file.
        let blank = |c: &Cell| c.id == NEW && c.is_space() && c.ink == Ink::None;
        let count = self.cells.iter().rposition(|c| !blank(c)).map_or(0, |i| i + 1);
        count != self.original.len() || self.cells[..count].iter().enumerate().any(|(i, c)| c.id != i || !c.is_plain())
    }

    /// How far to the right its lines can go, if somebody chose that.
    pub fn reach(&self) -> Option<f32> {
        self.sized.then_some(self.right)
    }

    /// Makes it as wide as this, with the breaks between its lines where they fall then.
    pub fn set_reach(&mut self, document: &Document, right: f32) {
        let least = self.left + 2.0 * self.lines.iter().map(|l| l.size).fold(1.0, f32::max);
        self.find_divided(document);
        (self.right, self.wraps, self.sized) = (right.max(least), true, true);
        self.lay_out();
    }

    /// Letters that look different, as the font in the file lacks them and only a similar one has them.
    pub fn borrowed(&self) -> &[char] {
        &self.borrowed
    }

    /// Letters that no font has.
    pub fn lacking(&self) -> &[char] {
        &self.lacking
    }

    fn show_original(&mut self) {
        self.cells = self.original.clone();
        self.text = self.was.clone();
        self.places = self.cells.iter().map(|c| c.x).collect();
        self.rows = self.lines.iter().map(|l| Row { cells: l.cells.clone(), y: l.y, left: l.left, right: l.right, size: l.size }).collect();
    }

    /// What it says and how that looks, to go back to.
    pub fn state(&self) -> PassageState {
        PassageState { text: self.text.clone(), cells: self.cells.clone(), last: self.last.clone(), reach: (self.right, self.wraps, self.sized) }
    }

    /// Goes back to a state that this passage had before.
    pub fn restore(&mut self, state: PassageState) {
        (self.text, self.cells, self.last) = (state.text, state.cells, state.last);
        (self.right, self.wraps, self.sized) = state.reach;
        if self.is_changed() { self.lay_out() } else { self.show_original() }
    }

    /// Takes the text as it is after a change, with the cursor behind that.
    pub fn retype(&mut self, document: &Document, text: &str, cursor: usize) {
        if self.text == text {
            return;
        }
        if text == self.was && !self.sized && self.cells.iter().all(Cell::is_plain) {
            return self.show_original();
        }
        let same = |a: &mut dyn Iterator<Item = (u8, u8)>| a.take_while(|(a, b)| a == b).count();
        let mut end = same(&mut self.text.bytes().rev().zip(text.bytes().rev())).min(text.len() - cursor.min(text.len()));
        while !text.is_char_boundary(text.len() - end) {
            end -= 1;
        }
        let mut start = same(&mut self.text.bytes().zip(text.bytes())).min(self.text.len().min(text.len()) - end);
        while !text.is_char_boundary(start) {
            start -= 1;
        }
        let gone = start..self.text.len() - end;
        let new = &text[start..text.len() - end];

        self.find_divided(document);
        // New letters look like those they replace, or else like what is before them on the line.
        let mut at = 0;
        let spans: Vec<Range<usize>> = self
            .cells
            .iter()
            .map(|c| {
                at += c.text.len();
                at - c.text.len()..at
            })
            .collect();
        let replaced = spans.iter().position(|s| s.start < gone.end && s.end > gone.start).filter(|_| !gone.is_empty());
        let before = spans.iter().rposition(|s| s.end <= gone.start && !s.is_empty()).filter(|i| !self.cells[*i].is_break());
        let after = spans.iter().position(|s| s.start >= gone.end && !s.is_empty()).filter(|i| !self.cells[*i].is_break());
        let any = replaced.or(before).or(after).or(spans.iter().rposition(|s| s.end <= gone.start));
        let like = any.map_or(self.last.clone(), |i| self.cells[i].clone());
        self.last = Cell { id: NEW, ..like.clone() };

        let mut cells: Vec<Cell> = vec![];
        let mut typed = false;
        let old = std::mem::take(&mut self.cells);
        let mut type_new = |this: &mut Self, cells: &mut Vec<Cell>| {
            if !std::mem::replace(&mut typed, true) {
                for c in new.chars() {
                    cells.push(this.cell(document, c, &like));
                }
            }
        };
        for (cell, span) in old.into_iter().zip(spans) {
            let before = span.end <= gone.start && !(span.is_empty() && span.start == gone.start && gone.is_empty());
            if before {
                cells.push(cell);
            } else if span.start >= gone.end {
                type_new(self, &mut cells);
                cells.push(cell);
            } else {
                // Some letters share a glyph, and those that stay need their own now.
                let kept = |range: Range<usize>| cell.text.get(range).unwrap_or_default().to_string();
                let first = kept(0..gone.start.saturating_sub(span.start));
                let rest = if span.end > gone.end { kept(gone.end - span.start..cell.text.len()) } else { String::new() };
                for c in first.chars() {
                    cells.push(self.cell(document, c, &cell));
                }
                if span.end > gone.end || !first.is_empty() {
                    type_new(self, &mut cells);
                }
                for c in rest.chars() {
                    cells.push(self.cell(document, c, &cell));
                }
            }
        }
        type_new(self, &mut cells);
        self.cells = cells;
        self.text = text.into();
        self.lay_out();
    }

    /// A new letter that looks like another one.
    fn cell(&mut self, document: &Document, c: char, like: &Cell) -> Cell {
        let mut cell = Cell { text: c.into(), id: NEW, kern: 0.0, width: 0.0, ink: Ink::None, divides: false, wide: false, ..like.clone() };
        if c == '\n' || c.is_control() && c != '\t' {
            return cell;
        }
        self.ink(document, &mut cell);
        cell
    }

    fn look(&self, step: usize) -> Option<&Arc<Look>> {
        show(&self.items, step).map(|s| s.3)
    }

    /// How much larger a letter is than its operator says.
    fn growth(&self, cell: &Cell) -> f32 {
        let Some((wanted, (ctm, tm, _, look))) = cell.changed.size.zip(show(&self.items, cell.step)) else { return 1.0 };
        direction(ctm, tm, look).map_or(1.0, |d| wanted / d.2)
    }

    fn style(&mut self, document: &Document, step: usize) -> Option<Style> {
        let look = self.look(step)?.clone();
        if let Some(style) = self.styles.get(&look.font.number) {
            return Some(style.clone());
        }
        let fonts = document.file.get(&self.resources, "Font");
        let font = look.name.as_deref().and_then(|n| Some(document.file.get(fonts.dict()?, n))).unwrap_or_default();
        let style = Style::of(&document.file, font.dict().unwrap_or(&Dict::default()));
        self.styles.insert(look.font.number, style.clone());
        Some(style)
    }

    /// Finds how a cell is drawn, and how wide it is.
    fn ink(&mut self, document: &Document, cell: &mut Cell) {
        let Some(look) = self.look(cell.step).cloned() else { return };
        let grown = self.growth(cell);
        if let Some((_, _, size)) = show(&self.items, cell.step).and_then(|(ctm, tm, _, look)| direction(ctm, tm, look)) {
            cell.size = size * grown;
        }
        let Some(style) = self.style(document, cell.step) else { return };
        let (bold, italic) = (cell.changed.bold.unwrap_or(style.bold), cell.changed.italic.unwrap_or(style.italic));
        let own = (bold, italic) == (style.bold, style.italic);
        let set = |this: &Self, cell: &mut Cell, ink: Ink, wide: f32, ratio: f32| {
            cell.ink = ink;
            cell.width = this.width(cell, wide, ratio);
        };
        if cell.id != NEW && own {
            // As it was in the file.
            let old = &self.original[cell.id];
            cell.ink = old.ink.clone();
            cell.width = if grown == 1.0 { old.width } else { old.width * grown };
            return;
        }
        let mut chars = cell.text.chars();
        let (Some(c), None) = (chars.next().map(|c| if c == '\t' { ' ' } else { c }), chars.next()) else {
            // Letters that share a glyph stay as they are if they can't be told apart.
            return;
        };
        if c == ' ' && (self.gaps || cell.id != NEW && self.original[cell.id].ink == Ink::None) {
            cell.width = self.space * cell.size;
            return;
        }
        if own {
            let draws = |code: &Vec<u8>| {
                let glyph = look.font.glyphs(code);
                let drawn = |g| look.font.type3.is_some() || look.font.outline(g).is_some();
                glyph.first().filter(|g| c.is_whitespace() || drawn(g)).map(|g| g.advance)
            };
            let used = self.used.get(&(look.font.number, c)).cloned();
            if let Some((code, wide)) = used.or_else(|| look.font.encode(c)).and_then(|code| Some((code.clone(), draws(&code)?))) {
                return set(self, cell, Ink::Own(code), wide, 1.0);
            }
        }
        if c == ' ' || c == '\u{A0}' {
            cell.width = self.space * cell.size;
            return;
        }
        if look.name.is_some() {
            let wanted = Style { bold, italic, ..style.clone() };
            for turn in 0.. {
                let Some(other) = self.other(document, &look.font, &wanted, turn, c) else { break };
                if let Some((code, wide)) = self.others[other].encode(c) {
                    let ratio = self.others[other].ratio;
                    if own && !self.others[other].is_of_page() && !self.others[other].alike && !self.borrowed.contains(&c) {
                        self.borrowed.push(c);
                    }
                    return set(self, cell, Ink::Other(other, code), wide, ratio);
                }
            }
            if !self.lacking.contains(&c) {
                self.lacking.push(c);
            }
            let standard = self.known.get(&(look.font.number, bold, italic)).into_iter().flatten().copied();
            let standard: Vec<usize> = standard.collect();
            for other in standard {
                if let Some((code, wide)) = self.others[other].encode('?') {
                    let ratio = self.others[other].ratio;
                    return set(self, cell, Ink::Other(other, code), wide, ratio);
                }
            }
        } else if !self.lacking.contains(&c) {
            self.lacking.push(c);
        }
    }

    /// The fonts to try for a letter, best first: others of the page, the same from the system, a standard one, and any that has it.
    fn other(&mut self, document: &Document, font: &Arc<Font>, wanted: &Style, turn: usize, c: char) -> Option<usize> {
        let key = (font.number, wanted.bold, wanted.italic);
        if !self.known.contains_key(&key) {
            let mut list = vec![];
            let mut found: Vec<StandIn> = vec![];
            for (style, _, other) in self.siblings(document).iter().filter(|s| s.2.number != font.number) {
                if style.family.len() > 1 && (&style.family, style.bold, style.italic) == (&wanted.family, wanted.bold, wanted.italic) {
                    let name = self.name_on_page(document, other);
                    found.extend(name.map(|n| StandIn::on_page(n, other.clone())));
                }
            }
            found.extend(StandIn::installed(wanted));
            found.push(StandIn::standard(&document.file, wanted));
            for mut one in found {
                one.ratio = if one.is_of_page() { font.em() / one.em() } else { self.ratio(font, &one, wanted.class) };
                list.push(self.others.len());
                self.others.push(one);
            }
            self.known.insert(key, list);
        }
        let list = self.known.get(&key)?;
        if let Some(one) = list.get(turn) {
            return Some(*one);
        }
        // Characters beyond Western Europe.
        if turn > list.len() {
            return None;
        }
        let mut any = StandIn::with(c)?;
        any.ratio = self.ratio(font, &any, wanted.class);
        any.encode(c)?;
        self.others.push(any);
        let at = self.others.len() - 1;
        self.known.get_mut(&key)?.push(at);
        Some(at)
    }

    fn siblings(&mut self, document: &Document) -> Vec<(Style, usize, Arc<Font>)> {
        if self.siblings.is_none() {
            // Those that the page draws with are loaded already.
            let mut fonts: Vec<(Style, usize, Arc<Font>)> = vec![];
            for step in 0..self.items.steps.len() {
                let Some(font) = self.look(step).map(|l| l.font.clone()) else { continue };
                if !fonts.iter().any(|f| f.1 == font.number)
                    && let Some(style) = self.style(document, step)
                {
                    fonts.push((style, font.number, font));
                }
            }
            self.siblings = Some(fonts);
        }
        self.siblings.clone().unwrap_or_default()
    }

    fn name_on_page(&self, _: &Document, font: &Arc<Font>) -> Option<Arc<str>> {
        let looks = self.items.steps.iter().filter_map(|s| if let StepKind::Show { look: Some(l), .. } = &s.kind { Some(l) } else { None });
        looks.into_iter().find(|l| l.font.number == font.number && l.name.is_some())?.name.clone()
    }

    /// How much larger the letters of another font have to be to look as high.
    fn ratio(&self, font: &Font, other: &StandIn, class: Class) -> f32 {
        let heights = "xnoeauszHETDNAILB".chars().filter_map(|c| Some(top(font, c)? / other.top(c).filter(|t| *t > 1.0)?));
        let ratio = median(heights.collect()).unwrap_or(1.0);
        if font.type3.is_some() {
            return font.em();
        }
        // All letters of a typewriter have the same width, which says more than their height.
        if class == Class::Mono || !(0.6..1.6).contains(&ratio) || (ratio - 1.0).abs() < 0.04 { 1.0 } else { ratio }
    }

    /// How wide a glyph is here, from thousandths of the text size.
    fn width(&self, cell: &Cell, wide: f32, ratio: f32) -> f32 {
        let Some((ctm, tm, _, look)) = show(&self.items, cell.step) else { return 0.0 };
        let Some((_, unit, _)) = direction(ctm, tm, look) else { return 0.0 };
        let size = look.size * self.growth(cell) * ratio;
        let blank = matches!(&cell.ink, Ink::Own(b) | Ink::Other(_, b) if b[..] == [32]);
        (wide / 1000.0 * size + look.char_space + if blank { look.word_space } else { 0.0 }) * look.scale * unit
    }

    /// Gives a part of the text another look.
    pub fn restyle(&mut self, document: &Document, part: Range<usize>, change: Restyle) {
        let mut at = 0;
        let mut cells = std::mem::take(&mut self.cells);
        for cell in &mut cells {
            let span = at..at + cell.text.len();
            at = span.end;
            if span.start >= part.end || span.end <= part.start {
                continue;
            }
            let base = self.style(document, cell.step);
            match change {
                Restyle::Bold(on) => cell.changed.bold = Some(on).filter(|on| base.as_ref().is_none_or(|b| b.bold != *on)),
                Restyle::Italic(on) => cell.changed.italic = Some(on).filter(|on| base.as_ref().is_none_or(|b| b.italic != *on)),
                Restyle::Size(size) => {
                    cell.changed.size = None;
                    let own = show(&self.items, cell.step).and_then(|(c, t, _, l)| direction(c, t, l)).map_or(0.0, |d| d.2);
                    cell.changed.size = Some(size).filter(|s| (s - own).abs() > 0.005);
                }
                Restyle::Color(color) => cell.changed.color = Some(color),
            }
            if !cell.is_break() {
                self.ink(document, cell);
            }
        }
        self.cells = cells;
        if self.is_changed() { self.lay_out() } else { self.show_original() }
    }

    /// How the letter before a place looks, or the first one of a part.
    pub fn looks(&mut self, document: &Document, part: Range<usize>) -> Option<Looks> {
        let mut at = 0;
        let mut found = None;
        for cell in &self.cells {
            let span = at..at + cell.text.len();
            at = span.end;
            if cell.is_break() || cell.text.is_empty() {
                continue;
            }
            let hit = if part.is_empty() { span.start < part.start || found.is_none() } else { found.is_none() && span.end > part.start };
            if hit {
                found = Some(cell.clone());
            }
        }
        let cell = found.unwrap_or(self.last.clone());
        let style = self.style(document, cell.step)?;
        let color = self.look(cell.step)?.color.map(|c| c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8));
        Some(Looks {
            bold: cell.changed.bold.unwrap_or(style.bold),
            italic: cell.changed.italic.unwrap_or(style.italic),
            size: cell.size,
            color: cell.changed.color.or(color),
        })
    }

    // Laying it out

    /// Whether a cell follows the one before it as in the file.
    fn goes_on(&self, i: usize) -> bool {
        let (a, b) = (&self.cells[i - 1], &self.cells[i]);
        a.id != NEW && b.id == a.id + 1 && a.line == b.line && a.changed.size.is_none()
    }

    /// How far the next cell is from this one if nothing stretches the line.
    fn advance(&self, i: usize) -> f32 {
        let cell = &self.cells[i];
        if cell.is_break() || cell.divides {
            return 0.0;
        }
        let kern = if i + 1 < self.cells.len() && self.goes_on(i + 1) { cell.kern } else { 0.0 };
        if cell.stretches() && (self.align == Align::Justified || cell.id == NEW) {
            return self.space * cell.size;
        }
        cell.width + kern
    }

    /// Whether the word at a cell is one of the file, as it was.
    fn is_old_word(&self, at: usize) -> bool {
        let Some(first) = self.cells.get(at).filter(|c| c.id != NEW) else { return false };
        for i in at.. {
            let id = first.id + i - at;
            let (now, was) = (self.cells.get(i), self.original.get(id));
            let ended = |c: Option<&Cell>| c.is_none_or(|c| c.is_space() || c.is_break());
            if ended(now) || ended(was) {
                return ended(now) && ended(was);
            }
            if now.is_none_or(|c| c.id != id || !c.is_plain()) {
                return false;
            }
        }
        false
    }

    /// How long some cells are without the spaces at their end, with the other spaces as narrow as they may be.
    fn long(&self, cells: Range<usize>, tight: f32) -> f32 {
        let end = cells.clone().rev().find(|i| !self.cells[*i].is_space() && !self.cells[*i].is_break()).map_or(cells.start, |i| i + 1);
        let inner = |i: usize| self.advance(i) * if self.cells[i].stretches() { tight } else { 1.0 };
        (cells.start..end).map(|i| if i + 1 == end { self.cells[i].width } else { inner(i) }).sum()
    }

    /// Where the word that starts at a cell ends.
    fn word_end(&self, at: usize) -> usize {
        let ends = |i: &usize| {
            let cell = &self.cells[*i];
            cell.is_break() || cell.is_space() || self.cells[i - 1].can_break(cell)
        };
        (at + 1..self.cells.len()).find(ends).unwrap_or(self.cells.len())
    }

    /// The end of the row that starts at a cell.
    fn fill(&self, at: usize, room: f32) -> usize {
        let count = self.cells.len();
        let stop = (at..count).find(|i| self.cells[*i].is_break()).map_or(count, |i| i + 1);
        if !self.wraps {
            return stop;
        }
        // Lines of the file can be tighter than what would be chosen here.
        let line = &self.lines[self.cells[at].line];
        let tight = if self.align == Align::Justified {
            let words = &self.original[line.cells.clone()];
            let spaces = words.windows(2).filter(|w| w[0].is_space() && !w[1].is_space()).map(|w| (w[1].x - w[0].x) / (self.space * w[0].size));
            median(spaces.collect()).map_or(0.85, |r| (r * 0.97).clamp(0.5, 0.85))
        } else {
            1.0
        };
        let room = room + 0.03 * self.cells[at].size;
        let mut end = at;
        while end < stop {
            let next = self.next_break(end, stop);
            let seen = self.cells[at..end].iter().any(|c| !c.is_space());
            if seen && self.long(at..next, tight) > room {
                break;
            }
            end = next;
        }
        // A word that is too long by itself is cut.
        if self.long(at..end, tight) > room {
            let mut cut = at + 1;
            while cut + 1 < end && self.long(at..cut + 1, tight) <= room {
                cut += 1;
            }
            return cut;
        }
        // Where the file has its break, that stays unless there is clearly room for more.
        let old = (at + 1..end).find(|i| {
            let (a, b) = (&self.cells[i - 1], &self.cells[*i]);
            b.id != NEW && b.line > 0 && b.id == self.lines[b.line].cells.start && !a.is_break()
        });
        if let Some(old) = old
            && self.align == Align::Justified
            && self.is_old_word(old)
            && self.long(at..self.word_end(old), 1.0) > room
        {
            return old;
        }
        end
    }

    /// The next place where a line could end.
    fn next_break(&self, from: usize, stop: usize) -> usize {
        (from + 1..stop).find(|i| self.cells[i - 1].can_break(&self.cells[*i])).unwrap_or(stop)
    }

    /// The line of the file that starts at a cell, or that comes after the one before.
    fn line_from(&self, at: usize) -> Option<usize> {
        if at == 0 {
            return Some(0);
        }
        if let Some(cell) = self.cells.get(at).filter(|c| c.id != NEW)
            && self.lines[cell.line].cells.start == cell.id
        {
            return Some(cell.line);
        }
        let last = self.cells.get(at - 1).filter(|c| c.id != NEW)?;
        (self.lines[last.line].cells.end == last.id + 1 && last.line + 1 < self.lines.len()).then_some(last.line + 1)
    }

    /// Whether a whole line of the file is at a cell and can stay as it is. Returns its end.
    fn intact(&self, at: usize) -> Option<usize> {
        if self.sized {
            return None;
        }
        let first = self.cells.get(at).filter(|c| c.id != NEW)?;
        let line = &self.lines[first.line];
        let end = at + line.cells.len();
        let same = |(c, id): (&Cell, usize)| c.id == id && c.is_plain();
        if line.cells.start != first.id || end > self.cells.len() || !self.cells[at..end].iter().zip(line.cells.clone()).all(same) {
            return None;
        }
        if self.cells[end - 1].is_break() || end == self.cells.len() || !self.wraps {
            // The last line of all may have got something behind it.
            return (self.cells[end - 1].is_break() || end == self.cells.len()).then_some(end);
        }
        if self.cells[end].is_break() {
            return None;
        }
        let last = self.cells[end - 1].can_break(&self.cells[end]);
        let next = self.word_end(end);
        let fits = self.long(at..next, 1.0) <= self.right - line.left;
        (last && (self.is_old_word(end) || !fits)).then_some(end)
    }

    fn lay_out(&mut self) {
        let count = self.cells.len();
        let mut rows: Vec<Row> = vec![];
        let mut places = vec![0.0; count];
        let mut at = 0;
        let mut paragraph = self.original[0].x;
        loop {
            let line = self.line_from(at);
            let begins = at == 0 || self.cells[at - 1].is_break();
            let beside = self.cells.get(at).or(at.checked_sub(1).and_then(|i| self.cells.get(i))).map_or(0, |c| c.line);
            let left = match line {
                Some(l) => self.original[self.lines[l].cells.start].x,
                None if begins => paragraph,
                None => self.lines[beside].next_left,
            };
            if begins {
                paragraph = left;
            }
            let intact = self.intact(at);
            let end = match intact {
                Some(end) => end,
                None if at >= count => count,
                None => {
                    let room = if matches!(self.align, Align::Center | Align::Right) { self.right - self.left } else { self.right - left };
                    self.fill(at, room)
                }
            };

            let own = self.lines[beside].size;
            let size = self.cells[at..end].iter().filter(|c| !c.is_break()).map(|c| c.size).fold(0.0, f32::max);
            let size = if size > 0.0 { size } else { own };
            let y = match (rows.last(), line) {
                (None, _) => self.lines[0].y,
                (Some(last), Some(l)) if l > 0 && (last.y - self.lines[l - 1].y).abs() < 1e-3 => self.lines[l].y,
                (Some(last), Some(l)) if l > 0 => last.y + self.lines[l].y - self.lines[l - 1].y,
                (Some(last), _) => last.y + self.pitch,
            };
            // Larger letters need more room above them.
            let y = if size > 1.02 * own && self.cells[at..end].iter().any(|c| c.changed.size.is_some()) && !rows.is_empty() {
                y + 1.1 * (size - own)
            } else {
                y
            };

            let (left, right) = if let Some(line) = intact.map(|_| &self.lines[self.cells[at].line]) {
                (at..end).for_each(|i| places[i] = self.cells[i].x);
                (line.left, line.right)
            } else {
                let long = self.long(at..end, 1.0);
                let seen = |c: &Cell| !c.is_space() && !c.is_break();
                let last = (at..end).rev().find(|i| seen(&self.cells[*i])).map_or(at, |i| i + 1);
                let ends = end == count || self.cells[end - 1].is_break();
                let left = match self.align {
                    Align::Center if self.sized => (self.left + self.right - long) / 2.0,
                    Align::Right if self.sized => self.right - long,
                    Align::Center => (self.lines[beside].left + self.lines[beside].right - long) / 2.0,
                    Align::Right => self.lines[beside].right - long,
                    _ => left,
                };
                let spaces: f32 = (at..last).filter(|i| self.cells[*i].stretches()).map(|i| self.advance(i)).sum();
                let more = self.right - left - long;
                let stretches = self.align == Align::Justified && spaces > 0.0 && (!ends || more < 0.0);
                let stretch = if stretches { (1.0 + more / spaces).clamp(0.5, 5.0) } else { 1.0 };
                let mut x = left;
                for i in at..end {
                    places[i] = x;
                    let plain = stretch == 1.0 && i + 1 < end && self.goes_on(i + 1) && self.cells[i].is_plain();
                    x += if plain && !(self.cells[i].stretches() && self.align == Align::Justified) {
                        self.cells[i + 1].x - self.cells[i].x
                    } else if i + 1 == last {
                        self.cells[i].width
                    } else {
                        self.advance(i) * if self.cells[i].stretches() { stretch } else { 1.0 }
                    };
                }
                let right = if last > at { places[last - 1] + self.cells[last - 1].width } else { left };
                (left, right)
            };
            rows.push(Row { cells: at..end, y, left, right, size });
            at = end;
            if at >= count {
                // After a line break at the end there is one more, which is still empty.
                if count > 0 && self.cells[count - 1].is_break() && !rows.last().is_some_and(|r| r.cells.is_empty()) {
                    continue;
                }
                break;
            }
        }
        (self.rows, self.places) = (rows, places);
    }

    // For showing it

    /// Where the characters are, for a cursor.
    pub fn rows(&self) -> Vec<PassageRow> {
        let mut at = 0;
        let mut out = vec![];
        for row in &self.rows {
            let mut places = vec![];
            let mut end = row.left;
            for i in row.cells.clone() {
                let cell = &self.cells[i];
                if cell.is_break() {
                    places.push((at, end));
                    at += 1;
                    continue;
                }
                let count = cell.text.chars().count().max(1) as f32;
                for (n, (byte, _)) in cell.text.char_indices().enumerate() {
                    places.push((at + byte, self.places[i] + if self.is_joined(i, row) { 0.0 } else { cell.width * n as f32 / count }));
                }
                at += cell.text.len();
                end = self.places[i] + if self.is_joined(i, row) { 0.0 } else { cell.width };
            }
            if row.cells.is_empty() || !self.cells[row.cells.end - 1].is_break() {
                places.push((at, end));
            }
            out.push(PassageRow { places, top: row.y - 0.85 * row.size, height: 1.1 * row.size });
        }
        out
    }

    /// Whether it is in a form, which the page draws as one thing. Then it can only be typed in, but not moved or turned by itself.
    pub fn is_in_form(&self) -> bool {
        !self.levels.is_empty()
    }

    /// Which way it runs, in degrees clockwise from left to right.
    pub fn angle(&self) -> f32 {
        self.frame.ky.atan2(self.frame.sx).to_degrees()
    }

    pub fn to_page(&self, p: (f32, f32)) -> (f32, f32) {
        apply(self.frame, p)
    }

    pub fn to_local(&self, p: (f32, f32)) -> (f32, f32) {
        apply(self.back, p)
    }

    /// The part of the page that it covers and covered before.
    pub fn rect(&self) -> [f32; 4] {
        let around = |left: f32, right: f32, y: f32, size: f32| [left - size, y - 1.3 * size - self.raised, right + size, y + 0.6 * size + self.raised];
        let now = self.rows.iter().map(|r| around(r.left, r.right, r.y, r.size));
        let all = now.chain(self.lines.iter().map(|l| around(l.left, l.right, l.y, l.size))).reduce(union).unwrap_or_default();
        bounds(corners(all).map(|p| self.to_page(p)))
    }

    // Highlights

    fn hold_marks(&mut self, document: &Document) {
        if self.frame.sx.abs().max(self.frame.ky.abs()) < 0.9998 {
            return;
        }
        for a in document.annotations(self.page) {
            if !matches!(a.kind, Kind::Mark(_)) || a.locked {
                continue;
            }
            let (mut ours, mut letters, mut around) = (vec![], None, (0.0, 0.0));
            for (i, part) in a.parts.iter().enumerate() {
                let [l, t, r, b] = bounds(corners(*part).map(|p| self.to_local(p)));
                let middle = (t + b) / 2.0;
                let Some(line) = self.lines.iter().find(|n| middle > n.y - 0.9 * n.size && middle < n.y + 0.3 * n.size) else { continue };
                let is_below = |c: &&Cell| !c.is_break() && !c.is_space() && (l..r).contains(&(c.x + c.width / 2.0));
                let below = self.original[line.cells.clone()].iter().filter(is_below);
                for c in below {
                    let (from, to) = letters.unwrap_or((c.id, c.id));
                    letters = Some((from.min(c.id), to.max(c.id)));
                    around = (t - line.y, b - line.y);
                    if ours.last() != Some(&i) {
                        ours.push(i);
                    }
                }
            }
            if let Some(letters) = letters {
                self.held.push(Held { id: a.id, parts: a.parts, ours, letters, around });
            }
        }
    }

    /// Where a highlight is now. None if it stays as it is.
    fn marked(&self, held: &Held) -> Option<Vec<[f32; 4]>> {
        let is_below = |c: &Cell| c.id != NEW && (held.letters.0..=held.letters.1).contains(&c.id) && !c.is_space() && !c.is_break();
        let from = self.cells.iter().position(is_below);
        let to = self.cells.iter().rposition(is_below);
        let mut new = vec![];
        let mut moved = false;
        if let (Some(from), Some(to)) = (from, to) {
            moved |= to - from != held.letters.1 - held.letters.0;
            for row in &self.rows {
                let part = row.cells.start.max(from)..row.cells.end.min(to + 1);
                let mut cells = part.filter(|i| !self.cells[*i].is_break() && !self.cells[*i].is_space());
                let Some(first) = cells.next() else { continue };
                let last = cells.next_back().unwrap_or(first);
                let is_moved = |i: usize| {
                    let c = &self.cells[i];
                    c.id == NEW || (self.places[i] - c.x).abs() > 0.02 || (row.y - self.lines[c.line].y).abs() > 0.02
                };
                moved |= (first..=last).any(is_moved);
                let rect = [self.places[first], row.y + held.around.0, self.places[last] + self.cells[last].width, row.y + held.around.1];
                new.push(bounds(corners(rect).map(|p| self.to_page(p))));
            }
        } else {
            moved = true;
        }
        if !moved {
            return None;
        }
        let mut parts = vec![];
        for (i, part) in held.parts.iter().enumerate() {
            if held.ours.first() == Some(&i) {
                parts.append(&mut new);
            }
            if !held.ours.contains(&i) {
                parts.push(*part);
            }
        }
        Some(parts)
    }

    // Writing it

    /// A version of the document that this came from with the text as it is now.
    pub fn written(&mut self, document: &Document) -> Result<Document, Error> {
        let page = document.page(self.page)?;
        let number = page.num.ok_or_else(|| say("the page is stored in a way that can't be changed"))?;
        let mut fonts = document.file.get(&self.resources, "Font").dict().cloned().unwrap_or_default();
        let had = fonts.0.len();
        let mut objects = vec![];
        // What the other fonts are called on this page. Only those in use.
        let mut names: HashMap<usize, Arc<str>> = HashMap::new();
        let wanted: Vec<usize> = self.cells.iter().filter_map(|c| if let Ink::Other(n, _) = c.ink { Some(n) } else { None }).collect();
        for n in wanted {
            if !names.contains_key(&n) {
                let name = self.others[n].add(&document.file, &mut fonts, &mut objects).ok_or_else(|| say("no suitable font is available"))?;
                names.insert(n, name);
            }
        }

        let mut parts = self.parts(&names)?;
        self.drop_spoken(document, &mut parts);
        let mut content = splice(&self.items, parts);
        let mut resources = self.resources.clone();
        let mut changed = fonts.0.len() != had;
        if changed {
            resources.0.insert("Font".into(), Object::Dict(fonts.into()));
        }
        // From the inside out: each form gets a copy for this page.
        for (depth, level) in self.levels.iter().enumerate().rev() {
            let mut dict = level.form.dict.clone();
            for key in ["Filter", "DecodeParms", "Length", "F", "FFilter", "FDecodeParms"] {
                dict.0.remove(key);
            }
            dict.0.insert("Resources".into(), Object::Dict(resources.into()));
            if let Some(frame) = self.wider_frame(document, level) {
                dict.0.insert("BBox".into(), numbers(frame));
            }
            let copy = document.file.fresh_number();
            objects.push((copy, compressed(dict, &content)));
            resources = match depth.checked_sub(1) {
                Some(outer) => self.resources_of(document, outer)?,
                None => page.resources.dict().cloned().unwrap_or_default(),
            };
            let mut all = document.file.get(&resources, "XObject").dict().cloned().unwrap_or_default();
            let name = (1..).map(|n| format!("PfX{n}")).find(|n| !all.has(n)).unwrap_or_default();
            all.0.insert(name.as_str().into(), Object::Ref(copy, 0));
            resources.0.insert("XObject".into(), Object::Dict(all.into()));
            content = splice(&level.items, BTreeMap::from([(level.step, format!("\n/{name} Do").into_bytes())]));
            changed = true;
        }
        let stream = document.file.fresh_number();
        let mut dict = (*page.dict).clone();
        dict.0.insert("Contents".into(), Object::Ref(stream, 0));
        if changed {
            dict.0.insert("Resources".into(), Object::Dict(resources.into()));
        }
        objects.push((stream, compressed(Dict::default(), &content)));
        objects.push((number, Object::Dict(dict.into())));
        let new = document.with(objects);
        self.with_marks(new)
    }

    /// The frame of a form if the text goes past it now, which would cut it off.
    fn wider_frame(&self, document: &Document, level: &Level) -> Option<[f32; 4]> {
        let StepKind::Picture { ctm, .. } = level.items.steps.get(level.step)?.kind else { return None };
        let [a, b, c, d] = document.numbers::<4>(&level.form.dict, "BBox")?;
        let old = [a.min(c), b.min(d), a.max(c), b.max(d)];
        let own = document.numbers::<6>(&level.form.dict, "Matrix");
        let own = own.map_or(Transform::identity(), |m| Transform::from_row(m[0], m[1], m[2], m[3], m[4], m[5]));
        let back = ctm.pre_concat(own).invert()?;
        let within = |r: [f32; 4]| bounds(corners(r).map(|p| apply(back, self.to_page(p))));
        // Only sides that the text did not reach before, as the rest was meant to be cut off.
        let was = self.lines.iter().map(|l| [l.left, l.y - 0.85 * l.size, l.right, l.y + 0.25 * l.size]).reduce(union).map(within)?;
        let now = self.rows.iter().map(|r| [r.left, r.y - 0.85 * r.size, r.right, r.y + 0.25 * r.size]).reduce(union).map(within)?;
        let mut new = old;
        for i in 0..4 {
            let outer = if i < 2 { f32::min } else { f32::max };
            if (outer(now[i], was[i]) - was[i]).abs() > 0.01 {
                new[i] = outer(old[i], now[i] + if i < 2 { -1.0 } else { 1.0 });
            }
        }
        (new != old && new.iter().all(|v| v.is_finite())).then_some(new)
    }

    fn resources_of(&self, document: &Document, depth: usize) -> Result<Dict, Error> {
        for level in self.levels[..=depth].iter().rev() {
            if let Some(own) = document.file.get(&level.form.dict, "Resources").dict() {
                return Ok(own.clone());
            }
        }
        Ok(document.page(self.page)?.resources.dict().cloned().unwrap_or_default())
    }

    fn with_marks(&self, mut new: Document) -> Result<Document, Error> {
        let turn = (self.frame.ky.atan2(self.frame.sx) / std::f32::consts::FRAC_PI_2).round().rem_euclid(4.0) as u8;
        let mut gone = vec![];
        for held in &self.held {
            match self.marked(held) {
                Some(parts) if parts.is_empty() => gone.push(held.id),
                Some(parts) => new = new.remark(self.page, held.id, &parts, turn)?,
                None => {}
            }
        }
        if gone.is_empty() { Ok(new) } else { new.remove_several(self.page, &gone) }
    }

    /// The same text with all of its operators written anew, which has to look the same.
    #[doc(hidden)]
    pub fn written_anew(&mut self, document: &Document) -> Result<Document, Error> {
        self.all_anew = true;
        let new = self.written(document);
        self.all_anew = false;
        new
    }

    /// What operators are replaced with.
    fn parts(&self, names: &HashMap<usize, Arc<str>>) -> Result<BTreeMap<usize, Vec<u8>>, Error> {
        // The cells of each operator, with where they go now.
        let mut now: BTreeMap<usize, Vec<(usize, f32, f32)>> = BTreeMap::new();
        for c in &self.original {
            now.entry(c.step).or_default();
        }
        for row in &self.rows {
            for i in row.cells.clone().filter(|i| self.cells[*i].ink != Ink::None && !self.is_joined(*i, row)) {
                now.entry(self.cells[i].step).or_default().push((i, self.places[i], row.y + self.cells[i].dy));
            }
        }
        let mut before: HashMap<usize, usize> = HashMap::new();
        self.original.iter().filter(|c| c.ink != Ink::None).for_each(|c| *before.entry(c.step).or_default() += 1);
        let mut parts = BTreeMap::new();
        for (step, cells) in now {
            // How far all of it moves, if it is still the same.
            let was = |i: usize| (self.cells[i].x, self.lines[self.cells[i].line].y + self.cells[i].dy);
            let by = cells.first().map(|c| (c.1 - was(c.0).0, c.2 - was(c.0).1));
            let is_same = |c: &(usize, f32, f32)| {
                let (cell, by) = (&self.cells[c.0], by.unwrap_or_default());
                cell.id != NEW && cell.is_plain() && (c.1 - was(c.0).0 - by.0).abs() < 2e-3 && (c.2 - was(c.0).1 - by.1).abs() < 2e-3
            };
            let whole = cells.len() == before.get(&step).copied().unwrap_or(0) && cells.iter().all(is_same);
            let by = by.filter(|_| whole && !self.all_anew);
            if whole && !self.all_anew && by.is_none_or(|b| b.0.abs() < 2e-3 && b.1.abs() < 2e-3) {
                continue;
            }
            parts.insert(step, self.drawn(step, &cells, by, (0.0, 0.0), names)?);
            for (double, _, off) in self.doubles.iter().filter(|d| d.1 == step) {
                parts.insert(*double, self.drawn(*double, &cells, by, *off, names)?);
            }
        }
        Ok(parts)
    }

    /// An operator that draws these cells, and leaves everything after it as it was.
    fn drawn(
        &self,
        step: usize,
        cells: &[(usize, f32, f32)],
        by: Option<(f32, f32)>,
        off: (f32, f32),
        names: &HashMap<usize, Arc<str>>,
    ) -> Result<Vec<u8>, Error> {
        let StepKind::Show { ctm, tm, quoted, line, long, look: Some(look), mode, .. } = &self.items.steps[step].kind else { return Err(refused()) };
        let (_, unit, _) = direction(*ctm, *tm, look).ok_or_else(refused)?;
        let back = ctm.invert().ok_or_else(refused)?;
        let mut out = vec![];
        if let Some((_, Some((word, char)))) = quoted {
            out.extend(format!("\n{word} Tw {char} Tc").bytes());
        }
        // The matrix that puts text at a place of the passage.
        let place = |x: f32, y: f32| {
            let (x, y) = apply(back, self.to_page((x + off.0, y + off.1)));
            write_matrix(Transform { tx: x, ty: y, ..*tm })
        };
        if let Some(by) = by {
            let from = self.to_local(apply(ctm.pre_concat(*tm), (0.0, 0.0)));
            out.extend(format!("\n{} Tm ", place(from.0 + by.0 - off.0, from.1 + by.1 - off.1)).bytes());
            match quoted {
                Some((text, _)) => out.extend(format!("<{}> Tj", hex(text)).bytes()),
                None => out.extend(&self.items.data[self.items.steps[step].start..self.items.steps[step].end]),
            }
        } else {
            self.draw_cells(&mut out, look, *mode, unit, cells, &place, names)?;
        }
        // The line goes on from where it was, also if text follows without a new place.
        out.extend(format!("\n{} Tm", write_matrix(*line)).bytes());
        let places = |s: &&Step| matches!(s.kind, StepKind::Show { .. } | StepKind::Place { .. } | StepKind::Begin | StepKind::End);
        let follows = self.items.steps[step + 1..].iter().find(places);
        if follows.is_some_and(|s| matches!(s.kind, StepKind::Show { quoted: None, .. })) {
            let from = line.invert().map_or(0.0, |t| t.pre_concat(*tm).tx);
            let far = from + long;
            if far != 0.0 {
                out.extend(format!(" [{}] TJ", short(-far * 1000.0 / (look.size * look.scale))).bytes());
            }
        }
        out.push(b'\n');
        Ok(out)
    }

    #[expect(clippy::too_many_arguments)]
    fn draw_cells(
        &self,
        out: &mut Vec<u8>,
        look: &Look,
        mode: i64,
        unit: f32,
        cells: &[(usize, f32, f32)],
        place: &dyn Fn(f32, f32) -> String,
        names: &HashMap<usize, Arc<str>>,
    ) -> Result<(), Error> {
        let own = (None, look.size);
        let mut font: (Option<usize>, f32) = own;
        let mut color: Option<Rgb> = None;
        let mut open = false;
        // Where the next letter would go, and the line it is on.
        let mut next: Option<(f32, f32)> = None;
        let choose = |out: &mut Vec<u8>, font: (Option<usize>, f32)| -> Result<(), Error> {
            let name = match font.0 {
                Some(n) => names.get(&n),
                None => look.name.as_ref(),
            };
            out.push(b'\n');
            crate::save::write_name(out, name.ok_or_else(refused)?);
            out.extend(format!(" {} Tf", short(font.1)).bytes());
            Ok(())
        };
        let shut = |out: &mut Vec<u8>, open: &mut bool| {
            if std::mem::take(open) {
                out.extend(b"] TJ");
            }
        };
        for (i, x, y) in cells {
            let cell = &self.cells[*i];
            let grown = self.growth(cell);
            let (wanted, bytes) = match &cell.ink {
                Ink::Own(bytes) => ((None, look.size * grown), bytes),
                Ink::Other(n, bytes) => ((Some(*n), look.size * grown * self.others[*n].ratio), bytes),
                Ink::None => continue,
            };
            if wanted != font {
                shut(out, &mut open);
                choose(out, wanted)?;
                font = wanted;
            }
            if cell.changed.color != color {
                shut(out, &mut open);
                self.choose_color(out, look, mode, cell.changed.color);
                color = cell.changed.color;
            }
            if next.is_none_or(|n| (n.1 - y).abs() > 1e-3) {
                shut(out, &mut open);
                out.extend(format!("\n{} Tm", place(*x, *y)).bytes());
                next = Some((*x, *y));
            }
            if !open {
                out.extend(b" [");
                open = true;
            }
            if let Some(at) = &mut next {
                // In thousandths of the text size, backwards.
                let gap = (x - at.0) / unit / look.scale / font.1 * -1000.0;
                let rounded = (gap * 1000.0).round() / 1000.0;
                if gap.abs() > 0.02 {
                    out.extend(short(rounded).bytes());
                    at.0 += -rounded / 1000.0 * font.1 * look.scale * unit;
                }
                at.0 += self.natural(cell);
            }
            out.extend(format!("<{}>", hex(bytes)).bytes());
        }
        shut(out, &mut open);
        if font != own {
            choose(out, own)?;
        }
        if color.is_some() {
            self.choose_color(out, look, mode, None);
        }
        Ok(())
    }

    /// How far a viewer goes on after a glyph.
    fn natural(&self, cell: &Cell) -> f32 {
        let Some(look) = self.look(cell.step) else { return 0.0 };
        match &cell.ink {
            Ink::Own(bytes) => self.width(cell, look.font.glyphs(bytes).first().map_or(0.0, |g| g.advance), 1.0),
            _ => cell.width,
        }
    }

    /// Another colour, or the one before again.
    fn choose_color(&self, out: &mut Vec<u8>, look: &Look, mode: i64, color: Option<Rgb>) {
        if let Some(color) = color {
            let [r, g, b] = fraction(color);
            out.extend(format!("\n{r:.3} {g:.3} {b:.3} rg").bytes());
            if mode == 1 || mode == 2 {
                out.extend(format!(" {r:.3} {g:.3} {b:.3} RG").bytes());
            }
            return;
        }
        for (which, ink) in look.inks.iter().enumerate().take(if mode == 1 || mode == 2 { 2 } else { 1 }) {
            let Some((first, last)) = ink else {
                out.extend(if which == 0 { &b"\n0 g"[..] } else { &b"\n0 G"[..] });
                continue;
            };
            for i in [Some(*first), Some(*last).filter(|l| l != first)].into_iter().flatten() {
                out.push(b'\n');
                out.extend(&self.items.data[self.items.steps[i].start..self.items.steps[i].end]);
            }
        }
    }

    /// Some files say apart from the letters what a part of the text reads. That would be the old text.
    fn drop_spoken(&self, document: &Document, parts: &mut BTreeMap<usize, Vec<u8>>) {
        let mut open: Vec<usize> = vec![];
        let mut found = vec![];
        for (i, step) in self.items.steps.iter().enumerate() {
            match step.op() {
                b"BDC" | b"BMC" => open.push(i),
                b"EMC" => {
                    open.pop();
                }
                _ if parts.contains_key(&i) => found.extend(open.iter().copied()),
                _ => {}
            }
        }
        let named = document.file.get(&self.resources, "Properties");
        for i in found {
            let step = &self.items.steps[i];
            let raw = &self.items.data[step.start..step.end];
            let about = step.name.as_deref().and_then(|n| Some(document.file.get(named.dict()?, n)));
            let speaks = raw.windows(11).any(|w| w == b"/ActualText") || about.is_some_and(|d| d.dict().is_some_and(|d| d.has("ActualText")));
            if speaks {
                parts.insert(i, b"\n/Span BMC".to_vec());
            }
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut hex, b| {
        let _ = write!(hex, "{b:02X}");
        hex
    })
}

/// A number without zeros at its end.
fn short(v: f32) -> String {
    let text = format!("{v:.4}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// The content with some of its operators replaced.
pub(crate) fn splice(items: &Items, parts: BTreeMap<usize, Vec<u8>>) -> Vec<u8> {
    let mut out = Vec::with_capacity(items.data.len() + 1024);
    let mut at = 0;
    for (step, part) in parts {
        let step = &items.steps[step];
        out.extend(&items.data[at..step.start]);
        out.extend(part);
        at = step.end;
    }
    out.extend(&items.data[at..]);
    out
}

/// Operators that only draw spaces, with where these begin and end, and how large they are. Some programs write each space by itself.
fn blanks(items: &Items, back: Transform, along: (f32, f32)) -> Vec<(usize, (f32, f32), f32, f32)> {
    let mut out = vec![];
    for (i, step) in items.steps.iter().enumerate() {
        let StepKind::Show { chars, long, mode: 0..=2, .. } = &step.kind else { continue };
        let text = items.chars.get(chars.clone()).unwrap_or_default();
        if text.is_empty() || !text.iter().all(|c| c.text.trim().is_empty()) {
            continue;
        }
        let Some((ctm, tm, _, look)) = show(items, i) else { continue };
        let Some((way, unit, size)) = direction(ctm, tm, look) else { continue };
        if way.0 * along.0 + way.1 * along.1 > 0.9998 && !look.font.is_vertical() {
            let from = apply(back, apply(ctm.pre_concat(tm), (0.0, 0.0)));
            out.push((i, from, from.0 + long * unit, size));
        }
    }
    out
}

/// The operators of a line together with those that only draw spaces on it.
fn with_blanks(items: &Items, steps: &[usize], blanks: &[(usize, (f32, f32), f32, f32)], back: Transform) -> Vec<usize> {
    let mut steps = steps.to_vec();
    let places: Vec<(f32, f32, f32)> = steps
        .iter()
        .filter_map(|s| {
            let (ctm, tm, _, look) = show(items, *s)?;
            let StepKind::Show { long, .. } = items.steps[*s].kind else { return None };
            let from = apply(back, apply(ctm.pre_concat(tm), (0.0, 0.0)));
            Some((from.0, from.0 + long * direction(ctm, tm, look)?.1, from.1))
        })
        .collect();
    for (i, from, to, size) in blanks {
        // Right after or right before something of the line.
        let beside = |p: &(f32, f32, f32)| (p.2 - from.1).abs() < 0.3 * size && ((from.0 - p.1).abs() < 0.5 * size || (p.0 - to).abs() < 0.5 * size);
        if places.iter().any(beside) {
            let at = steps.iter().position(|s| s > i).unwrap_or(steps.len());
            steps.insert(at, *i);
        }
    }
    steps
}

/// The glyphs of a line, from left to right.
fn letters(items: &Items, steps: &[usize], back: Transform, along: (f32, f32)) -> Result<Vec<Letter>, Error> {
    let mut out: Vec<Letter> = vec![];
    let mut sorted = true;
    for step in steps {
        let StepKind::Show { mode, .. } = &items.steps[*step].kind else { return Err(refused()) };
        let (ctm, tm, glyphs, look) = show(items, *step).ok_or_else(refused)?;
        if *mode > 2 {
            return Err(say("it is used as a clipping path"));
        }
        if look.font.is_vertical() {
            return Err(say("vertical text is not supported yet"));
        }
        let (way, unit, size) = direction(ctm, tm, look).ok_or_else(|| say("mirrored text is not supported"))?;
        if way.0 * along.0 + way.1 * along.1 < 0.9998 {
            return Err(say("text with mixed rotation is not supported"));
        }
        let from = apply(back, apply(ctm.pre_concat(tm), (0.0, 0.0)));
        let before = out.iter().map(|l| l.x + l.width).fold(f32::MIN, f32::max);
        sorted &= from.0 > before - 0.3 * size;
        for shown in &items.shown[glyphs] {
            let text = items.chars.get(shown.char).map(|c| c.text.as_str()).ok_or_else(refused)?;
            let odd = |c: char| c.is_control() || c == '\u{2028}' || c == '\u{2029}';
            let text = text.chars().map(|c| if odd(c) { ' ' } else { c }).collect();
            let bytes = shown.bytes[..shown.count as usize].to_vec();
            out.push(Letter { step: *step, text, bytes, x: from.0 + shown.x * unit, width: shown.wide * unit, y: from.1, size });
        }
    }
    if !sorted {
        out.sort_by(|a, b| a.x.total_cmp(&b.x));
    }
    if out.iter().any(|l| !(l.x + l.y + l.width).is_finite()) {
        return Err(refused());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::annotate::{Mark, New};

    /// Three lines of a paragraph that is 200 points wide, text in a form, and a line with a font that only has some letters.
    const CONTENT: &str = "BT /F 10 Tf 12 TL 20 170 Td [(The first line of a paragraph ) -20 (that goes on)] TJ T*\n\
        (below this and has a third line of text) Tj T*\n\
        (with some more.) Tj ET\n\
        BT /F 10 Tf 1 0 0 1 20 100 Tm (Left ) Tj (of it) Tj 1 0 0 rg (Red) Tj ET\n\
        BT /G 10 Tf 1 0 0 1 20 80 Tm (abc) Tj ET\n\
        q 1 0 0 1 100 20 cm /X Do Q\n\
        BT 3 Tr /F 10 Tf 20 40 Td (unseen) Tj ET";

    fn page(rotate: u16) -> Document {
        let form = "BT /F 10 Tf 0 0 Td (Inside) Tj ET";
        let file = format!(
            "%PDF-1.7\n1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj 2 0 obj <</Type/Pages/Count 1/Kids[3 0 R]>> endobj\n\
             3 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 300 200]/Rotate {rotate}/Contents 4 0 R/Resources 8 0 R>> endobj\n\
             8 0 obj <</Font<</F 5 0 R/G 7 0 R>>/XObject<</X 6 0 R>>>> endobj\n\
             4 0 obj <</Length {}>> stream\n{CONTENT}\nendstream endobj\n\
             5 0 obj <</Type/Font/Subtype/Type1/BaseFont/Helvetica/Encoding/WinAnsiEncoding>> endobj\n\
             7 0 obj <</Type/Font/Subtype/Type1/BaseFont/Times-Roman/Encoding/WinAnsiEncoding/FirstChar 97/LastChar 99/Widths[444 500 444]>> endobj\n\
             6 0 obj <</Type/XObject/Subtype/Form/BBox[0 -5 100 20]/Resources 8 0 R/Length {}>> stream\n{form}\nendstream endobj\n\
             trailer <</Root 1 0 R/Size 9>>",
            CONTENT.len(),
            form.len()
        );
        Document::open(file.into_bytes()).unwrap()
    }

    /// The passage that starts with a text, and where that is.
    fn open(document: &Document, text: &str) -> Passage {
        let chars = document.text(0).unwrap();
        let all: String = chars.iter().map(|c| c.text.as_str()).collect();
        let c = &chars[all.find(text).unwrap()];
        let items = Arc::new(document.items(0).unwrap());
        document.passage(0, &items, (c.x + c.width / 2.0, c.y + c.height / 2.0)).unwrap().unwrap()
    }

    /// Types over a part, saves, and returns the text of the page as it is read back.
    fn typed(document: &Document, passage: &mut Passage, old: &str, new: &str) -> (Document, String) {
        let at = passage.text().find(old).unwrap();
        let text = passage.text().replacen(old, new, 1);
        passage.retype(document, &text, at + new.len());
        assert_eq!(passage.text(), text);
        let saved = Document::open(passage.written(document).unwrap().save()).unwrap();
        let text = saved.page_text(0);
        let text = text.slice(0..text.len()).replace(" \n", "\n");
        (saved, text)
    }

    fn place(document: &Document, text: &str) -> (f32, f32) {
        let chars = document.text(0).unwrap();
        let all: String = chars.iter().map(|c| c.text.as_str()).collect();
        let c = &chars[all.find(text).unwrap()];
        (c.x, c.y)
    }

    fn near(a: (f32, f32), b: (f32, f32)) -> bool {
        (a.0 - b.0).abs() < 0.02 && (a.1 - b.1).abs() < 0.02
    }

    #[test]
    fn a_paragraph_reads_as_one() {
        let mut passage = open(&page(0), "below");
        assert_eq!(passage.text(), "The first line of a paragraph that goes on below this and has a third line of text with some more.");
        assert_eq!(passage.rows().len(), 3);
        assert!(!passage.is_changed());
        assert_eq!(passage.looks(&page(0), 0..1).unwrap(), Looks { bold: false, italic: false, size: 10.0, color: Some([0; 3]) });
    }

    #[test]
    fn what_follows_on_the_line_shifts() {
        for rotate in [0, 90, 180, 270] {
            let document = page(rotate);
            let mut passage = open(&document, "Left");
            assert_eq!(passage.text(), "Left of itRed");
            let (new, text) = typed(&document, &mut passage, "Left", "Leftmost");
            assert!(text.contains("Leftmost of itRed") || rotate != 0, "{text}");
            // The letters "most" are so wide in Helvetica.
            let wide = (833 + 556 + 500 + 278) as f32 / 100.0;
            let by = [(wide, 0.0), (0.0, wide), (-wide, 0.0), (0.0, -wide)][rotate as usize / 90];
            for part in ["Red", "of it"] {
                let (was, now) = (place(&document, part), place(&new, part));
                assert!(near((was.0 + by.0, was.1 + by.1), now), "{rotate} {part}: {was:?} {now:?}");
            }
            for part in ["The first", "abc", "Inside", "unseen", "with some"] {
                assert!(near(place(&document, part), place(&new, part)), "{rotate} {part}");
            }
        }
    }

    #[test]
    fn long_lines_go_on_below() {
        let document = page(0);
        let mut passage = open(&document, "first");
        let (new, text) = typed(&document, &mut passage, "a paragraph", "a much longer paragraph");
        assert!(text.contains("The first line of a much longer paragraph\nthat goes on below"), "{text}");
        assert!(near(place(&new, "Left"), place(&document, "Left")));
        // And back up again.
        let (_, text) = typed(&document, &mut passage, "a much longer paragraph", "it");
        assert!(text.contains("The first line of it that goes on below"), "{text}");
        let (longer, before) = (passage.state(), passage.rows());
        passage.restyle(&document, 0..3, Restyle::Bold(true));
        passage.retype(&document, "", 0);
        passage.restore(longer);
        assert_eq!(passage.rows(), before);
        // Undoing it by hand leaves nothing behind.
        passage.retype(&document, "The first line of a paragraph that goes on below this and has a third line of text with some more.", 20);
        assert!(!passage.is_changed());
    }

    #[test]
    fn enter_makes_a_line() {
        let document = page(0);
        let mut passage = open(&document, "Left");
        let (new, _) = typed(&document, &mut passage, "of", "\nof");
        let (was, now) = (place(&document, "Left"), place(&new, "of it"));
        assert!((was.0 - now.0).abs() < 0.02 && now.1 > was.1 + 11.0);
        assert_eq!(passage.rows().len(), 2);
        // The cursor can be on an empty line.
        passage.retype(&document, "Left \n", 6);
        assert_eq!(passage.rows()[1].places, [(6, 0.0)]);
        passage.retype(&document, "", 0);
        assert_eq!(passage.rows().len(), 1);
        passage.retype(&document, "New", 3);
        assert!(passage.written(&document).unwrap().page_text(0).find("New").len() == 1);
    }

    #[test]
    fn missing_letters_come_from_a_similar_font() {
        let document = page(0);
        let mut passage = open(&document, "abc");
        let (new, text) = typed(&document, &mut passage, "abc", "abxc");
        assert!(text.contains("abxc"), "{text}");
        assert!(passage.borrowed().is_empty(), "the letters of Times look like the others");
        // As wide as in Times.
        let (was, now) = (place(&document, "cInside"), place(&new, "cInside"));
        assert!(near((was.0 + 5.0, was.1), now), "{was:?} {now:?}");
        let (_, text) = typed(&document, &mut passage, "abxc", "ab\u{3A9}c");
        assert!(text.contains("ab?c"), "{text}");
        assert_eq!(passage.lacking(), ['\u{3A9}']);
    }

    #[test]
    fn forms_get_a_copy() {
        let document = page(0);
        let mut passage = open(&document, "Inside");
        let (new, text) = typed(&document, &mut passage, "Inside", "Insides");
        assert!(text.contains("Insides"), "{text}");
        assert!(near(place(&new, "Inside"), place(&document, "Inside")));
    }

    #[test]
    fn forms_grow_with_their_text() {
        let document = page(0);
        let items = document.items(0).unwrap();
        let inner = document.texts_in_forms(0, &items);
        assert_eq!(inner.iter().map(|i| i.text.as_str()).collect::<Vec<_>>(), ["Inside"]);
        // Its frame ends at 200, and what is past that does not show.
        let mut passage = open(&document, "Inside");
        let (new, _) = typed(&document, &mut passage, "Inside", "Inside of a form goes a zebra");
        let x = place(&new, "zebra").0;
        assert!(x > 200.0, "{x}");
        let ink = |d: &Document| {
            let r = d.render_area(0, 4.0, [x as u32 * 4, 660, 80, 80]).unwrap();
            r.rgba.chunks_exact(4).filter(|p| p[1] < 128).count()
        };
        assert_eq!(ink(&document), 0);
        assert!(ink(&new) > 5);
    }

    #[test]
    fn unseen_text_is_refused() {
        let document = page(0);
        let (x, y) = place(&document, "unseen");
        let items = Arc::new(document.items(0).unwrap());
        assert!(document.passage(0, &items, (x + 3.0, y + 5.0)).is_err());
        assert!(document.passage(0, &items, (290.0, 100.0)).unwrap().is_none());
    }

    #[test]
    fn highlights_follow() {
        let document = page(0);
        let (x, y) = place(&document, "of it");
        let part = [x, y, x + 17.0, y + 10.0];
        let (document, _) = document.annotate(0, New::Mark { mark: Mark::Highlight, parts: &[part], turn: 0, color: [255, 200, 0] }).unwrap();
        let mut passage = open(&document, "Left");
        let (new, _) = typed(&document, &mut passage, "Left", "Leftmost");
        let now = new.annotations(0)[0].parts[0];
        assert!((now[0] - x - 21.67).abs() < 0.1 && (now[1] - part[1]).abs() < 0.1, "{now:?} {part:?}");
        let (new, _) = typed(&document, &mut passage, "of it", "");
        assert!(new.annotations(0).is_empty());
    }

    #[test]
    fn looks_change_for_a_part() {
        let document = page(0);
        let mut passage = open(&document, "Left");
        passage.restyle(&document, 0..4, Restyle::Bold(true));
        passage.restyle(&document, 5..7, Restyle::Color([0, 0, 255]));
        passage.restyle(&document, 5..7, Restyle::Size(20.0));
        assert_eq!(passage.looks(&document, 0..4).map(|l| (l.bold, l.size)), Some((true, 10.0)));
        assert_eq!(passage.looks(&document, 5..7).map(|l| (l.bold, l.size, l.color)), Some((false, 20.0, Some([0, 0, 255]))));
        let new = Document::open(passage.written(&document).unwrap().save()).unwrap();
        let mut again = open(&new, "Left");
        assert_eq!(again.text(), "Left of itRed", "{}", String::from_utf8_lossy(&new.items(0).unwrap().data));
        assert_eq!(again.looks(&new, 0..4).map(|l| l.bold), Some(true));
        assert_eq!(again.looks(&new, 5..7).and_then(|l| l.color), Some([0, 0, 255]));
        assert_eq!(again.looks(&new, 10..13).and_then(|l| l.color), Some([255, 0, 0]));
        passage.restyle(&document, 0..4, Restyle::Bold(false));
        assert!(passage.is_changed());
    }

    #[test]
    fn a_paragraph_gets_another_width() {
        for rotate in [0, 90] {
            let document = page(rotate);
            let mut passage = open(&document, "below");
            let (old, was, words) = (passage.state(), passage.rect(), passage.text().to_string());
            passage.set_reach(&document, 90.0);
            assert!(passage.is_changed() && passage.rows().len() > 3 && passage.text() == words);
            assert!(passage.rows().iter().all(|r| r.places.last().unwrap().1 < 95.0));
            let saved = Document::open(passage.written(&document).unwrap().save()).unwrap();
            let text = saved.page_text(0);
            let text = text.slice(0..text.len()).split_whitespace().collect::<Vec<_>>().join(" ");
            assert!(text.contains(&words), "{text}");
            // Typing keeps the width, and wider makes fewer lines.
            passage.retype(&document, &format!("{words} More"), words.len() + 5);
            assert_eq!(passage.reach(), Some(90.0));
            let narrow = passage.rows().len();
            passage.set_reach(&document, 400.0);
            assert!(passage.rows().len() < narrow);
            passage.restore(old);
            assert!(!passage.is_changed() && passage.rect() == was && passage.reach().is_none());
        }
    }
}
