//! Finds the columns of a page, and with them the order in which it is read.
use super::frame::{Rect, union};
use super::page::Placed;
use super::rules::Table;
use super::words::Segment;

pub(crate) enum Item {
    Text(Segment),
    Table(Table),
    Picture(Placed),
}

impl Item {
    pub fn rect(&self) -> Rect {
        match self {
            Item::Text(s) => s.rect,
            Item::Table(t) => t.rect,
            Item::Picture(p) => p.rect,
        }
    }
}

/// Things that are read from top to bottom, without columns.
pub(crate) type Leaf = Vec<Item>;

/// A part of a page with one or more columns next to each other. All of a column is read before the next.
pub(crate) struct Zone {
    pub columns: Vec<Vec<Leaf>>,
}

pub(crate) fn around(items: &[Item]) -> Option<Rect> {
    items.iter().map(Item::rect).reduce(union)
}

/// Splits what is on a page into zones, from top to bottom.
pub(crate) fn zones(items: Vec<Item>, size: f32, backward: bool) -> Vec<Zone> {
    split(items, size, backward, 0)
}

fn split(items: Vec<Item>, size: f32, backward: bool, depth: usize) -> Vec<Zone> {
    if items.is_empty() {
        return vec![];
    }
    let Some((x, top, bottom)) = gutter(&items, size).filter(|_| depth < 12) else {
        return vec![Zone { columns: vec![vec![items]] }];
    };
    let (mut above, mut left, mut right, mut below) = (vec![], vec![], vec![], vec![]);
    for item in items {
        let r = item.rect();
        let y = (r[1] + r[3]) / 2.0;
        if y < top {
            above.push(item);
        } else if y > bottom {
            below.push(item);
        } else if (r[0] + r[2]) / 2.0 < x {
            left.push(item);
        } else {
            right.push(item);
        }
    }
    // Without both sides nothing would have been split.
    if left.is_empty() || right.is_empty() {
        let all = [above, left, right, below].into_iter().flatten().collect();
        return vec![Zone { columns: vec![vec![all]] }];
    }
    let side = |items: Vec<Item>| -> Vec<Vec<Leaf>> {
        let mut zones = split(items, size, backward, depth + 1);
        if zones.len() == 1 {
            return zones.remove(0).columns;
        }
        vec![zones.into_iter().flat_map(|z| z.columns).flatten().collect()]
    };
    let (left, right) = (side(left), side(right));
    let columns = if backward { right.into_iter().chain(left).collect() } else { left.into_iter().chain(right).collect() };
    let mut out = split(above, size, backward, depth + 1);
    out.push(Zone { columns });
    out.extend(split(below, size, backward, depth + 1));
    out
}

/// What is on one side of a gap.
struct Side {
    top: f32,
    bottom: f32,
    /// The heights of its lines.
    bases: Vec<f32>,
    prose: bool,
}

fn side<'a>(items: impl Iterator<Item = &'a Item>) -> Option<Side> {
    let mut rect: Option<Rect> = None;
    let mut lines: Vec<(f32, f32, usize)> = vec![];
    for item in items {
        rect = Some(rect.map_or(item.rect(), |r| union(r, item.rect())));
        match item {
            Item::Text(s) => {
                let letters = s.words.iter().map(|w| w.text.chars().map(|c| if super::words::is_wide(c) { 2 } else { 1 }).sum::<usize>() + 1).sum();
                lines.push((s.base, s.rect[2] - s.rect[0], letters));
            }
            _ => {}
        }
    }
    let rect = rect?;
    lines.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut rows: Vec<(f32, f32, usize)> = vec![];
    for line in lines {
        match rows.last_mut() {
            Some(row) if line.0 - row.0 < 3.0 => {
                row.1 += line.1;
                row.2 += line.2;
            }
            _ => rows.push(line),
        }
    }
    let width = rect[2] - rect[0];
    let mut letters: Vec<usize> = rows.iter().map(|r| r.2).collect();
    letters.sort();
    let full = rows.iter().filter(|r| r.1 > 0.6 * width).count();
    let prose = letters.get(letters.len() / 2).is_some_and(|m| *m >= 18) && full * 2 >= rows.len();
    Some(Side { top: rect[1], bottom: rect[3], bases: rows.iter().map(|r| r.0).collect(), prose })
}

/// The best gap between two columns: its place, and from where to where it goes.
fn gutter(items: &[Item], size: f32) -> Option<(f32, f32, f32)> {
    if items.len() < 6 || items.len() > 20_000 {
        return None;
    }
    let least = (0.75 * size).max(6.0);
    // A gap begins where something ends.
    let mut starts: Vec<i32> = items.iter().map(|i| (i.rect()[2] / 2.0).ceil() as i32).collect();
    starts.sort();
    let mut counted: Vec<(i32, usize)> = vec![];
    for s in starts {
        match counted.last_mut() {
            Some(last) if last.0 == s => last.1 += 1,
            _ => counted.push((s, 1)),
        }
    }
    let rects: Vec<Rect> = items.iter().map(Item::rect).collect();
    let mut best: Option<(f32, (f32, f32, f32))> = None;
    for (start, _) in counted {
        let (x0, x1) = (start as f32 * 2.0, start as f32 * 2.0 + least);
        // What goes across it cuts it into parts.
        let mut across: Vec<(f32, f32)> = rects.iter().filter(|r| r[0] < x1 - 0.5 && r[2] > x0 + 0.5).map(|r| (r[1], r[3])).collect();
        across.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut from = f32::MIN;
        let mut parts = vec![];
        for (top, bottom) in across {
            if top > from {
                parts.push((from, top));
            }
            from = from.max(bottom);
        }
        parts.push((from, f32::MAX));
        for (from, to) in parts {
            if to - from < 3.0 * size {
                continue;
            }
            let inside = |r: &Rect| (r[1] + r[3]) / 2.0 > from && (r[1] + r[3]) / 2.0 < to;
            let on = |left: bool, from: f32, to: f32| {
                let part = items.iter().zip(&rects).filter(move |(_, r)| (r[1] + r[3]) / 2.0 > from && (r[1] + r[3]) / 2.0 < to);
                side(part.filter(move |(_, r)| ((r[0] + r[2]) / 2.0 < x0 + least / 2.0) == left).map(|(i, _)| i))
            };
            if rects.iter().filter(|r| inside(r)).count() < 6 {
                continue;
            }
            let (Some(left), Some(right)) = (on(true, from, to), on(false, from, to)) else { continue };
            // What is above the start of the other side comes before both.
            let top = left.top.max(right.top) - 1.5 * size;
            let (Some(left), Some(right)) = (on(true, top.max(from), to), on(false, top.max(from), to)) else { continue };
            let (a, b) = (left.bases.len(), right.bases.len());
            if a < 3 || b < 3 {
                continue;
            }
            // The rows of a table stand side by side, which lines of columns only do by chance.
            let (few, many) = if a < b { (&left.bases, &right.bases) } else { (&right.bases, &left.bases) };
            let level = few.iter().filter(|y| many.iter().any(|o| (*o - **y).abs() < 1.0)).count();
            let apart = level * 2 < few.len() && a.min(b) >= 4;
            if !(left.prose && right.prose || apart && (left.prose || right.prose)) {
                continue;
            }
            let shared = left.bottom.min(right.bottom) - left.top.max(right.top);
            if shared < 2.5 * size {
                continue;
            }
            let score = shared * (a.min(b) as f32).sqrt();
            if best.is_none_or(|b| score > b.0) {
                let end = left.bottom.max(right.bottom);
                best = Some((score, (x0 + least / 2.0, left.top.min(right.top) - 0.1, end + 0.1)));
            }
        }
    }
    best.map(|b| b.1)
}
