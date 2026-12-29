//! What pages are made of: lines, rows of tables and pictures, one below the other, and how these are drawn.
use crate::chart::Chart;
use crate::drawing::Shape;
use crate::lines::Lines;
use crate::table::{self, BOTTOM, Content, Edge, LEFT, RIGHT, TOP};
use crate::text::{Laid, Page};
use crate::theme::Rgb;
use krilla::geom::Transform;
use std::collections::VecDeque;
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Break {
    #[default]
    None,
    Column,
    Page,
}

/// Something that is not split between two pages, except for rows of tables.
#[derive(Clone, Default)]
pub struct Piece {
    /// Free space above. It is left out at the top of a page that was begun because the last one was full.
    pub before: f32,
    pub height: f32,
    /// Free space below, which may go over the end of a page.
    pub after: f32,
    /// Stays on the page of the next piece.
    pub keep: bool,
    /// Comes from a paragraph that stays with the next one, which holds a row together with the next row.
    pub next: bool,
    pub start: Break,
    pub what: What,
    pub boxed: Option<Boxed>,
    /// Footnotes that are mentioned here.
    pub notes: Vec<Stack>,
    pub floats: Vec<Float>,
    /// Names of places that links can lead to.
    pub places: Vec<String>,
}

#[derive(Clone, Default)]
pub enum What {
    #[default]
    Nothing,
    /// A line of a paragraph.
    Line(Rc<Paragraph>, usize),
    /// A row, how far right its table is, and the rows that are repeated when the table goes on on another page.
    Row(Box<table::Laid<Stack>>, f32, Rc<Vec<Piece>>),
}

pub struct Paragraph {
    pub lines: Lines,
    /// Pictures among the text.
    pub drawings: Vec<Rc<Drawing>>,
}

/// The background and borders of a paragraph.
#[derive(Clone, Copy, Debug)]
pub struct Boxed {
    pub left: f32,
    pub right: f32,
    pub fill: Option<Rgb>,
    pub edges: [Option<Edge>; 4],
}

/// A picture, a shape or a group of these, with the text in them.
#[derive(Clone, Default)]
pub struct Drawing {
    pub size: [f32; 2],
    pub parts: Vec<Part>,
}

#[derive(Clone)]
pub enum Part {
    Shape(Box<Shape>),
    Chart(Rc<Chart>),
    /// Text with its place and width, turned and moved by the transform.
    Text(Transform, Stack, f32),
    /// Large words behind the text, stretched to a size.
    Mark(Rc<Laid>, Transform),
}

/// Where something is that is not in the text: from which place it is counted, and how far.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Place {
    /// By how much of the free space is before it.
    Aligned(From, f32),
    At(From, f32),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum From {
    Page,
    Margin,
    /// The column, or the paragraph if it is about the height.
    Text,
    /// The margin before and the one after the text.
    Before,
    After,
}

#[derive(Clone)]
pub struct Float {
    pub drawing: Rc<Drawing>,
    pub x: Place,
    pub y: Place,
    pub behind: bool,
    /// Whether no text may be next to it.
    pub alone: bool,
}

/// The page that something is on, as far as it matters for places on it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sheet {
    pub size: [f32; 2],
    /// On the left, top, right and bottom.
    pub margins: [f32; 4],
}

impl Boxed {
    /// Whether another one is only the next part of this one.
    fn goes_on(&self, next: &Boxed) -> bool {
        let sides = |b: &Boxed| (b.left, b.right, b.edges[LEFT], b.edges[RIGHT]);
        sides(self) == sides(next) && self.edges[BOTTOM].is_none() && next.edges[TOP].is_none()
    }
}

impl Place {
    /// Where that is, given the start and the length of the page, its margins, and the start and the length of the text there.
    fn resolve(self, size: f32, page: f32, margins: [f32; 2], text: [f32; 2]) -> f32 {
        let area = |from| match from {
            From::Page => [0.0, page],
            From::Margin => [margins[0], page - margins[0] - margins[1]],
            From::Text => text,
            From::Before => [0.0, margins[0]],
            From::After => [page - margins[1], margins[1]],
        };
        match self {
            Place::Aligned(from, part) => {
                let [start, long] = area(from);
                start + (long - size) * part
            }
            Place::At(from, v) => area(from)[0] + v,
        }
    }
}

impl Float {
    /// The left and the top, for text at a place on a page.
    pub fn at(&self, sheet: &Sheet, x: f32, y: f32, width: f32) -> [f32; 2] {
        let ([w, h], m) = (self.drawing.size, sheet.margins);
        [
            self.x.resolve(w, sheet.size[0], [m[LEFT], m[RIGHT]], [x, width]),
            self.y.resolve(h, sheet.size[1], [m[TOP], m[BOTTOM]], [y, 0.0]),
        ]
    }
}

/// Pieces below each other, such as in a cell.
#[derive(Clone, Default)]
pub struct Stack(pub VecDeque<Piece>);

impl Content for Stack {
    fn height(&self) -> f32 {
        self.0.iter().map(|p| p.before + p.height + p.after).sum()
    }

    fn least(&self) -> f32 {
        let mut sum = 0.0;
        for piece in &self.0 {
            sum += piece.before + piece.least();
            // Only lines of one paragraph, as otherwise a whole table could end up as one.
            if !piece.keep || piece.next {
                break;
            }
            sum += piece.after;
        }
        sum
    }

    fn split(mut self, room: f32) -> (Option<Stack>, Option<Stack>) {
        let (mut first, mut used) = (VecDeque::new(), 0.0);
        while let Some(mut piece) = self.0.pop_front() {
            let left = room - used - piece.before;
            if piece.height <= left + 0.01 {
                used += piece.before + piece.height + piece.after;
                first.push_back(piece);
                continue;
            }
            if piece.least() <= left + 0.01 {
                let (above, below) = piece.split(left);
                first.push_back(above);
                piece = below;
            } else {
                // Lines that belong together go on together, unless nothing is left then.
                let from = first.iter().rposition(|p| !p.keep).map_or(0, |i| i + 1);
                if from > 0 {
                    first.drain(from..).rev().for_each(|p| self.0.push_front(std::mem::replace(&mut piece, p)));
                }
                piece.before = 0.0;
            }
            self.0.push_front(piece);
            break;
        }
        let some = |s: VecDeque<Piece>| (!s.is_empty()).then_some(Stack(s));
        (some(first), some(self.0))
    }
}

impl Piece {
    /// The height of what can not be split.
    pub fn least(&self) -> f32 {
        match &self.what {
            What::Row(row, ..) => row.least(),
            _ => self.height,
        }
    }

    /// Splits a row after a height. All else stays whole and goes first.
    pub fn split(self, room: f32) -> (Piece, Piece) {
        match self.what {
            What::Row(row, x, heads) => {
                let (above, below) = row.split(room);
                let rest = Piece { height: below.height, after: self.after, keep: self.keep, next: self.next, ..Default::default() };
                let rest = Piece { what: What::Row(Box::new(below), x, heads.clone()), ..rest };
                (Piece { height: above.height, after: 0.0, keep: false, what: What::Row(Box::new(above), x, heads), ..self }, rest)
            }
            what => (Piece { what, ..self }, Piece::default()),
        }
    }

    /// All footnotes in it, also those in cells.
    pub fn take_notes(&mut self) -> Vec<Stack> {
        let mut all = std::mem::take(&mut self.notes);
        if let What::Row(row, ..) = &mut self.what {
            let cells = row.cells.iter_mut().filter_map(|c| c.cell.content.as_mut());
            all.extend(cells.flat_map(|s| s.0.iter_mut()).flat_map(Piece::take_notes));
        }
        all
    }

    /// Calls a function with all names of places in it, and how far down these are.
    pub fn find_places(&self, top: f32, found: &mut dyn FnMut(&str, f32)) {
        self.places.iter().for_each(|p| found(p, top));
        if let What::Row(row, ..) = &self.what {
            for piece in row.cells.iter().filter_map(|c| c.cell.content.as_ref()).flat_map(|s| &s.0) {
                piece.find_places(top, found);
            }
        }
    }
}

/// Draws pieces, each with its left and top, where `width` is that of the column. Those next to each other are in order.
pub fn draw(page: &mut Page, sheet: &Sheet, pieces: &[(&Piece, f32, f32)], width: f32) {
    floats(page, sheet, pieces, width, true);
    for (piece, x, y) in pieces {
        if let Some(Boxed { left, right, fill: Some(color), .. }) = piece.boxed {
            // A little more, so that there is no thin line between two of them.
            page.rect(x + left, *y, right - left, piece.height + 0.1, color);
        }
    }
    let mut i = 0;
    while let Some((piece, x, y)) = pieces.get(i) {
        i += 1;
        match &piece.what {
            What::Nothing => {}
            What::Line(paragraph, index) => {
                paragraph.lines.draw_line(page, *index, *x, *y);
                let Some(line) = paragraph.lines.lines.get(*index) else { continue };
                for (object, at) in &line.objects {
                    if let Some(drawing) = paragraph.drawings.get(*object) {
                        drawing.draw(page, sheet, x + at, y + line.baseline - drawing.size[1]);
                    }
                }
            }
            What::Row(row, left, _) => {
                // The rows of a table together, as the borders between them belong to both.
                let mut rows = vec![(*y, row.as_ref())];
                while let Some((Piece { what: What::Row(next, also, _), .. }, nx, ny)) = pieces.get(i) {
                    let last: &(f32, &table::Laid<Stack>) = &rows[rows.len() - 1];
                    if also != left || nx != x || (last.0 + last.1.height - ny).abs() > 0.1 {
                        break;
                    }
                    rows.push((*ny, next));
                    i += 1;
                }
                table::draw(page, &rows, x + left, &mut |page, stack, [x, y, w, _]| stack.draw(page, sheet, x, y, w));
            }
        }
    }
    // The sides of a box as one line, as they would show where they meet.
    let mut boxes: Vec<(Boxed, f32, f32, f32)> = vec![];
    for (piece, x, y) in pieces {
        let Some(boxed) = piece.boxed else { continue };
        let end = y + piece.height;
        match boxes.last_mut() {
            Some((above, ax, _, bottom)) if (*bottom - y).abs() < 0.1 && above.goes_on(&boxed) && *ax == *x => {
                *bottom = end;
                above.edges[BOTTOM] = boxed.edges[BOTTOM];
            }
            _ => boxes.push((boxed, *x, *y, end)),
        }
    }
    for (Boxed { left, right, edges, .. }, x, y0, y1) in boxes {
        let (x0, x1) = (x + left, x + right);
        let sides = [(x0, y0, x0, y1), (x0, y0, x1, y0), (x1, y0, x1, y1), (x0, y1, x1, y1)];
        for (edge, (ax, ay, bx, by)) in edges.iter().zip(sides) {
            if let Some(edge) = edge {
                table::line(page, edge, ax, ay, bx, by);
            }
        }
    }
    floats(page, sheet, pieces, width, false);
}

fn floats(page: &mut Page, sheet: &Sheet, pieces: &[(&Piece, f32, f32)], width: f32, behind: bool) {
    for (piece, x, y) in pieces {
        for float in piece.floats.iter().filter(|f| f.behind == behind) {
            let [left, top] = float.at(sheet, *x, *y, width);
            float.drawing.draw(page, sheet, left, top);
        }
    }
}

impl Stack {
    pub fn draw(&self, page: &mut Page, sheet: &Sheet, x: f32, y: f32, width: f32) {
        let mut top = y;
        let place = |p| {
            let at: &Piece = p;
            let y = top + at.before;
            top = y + at.height + at.after;
            (at, x, y)
        };
        let all: Vec<_> = self.0.iter().map(place).collect();
        draw(page, sheet, &all, width);
    }
}

impl Drawing {
    pub fn draw(&self, page: &mut Page, sheet: &Sheet, x: f32, y: f32) {
        page.surface.push_transform(&Transform::from_translate(x, y));
        for part in &self.parts {
            match part {
                Part::Shape(shape) => shape.draw(page),
                Part::Chart(chart) => chart.draw(page),
                Part::Text(transform, stack, width) => {
                    page.surface.push_transform(transform);
                    stack.draw(page, sheet, 0.0, 0.0, *width);
                    page.surface.pop();
                }
                Part::Mark(laid, transform) => {
                    page.surface.push_transform(transform);
                    page.text(laid, 0.0, 0.0);
                    page.surface.pop();
                }
            }
        }
        page.surface.pop();
    }
}
