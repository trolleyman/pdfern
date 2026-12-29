//! Tables of Word: which style counts for which cell, how wide the columns are, and which borders win.
use super::pieces::{Piece, Stack, What};
use super::read::{Around, Element, Flow, Reader, choose};
use super::styles::{Borders, CellProps, Part, Style, TableProps, Width, length, width};
use crate::package::Xml;
use crate::table::{self, Anchor, BOTTOM, Cell, Edge, Height, LEFT, RIGHT, Row, TOP};
use crate::text::Align;
use std::collections::HashMap;
use std::rc::Rc;

/// Word itself has at most 63 columns.
const MOST_COLUMNS: usize = 256;

/// Which parts of the table style are used.
struct Shown {
    first_row: bool,
    last_row: bool,
    first_column: bool,
    last_column: bool,
    rows: bool,
    columns: bool,
}

impl Shown {
    fn read(look: Option<Element>) -> Shown {
        let bits = look.and_then(|l| l.attr("val")).and_then(|v| u32::from_str_radix(v, 16).ok()).unwrap_or(0x04A0);
        let yes = |name: &str, bit: u32| match look.and_then(|l| l.attr(name)) {
            Some(v) => matches!(v, "1" | "true" | "on"),
            None => bits & bit != 0,
        };
        Shown {
            first_row: yes("firstRow", 0x20),
            last_row: yes("lastRow", 0x40),
            first_column: yes("firstColumn", 0x80),
            last_column: yes("lastColumn", 0x100),
            rows: !yes("noHBand", 0x200),
            columns: !yes("noVBand", 0x400),
        }
    }
}

/// A cell as the file has it.
struct Raw<'a> {
    node: Element<'a>,
    column: usize,
    span: usize,
    /// How many rows it takes.
    rows: usize,
    own: CellProps,
    width: Option<Width>,
}

struct RawRow<'a> {
    node: Element<'a>,
    cells: Vec<Raw<'a>>,
}

/// All about a table that does not depend on what is in the cells.
struct Table<'a> {
    rows: Vec<RawRow<'a>>,
    /// As the file says, which may be wrong or missing.
    grid: Vec<f32>,
    props: TableProps,
    chain: Vec<&'a Style>,
    shown: Shown,
}

fn children<'a>(node: Element<'a>, name: &str, depth: usize, all: &mut Vec<Element<'a>>) {
    for child in node.children().filter(|n| n.is_element()) {
        match child.tag_name().name() {
            n if n == name => all.push(child),
            _ if depth > 20 => {}
            "sdt" => child.child("sdtContent").into_iter().for_each(|c| children(c, name, depth + 1, all)),
            "customXml" | "ins" => children(child, name, depth + 1, all),
            "AlternateContent" => choose(child).into_iter().for_each(|c| children(c, name, depth + 1, all)),
            _ => {}
        }
    }
}

impl<'a> Reader<'a> {
    fn read_table(&self, node: Element<'a>) -> Table<'a> {
        let own = node.child("tblPr");
        let chain = self.styles.chain(own.and_then(|p| p.val("tblStyle")).or(self.styles.usual("table")));
        let mut props = TableProps::default();
        chain.iter().for_each(|s| props.merge(&s.table));
        props.merge(&TableProps::read(own, self.colors));
        let grid = node.child("tblGrid");
        let grid = grid.iter().flat_map(|g| g.all("gridCol")).take(MOST_COLUMNS);
        let grid: Vec<f32> = grid.map(|c| length(c, "w").unwrap_or(0.0).max(0.0)).collect();

        let mut nodes = vec![];
        children(node, "tr", 0, &mut nodes);
        nodes.retain(|r| !r.child("trPr").is_some_and(|p| p.child("del").is_some() || p.flag("hidden") == Some(true)));
        let mut rows: Vec<RawRow> = vec![];
        // The cells that can go on in the next row: the column, and the row and the number of the cell.
        let mut open: Vec<(usize, usize, usize)> = vec![];
        for (i, node) in nodes.into_iter().enumerate() {
            let skip = |name| node.child("trPr").and_then(|p| p.child(name)?.num("val")).unwrap_or(0.0).clamp(0.0, 200.0) as usize;
            let mut column = skip("gridBefore");
            let mut nodes = vec![];
            children(node, "tc", 0, &mut nodes);
            let (mut cells, mut still): (Vec<Raw>, _) = (vec![], vec![]);
            for node in nodes {
                if column >= MOST_COLUMNS {
                    break;
                }
                let own = node.child("tcPr");
                let span = own.and_then(|p| p.child("gridSpan")?.num("val")).unwrap_or(1.0).clamp(1.0, (MOST_COLUMNS - column) as f32) as usize;
                let merge = own.and_then(|p| p.child("vMerge")).map(|m| m.attr("val") == Some("restart"));
                let above = open.iter().find(|o| o.0 == column).copied().filter(|_| merge == Some(false));
                if let Some((_, row, cell)) = above {
                    rows[row].cells[cell].rows = i - row + 1;
                    still.push((column, row, cell));
                } else {
                    if merge.is_some() {
                        still.push((column, i, cells.len()));
                    }
                    let width = width(own.and_then(|p| p.child("tcW")));
                    cells.push(Raw { node, column, span, rows: 1, own: CellProps::read(own, self.colors), width });
                }
                column += span;
            }
            open = still;
            rows.push(RawRow { node, cells });
        }
        Table { rows, grid, props, chain, shown: Shown::read(own.and_then(|p| p.child("tblLook"))) }
    }

    /// How wide the columns are. `room` is the width of what the table is in.
    fn columns(&mut self, table: &Table<'a>, around: &Around<'a>, room: f32) -> Vec<f32> {
        let all = || table.rows.iter().flat_map(|r| &r.cells);
        let count = all().map(|c| c.column + c.span).max().unwrap_or(0);
        let total = match table.props.width {
            Some(Width::Points(v)) => Some(v),
            Some(Width::Part(v)) => Some(room * v),
            _ => None,
        };
        // What the cells say, for those that take one column.
        let mut wanted = vec![0.0f32; count];
        for cell in all().filter(|c| c.span == 1) {
            let v = match cell.width {
                Some(Width::Points(v)) => v,
                Some(Width::Part(v)) => v * total.unwrap_or(room),
                _ => 0.0,
            };
            wanted[cell.column] = wanted[cell.column].max(v);
        }
        let grid: Vec<f32> = (0..count).map(|i| table.grid.get(i).copied().unwrap_or(0.0)).collect();
        let sum = |w: &[f32]| w.iter().sum::<f32>();
        // Word writes the widths that it found into the grid. Other programs often write any numbers there, but right ones into cells.
        let known = wanted.iter().all(|w| *w > 0.0);
        let sound = count > 0 && grid.iter().all(|w| *w > 0.0);
        let near = |a: f32, b: f32| (a - b).abs() < 0.25 * b.max(1.0);
        if sound && (!known || near(sum(&grid), sum(&wanted))) && total.is_none_or(|t| near(sum(&grid), t)) {
            return grid;
        }
        let mut columns = if known {
            wanted
        } else if sound {
            grid
        } else {
            self.fitted(table, around, count, &wanted, total.unwrap_or(room), total.is_some())
        };
        if let Some(total) = total.filter(|_| sum(&columns) > 0.0) {
            let scale = total / sum(&columns);
            columns.iter_mut().for_each(|w| *w *= scale);
        }
        columns
    }

    /// Widths for what is in the cells: as much as it needs, and if that is too much, less for the columns that need most.
    fn fitted(&mut self, table: &Table<'a>, around: &Around<'a>, count: usize, wanted: &[f32], room: f32, fill: bool) -> Vec<f32> {
        // Reading counts lists and notes, which is undone after.
        let state = (self.lists.count(), self.counted, self.ends.len());
        let (mut most, mut least) = (vec![1.0f32; count], vec![1.0f32; count]);
        let inner = Around { body: false, depth: around.depth + 1, ..around.clone() };
        for cell in table.rows.iter().flat_map(|r| &r.cells).filter(|c| c.span == 1) {
            if inner.depth > 6 {
                break;
            }
            let margins = self.margins(table, &cell.own);
            let (a, b) = self.measure(cell.node, &inner);
            let more = margins[LEFT] + margins[RIGHT] + 1.0;
            most[cell.column] = most[cell.column].max(a + more);
            least[cell.column] = least[cell.column].max(b + more);
        }
        self.lists.set_count(state.0);
        self.counted = state.1;
        self.ends.truncate(state.2);
        for i in 0..count {
            if wanted[i] > 0.0 {
                (most[i], least[i]) = (wanted[i], wanted[i]);
            }
        }
        let (all, needed): (f32, f32) = (most.iter().sum(), least.iter().sum());
        if all <= room {
            let scale = if fill { room / all.max(1.0) } else { 1.0 };
            return most.iter().map(|w| w * scale).collect();
        }
        if needed >= room {
            return least.iter().map(|w| w * room / needed.max(1.0)).collect();
        }
        let part = (room - needed) / (all - needed).max(1.0);
        most.iter().zip(&least).map(|(m, l)| l + (m - l) * part).collect()
    }

    fn margins(&self, table: &Table, own: &CellProps) -> [f32; 4] {
        let usual = [5.4, 0.0, 5.4, 0.0];
        std::array::from_fn(|i| own.margins[i].or(table.props.margins[i]).unwrap_or(usual[i]))
    }

    /// How wide a table is as a whole.
    pub fn table_width(&mut self, node: Element<'a>, around: &Around<'a>) -> f32 {
        if around.depth > 6 {
            return 0.0;
        }
        let table = self.read_table(node);
        self.columns(&table, around, around.width).iter().sum()
    }

    pub fn table(&mut self, node: Element<'a>, around: &Around<'a>, flow: &mut Flow) {
        let table = self.read_table(node);
        let columns = self.columns(&table, around, around.width);
        let (count, total) = (table.rows.len(), columns.iter().sum::<f32>());
        if count == 0 || columns.is_empty() {
            return;
        }
        let explicit = self.explicit(&table);
        let mut rows = vec![];
        let mut heads = 0;
        // Whether a row stays with the next one.
        let mut stays = vec![];
        for (i, row) in table.rows.iter().enumerate() {
            let own = row.node.child("trPr");
            let height = own.and_then(|p| p.child("trHeight"));
            let height = match height.map(|h| (h.attr("hRule"), length(h, "val").unwrap_or(0.0).max(0.0))) {
                Some((Some("exact"), v)) => Height::Exactly(v),
                Some((Some("auto"), _)) | None => Height::AtLeast(0.0),
                Some((_, v)) => Height::AtLeast(v),
            };
            if heads == i && own.and_then(|p| p.flag("tblHeader")) == Some(true) {
                heads = i + 1;
            }
            let mut cells = vec![];
            let mut stay = false;
            for raw in &row.cells {
                let parts = parts_for(&table, i, raw, count, columns.len());
                let mut cell = CellProps::default();
                let (mut para, mut run) = (Default::default(), Default::default());
                merge(&mut para, &mut run, &table.chain);
                for style in &table.chain {
                    merge_cell(&mut cell, &style.cell);
                }
                for part in &parts {
                    para.merge(&part.0.para);
                    run.merge(&part.0.run);
                    merge_cell(&mut cell, &part.0.cell);
                }
                merge_cell(&mut cell, &raw.own);
                let margins = self.margins(&table, &cell);
                let shade = cell.shade.or(table.props.shade).flatten();
                let inner = Around {
                    width: table::room(&columns, raw.column, raw.span, &margins),
                    para: Rc::new(para),
                    run: Rc::new(run),
                    behind: shade.or(around.behind),
                    body: false,
                    depth: around.depth + 1,
                    ..around.clone()
                };
                let turned = raw.node.child("tcPr").and_then(|p| p.val("textDirection"));
                let stack = match turned {
                    Some("btLr" | "tbRl" | "tbRlV" | "btLrV" | "rl" | "lr") => {
                        let (Height::AtLeast(v) | Height::Exactly(v)) = height;
                        let length = v - margins[TOP] - margins[BOTTOM];
                        self.turned(raw.node, &inner, length, matches!(turned, Some("btLr" | "btLrV" | "lr")))
                    }
                    _ => self.stack(raw.node, &inner),
                };
                if cells.is_empty() {
                    stay = stack.0.iter().find(|p| !p.keep || p.next).is_some_and(|p| p.next);
                }
                let borders = borders_for(&table, i, raw, &parts, &explicit, count, columns.len());
                let anchor = cell.anchor.unwrap_or(Anchor::Top);
                let fill = shade.map(|c| (c, 1.0));
                let content = (!stack.0.is_empty()).then_some(stack);
                cells.push(Cell { column: raw.column, span: raw.span, rows: raw.rows, margins, fill, borders, anchor, content });
            }
            let whole = own.and_then(|p| p.flag("cantSplit")) == Some(true);
            rows.push(Row { height, cells, whole });
            stays.push(stay);
        }
        let mut laid = table::rows(&columns, rows);
        if table.props.rtl == Some(true) {
            laid.iter_mut().flat_map(|r| &mut r.cells).for_each(|c| {
                c.x = total - c.x - c.width;
                c.cell.borders.swap(LEFT, RIGHT);
            });
        }
        let left = match table.props.align {
            Some(Align::Center) => (around.width - total) / 2.0,
            Some(Align::Right) => around.width - total,
            _ => {
                // Before Word 2013, it was the text in the first cell that was at the indent.
                let margin = table.props.margins[LEFT].unwrap_or(5.4);
                table.props.indent.unwrap_or(0.0) - if self.settings.version < 15.0 && around.depth == 0 { margin } else { 0.0 }
            }
        };
        // If all rows are heads, there is nothing that they could be above of.
        heads = if heads == count { 0 } else { heads };
        let mut above = flow.clear();
        let mut repeated: Vec<Piece> = vec![];
        let none = Rc::new(vec![]);
        let mut shared = none.clone();
        for (i, row) in laid.into_iter().enumerate() {
            if i == heads {
                shared = Rc::new(std::mem::take(&mut repeated));
            }
            let piece = Piece {
                before: std::mem::take(&mut above),
                height: row.height,
                keep: i < heads || (stays[i] && i + 1 < count),
                next: stays[i],
                what: What::Row(Box::new(row), left, if i < heads { none.clone() } else { shared.clone() }),
                ..Default::default()
            };
            if i < heads {
                // The notes in a head are only shown once.
                let mut head = piece.clone();
                head.take_notes();
                (head.before, head.keep) = (0.0, false);
                repeated.push(head);
            }
            flow.push(piece);
        }
    }

    /// Text in a cell that goes up or down, as one drawing.
    fn turned(&mut self, node: Element<'a>, around: &Around<'a>, length: f32, up: bool) -> Stack {
        use super::pieces::{Drawing, Float, From, Part, Place};
        use crate::table::Content;
        use krilla::geom::Transform;
        let long = if length > 10.0 {
            length
        } else {
            // The row must be as high as the text is long.
            let state = (self.lists.count(), self.counted, self.ends.len());
            let long = self.measure(node, around).0.clamp(10.0, 400.0) + 1.0;
            self.lists.set_count(state.0);
            self.counted = state.1;
            self.ends.truncate(state.2);
            long
        };
        let stack = self.stack(node, &Around { width: long, ..around.clone() });
        let thick = stack.height();
        let free = ((around.width - thick) / 2.0).max(0.0);
        let transform = if up { Transform::from_row(0.0, -1.0, 1.0, 0.0, free, long) } else { Transform::from_row(0.0, 1.0, -1.0, 0.0, around.width - free, 0.0) };
        let drawing = Drawing { size: [around.width, long], parts: vec![Part::Text(transform, stack, long)] };
        let at = Place::At(From::Text, 0.0);
        let float = Float { drawing: Rc::new(drawing), x: at, y: at, behind: false, alone: false };
        Stack([Piece { height: long, floats: vec![float], ..Default::default() }].into())
    }

    /// The borders that single cells have of their own, by row and column, as they count more than those of the table, also for the
    /// cell on the other side.
    fn explicit(&self, table: &Table) -> Explicit {
        let mut all = Explicit::new();
        for (i, row) in table.rows.iter().enumerate() {
            for cell in &row.cells {
                let sides = &cell.own.borders.sides;
                let mut set = |row: usize, column: usize, side: usize| {
                    if sides[side].is_some() {
                        all.entry((row, column)).or_default()[side] = sides[side];
                    }
                };
                let (last_row, last_column) = (i + cell.rows - 1, cell.column + cell.span - 1);
                for c in cell.column..=last_column {
                    set(i, c, TOP);
                    set(last_row, c, BOTTOM);
                }
                for row in i..=last_row {
                    set(row, cell.column, LEFT);
                    set(row, last_column, RIGHT);
                }
            }
        }
        all
    }
}

type Explicit = HashMap<(usize, usize), [Option<Option<Edge>>; 4]>;

fn merge(para: &mut super::styles::ParaProps, run: &mut super::styles::RunProps, chain: &[&Style]) {
    for style in chain {
        para.merge(&style.para);
        run.merge(&style.run);
    }
}

fn merge_cell(to: &mut CellProps, over: &CellProps) {
    to.shade = over.shade.or(to.shade);
    to.anchor = over.anchor.or(to.anchor);
    for (to, from) in to.margins.iter_mut().zip(&over.margins) {
        *to = from.or(*to);
    }
}

/// The parts of the table style that count for a cell, the strongest last, each with whether the sides of the cell are also those of
/// the part.
fn parts_for<'t>(table: &Table<'t>, row: usize, cell: &Raw, rows: usize, columns: usize) -> Vec<(&'t Part, [bool; 4])> {
    let shown = &table.shown;
    let (end_row, end) = (row + cell.rows, cell.column + cell.span);
    let first_row = shown.first_row && row == 0;
    let last_row = shown.last_row && end_row == rows && rows > 1;
    let first_column = shown.first_column && cell.column == 0;
    let last_column = shown.last_column && end == columns && columns > 1;
    let (at_left, at_right, at_top, at_bottom) = (cell.column == 0, end == columns, row == 0, end_row == rows);
    let across = |top: bool, bottom: bool| [at_left, top, at_right, bottom];
    let down = |left: bool, right: bool| [left, at_top, right, at_bottom];
    let [high, wide] = table.props.stripes.map(|s| s.unwrap_or(1));
    let mut names: Vec<(&str, [bool; 4])> = vec![("wholeTable", [at_left, at_top, at_right, at_bottom])];
    if shown.columns && !first_column && !last_column {
        let at = cell.column.saturating_sub(shown.first_column as usize);
        let sides = down(at % wide == 0, (at + cell.span) % wide == 0);
        names.push((if at / wide % 2 == 0 { "band1Vert" } else { "band2Vert" }, sides));
    }
    if shown.rows && !first_row && !last_row {
        let at = row.saturating_sub(shown.first_row as usize);
        let sides = across(at % high == 0, (at + cell.rows) % high == 0);
        names.push((if at / high % 2 == 0 { "band1Horz" } else { "band2Horz" }, sides));
    }
    let mut add = |yes: bool, name, sides| {
        if yes {
            names.push((name, sides));
        }
    };
    add(first_column, "firstCol", down(true, true));
    add(last_column, "lastCol", down(true, true));
    add(first_row, "firstRow", across(true, true));
    add(last_row, "lastRow", across(true, true));
    add(first_row && first_column, "nwCell", [true; 4]);
    add(first_row && last_column, "neCell", [true; 4]);
    add(last_row && first_column, "swCell", [true; 4]);
    add(last_row && last_column, "seCell", [true; 4]);
    // For each part, first what the most general style says.
    names.iter().flat_map(|(name, sides)| table.chain.iter().filter_map(move |s| Some((s.parts.get(*name)?, *sides)))).collect()
}

fn borders_for(table: &Table, row: usize, cell: &Raw, parts: &[(&Part, [bool; 4])], explicit: &Explicit, rows: usize, columns: usize) -> [Option<Edge>; 4] {
    let (last_row, last) = ((row + cell.rows - 1).min(rows - 1), (cell.column + cell.span - 1).min(columns - 1));
    let outside = [cell.column == 0, row == 0, last + 1 == columns, last_row + 1 == rows];
    // The cell on the other side of each border.
    let beyond = |side: usize| match side {
        LEFT => explicit.get(&(row, cell.column.checked_sub(1)?)).map(|c| c[RIGHT]),
        TOP => explicit.get(&(row.checked_sub(1)?, cell.column)).map(|c| c[BOTTOM]),
        RIGHT => explicit.get(&(row, last + 1)).map(|c| c[LEFT]),
        _ => explicit.get(&(last_row + 1, cell.column)).map(|c| c[TOP]),
    };
    std::array::from_fn(|side| {
        if let Some(own) = cell.own.borders.sides[side].or_else(|| beyond(side).flatten()) {
            return own;
        }
        let mut found = Borders::at(&table.props.borders, side, outside[side]);
        for (part, sides) in parts {
            found = part.cell.borders.at(side, sides[side]).or(found);
        }
        found.flatten()
    })
}
