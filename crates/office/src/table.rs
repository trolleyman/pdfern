//! Tables, for Word and PowerPoint. What is in the cells comes from the caller, as something that has a height.
//!
//! The caller breaks the text of each cell into lines, for which `room` tells the width. `rows` then finds out how high the rows are,
//! and `draw` puts them on a page. For Word, rows can also be split where a page ends.
use crate::text::{Page, fill, stroke};
use crate::theme::Rgb;
use krilla::geom::{PathBuilder, Rect};
use krilla::paint::StrokeDash;

/// What a cell has in it.
pub trait Content: Sized {
    fn height(&self) -> f32;
    /// The height of the first part of it that can stand alone at the end of a page, such as a line.
    fn least(&self) -> f32 {
        self.height()
    }
    /// What fits into a height, and the rest if there is any. What can not be split goes into the rest as a whole.
    fn split(self, _room: f32) -> (Option<Self>, Option<Self>) {
        (None, Some(self))
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Pattern {
    #[default]
    Solid,
    Dashed,
    Dotted,
    Double,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Edge {
    /// Of one line, so that a double one takes three times as much.
    pub width: f32,
    pub color: Rgb,
    pub alpha: f32,
    pub pattern: Pattern,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Anchor {
    #[default]
    Top,
    Middle,
    Bottom,
}

/// The four sides of something, in this order wherever they are a list.
pub const LEFT: usize = 0;
pub const TOP: usize = 1;
pub const RIGHT: usize = 2;
pub const BOTTOM: usize = 3;

#[derive(Clone, Debug)]
pub struct Cell<C> {
    /// The first of its columns.
    pub column: usize,
    /// How many columns and rows it takes, at least one each.
    pub span: usize,
    pub rows: usize,
    pub margins: [f32; 4],
    pub fill: Option<(Rgb, f32)>,
    pub borders: [Option<Edge>; 4],
    pub anchor: Anchor,
    /// Nothing for an empty cell.
    pub content: Option<C>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Height {
    AtLeast(f32),
    Exactly(f32),
}

#[derive(Clone, Debug)]
pub struct Row<C> {
    pub height: Height,
    /// Only those that start in this row. A cell that goes on from the row above is left out.
    pub cells: Vec<Cell<C>>,
    /// Never split between two pages.
    pub whole: bool,
}

/// A row that knows its size.
#[derive(Clone, Debug)]
pub struct Laid<C> {
    pub height: f32,
    pub cells: Vec<LaidCell<C>>,
    pub whole: bool,
    /// What does not fit is not shown, as the height is fixed.
    pub cut: bool,
}

#[derive(Clone, Debug)]
pub struct LaidCell<C> {
    /// From the left of the table.
    pub x: f32,
    pub width: f32,
    /// More than that of the row if the cell takes several rows.
    pub height: f32,
    pub cell: Cell<C>,
}

/// How wide some columns are together. Those that do not exist have no width.
pub fn width(columns: &[f32], column: usize, span: usize) -> f32 {
    columns.iter().skip(column).take(span).sum()
}

/// How wide the text of a cell can be.
pub fn room(columns: &[f32], column: usize, span: usize, margins: &[f32; 4]) -> f32 {
    (width(columns, column, span) - margins[LEFT] - margins[RIGHT]).max(1.0)
}

/// Finds out how high rows are, so that everything fits.
pub fn rows<C: Content>(columns: &[f32], rows: Vec<Row<C>>) -> Vec<Laid<C>> {
    let one = |row: &Row<C>| match row.height {
        Height::Exactly(v) => v.max(0.0),
        Height::AtLeast(v) => row.cells.iter().filter(|c| c.rows <= 1).map(needs).fold(v.max(0.0), f32::max),
    };
    let mut heights: Vec<f32> = rows.iter().map(one).collect();
    // The last row of a cell that takes several grows if the others do not give it enough.
    for (i, row) in rows.iter().enumerate() {
        for cell in row.cells.iter().filter(|c| c.rows > 1) {
            let last = i.saturating_add(cell.rows).min(rows.len()) - 1;
            let missing = needs(cell) - heights[i..=last].iter().sum::<f32>();
            if missing > 0.0 && !matches!(rows[last].height, Height::Exactly(_)) {
                heights[last] += missing;
            }
        }
    }
    let lay = |(i, row): (usize, Row<C>)| {
        let cell = |mut cell: Cell<C>| {
            cell.rows = cell.rows.clamp(1, heights.len() - i);
            let height = heights[i..i + cell.rows].iter().sum();
            LaidCell { x: width(columns, 0, cell.column), width: width(columns, cell.column, cell.span), height, cell }
        };
        let cut = matches!(row.height, Height::Exactly(_));
        Laid { height: heights[i], cells: row.cells.into_iter().map(cell).collect(), whole: row.whole || cut, cut }
    };
    rows.into_iter().enumerate().map(lay).collect()
}

fn needs<C: Content>(cell: &Cell<C>) -> f32 {
    cell.content.as_ref().map_or(0.0, C::height) + cell.margins[TOP] + cell.margins[BOTTOM]
}

impl<C: Content> Laid<C> {
    /// How much room there must be for the row to start on a page.
    pub fn least(&self) -> f32 {
        if self.whole {
            return self.height;
        }
        let one = |c: &LaidCell<C>| c.cell.content.as_ref().map_or(0.0, C::least) + c.cell.margins[TOP] + c.cell.margins[BOTTOM];
        self.cells.iter().map(one).fold(0.0, f32::max).min(self.height)
    }

    /// Splits a row, so that the first part is as high as `room`. Check `least` before, as this does not.
    pub fn split(mut self, room: f32) -> (Laid<C>, Laid<C>) {
        let mut rest = Laid { height: (self.height - room).max(0.0), cells: vec![], whole: false, cut: false };
        rest.take(self.cells.iter_mut().map(|c| c.split(room)).collect());
        self.height = room;
        (self, rest)
    }

    /// For when a page ends between two rows, this one and `below`, with `depth` from the top of this row to that place. What
    /// takes several rows and goes on there is moved to the other row.
    pub fn carry(&mut self, depth: f32, below: &mut Laid<C>) {
        below.take(self.cells.iter_mut().filter(|c| c.height > depth + 0.01).map(|c| c.split(depth)).collect());
    }

    /// Lines are never cut in two, so what is left of cells can need more than the height that was left, and then the row grows.
    fn take(&mut self, cells: Vec<LaidCell<C>>) {
        let more = cells.iter().map(|c| needs(&c.cell) - c.height).fold(0.0, f32::max);
        self.cells.extend(cells);
        if more > 0.0 {
            self.height += more;
            self.cells.iter_mut().for_each(|c| c.height += more);
        }
    }
}

impl<C: Content> LaidCell<C> {
    /// Leaves what fits into a height here, and gives the rest.
    fn split(&mut self, room: f32) -> LaidCell<C> {
        let inner = room - self.cell.margins[TOP] - self.cell.margins[BOTTOM];
        let (first, second) = self.cell.content.take().map_or((None, None), |c| c.split(inner));
        // In the middle of what is left would look odd.
        self.cell.anchor = Anchor::Top;
        let Cell { column, span, rows, margins, fill, borders, anchor, .. } = self.cell;
        let rest = Cell { column, span, rows, margins, fill, borders, anchor, content: second };
        let rest = LaidCell { x: self.x, width: self.width, height: (self.height - room).max(0.0), cell: rest };
        self.cell.content = first;
        self.height = room;
        rest
    }
}

/// Puts rows of one table on a page, each with its top. `paint` puts in the content of a cell, for which it gets the left, the top,
/// the width and the height.
pub fn draw<C: Content>(page: &mut Page, rows: &[(f32, &Laid<C>)], left: f32, paint: &mut dyn FnMut(&mut Page, &C, [f32; 4])) {
    let cells = || rows.iter().flat_map(|(top, row)| row.cells.iter().map(move |c| (*top, row.cut, c)));
    // One after the other, so that no cell covers the text or the borders of the one next to it.
    for (top, _, c) in cells() {
        let area = Rect::from_xywh(left + c.x, top, c.width, c.height).and_then(rect_path);
        if let (Some((color, alpha)), Some(path)) = (c.cell.fill, area) {
            page.surface.set_stroke(None);
            page.surface.set_fill(Some(fill(color, alpha)));
            page.surface.draw_path(&path);
        }
    }
    for (top, cut, c) in cells() {
        let Some(content) = &c.cell.content else { continue };
        let free = c.height - needs(&c.cell);
        let down = match c.cell.anchor {
            Anchor::Top => 0.0,
            Anchor::Middle => free.max(0.0) / 2.0,
            Anchor::Bottom => free.max(0.0),
        };
        let m = &c.cell.margins;
        let area = [left + c.x + m[LEFT], top + m[TOP] + down, c.width - m[LEFT] - m[RIGHT], c.height - m[TOP] - m[BOTTOM]];
        let clip = Rect::from_xywh(left + c.x, top, c.width, c.height).filter(|_| cut && free < -0.5).and_then(rect_path);
        if let Some(clip) = &clip {
            page.surface.push_clip_path(clip, &Default::default());
        }
        paint(page, content, area);
        if clip.is_some() {
            page.surface.pop();
        }
    }
    for (top, _, c) in cells() {
        let (x0, x1, y0, y1) = (left + c.x, left + c.x + c.width, top, top + c.height);
        let sides = [(x0, y0, x0, y1), (x0, y0, x1, y0), (x1, y0, x1, y1), (x0, y1, x1, y1)];
        for (edge, (ax, ay, bx, by)) in c.cell.borders.iter().zip(sides) {
            if let Some(edge) = edge {
                line(page, edge, ax, ay, bx, by);
            }
        }
    }
}

fn rect_path(rect: Rect) -> Option<krilla::geom::Path> {
    let mut path = PathBuilder::new();
    path.push_rect(rect);
    path.finish()
}

/// A border, which goes across or down. It is a bit longer at both ends, so that corners are closed.
pub fn line(page: &mut Page, edge: &Edge, ax: f32, ay: f32, bx: f32, by: f32) {
    let w = edge.width.clamp(0.1, 100.0);
    let across = (by - ay).abs() < (bx - ax).abs();
    let dash = match edge.pattern {
        Pattern::Dashed => Some(StrokeDash { array: vec![w * 4.0, w * 3.0], offset: 0.0 }),
        Pattern::Dotted => Some(StrokeDash { array: vec![w, w * 1.5], offset: 0.0 }),
        _ => None,
    };
    let double = edge.pattern == Pattern::Double;
    let sides: &[f32] = if double { &[-w, w] } else { &[0.0] };
    let more = match edge.pattern {
        Pattern::Solid => w / 2.0,
        Pattern::Double => w * 1.5,
        _ => 0.0,
    };
    for side in sides {
        let mut path = PathBuilder::new();
        if across {
            path.move_to(ax - more, ay + side);
            path.line_to(bx + more, by + side);
        } else {
            path.move_to(ax + side, ay - more);
            path.line_to(bx + side, by + more);
        }
        if let Some(path) = path.finish() {
            page.surface.set_fill(None);
            page.surface.set_stroke(Some(krilla::paint::Stroke { dash: dash.clone(), ..stroke(edge.color, edge.alpha, w) }));
            page.surface.draw_path(&path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lines of ten points.
    #[derive(Clone, Debug, PartialEq)]
    struct Lines(usize);
    impl Content for Lines {
        fn height(&self) -> f32 {
            self.0 as f32 * 10.0
        }
        fn least(&self) -> f32 {
            10.0
        }
        fn split(self, room: f32) -> (Option<Lines>, Option<Lines>) {
            let first = self.0.min((room.max(0.0) / 10.0) as usize);
            let some = |n| (n > 0).then_some(Lines(n));
            (some(first), some(self.0 - first))
        }
    }

    fn cell(column: usize, rows: usize, lines: usize) -> Cell<Lines> {
        let edge = Edge { width: 1.0, color: [0; 3], alpha: 1.0, pattern: Pattern::Solid };
        let (margins, borders) = ([1.0; 4], [Some(edge); 4]);
        Cell { column, span: 1, rows, margins, fill: None, borders, anchor: Anchor::Middle, content: Some(Lines(lines)) }
    }

    fn row(cells: Vec<Cell<Lines>>) -> Row<Lines> {
        Row { height: Height::AtLeast(0.0), cells, whole: false }
    }

    #[test]
    fn rows_grow() {
        let laid = rows(&[50.0, 60.0], vec![row(vec![cell(0, 2, 5), cell(1, 1, 1)]), row(vec![cell(1, 1, 2)])]);
        assert_eq!(laid.iter().map(|r| r.height).collect::<Vec<_>>(), [12.0, 40.0]);
        assert_eq!((laid[0].cells[0].height, laid[0].cells[1].height), (52.0, 12.0));
        assert_eq!((laid[1].cells[0].x, laid[1].cells[0].width), (50.0, 60.0));
        assert_eq!(room(&[50.0, 60.0], 0, 2, &[1.0; 4]), 108.0);
        // More rows and columns than there are.
        let laid = rows(&[50.0], vec![row(vec![cell(7, 9, 1)])]);
        assert_eq!((laid[0].height, laid[0].cells[0].width, laid[0].cells[0].cell.rows), (12.0, 0.0, 1));
    }

    #[test]
    fn rows_split() {
        let all = |r: &Laid<Lines>| r.cells.iter().map(|c| c.cell.content.clone().map_or(0, |l| l.0)).collect::<Vec<_>>();
        let laid = rows(&[50.0, 60.0], vec![row(vec![cell(0, 1, 5), cell(1, 1, 1)])]).remove(0);
        assert_eq!(laid.least(), 12.0);
        let (first, second) = laid.split(25.0);
        assert_eq!((first.height, all(&first)), (25.0, vec![2, 1]));
        assert_eq!((second.height, all(&second)), (32.0, vec![3, 0]));
        assert!(second.cells.iter().all(|c| c.height == 32.0));
        // A cell that takes both rows goes on where the page ends between them.
        let mut laid = rows(&[50.0, 60.0], vec![row(vec![cell(0, 2, 5), cell(1, 1, 1)]), row(vec![cell(1, 1, 2)])]);
        let mut below = laid.remove(1);
        laid[0].carry(12.0, &mut below);
        assert_eq!((all(&laid[0]), laid[0].cells[0].height), (vec![1, 1], 12.0));
        assert_eq!((all(&below), below.height), (vec![2, 4], 42.0));
    }
}
