//! Tables: those with lines around their cells, and simple ones without when their columns are clear.
use super::columns::Item;
use super::frame::{Rect, union};
use super::lines::Line;
use super::paragraphs::{Context, Place, blocks, cell_blocks};
use super::rules::{self, Rule};
use super::words::Segment;
use super::{Align, Block, Border, Cell, Merge, Row, Table};

/// Fills a table that lines on the page make.
pub(crate) fn ruled(table: rules::Table, place: Place, cx: &Context) -> Table {
    // How far text is from the lines.
    let near = table.cells.iter().filter_map(|c| Some(c.words.iter().map(|w| w.rect[0]).reduce(f32::min)? - c.rect[0]));
    let padding = near.fold(5.4, f32::min).clamp(1.5, 5.4);
    let widths: Vec<f32> = table.xs.windows(2).map(|w| w[1] - w[0]).collect();
    let mut rows: Vec<Row> = table.ys.windows(2).map(|y| Row { height: y[1] - y[0], header: false, cells: vec![] }).collect();
    for cell in table.cells {
        let own = Place { left: cell.rect[0] + padding, right: cell.rect[2] - padding, cell: true, ..place };
        let content = cell.words.iter().map(|w| w.rect).chain(cell.pictures.iter().map(|p| p.rect)).chain(cell.asides.iter().map(|a| a.rect)).reduce(union);
        let middle = content.is_some_and(|c| {
            let (top, bottom) = (c[1] - cell.rect[1], cell.rect[3] - c[3]);
            top > 4.0 && (top - bottom).abs() < 0.3 * (top + bottom)
        });
        // A cell with nothing but sideways text is sideways itself.
        let turn = if cell.words.is_empty() && cell.pictures.is_empty() { cell.asides.first().map_or(0, |a| a.turn) } else { 0 };
        let borders = cell.borders.map(|b| b.map(|(width, color)| Border { width, color }));
        for row in cell.row + 1..cell.row + cell.rows {
            rows[row].cells.push(Cell { column: cell.column, span: cell.columns, merge: Merge::Below, borders, fill: cell.fill, ..Default::default() });
        }
        rows[cell.row].cells.push(Cell {
            column: cell.column,
            span: cell.columns,
            merge: if cell.rows > 1 { Merge::Start } else { Merge::None },
            borders,
            fill: cell.fill,
            blocks: cell_blocks(cell.words, cell.pictures, cell.asides, own, cx),
            middle,
            turn,
        });
    }
    rows.iter_mut().for_each(|r| r.cells.sort_by_key(|c| c.column));
    if rows.len() > 2 && is_header(&rows[0]) && !is_header(&rows[1]) && rows[0].cells.iter().all(|c| c.merge == Merge::None) {
        rows[0].header = true;
    }
    Table { columns: widths, rows, left: table.rect[0] - place.left, before: 0.0, padding, rect: table.rect, page: place.page }
}

/// Whether all of a row is bold.
fn is_header(row: &Row) -> bool {
    let paragraphs = row.cells.iter().flat_map(|c| &c.blocks).filter_map(|b| if let Block::Paragraph(p) = b { Some(p) } else { None });
    let mut any = false;
    for p in paragraphs {
        any = true;
        if !p.origin.bold {
            return false;
        }
    }
    any
}

/// A table without lines between its cells at the start of these rows of text, and how many of them it has. Only when it is clear.
pub(crate) fn unruled(rows: &[Vec<Segment>], place: Place, cx: &Context) -> Option<(usize, Table)> {
    if rows[0].len() < 2 {
        return None;
    }
    let size = rows[0][0].size;
    let gap = 0.9 * size;
    let rect = |row: &[Segment]| row.iter().map(|s| s.rect).reduce(union).unwrap_or_default();
    // Lines over most of the table, as many papers have above and below.
    let wide = |r: &&Rule, area: Rect| r.from < area[0] + 0.15 * (area[2] - area[0]) && r.to > area[2] - 0.15 * (area[2] - area[0]) && r.to - r.from > 30.0;

    let mut columns: Vec<(f32, f32)> = vec![];
    let mut count = 0;
    let mut whole = rect(&rows[0]);
    for (i, row) in rows.iter().enumerate().take(400) {
        let r = rect(row);
        if i > 0 {
            let step = row[0].base - rows[i - 1][0].base;
            let ruled = place.rules.across.iter().any(|l| l.at > rows[i - 1][0].base && l.at < row[0].base - 0.6 * row[0].size && wide(&l, whole));
            if step > 2.6 * size.max(row[0].size) && !(ruled && step < 4.0 * size) {
                break;
            }
        }
        let merged = with_row(&columns, row, gap);
        let shrinks = merged.len() < columns.len();
        if merged.len() < 2 || shrinks && i >= 2 || shrinks && row.len() < 2 {
            break;
        }
        columns = merged;
        whole = union(whole, r);
        count = i + 1;
    }
    // One piece of text below the table that happens to fit into a column is not a part of it.
    let above = |i: usize| rows[i][0].base - rows[i - 1][0].base;
    while count > 1 && rows[count - 1].len() < 2 && (above(count - 1) > 1.3 * size || rows[count - 1][0].rect[0] < columns[0].1) {
        count -= 1;
    }
    let rows = &rows[..count];
    let columns = rows.iter().fold(vec![], |c, row| with_row(&c, row, gap));
    let k = columns.len();
    let several = rows.iter().filter(|r| r.len() > 1).count();
    if several < 2 || !(2..=40).contains(&k) || rows.iter().flatten().all(|s| cx.mono.contains(&s.words[0].runs[0].style.font)) || rows.iter().any(|r| is_contents(r)) {
        return None;
    }
    let whole = rows.iter().map(|r| rect(r)).reduce(union)?;
    let lines: Vec<&Rule> = place.rules.across.iter().filter(|l| wide(l, whole) && l.at > whole[1] - 1.2 * size && l.at < whole[3] + 1.2 * size).collect();
    let bounded = lines.iter().any(|l| l.at < rows[0][0].base - 0.6 * size) && lines.iter().any(|l| l.at > rows[count - 1][0].base - 0.2 * size);
    let of = |s: &Segment| columns.iter().position(|c| s.rect[0] < c.1 + 0.1 && s.rect[2] > c.0 - 0.1).unwrap_or(0);

    let filled: usize = rows.iter().map(|r| r.len().min(k)).sum();
    let full = filled as f32 / (count * k) as f32;
    let mut text: Vec<Vec<&Segment>> = vec![vec![]; k];
    rows.iter().flatten().for_each(|s| text[of(s)].push(s));
    let is_number = |s: &&Segment| {
        let t = s.text();
        t.chars().any(|c| c.is_ascii_digit()) && t.chars().filter(|c| c.is_alphabetic()).count() <= 2
    };
    let is_marker = |s: &&Segment| s.words.len() == 1 && s.words[0].text.chars().count() <= 4;
    if text[0].iter().all(is_marker) && k == 2 {
        return None;
    }
    if !(bounded && lines.len() >= 2) {
        let aligned = |column: &Vec<&Segment>| {
            let edges: [fn(&Rect) -> f32; 3] = [|r| r[0], |r| r[2], |r| (r[0] + r[2]) / 2.0];
            edges.iter().any(|edge| {
                let mut all: Vec<f32> = column.iter().map(|s| edge(&s.rect)).collect();
                all.sort_by(f32::total_cmp);
                let middle = all[all.len() / 2];
                all.iter().filter(|v| (*v - middle).abs() < 1.6).count() * 4 >= all.len() * 3
            })
        };
        let numbers = text[k - 1].iter().filter(|s| is_number(s)).count() * 2 >= text[k - 1].len();
        let enough = if k == 2 { several >= if numbers { 3 } else { 4 } } else { several >= 3 };
        // Sentences next to each other are something else.
        let long = rows.iter().flatten().filter(|s| s.words.len() > 12).count() * 3 > rows.iter().flatten().count();
        if !enough || full < 0.6 || !text.iter().all(aligned) || long {
            return None;
        }
    }

    // Lines that go on with the text of a cell belong to the row above them.
    let mut logical: Vec<(f32, f32, Vec<Vec<Segment>>)> = vec![];
    for (i, row) in rows.iter().enumerate() {
        let r = rect(row);
        let mut cells: Vec<Vec<Segment>> = vec![vec![]; k];
        row.iter().for_each(|s| cells[of(s)].push(s.clone()));
        let ruled = i > 0 && lines.iter().any(|l| l.at > rows[i - 1][0].base && l.at < row[0].base - 0.5 * size);
        let goes_on = i > 0 && cells[0].is_empty() && row.len() < k && !ruled && above_in(rows, i) < 1.35 * size;
        match logical.last_mut().filter(|_| goes_on) {
            Some(last) => {
                last.1 = r[3];
                last.2.iter_mut().zip(cells).for_each(|(a, b)| a.extend(b));
            }
            None => logical.push((r[1], r[3], cells)),
        }
    }
    if logical.len() < 2 {
        return None;
    }

    let padding = 3.0;
    let mut xs = vec![columns[0].0 - padding];
    xs.extend(columns.windows(2).map(|w| if w[1].0 - w[0].1 < 4.0 * padding { (w[0].1 + w[1].0) / 2.0 } else { w[1].0 - 2.0 * padding }));
    xs.push(columns[k - 1].1 + padding);
    if let Some(l) = lines.first() {
        xs[0] = xs[0].min(l.from);
        xs[k] = xs[k].max(l.to);
    }
    let border = |from: f32, to: f32| lines.iter().find(|l| l.at > from && l.at < to).map(|l| Border { width: l.width, color: l.color });
    let tops: Vec<(f32, f32)> = logical.iter().map(|l| (l.0, l.1)).collect();
    let n = tops.len();
    let mut made: Vec<Row> = vec![];
    for (i, (top, bottom, cells)) in logical.into_iter().enumerate() {
        let half = |a: f32, b: f32| (a + b) / 2.0;
        let up = if i == 0 { border(top - 1.2 * size, top + 0.35 * size) } else { border(half(tops[i - 1].0, tops[i - 1].1), half(top, bottom)) };
        let down = if i + 1 == n { border(bottom - 0.35 * size, bottom + 1.2 * size) } else { border(half(top, bottom), half(tops[i + 1].0, tops[i + 1].1)) };
        let cells = cells.into_iter().enumerate().map(|(c, segments)| {
            let area = [xs[c], top, xs[c + 1], bottom];
            let own = Place { left: xs[c] + padding, right: xs[c + 1] - padding, ..place };
            let blocks = blocks(segments.into_iter().map(Item::Text).collect(), own, cx);
            Cell { column: c, span: 1, borders: [None, up, None, down], fill: place.rules.behind(area), blocks, ..Default::default() }
        });
        made.push(Row { height: 0.0, header: false, cells: cells.collect() });
    }
    // Numbers at the same end of their column.
    for c in 0..k {
        let ends = text[c].iter().filter(|s| (s.rect[2] - columns[c].1).abs() < 1.6).count();
        let starts = text[c].iter().filter(|s| (s.rect[0] - columns[c].0).abs() < 1.6).count();
        let middles = text[c].iter().filter(|s| (s.rect[0] + s.rect[2] - columns[c].0 - columns[c].1).abs() < 3.2).count();
        let align = if starts * 4 >= text[c].len() * 3 {
            Align::Left
        } else if ends * 4 >= text[c].len() * 3 {
            Align::Right
        } else if middles * 2 > text[c].len() {
            Align::Center
        } else {
            continue;
        };
        for block in made.iter_mut().flat_map(|r| &mut r.cells[c].blocks) {
            if let Block::Paragraph(p) = block
                && p.origin.lines == 1
                && p.list.is_none()
            {
                (p.align, p.left, p.first) = (align, 0.0, 0.0);
            }
        }
    }
    let below_first = made[0].cells.iter().any(|c| c.borders[3].is_some()) && made.len() > 2 && !made[1].cells.iter().any(|c| c.borders[3].is_some());
    if below_first || is_header(&made[0]) && !is_header(&made[1]) {
        made[0].header = true;
    }
    let widths = xs.windows(2).map(|w| w[1] - w[0]).collect();
    let table = Table { columns: widths, rows: made, left: xs[0] - place.left, before: 0.0, padding, rect: whole, page: place.page };
    Some((count, table))
}

/// Columns with one more row, whose pieces widen or join them.
fn with_row(columns: &[(f32, f32)], row: &[Segment], gap: f32) -> Vec<(f32, f32)> {
    let mut all: Vec<(f32, f32)> = columns.iter().copied().chain(row.iter().map(|s| (s.rect[0], s.rect[2]))).collect();
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut merged: Vec<(f32, f32)> = vec![];
    for c in all {
        match merged.last_mut() {
            Some(last) if c.0 < last.1 + gap => last.1 = last.1.max(c.1),
            _ => merged.push(c),
        }
    }
    merged
}

fn above_in(rows: &[Vec<Segment>], i: usize) -> f32 {
    rows[i][0].base - rows[i - 1][0].base
}

/// Whether it is a line of a table of contents, with dots before the number of the page.
fn is_contents(row: &[Segment]) -> bool {
    let text = Line::new(row.to_vec()).text();
    text.contains(".....") || text.contains(". . . .") || text.contains("\u{2026}\u{2026}")
}
