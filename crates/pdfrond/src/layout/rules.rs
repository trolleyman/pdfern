//! The straight lines and filled areas of a page, and the tables that they make.
use super::frame::{Frame, Rect, grown, holds, middle, overlap, union};
use super::words::Word;
use crate::collect::Drawn;

/// A line that runs across or down the page.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Rule {
    /// Its height on the page, or for an upright one its distance from the left.
    pub at: f32,
    pub from: f32,
    pub to: f32,
    pub width: f32,
    pub color: [u8; 3],
}

#[derive(Default)]
pub(crate) struct Rules {
    pub across: Vec<Rule>,
    pub down: Vec<Rule>,
    /// Filled areas, with the topmost last.
    pub fills: Vec<(Rect, [u8; 3])>,
    /// Everything that is not made of straight lines and rectangles.
    pub shapes: Vec<(Rect, Option<[u8; 3]>)>,
    /// Small filled marks, such as those before the parts of a list.
    pub dots: Vec<Rect>,
}

/// Lines that end this close to each other meet.
const NEAR: f32 = 2.5;
/// Areas thinner than this are lines.
const THIN: f32 = 3.2;

impl Rules {
    pub fn new(drawn: &[Drawn], frame: &Frame) -> Rules {
        let mut rules = Rules::default();
        for path in drawn {
            let bounds = frame.rect(path.bounds);
            let straight = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 0.3 || (a.1 - b.1).abs() < 0.3;
            let simple = path.lines.iter().all(|l| l.windows(2).all(|w| straight(w[0], w[1])));
            let (w, h) = (bounds[2] - bounds[0], bounds[3] - bounds[1]);
            if path.fill.is_some_and(|f| f != [255; 3]) && w.max(h) < 9.0 && w.min(h) > 1.2 && w < 2.0 * h && h < 2.0 * w && path.lines.len() <= 2 {
                rules.dots.push(bounds);
                continue;
            }
            if !simple {
                rules.shapes.push((bounds, path.fill));
                continue;
            }
            for line in &path.lines {
                let points: Vec<(f32, f32)> = line.iter().map(|p| frame.point(*p)).collect();
                let b = crate::annotate::bounds(points.iter().copied());
                // What is cut off by the clip does not count.
                let b = [b[0].max(bounds[0]), b[1].max(bounds[1]), b[2].min(bounds[2]), b[3].min(bounds[3])];
                let (w, h) = (b[2] - b[0], b[3] - b[1]);
                if w < -0.01 || h < -0.01 {
                    continue;
                }
                if let Some(color) = path.fill {
                    if h <= THIN && w > 2.0 * h && w > 1.0 {
                        rules.across.push(Rule { at: (b[1] + b[3]) / 2.0, from: b[0], to: b[2], width: h.max(0.25), color });
                    } else if w <= THIN && h > 2.0 * w && h > 1.0 {
                        rules.down.push(Rule { at: (b[0] + b[2]) / 2.0, from: b[1], to: b[3], width: w.max(0.25), color });
                    } else if w > THIN && h > THIN {
                        rules.fills.push((b, color));
                    }
                }
                let Some(color) = path.stroke else { continue };
                for pair in points.windows(2) {
                    let (p, q) = (pair[0], pair[1]);
                    let width = path.width.max(0.25);
                    let clip = |v: f32, low: f32, high: f32| v.clamp(low, high.max(low));
                    if (p.1 - q.1).abs() < 0.3 && (p.0 - q.0).abs() > 0.5 {
                        let (a, z) = (clip(p.0.min(q.0), bounds[0], bounds[2]), clip(p.0.max(q.0), bounds[0], bounds[2]));
                        rules.across.push(Rule { at: (p.1 + q.1) / 2.0, from: a, to: z, width, color });
                    } else if (p.0 - q.0).abs() < 0.3 && (p.1 - q.1).abs() > 0.5 {
                        let (a, z) = (clip(p.1.min(q.1), bounds[1], bounds[3]), clip(p.1.max(q.1), bounds[1], bounds[3]));
                        rules.down.push(Rule { at: (p.0 + q.0) / 2.0, from: a, to: z, width, color });
                    }
                }
            }
        }
        // Nothing can be seen of white lines on white paper.
        let paper = |r: &Rule, upright: bool, fills: &[(Rect, [u8; 3])]| {
            let p = if upright { (r.at, (r.from + r.to) / 2.0) } else { ((r.from + r.to) / 2.0, r.at) };
            r.color == [255; 3] && !fills.iter().any(|(f, c)| *c != [255; 3] && holds(grown(*f, 1.0), p))
        };
        let fills = std::mem::take(&mut rules.fills);
        rules.across.retain(|r| !paper(r, false, &fills));
        rules.down.retain(|r| !paper(r, true, &fills));
        rules.fills = fills;
        rules.across = joined(std::mem::take(&mut rules.across));
        rules.down = joined(std::mem::take(&mut rules.down));
        rules
    }

    /// Forgets the lines and areas within a part of the page.
    pub fn clear(&mut self, r: Rect) {
        let r = grown(r, 1.0);
        self.across.retain(|l| !holds(r, ((l.from + l.to) / 2.0, l.at)));
        self.down.retain(|l| !holds(r, (l.at, (l.from + l.to) / 2.0)));
        self.fills.retain(|f| !holds(r, middle(f.0)));
    }

    /// The colour behind a part of the page, if it is not that of paper.
    pub fn behind(&self, r: Rect) -> Option<[u8; 3]> {
        self.area_behind(r).map(|f| f.1)
    }

    pub fn area_behind(&self, r: Rect) -> Option<(Rect, [u8; 3])> {
        let point = middle(r);
        let covers = |f: &&(Rect, [u8; 3])| {
            let shared = (f.0[2].min(r[2]) - f.0[0].max(r[0])).max(0.0) * (f.0[3].min(r[3]) - f.0[1].max(r[1])).max(0.0);
            holds(f.0, point) && shared > 0.6 * (r[2] - r[0]) * (r[3] - r[1])
        };
        self.fills.iter().rev().find(covers).copied().filter(|f| f.1.iter().any(|v| *v < 250))
    }

    /// Upright lines as walls that no word goes through.
    pub fn walls(&self) -> Vec<(f32, f32, f32)> {
        self.down.iter().filter(|r| r.to - r.from > 5.0).map(|r| (r.at, r.from, r.to)).collect()
    }
}

/// Joins the parts of a line, such as those of a dashed one, or one for each cell.
fn joined(mut rules: Vec<Rule>) -> Vec<Rule> {
    rules.sort_by(|a, b| a.at.total_cmp(&b.at).then(a.from.total_cmp(&b.from)));
    let mut done: Vec<Rule> = vec![];
    for rule in rules {
        let fits = |r: &&mut Rule| (r.at - rule.at).abs() < 0.8 && rule.from < r.to + 3.0 && rule.to > r.from - 3.0;
        match done.iter_mut().rev().take(80).find(fits) {
            Some(r) => {
                (r.from, r.to) = (r.from.min(rule.from), r.to.max(rule.to));
                r.width = r.width.max(rule.width);
            }
            None => done.push(rule),
        }
    }
    done
}

pub(crate) struct Cell {
    pub row: usize,
    pub column: usize,
    pub rows: usize,
    pub columns: usize,
    pub rect: Rect,
    pub words: Vec<Word>,
    pub asides: Vec<super::page::Aside>,
    pub pictures: Vec<super::page::Placed>,
    pub fill: Option<[u8; 3]>,
    /// Left, top, right and bottom, with their width and colour.
    pub borders: [Option<(f32, [u8; 3])>; 4],
}

pub(crate) struct Table {
    pub rect: Rect,
    /// Where columns and rows begin, and the last ones end.
    pub xs: Vec<f32>,
    pub ys: Vec<f32>,
    pub cells: Vec<Cell>,
}

/// Values that are nearly the same become one.
fn merged(mut values: Vec<f32>) -> Vec<f32> {
    values.sort_by(f32::total_cmp);
    let mut out: Vec<(f32, f32, usize)> = vec![];
    for v in values {
        match out.last_mut() {
            Some((first, sum, n)) if v - *first < NEAR + 1.0 => {
                *sum += v;
                *n += 1;
            }
            _ => out.push((v, v, 1)),
        }
    }
    out.into_iter().map(|(_, sum, n)| sum / n as f32).collect()
}

/// More than any table has. Beyond this it is graph paper or a drawing.
const MOST_COLUMNS: usize = 63;
const MOST_ROWS: usize = 400;

/// The tables that lines make on a page. Their lines are taken out of the rules.
pub(crate) fn tables(rules: &mut Rules, page: (f32, f32)) -> Vec<Table> {
    let (across, down) = (&rules.across, &rules.down);
    if across.len() * down.len() > 4_000_000 {
        return vec![];
    }
    // Lines that touch belong together. Numbers up to `across.len()` are lines across, and the others upright ones.
    let mut group: Vec<usize> = (0..across.len() + down.len()).collect();
    fn root(group: &mut [usize], mut i: usize) -> usize {
        while group[i] != i {
            group[i] = group[group[i]];
            i = group[i];
        }
        i
    }
    for (i, h) in across.iter().enumerate() {
        for (j, v) in down.iter().enumerate() {
            if v.at > h.from - NEAR && v.at < h.to + NEAR && h.at > v.from - NEAR && h.at < v.to + NEAR {
                let (a, b) = (root(&mut group, i), root(&mut group, across.len() + j));
                group[a] = b;
            }
        }
    }
    let roots: Vec<usize> = (0..group.len()).map(|i| root(&mut group, i)).collect();
    let mut parts: std::collections::BTreeMap<usize, (Vec<Rule>, Vec<Rule>)> = Default::default();
    for (i, root) in roots.iter().enumerate() {
        let part = parts.entry(*root).or_default();
        if i < across.len() { part.0.push(across[i]) } else { part.1.push(down[i - across.len()]) }
    }
    let mut found: Vec<Table> = parts.into_values().filter_map(|(across, down)| table(&across, &down, rules)).collect();
    // A frame around everything is no table, and what is within a cell of another table belongs to that.
    let area = |r: Rect| (r[2] - r[0]) * (r[3] - r[1]);
    found.retain(|t| t.cells.len() > 1 || area(t.rect) < 0.5 * page.0 * page.1);
    found.sort_by(|a, b| area(b.rect).total_cmp(&area(a.rect)));
    let mut done: Vec<Table> = vec![];
    for table in found {
        if let Some(i) = done.iter().position(|t| holds(grown(t.rect, 1.0), middle(table.rect)) && overlap(t.rect, table.rect)) {
            // Rather the table than a box around it.
            if done[i].cells.len() == 1 && table.cells.len() > 1 {
                done[i] = table;
            }
            continue;
        }
        done.push(table);
    }
    done.iter().for_each(|t| rules.clear(t.rect));
    done
}

fn table(across: &[Rule], down: &[Rule], rules: &Rules) -> Option<Table> {
    if across.is_empty() || down.is_empty() || across.len() + down.len() < 3 {
        return None;
    }
    let least = |rules: &[Rule]| rules.iter().map(|r| r.from).fold(f32::MAX, f32::min);
    let most = |rules: &[Rule]| rules.iter().map(|r| r.to).fold(f32::MIN, f32::max);
    let xs = merged(down.iter().map(|r| r.at).chain([least(across), most(across)]).collect());
    let ys = merged(across.iter().map(|r| r.at).chain([least(down), most(down)]).collect());
    let (columns, rows) = (xs.len().checked_sub(1)?, ys.len().checked_sub(1)?);
    if columns == 0 || rows == 0 || columns > MOST_COLUMNS || rows > MOST_ROWS {
        return None;
    }
    // The line at a place between two others, if it covers most of it.
    let line = |rules: &[Rule], at: f32, from: f32, to: f32| {
        let on = rules.iter().filter(|r| (r.at - at).abs() < NEAR + 0.5);
        let covered: f32 = on.clone().map(|r| (r.to.min(to) - r.from.max(from)).max(0.0)).sum();
        (covered > 0.6 * (to - from)).then(|| on.max_by(|a, b| a.width.total_cmp(&b.width)).map(|r| (r.width, r.color))).flatten()
    };
    let right: Vec<Vec<_>> = (0..rows).map(|r| xs.iter().map(|x| line(down, *x, ys[r], ys[r + 1])).collect()).collect();
    let below: Vec<Vec<_>> = ys.iter().map(|y| (0..columns).map(|c| line(across, *y, xs[c], xs[c + 1])).collect()).collect();

    // Cells without a line between them are one, which has to be a rectangle.
    let mut number: Vec<Vec<usize>> = (0..rows).map(|r| (0..columns).map(|c| r * columns + c).collect()).collect();
    let become_one = |number: &mut Vec<Vec<usize>>, a: usize, b: usize| {
        let (low, high) = (a.min(b), a.max(b));
        number.iter_mut().flatten().filter(|n| **n == high).for_each(|n| *n = low);
    };
    for r in 0..rows {
        for c in 0..columns {
            if c + 1 < columns && right[r][c + 1].is_none() && number[r][c] != number[r][c + 1] {
                let (a, b) = (number[r][c], number[r][c + 1]);
                become_one(&mut number, a, b);
            }
            if r + 1 < rows && below[r + 1][c].is_none() && number[r][c] != number[r + 1][c] {
                let (a, b) = (number[r][c], number[r + 1][c]);
                become_one(&mut number, a, b);
            }
        }
    }
    let mut boxes: std::collections::BTreeMap<usize, [usize; 4]>;
    loop {
        boxes = Default::default();
        for (r, row) in number.iter().enumerate() {
            for (c, n) in row.iter().enumerate() {
                let b = boxes.entry(*n).or_insert([r, c, r, c]);
                *b = [b[0].min(r), b[1].min(c), b[2].max(r), b[3].max(c)];
            }
        }
        let mut changed = false;
        for (n, [r0, c0, r1, c1]) in &boxes {
            for r in *r0..=*r1 {
                for c in *c0..=*c1 {
                    if number[r][c] != *n {
                        let other = number[r][c];
                        become_one(&mut number, *n, other);
                        changed = true;
                    }
                }
            }
            if changed {
                break;
            }
        }
        if !changed {
            break;
        }
    }
    let cells: Vec<Cell> = boxes
        .into_values()
        .map(|[r0, c0, r1, c1]| {
            let rect = [xs[c0], ys[r0], xs[c1 + 1], ys[r1 + 1]];
            Cell {
                row: r0,
                column: c0,
                rows: r1 + 1 - r0,
                columns: c1 + 1 - c0,
                rect,
                words: vec![],
                asides: vec![],
                pictures: vec![],
                fill: rules.behind(rect),
                borders: [right[r0][c0], below[r0][c0], right[r0][c1 + 1], below[r1 + 1][c0]],
            }
        })
        .collect();
    let rect = [xs[0], ys[0], xs[columns], ys[rows]];
    Some(Table { rect, xs, ys, cells })
}

/// Joins areas that touch or are close.
pub(crate) fn clusters(rects: &[Rect], near: f32) -> Vec<Rect> {
    let mut done: Vec<Rect> = vec![];
    for rect in rects {
        let mut rect = *rect;
        // One that joins others can reach even more of them.
        while let Some(i) = done.iter().position(|d| overlap(grown(*d, near), rect)) {
            rect = union(rect, done.swap_remove(i));
        }
        done.push(rect);
    }
    done
}
