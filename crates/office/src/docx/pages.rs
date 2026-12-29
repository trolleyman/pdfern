//! Puts pieces on pages: sections, columns, headers and footers, and footnotes at the bottom.
use super::pieces::{Break, Piece, Sheet, Stack, What, draw};
use super::read::{Around, Element, Part, Reader};
use super::styles::length;
use crate::Result;
use crate::numbering::Numeral;
use crate::package::Xml;
use crate::table::{self, Anchor, BOTTOM, Content, Edge, LEFT, RIGHT, TOP};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

/// More than this is not a document but an attack.
const MOST_PAGES: usize = 5000;

/// The room for the short line above footnotes.
const RULE: f32 = 8.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Start {
    Page,
    Continuous,
    Column,
    Even,
    Odd,
}

pub struct Section<'a> {
    start: Start,
    sheet: Sheet,
    /// How far headers and footers are from the edges.
    distance: [f32; 2],
    /// How far each column is from the left margin, and its width.
    pub columns: Vec<[f32; 2]>,
    /// A line between them.
    ruled: bool,
    /// Headers, and footers, for all other pages, the first and the even ones.
    heads: [[Option<&'a Part<'a>>; 3]; 2],
    title: bool,
    anchor: Anchor,
    number: Option<i32>,
    numeral: Numeral,
    borders: [Option<(Edge, f32)>; 4],
    /// Whether these are counted from the edge of the page, and not from the text.
    borders_from_page: bool,
}

impl<'a> Section<'a> {
    /// From a `sectPr`. What it does not say about headers and footers comes from the section before.
    pub fn read(node: Option<Element<'a>>, before: Option<&Section<'a>>, reader: &Reader<'a>, main: &Part<'a>, parts: &'a HashMap<String, Part<'a>>) -> Section<'a> {
        let get = |child: &str, name: &str| length(node?.child(child)?, name);
        let size = ["w", "h"].map(|n| get("pgSz", n));
        // Letter size is what Word falls back to.
        let size = [size[0].unwrap_or(612.0), size[1].unwrap_or(792.0)].map(|v| v.clamp(36.0, 4000.0));
        let margin = |name| get("pgMar", name).unwrap_or(72.0);
        let gutter = get("pgMar", "gutter").unwrap_or(0.0).max(0.0);
        let mut margins = [margin("left").max(0.0) + gutter, margin("top"), margin("right").max(0.0), margin("bottom")];
        // Some room must be left for text, whatever the file says.
        if margins[LEFT] + margins[RIGHT] > size[0] - 18.0 {
            (margins[LEFT], margins[RIGHT]) = (size[0] * 0.1, size[0] * 0.1);
        }
        if margins[TOP].abs() + margins[BOTTOM].abs() > size[1] - 18.0 {
            (margins[TOP], margins[BOTTOM]) = (size[1] * 0.1, size[1] * 0.1);
        }
        let width = size[0] - margins[LEFT] - margins[RIGHT];
        let cols = node.and_then(|n| n.child("cols"));
        let gap = cols.and_then(|c| length(c, "space")).unwrap_or(36.0).max(0.0);
        let count = cols.and_then(|c| c.num("num")).unwrap_or(1.0).clamp(1.0, 45.0) as usize;
        let mut columns = vec![];
        if cols.is_some_and(|c| matches!(c.attr("equalWidth"), Some("0" | "false"))) {
            let mut x = 0.0;
            for col in cols.iter().flat_map(|c| c.all("col")).take(45) {
                let w = length(col, "w").unwrap_or(0.0);
                if w >= 1.0 && x + w <= width + 1.0 {
                    columns.push([x, w]);
                }
                x += w + length(col, "space").unwrap_or(0.0).max(0.0);
            }
        } else {
            let one = (width - gap * (count - 1) as f32) / count as f32;
            if one >= 12.0 {
                columns.extend((0..count).map(|i| [i as f32 * (one + gap), one]));
            }
        }
        if columns.is_empty() {
            columns.push([0.0, width]);
        }
        let mut heads = before.map_or([[None; 3]; 2], |b| b.heads);
        for (which, name) in ["headerReference", "footerReference"].iter().enumerate() {
            for reference in node.iter().flat_map(|n| n.all(name)) {
                let part = reference.attr("id").and_then(|id| parts.get(&main.relations.get(id)?.target));
                let kind = match reference.attr("type") {
                    Some("first") => 1,
                    Some("even") => 2,
                    _ => 0,
                };
                heads[which][kind] = part;
            }
        }
        let borders = node.and_then(|n| n.child("pgBorders"));
        let border = |name: &str| reader.colors.border(borders?, &[name]).flatten();
        let numbers = node.and_then(|n| n.child("pgNumType"));
        Section {
            start: match node.and_then(|n| n.val("type")) {
                Some("continuous") => Start::Continuous,
                Some("nextColumn") => Start::Column,
                Some("evenPage") => Start::Even,
                Some("oddPage") => Start::Odd,
                _ => Start::Page,
            },
            sheet: Sheet { size, margins },
            distance: [get("pgMar", "header").unwrap_or(36.0).max(0.0), get("pgMar", "footer").unwrap_or(36.0).max(0.0)],
            columns,
            ruled: cols.is_some_and(|c| matches!(c.attr("sep"), Some("1" | "true" | "on"))),
            heads,
            title: node.and_then(|n| n.flag("titlePg")) == Some(true),
            anchor: match node.and_then(|n| n.val("vAlign")) {
                Some("center") => Anchor::Middle,
                Some("bottom") => Anchor::Bottom,
                _ => Anchor::Top,
            },
            number: numbers.and_then(|n| n.num("start")).map(|v| v as i32),
            numeral: numbers.and_then(|n| n.attr("fmt")).map(Numeral::word).unwrap_or_default(),
            borders: [border("left"), border("top"), border("right"), border("bottom")],
            borders_from_page: borders.is_some_and(|b| b.attr("offsetFrom") == Some("page")),
        }
    }

    pub fn around(&self, column: usize, part: &'a Part<'a>) -> Around<'a> {
        let [x, width] = self.columns[column % self.columns.len()];
        let left = self.sheet.margins[LEFT] + x;
        Around { part, width, left, sheet: self.sheet, para: Rc::default(), run: Rc::default(), behind: None, body: true, depth: 0, page: None }
    }
}

/// Footnotes at the bottom of a column.
struct Notes {
    x: f32,
    width: f32,
    bottom: f32,
    height: f32,
    stacks: Vec<Stack>,
}

/// A page with everything that is on it.
struct Full {
    section: usize,
    number: i32,
    /// Which of the headers it has: 0 for the usual one, 1 for the first and 2 for even pages.
    kind: usize,
    /// Only there so that the next one has an odd or an even number.
    blank: bool,
    items: Vec<Item>,
    notes: Vec<Notes>,
    /// Lines between columns: from the left, the top and the bottom.
    rules: Vec<[f32; 3]>,
}

struct Item {
    piece: Piece,
    x: f32,
    y: f32,
    width: f32,
}

pub struct Pager<'a> {
    sections: Vec<Section<'a>>,
    pages: Vec<Full>,
    section: usize,
    column: usize,
    /// Where the columns begin, and where they end if there are no notes.
    top: f32,
    bottom: f32,
    y: f32,
    /// How far down the columns before this one go.
    lowest: f32,
    /// Nothing is in this column yet.
    fresh: bool,
    /// The column was begun as the last one was full.
    flowing: bool,
    /// The notes of each column, in those of the page.
    notes: Vec<Option<usize>>,
    /// Notes that did not fit.
    carried: Vec<Stack>,
    /// Areas that no text goes into.
    bands: Vec<[f32; 2]>,
    /// The heights of headers and footers, by section and kind.
    heights: HashMap<(usize, usize), [f32; 2]>,
    /// A higher end of the columns, so that all are about as long.
    level: Option<f32>,
}

fn notes_height(piece: &Piece) -> f32 {
    let own: f32 = piece.notes.iter().map(Content::height).sum();
    let What::Row(row, ..) = &piece.what else { return own };
    own + row.cells.iter().filter_map(|c| c.cell.content.as_ref()).flat_map(|s| &s.0).map(notes_height).sum::<f32>()
}

/// A line without anything in it.
fn is_empty(piece: &Piece) -> bool {
    let What::Line(paragraph, i) = &piece.what else { return false };
    let empty = paragraph.lines.lines.get(*i).is_none_or(|l| l.width == 0.0 && l.objects.is_empty());
    empty && piece.floats.is_empty() && piece.boxed.is_none() && piece.notes.is_empty()
}

impl<'a> Pager<'a> {
    pub fn new() -> Pager<'a> {
        Pager {
            sections: vec![],
            pages: vec![],
            section: 0,
            column: 0,
            top: 0.0,
            bottom: 0.0,
            y: 0.0,
            lowest: 0.0,
            fresh: true,
            flowing: false,
            notes: vec![],
            carried: vec![],
            bands: vec![],
            heights: HashMap::new(),
            level: None,
        }
    }

    pub fn last(&self) -> Option<&Section<'a>> {
        self.sections.last()
    }

    /// Whether there are as many pages as there can be.
    pub fn is_full(&self) -> bool {
        self.pages.len() >= MOST_PAGES
    }

    pub fn begin(&mut self, section: Section<'a>, reader: &mut Reader<'a>) {
        let same = self.last().is_some_and(|l| l.sheet.size == section.sheet.size);
        let start = section.start;
        self.sections.push(section);
        let index = self.sections.len() - 1;
        if !same || !matches!(start, Start::Continuous | Start::Column) || self.pages.is_empty() {
            self.finish_page();
            self.section = index;
            let number = self.sections[index].number.unwrap_or(self.next_number());
            let odd = number.rem_euclid(2) == 1;
            if !self.pages.is_empty() && ((start == Start::Even && odd) || (start == Start::Odd && !odd)) {
                if self.sections[index].number.is_some() {
                    // The number is what it is, whatever comes before it.
                } else {
                    let before = self.next_number();
                    self.pages.push(Full { section: index, number: before, kind: 0, blank: true, items: vec![], notes: vec![], rules: vec![] });
                }
            }
            self.page(reader, true);
            return;
        }
        // The new columns begin below those that are there, and end above the notes that are there.
        self.rule();
        self.section = index;
        self.top = self.lowest.max(self.y);
        let count = self.sections[index].columns.len();
        let [x, width] = self.sections[index].columns[0];
        let left = self.sections[index].sheet.margins[LEFT] + x;
        self.notes = vec![None; count];
        if let Some(page) = self.pages.last() {
            let same = page.notes.iter().position(|n| count == 1 && (n.x, n.width) == (left, width) && page.notes.len() == 1);
            if let Some(i) = same {
                self.notes[0] = Some(i);
            } else {
                self.bottom = page.notes.iter().map(|n| n.bottom - n.height).fold(self.bottom, f32::min);
            }
        }
        (self.column, self.y, self.lowest, self.level) = (0, self.top, self.top, None);
        (self.fresh, self.flowing) = (true, false);
    }

    fn next_number(&self) -> i32 {
        self.pages.last().map_or(1, |p| p.number.saturating_add(1))
    }

    /// Begins a page. `first` is for the first one of a section.
    fn page(&mut self, reader: &mut Reader<'a>, first: bool) {
        let number = self.sections[self.section].number.filter(|_| first).unwrap_or(self.next_number());
        let section = &self.sections[self.section];
        let kind = match () {
            _ if first && section.title => 1,
            _ if reader.settings.even_and_odd && number.rem_euclid(2) == 0 => 2,
            _ => 0,
        };
        let [head, foot] = match self.heights.get(&(self.section, kind)) {
            Some(known) => *known,
            None => {
                let page = ("1".to_string(), "1".to_string());
                let heights = [0, 1].map(|which| self.head(reader, self.section, kind, which, &page).height());
                self.heights.insert((self.section, kind), heights);
                heights
            }
        };
        let section = &self.sections[self.section];
        let (size, margins) = (section.sheet.size, section.sheet.margins);
        // Long headers push the text down, unless the margin is negative, which says that it must not.
        let edge = |margin: f32, distance: f32, height: f32| if margin < 0.0 || height == 0.0 { margin.abs() } else { margin.max(distance + height) };
        self.top = edge(margins[TOP], section.distance[0], head).min(size[1] * 0.8);
        self.bottom = (size[1] - edge(margins[BOTTOM], section.distance[1], foot)).max(self.top + 12.0);
        self.pages.push(Full { section: self.section, number, kind, blank: false, items: vec![], notes: vec![], rules: vec![] });
        self.notes = vec![None; section.columns.len()];
        self.bands.clear();
        (self.column, self.y, self.lowest, self.level) = (0, self.top, self.top, None);
        (self.fresh, self.flowing) = (true, !first);
    }

    /// The pieces of a header (0) or footer (1).
    fn head(&self, reader: &mut Reader<'a>, section: usize, kind: usize, which: usize, page: &(String, String)) -> Stack {
        let section = &self.sections[section];
        let Some(part) = section.heads[which][kind] else { return Stack::default() };
        let sheet = section.sheet;
        let width = sheet.size[0] - sheet.margins[LEFT] - sheet.margins[RIGHT];
        let around = Around { width, left: sheet.margins[LEFT], body: false, page: Some(page.clone()), ..section.around(0, part) };
        let count = reader.lists.count();
        let stack = reader.stack(part.root, &around);
        reader.lists.set_count(count);
        stack
    }

    /// Draws the lines between columns that end now.
    fn rule(&mut self) {
        let Some(section) = self.sections.get(self.section).filter(|s| s.ruled) else { return };
        let bottom = self.lowest.max(self.y);
        let left = section.sheet.margins[LEFT];
        let rules: Vec<_> = section.columns.windows(2).map(|w| [left + (w[0][0] + w[0][1] + w[1][0]) / 2.0, self.top, bottom]).collect();
        if let Some(page) = self.pages.last_mut().filter(|_| bottom > self.top) {
            page.rules.extend(rules);
        }
    }

    fn finish_page(&mut self) {
        self.rule();
        let (Some(section), Some(page)) = (self.sections.get(self.section), self.pages.last_mut()) else { return };
        let part = match section.anchor {
            Anchor::Top => return,
            Anchor::Middle => 0.5,
            Anchor::Bottom => 1.0,
        };
        let down = (self.bottom - self.lowest.max(self.y)).max(0.0) * part;
        page.items.iter_mut().filter(|_| page.section == self.section).for_each(|i| i.y += down);
    }

    /// Goes to the next column, or the next page if there is none.
    fn next(&mut self, reader: &mut Reader<'a>, whole_page: bool, flowing: bool) {
        self.lowest = self.lowest.max(self.y);
        if whole_page || self.column + 1 >= self.sections[self.section].columns.len() {
            self.finish_page();
            self.page(reader, false);
        } else {
            self.column += 1;
            self.y = self.top;
            self.fresh = true;
        }
        self.flowing = flowing;
        if self.is_full() {
            return;
        }
        // What is left of the notes comes first.
        let carried = std::mem::take(&mut self.carried);
        if !carried.is_empty() {
            let count: usize = carried.iter().map(|s| s.0.len()).sum();
            self.add_notes(carried);
            // Only notes fit here. If not even one line of them did, all of them stay, so that this comes to an end.
            if !self.carried.is_empty() {
                if self.carried.iter().map(|s| s.0.len()).sum::<usize>() >= count {
                    let rest = std::mem::take(&mut self.carried);
                    self.force_notes(rest);
                } else {
                    self.next(reader, false, true);
                }
            }
        }
    }

    /// Where the text of this column must end.
    fn limit(&self) -> f32 {
        let notes = self.notes.get(self.column).copied().flatten().and_then(|i| self.pages.last()?.notes.get(i));
        let bottom = notes.map_or(self.bottom, |n| n.bottom - n.height);
        self.level.map_or(bottom, |l| l.min(bottom))
    }

    /// Whether there are notes in this column already, and so also a line above them.
    fn has_notes(&self) -> bool {
        self.notes.get(self.column).copied().flatten().is_some()
    }

    fn add_notes(&mut self, stacks: Vec<Stack>) {
        for stack in stacks {
            if stack.0.is_empty() {
                continue;
            }
            // Those after one that did not fit do not go before it.
            if !self.carried.is_empty() {
                self.carried.push(stack);
                continue;
            }
            let room = self.limit() - self.y - if self.has_notes() { 0.0 } else { RULE };
            if stack.height() <= room + 0.1 {
                self.force_notes(vec![stack]);
                continue;
            }
            let (first, rest) = stack.split(room.max(0.0));
            self.force_notes(first.into_iter().collect());
            self.carried.extend(rest);
        }
    }

    fn force_notes(&mut self, stacks: Vec<Stack>) {
        let section = &self.sections[self.section];
        let [x, width] = section.columns[self.column];
        let x = x + section.sheet.margins[LEFT];
        let Some(page) = self.pages.last_mut() else { return };
        for stack in stacks {
            let index = *self.notes[self.column].get_or_insert_with(|| {
                page.notes.push(Notes { x, width, bottom: self.bottom, height: RULE, stacks: vec![] });
                page.notes.len() - 1
            });
            page.notes[index].height += stack.height();
            page.notes[index].stacks.push(stack);
        }
    }

    /// Puts the pieces of a section on pages. `level` is for columns that end at the same height, as other text comes below them.
    pub fn fill(&mut self, pieces: Vec<Piece>, reader: &mut Reader<'a>, level: bool, last: bool) {
        if level && self.sections[self.section].columns.len() > 1 {
            self.balance(&pieces);
        }
        let mut left: VecDeque<Piece> = pieces.into();
        // How many of the next pieces were found to fit together.
        let mut granted = 0usize;
        // How many belong together but need more than a page, so that each goes where it fits.
        let mut loose = 0usize;
        while let Some(mut piece) = left.pop_front() {
            if self.is_full() {
                return;
            }
            let start = std::mem::take(&mut piece.start);
            let page_is_empty = self.pages.last().is_none_or(|p| p.items.is_empty() && p.notes.is_empty());
            if (start == Break::Page && !page_is_empty) || (start == Break::Column && !(self.fresh && self.column == 0 && page_is_empty)) {
                self.next(reader, start == Break::Page, false);
                granted = 0;
            }
            if self.fresh && self.flowing {
                piece.before = 0.0;
            }
            let from = self.y;
            self.pass_bands(&piece);
            let room = self.limit() - self.y - piece.before + 0.05;
            let rule = if self.has_notes() { 0.0 } else { RULE };
            if granted == 0 {
                // Everything that must stay on one page with this piece.
                let (mut sum, mut notes, mut count) = (0.0, 0.0, 0);
                let mut before = 0.0;
                for next in std::iter::once(&piece).chain(&left) {
                    if count > 0 && next.start != Break::None {
                        break;
                    }
                    sum += if count > 0 { before + next.before } else { 0.0 };
                    let own = notes_height(next);
                    let splits = matches!(&next.what, What::Row(row, ..) if !row.whole) && !next.keep;
                    // A row that can be split only needs room for its first lines.
                    let height = if splits { next.least() } else { next.height };
                    notes += if splits { 0.0 } else { own };
                    sum += height;
                    before = next.after;
                    count += 1;
                    if !next.keep || sum > room || loose > 0 {
                        break;
                    }
                }
                let notes = if notes > 0.0 { notes + rule } else { 0.0 };
                if sum + notes > room {
                    if !self.fresh {
                        // Empty lines at the end are no reason for another page.
                        if last && is_empty(&piece) && left.iter().all(is_empty) {
                            return;
                        }
                        self.y = from;
                        left.push_front(piece);
                        self.repeat(&mut left);
                        self.next(reader, false, true);
                        continue;
                    }
                    if loose == 0 {
                        loose = 1 + std::iter::once(&piece).chain(&left).take_while(|p| p.keep).count();
                    }
                    count = 1;
                }
                granted = count;
            }
            granted -= 1;
            loose = loose.saturating_sub(1);
            let notes = notes_height(&piece);
            let notes = if notes > 0.0 { notes + rule } else { 0.0 };
            if piece.height > room && matches!(piece.what, What::Row(..)) {
                if let What::Row(row, ..) = &mut piece.what {
                    // One that is longer than a page is split all the same, unless its height is fixed.
                    row.whole = row.whole && !(self.fresh && !row.cut);
                }
                // The notes may take the room of some lines, but not of all.
                let height = if piece.least() <= room - notes { room - notes } else { room };
                if piece.least() <= height {
                    let (above, below) = piece.split(height);
                    left.push_front(below);
                    self.put(above);
                    self.repeat(&mut left);
                    self.next(reader, false, true);
                    granted = 0;
                    continue;
                }
                if !self.fresh {
                    left.push_front(piece);
                    self.repeat(&mut left);
                    self.next(reader, false, true);
                    granted = 0;
                    continue;
                }
            }
            self.put(piece);
        }
    }

    /// When a table goes on on another page, its heads come again, and cells that take several rows are split.
    fn repeat(&mut self, left: &mut VecDeque<Piece>) {
        let break_at = self.y;
        let Some(piece) = left.front_mut() else { return };
        if piece.start != Break::None {
            return;
        }
        let What::Row(row, x, heads) = &mut piece.what else { return };
        let (x, heads) = (*x, heads.clone());
        let above = self.pages.last_mut().map(|p| &mut p.items);
        let mut goes_on = false;
        for item in above.into_iter().flat_map(|i| i.iter_mut().rev()) {
            let What::Row(before, bx, others) = &mut item.piece.what else { break };
            if *bx != x || item.y > break_at {
                break;
            }
            goes_on = goes_on || Rc::ptr_eq(others, &heads);
            before.carry(break_at - item.y, row);
        }
        piece.height = row.height;
        // On a page that the table does not reach, there is nothing to repeat.
        if goes_on {
            for head in heads.iter().rev() {
                left.push_front(Piece { keep: true, ..head.clone() });
            }
        }
    }

    /// Moves down below things that no text goes next to.
    fn pass_bands(&mut self, piece: &Piece) {
        for float in piece.floats.iter().filter(|f| f.alone) {
            let section = &self.sections[self.section];
            let [x, width] = section.columns[self.column];
            let [left, top] = float.at(&section.sheet, section.sheet.margins[LEFT] + x, self.y, width);
            let from = section.sheet.margins[LEFT] + x;
            // One in the margin is in nobody's way.
            if left < from + width && left + float.drawing.size[0] > from {
                self.bands.push([top, top + float.drawing.size[1]]);
            }
        }
        for _ in 0..self.bands.len().min(100) {
            let (top, end) = (self.y + piece.before, self.y + piece.before + piece.height);
            let Some(band) = self.bands.iter().find(|b| b[0] < end - 0.1 && b[1] > top + 0.1) else { break };
            // If nothing fits below, one that belongs to this very piece can not move it, or it would never end.
            if band[1] + piece.height > self.limit() && !piece.floats.is_empty() {
                break;
            }
            self.y = band[1] - piece.before;
        }
    }

    fn put(&mut self, mut piece: Piece) {
        let section = &self.sections[self.section];
        let [x, width] = section.columns[self.column];
        let x = section.sheet.margins[LEFT] + x;
        let notes = piece.take_notes();
        let y = self.y + piece.before;
        self.y = y + piece.height;
        // Before the space below, which notes can take.
        if !notes.is_empty() {
            self.add_notes(notes);
        }
        self.y += piece.after;
        if let Some(page) = self.pages.last_mut() {
            page.items.push(Item { piece, x, y, width });
        }
        self.fresh = false;
    }

    /// Finds how long columns must be for the text to fill them alike.
    fn balance(&mut self, pieces: &[Piece]) {
        if self.column > 0 || pieces.iter().any(|p| p.start != Break::None || matches!(p.what, What::Row(..))) {
            return;
        }
        let count = self.sections[self.section].columns.len();
        let needed = |room: f32| {
            let (mut columns, mut y) = (1, 0.0);
            for piece in pieces {
                if y > 0.0 && y + piece.before + piece.height > room {
                    (columns, y) = (columns + 1, 0.0);
                }
                y += if y > 0.0 { piece.before } else { 0.0 } + piece.height + piece.after;
            }
            columns
        };
        let (mut least, mut most) = (0.0, self.limit() - self.top);
        if needed(most) > count {
            return;
        }
        for _ in 0..16 {
            let middle = (least + most) / 2.0;
            if needed(middle) <= count { most = middle } else { least = middle }
        }
        // Lines that stay together may need a little more.
        self.level = Some(self.top + most + 0.5);
    }

    /// Notes that are left at the end.
    pub fn finish_notes(&mut self, reader: &mut Reader<'a>) {
        while !self.carried.is_empty() && !self.is_full() {
            self.next(reader, false, true);
        }
    }

    pub fn draw(mut self, reader: &mut Reader<'a>) -> Result<()> {
        self.finish_page();
        let total = self.pages.len();
        for (i, page) in self.pages.iter().enumerate() {
            for item in &page.items {
                item.piece.find_places(item.y, &mut |name, y| {
                    reader.writer.places.entry(name.to_string()).or_insert((i, y));
                });
            }
        }
        for full in std::mem::take(&mut self.pages) {
            let section = &self.sections[full.section];
            let sheet = section.sheet;
            let numbers = (section.numeral.write(full.number), total.to_string());
            let heads = [0, 1].map(|which| if full.blank { Stack::default() } else { self.head(reader, full.section, full.kind, which, &numbers) });
            reader.writer.page(sheet.size[0], sheet.size[1], |page| {
                let [w, h] = sheet.size;
                let left = sheet.margins[LEFT];
                let width = w - left - sheet.margins[RIGHT];
                heads[0].draw(page, &sheet, left, section.distance[0], width);
                // The footer comes after the text for those who read aloud or copy, unless it has something that goes behind the text.
                let foot = |page: &mut crate::text::Page| heads[1].draw(page, &sheet, left, h - section.distance[1] - heads[1].height(), width);
                let behind = heads[1].0.iter().any(|p| p.floats.iter().any(|f| f.behind));
                if behind {
                    foot(page);
                }
                if !full.blank {
                    section.draw_borders(page);
                }
                for [x, top, bottom] in &full.rules {
                    page.rect(*x, *top, 0.5, bottom - top, [0; 3]);
                }
                for column in full.items.chunk_by(|a, b| (a.x, a.width) == (b.x, b.width)) {
                    let all: Vec<_> = column.iter().map(|i| (&i.piece, i.x, i.y)).collect();
                    draw(page, &sheet, &all, column[0].width);
                }
                for notes in &full.notes {
                    let mut y = notes.bottom - notes.height;
                    page.rect(notes.x, y + RULE / 2.0, notes.width.min(144.0), 0.5, [0; 3]);
                    y += RULE;
                    for stack in &notes.stacks {
                        stack.draw(page, &sheet, notes.x, y, notes.width);
                        y += stack.height();
                    }
                }
                if !behind {
                    foot(page);
                }
            })?;
        }
        Ok(())
    }
}

impl Section<'_> {
    fn draw_borders(&self, page: &mut crate::text::Page) {
        let [w, h] = self.sheet.size;
        let m = self.sheet.margins;
        let (top, bottom) = (m[TOP].abs(), h - m[BOTTOM].abs());
        let gap = |i: usize| self.borders[i].map_or(0.0, |b| b.1);
        let [x0, y0, x1, y1] = if self.borders_from_page {
            [gap(LEFT), gap(TOP), w - gap(RIGHT), h - gap(BOTTOM)]
        } else {
            [m[LEFT] - gap(LEFT), top - gap(TOP), w - m[RIGHT] + gap(RIGHT), bottom + gap(BOTTOM)]
        };
        let sides = [(x0, y0, x0, y1), (x0, y0, x1, y0), (x1, y0, x1, y1), (x0, y1, x1, y1)];
        for (border, (ax, ay, bx, by)) in self.borders.iter().zip(sides) {
            if let Some((edge, _)) = border {
                table::line(page, edge, ax, ay, bx, by);
            }
        }
    }
}
