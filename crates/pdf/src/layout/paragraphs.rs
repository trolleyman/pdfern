//! Joins lines to paragraphs that flow, and finds how these are aligned and indented.
use super::columns::{Item, Leaf};
use super::frame::{Rect, union};
use super::lines::{Line, Marker};
use super::page::{Aside, Placed};
use super::rules::Rules;
use super::tags::Role;
use super::words::{Segment, Style, Word, is_wide, spaced};
use super::{Align, Block, Border, Float, Inline, Leader, Paragraph, Tab};
use std::collections::{HashMap, HashSet};

/// What is known about the whole document.
#[derive(Default)]
pub(crate) struct Context {
    /// How far the lines of text of a size are apart, by the size in half points.
    pub leading: HashMap<u16, f32>,
    pub words: HashSet<String>,
    /// Words are divided at the end of lines.
    pub hyphenates: bool,
    /// Fonts whose letters are all of the same width, as for code.
    pub mono: HashSet<u16>,
    /// The structure of the document says where paragraphs start and end.
    pub tagged: bool,
}

/// Where the text of a column starts and ends, and what else there is on the page.
#[derive(Clone, Copy)]
pub(crate) struct Place<'a> {
    pub left: f32,
    pub right: f32,
    pub page: usize,
    /// It is a cell of a table.
    pub cell: bool,
    pub rules: &'a Rules,
}

/// What is left to be decided when all paragraphs are known.
#[derive(Clone, Debug, Default)]
pub(crate) struct Origin {
    pub page: usize,
    pub rect: Rect,
    /// The size of most of its letters.
    pub size: f32,
    pub bold: bool,
    pub font: u16,
    pub lines: usize,
    /// Its last line goes to the end of the column, so that it may go on elsewhere.
    pub open: bool,
    /// Its first line is indented, or its first word had room on a line before.
    pub begins: bool,
    pub marker: Option<Marker>,
    pub role: Option<Role>,
    pub element: Option<u32>,
}

impl Context {
    pub fn leading(&self, size: f32) -> f32 {
        let key = (size * 2.0).round() as u16;
        let near = |k: u16| self.leading.get(&k).copied();
        near(key).or_else(|| near(key.wrapping_sub(1))).or_else(|| near(key + 1)).unwrap_or(size * 1.2)
    }

    /// Whether the hyphen between two parts of a word was only put there to divide it.
    pub fn divided(&self, a: &str, b: &str) -> bool {
        let Some(hyphen) = a.chars().last() else { return false };
        let clean = |t: &str| t.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
        let (first, second) = (clean(a), clean(b));
        let whole = self.words.contains(&format!("{first}{second}"));
        // Names such as `TraceMonkey` have capitals within.
        let begins = b.chars().next().is_some_and(|c| c.is_lowercase() || c.is_alphabetic() && whole);
        if !begins || !first.chars().last().is_some_and(char::is_alphabetic) || a.chars().rev().nth(1).is_none_or(|c| !c.is_alphabetic()) {
            return false;
        }
        if hyphen == '\u{AD}' || whole {
            return true;
        }
        if self.words.contains(&format!("{first}-{second}")) || first.contains('-') {
            return false;
        }
        let both = second.len() > 2 && self.words.contains(&first) && self.words.contains(&second);
        self.hyphenates && !both
    }
}

/// Puts large letters at the start of a text, which go over several lines, back into its first word.
fn drop_caps(segments: &mut Vec<Segment>) {
    let mut at = 0;
    while at < segments.len() {
        let cap = &segments[at];
        let r = cap.rect;
        let single = cap.words.len() == 1 && cap.words[0].text.chars().count() <= 2 && cap.words[0].text.starts_with(char::is_uppercase);
        let beside = |s: &Segment| s.size * 1.8 < cap.size && s.rect[0] > r[2] - 3.0 && s.rect[0] < r[2] + 1.2 * s.size && s.base > r[1] && s.base < cap.base + 0.5 * s.size;
        let first = (0..segments.len()).filter(|i| single && *i != at && beside(&segments[*i])).min_by(|a, b| segments[*a].base.total_cmp(&segments[*b].base));
        let lines = segments.iter().filter(|s| single && beside(s)).count();
        // The first line is at its top.
        let Some(first) = first.filter(|i| lines > 1 && segments[*i].base < r[1] + 0.65 * (cap.base - r[1])) else {
            at += 1;
            continue;
        };
        let text = cap.words[0].text.clone();
        for s in segments.iter_mut().filter(|s| s.rect[0] > r[2] - 3.0 && s.rect[0] < r[2] + 1.2 * s.size && s.base > r[1] && s.base < r[3]) {
            s.rect[0] = r[0];
            s.words[0].rect[0] = r[0];
        }
        let word = &mut segments[first].words[0];
        word.runs.iter_mut().skip(1).for_each(|run| run.at += text.len());
        word.text.insert_str(0, &text);
        segments.remove(at);
    }
}

/// Puts the pieces of lines at the same height together.
fn rows(segments: Vec<Segment>) -> Vec<Vec<Segment>> {
    let mut segments = segments;
    segments.sort_by(|a, b| a.base.total_cmp(&b.base));
    let mut rows: Vec<Vec<Segment>> = vec![];
    for segment in segments {
        let fits = |row: &Vec<Segment>| {
            let beside = |s: &Segment| s.rect[0] > segment.rect[2] - 1.0 || segment.rect[0] > s.rect[2] - 1.0;
            let first = &row[0];
            (segment.base - first.base).abs() < 0.3 * segment.size.min(first.size) && row.iter().all(beside)
        };
        match rows.iter_mut().rev().take(3).find(|r| fits(r)) {
            Some(row) => row.push(segment),
            None => rows.push(vec![segment]),
        }
    }
    rows
}

enum Piece {
    Row(Vec<Segment>),
    Table(super::rules::Table),
    Pictures(Vec<Placed>),
}

impl Piece {
    fn rect(&self) -> Rect {
        match self {
            Piece::Row(r) => r.iter().map(|s| s.rect).reduce(union).unwrap_or_default(),
            Piece::Table(t) => t.rect,
            Piece::Pictures(p) => p.iter().map(|p| p.rect).reduce(union).unwrap_or_default(),
        }
    }
}

/// Turns what is in a column into paragraphs and tables, from top to bottom.
pub(crate) fn blocks(leaf: Leaf, place: Place, cx: &Context) -> Vec<Block> {
    let (mut segments, mut pictures, mut pieces) = (vec![], vec![], vec![]);
    for item in leaf {
        match item {
            Item::Text(s) => segments.push(s),
            Item::Picture(p) => pictures.push(p),
            Item::Table(t) => pieces.push(Piece::Table(t)),
        }
    }
    drop_caps(&mut segments);
    let mut rows = rows(segments);
    let mut floats: Vec<Placed> = vec![];
    pictures.sort_by(|a, b| a.rect[1].total_cmp(&b.rect[1]));
    for picture in pictures {
        let r = picture.rect;
        let beside = |row: &&mut Vec<Segment>| row.iter().any(|s| s.base - 0.3 * s.size > r[1] && s.base - 0.3 * s.size < r[3]);
        let first = rows.iter_mut().find(beside);
        match first {
            // As a letter in the line.
            Some(row) if !picture.behind && r[3] - r[1] < 1.8 * row[0].size => {
                let near = |s: &Segment| (s.rect[0] - r[2]).max(r[0] - s.rect[2]);
                let Some(segment) = row.iter_mut().min_by(|a, b| near(a).total_cmp(&near(b))) else { continue };
                let run = segment.words[0].runs[0].clone();
                segment.words.push(Word {
                    text: String::new(),
                    runs: vec![run],
                    rect: [r[0], segment.rect[1], r[2], segment.rect[3]],
                    base: segment.base,
                    size: segment.size,
                    space: true,
                    tag: None,
                    artifact: false,
                    picture: Some(picture.into()),
                });
                segment.rect = [segment.rect[0].min(r[0]), segment.rect[1], segment.rect[2].max(r[2]), segment.rect[3]];
            }
            Some(_) => floats.push(picture),
            None if picture.behind => floats.push(picture),
            None => match pieces.last_mut() {
                // Next to each other.
                Some(Piece::Pictures(all)) if all.iter().all(|p| p.rect[1] < r[3] - 0.5 * (r[3] - r[1]) && p.rect[3] > r[1] + 0.5 * (r[3] - r[1]) && (p.rect[2] < r[0] + 1.0 || p.rect[0] > r[2] - 1.0)) => all.push(picture),
                _ => pieces.push(Piece::Pictures(vec![picture])),
            },
        }
    }
    pieces.extend(rows.into_iter().map(Piece::Row));
    let order = |p: &Piece| match p {
        Piece::Row(r) => r[0].base - 0.4 * r[0].size,
        // By what is in the middle of the first row or so.
        p => p.rect()[1] + 4.0,
    };
    pieces.sort_by(|a, b| order(a).total_cmp(&order(b)));

    let mut out: Vec<Block> = vec![];
    let mut waiting: Vec<Vec<Segment>> = vec![];
    let mut above: Option<f32> = None;
    for piece in pieces {
        let rect = piece.rect();
        match piece {
            Piece::Row(row) => {
                waiting.push(row);
                continue;
            }
            Piece::Table(table) => {
                above = text(std::mem::take(&mut waiting), above, place, cx, &mut out).or(above);
                let mut made = super::grid::ruled(table, place, cx);
                made.before = above.map_or(0.0, |a| rect[1] - a).clamp(0.0, 60.0);
                out.push(Block::Table(made));
            }
            Piece::Pictures(mut all) => {
                above = text(std::mem::take(&mut waiting), above, place, cx, &mut out).or(above);
                all.sort_by(|a, b| a.rect[0].total_cmp(&b.rect[0]));
                let (start, end) = (rect[0] - place.left, place.right - rect[2]);
                let align = if (start - end).abs() < 8.0 && start > 4.0 {
                    Align::Center
                } else if end.abs() < 4.0 && start > 40.0 {
                    Align::Right
                } else {
                    Align::Left
                };
                let mut content = vec![];
                for picture in all {
                    if !content.is_empty() {
                        content.push(Inline::Text(" ".into(), plain_style()));
                    }
                    content.push(inline(picture));
                }
                out.push(Block::Paragraph(Paragraph {
                    content,
                    align,
                    left: if align == Align::Left && start > 2.0 { start } else { 0.0 },
                    before: above.map_or(0.0, |a| rect[1] - a).clamp(0.0, 60.0),
                    origin: Origin { page: place.page, rect, lines: 1, begins: true, ..Default::default() },
                    ..Default::default()
                }));
            }
        }
        above = Some(rect[3]);
    }
    text(waiting, above, place, cx, &mut out);
    draw_rules(&mut out, place);
    for picture in floats {
        float(picture, &mut out, place);
    }
    out
}

/// Gives lines over the whole column to the paragraphs above or below them.
fn draw_rules(out: &mut [Block], place: Place) {
    let width = place.right - place.left;
    let tables: Vec<Rect> = out.iter().filter_map(|b| if let Block::Table(t) = b { Some(t.rect) } else { None }).collect();
    for rule in &place.rules.across {
        let over = rule.to.min(place.right) - rule.from.max(place.left);
        if over < 0.7 * width || rule.width > 6.0 || tables.iter().any(|t| rule.at > t[1] - 6.0 && rule.at < t[3] + 6.0) {
            continue;
        }
        let border = Some(Border { width: rule.width, color: rule.color });
        let mut near: Option<(f32, usize, usize)> = None;
        for (i, block) in out.iter().enumerate() {
            let Block::Paragraph(p) = block else { continue };
            let size = p.origin.size.max(6.0);
            // The box of a line goes a little below its letters.
            let (up, down) = (p.origin.rect[1] + 0.1 * size - rule.at, rule.at - p.origin.rect[3] + 0.2 * size);
            for (side, gap) in [(0, up), (1, down)] {
                if gap > -0.05 * size && gap < 1.6 * size && near.is_none_or(|n| gap < n.0) {
                    near = Some((gap, i, side));
                }
            }
        }
        if let Some((_, i, side)) = near
            && let Block::Paragraph(p) = &mut out[i]
        {
            p.rules[side] = border;
        }
    }
}

/// For what is not text itself, such as the space between two pictures.
pub(crate) fn plain_style() -> Style {
    Style { font: u16::MAX, size: 0, bold: false, italic: false, underline: false, strike: false, color: [0; 3], raised: 0, highlight: None, link: None, comment: None }
}

fn inline(picture: Placed) -> Inline {
    let r = picture.rect;
    Inline::Picture { picture: picture.picture, size: (r[2] - r[0], r[3] - r[1]), float: None }
}

/// Lets a picture hang from the paragraph beside it.
fn float(picture: Placed, out: &mut Vec<Block>, place: Place) {
    let r = picture.rect;
    let paragraphs = out.iter_mut().filter_map(|b| if let Block::Paragraph(p) = b { Some(p) } else { None });
    let near = |p: &Paragraph| {
        let o = p.origin.rect;
        // Rather the first one beside it than one that ends there.
        (o[1] - r[1]).max(0.0) + 2.0 * (r[1] - o[3]).max(0.0) + if o[1] < r[1] - 4.0 { 0.5 * (r[1] - o[1]) } else { 0.0 }
    };
    let mut made = Inline::Picture { picture: picture.picture, size: (r[2] - r[0], r[3] - r[1]), float: None };
    let set = |made: &mut Inline, top: f32| {
        if let Inline::Picture { float, .. } = made {
            *float = Some(Float { x: r[0], y: top, behind: picture.behind });
        }
    };
    match paragraphs.min_by(|a, b| near(a).total_cmp(&near(b))) {
        Some(p) => {
            set(&mut made, if picture.behind { r[1] } else { r[1] - p.origin.rect[1] });
            p.content.insert(0, made);
        }
        None => {
            set(&mut made, if picture.behind { r[1] } else { 0.0 });
            out.push(Block::Paragraph(Paragraph {
                content: vec![made],
                origin: Origin { page: place.page, rect: r, begins: true, ..Default::default() },
                ..Default::default()
            }));
        }
    }
}

/// Text that runs in another direction, by itself.
pub(crate) fn aside(aside: Aside, place: Place, cx: &Context) -> Vec<Block> {
    let around = aside.segments.iter().map(|s| s.rect).reduce(union).unwrap_or_default();
    let inner = Rules::default();
    let own = Place { left: around[0], right: around[2], page: place.page, cell: false, rules: &inner };
    let mut out = blocks(aside.segments.into_iter().map(Item::Text).collect(), own, cx);
    for block in &mut out {
        if let Block::Paragraph(p) = block {
            p.origin.rect = aside.rect;
            p.origin.begins = true;
            p.origin.open = false;
        }
    }
    out
}

/// Turns rows of text into paragraphs, and tables without lines. Returns where the last line ends.
fn text(rows: Vec<Vec<Segment>>, mut above: Option<f32>, place: Place, cx: &Context, out: &mut Vec<Block>) -> Option<f32> {
    let mut lines: Vec<Line> = vec![];
    let mut at = 0;
    let mut end = None;
    while at < rows.len() {
        if let Some((count, mut table)) = super::grid::unruled(&rows[at..], place, cx) {
            above = paragraphs(std::mem::take(&mut lines), above, place, cx, out).or(above);
            let rect = table.rect;
            table.before = above.map_or(0.0, |a| rect[1] - a).clamp(0.0, 60.0);
            out.push(Block::Table(table));
            above = Some(rect[3]);
            end = above;
            at += count;
            continue;
        }
        lines.push(Line::new(rows[at].clone()));
        at += 1;
    }
    paragraphs(lines, above, place, cx, out).or(end)
}

/// How the lines of a part of the text are aligned.
#[derive(Clone, Copy, PartialEq)]
enum Ragged {
    Left,
    Center,
    Right,
}

fn ragged(lines: &[Line], place: Place) -> Ragged {
    let spread = |f: &dyn Fn(&Line) -> f32| {
        let (low, high) = lines.iter().map(f).fold((f32::MAX, f32::MIN), |(l, h), v| (l.min(v), h.max(v)));
        high - low
    };
    if lines.len() < 2 {
        return Ragged::Left;
    }
    let (left, right) = (spread(&|l| l.rect[0]), spread(&|l| l.rect[2]));
    let widest = lines.iter().map(|l| l.rect[2] - l.rect[0]).fold(0.0, f32::max);
    if left > 3.0 && right > 3.0 && spread(&|l| (l.rect[0] + l.rect[2]) / 2.0) < 3.0 {
        Ragged::Center
    } else if left > 3.0 && right < 1.5 && place.right - lines[0].rect[2] < 6.0 && !lines[0].backward {
        // Unlike a justified paragraph, whose first line can be indented.
        let starts = lines[1..].iter().map(|l| l.rect[0]);
        let vary = starts.clone().fold(f32::MIN, f32::max) - starts.fold(f32::MAX, f32::min) > 3.0;
        let short = lines.len() == 2 && lines[1].rect[0] > lines[0].rect[0] + 3.0;
        if vary || short || widest < 0.5 * (place.right - place.left) { Ragged::Right } else { Ragged::Left }
    } else {
        Ragged::Left
    }
}

/// How lines come to be in one paragraph.
#[derive(Clone, Copy, PartialEq)]
enum Join {
    New,
    /// The line before ended early, but it goes on.
    Break,
    Flow,
}

fn paragraphs(lines: Vec<Line>, mut above: Option<f32>, place: Place, cx: &Context, out: &mut Vec<Block>) -> Option<f32> {
    // First where the gaps between lines and their size leave no doubt.
    let mut chunks: Vec<Vec<Line>> = vec![];
    for line in lines {
        if let Some(chunk) = chunks.last_mut() {
            let last = &chunk[chunk.len() - 1];
            let gap = line.base - last.base;
            let usual = if chunk.len() > 1 { (last.base - chunk[0].base) / (chunk.len() - 1) as f32 } else { cx.leading(line.size).max(1.05 * line.size) };
            let same = (line.size - last.size).abs() < 0.08 * line.size.max(last.size);
            if same && gap < usual * 1.22 + 0.3 && line.backward == last.backward {
                chunk.push(line);
                continue;
            }
        }
        chunks.push(vec![line]);
    }
    for chunk in chunks {
        let look = ragged(&chunk, place);
        let reach = chunk.iter().map(|l| l.rect[2]).fold(0.0, f32::max);
        let early = |i: usize, edge: f32| {
            let (line, next) = (&chunk[i], &chunk[i + 1]);
            if line.backward {
                let start = chunk.iter().map(|l| l.rect[0]).fold(f32::MAX, f32::min).min(place.left + 40.0);
                return line.rect[0] - 0.25 * line.size - next.first_width() > start + 0.3 * line.size;
            }
            line.rect[2] + 0.25 * line.size + next.first_width() < edge - 0.3 * line.size
        };
        // Quotes and the like are narrower than the rest. Then most of their lines go to an end of their own.
        let ends = (0..chunk.len() - 1).filter(|i| !early(*i, reach)).count();
        let start = chunk.iter().map(|l| l.rect[0]).fold(f32::MAX, f32::min);
        let wide = reach - start > 0.45 * (place.right - place.left) || chunk[..chunk.len() - 1].iter().filter(|l| reach - l.rect[2] < 1.0).count() > 1;
        let edge = if chunk.len() > 2 && wide && ends * 5 >= (chunk.len() - 1) * 3 { reach } else { place.right.max(reach) };
        // Names below each other and the like, of which some happen to be as long as the column is wide.
        let short = (0..chunk.len() - 1).filter(|i| early(*i, edge)).count();
        let loose = look == Ragged::Left && short >= 2 && short * 5 >= (chunk.len() - 1) * 3;
        let mut joins = vec![Join::New];
        let mut start = 0;
        for i in 1..chunk.len() {
            let mut join = join(&chunk, start, i, look, &|i| early(i, edge), place, cx);
            let begins = !chunk[i].words[0].text.starts_with(char::is_lowercase) && !chunk[i - 1].words.last().is_some_and(|w| w.text.ends_with([',', '-']));
            if join == Join::Flow && loose && begins && !cx.tagged {
                join = Join::New;
            }
            if join == Join::New {
                start = i;
            }
            joins.push(join);
        }
        let mut chunk = chunk.into_iter().zip(joins).peekable();
        while let Some((first, _)) = chunk.next() {
            let mut lines = vec![(first, Join::New)];
            while let Some(next) = chunk.next_if(|(_, join)| *join != Join::New) {
                lines.push(next);
            }
            let (paragraph, bottom) = paragraph(lines, above, look, edge, place, cx);
            out.push(Block::Paragraph(paragraph));
            above = Some(bottom);
        }
    }
    above
}

fn join(lines: &[Line], start: usize, i: usize, look: Ragged, early: &dyn Fn(usize) -> bool, place: Place, cx: &Context) -> Join {
    let (last, line) = (&lines[i - 1], &lines[i]);
    let size = line.size;
    if !line.gaps.is_empty() || !last.gaps.is_empty() {
        // Wide gaps are kept, so these lines do not flow. After a number there can be one.
        let only_marker = |l: &Line| l.gaps == [1] && l.marker().is_some();
        if !line.gaps.is_empty() || !(only_marker(last) && i - 1 == start) {
            return Join::New;
        }
    }
    let element = |l: &Line| l.words.iter().find_map(|w| w.tag).map(|t| t.0);
    let broken = early(i - 1);
    if cx.tagged
        && let (Some(a), Some(b)) = (element(last), element(line))
        && !matches!(line.marker(), Some(Marker { kind: super::MarkerKind::Bullet(_), .. }))
    {
        // A list item can have its marker in another element than its text.
        if a != b {
            return Join::New;
        }
        return if broken { Join::Break } else { Join::Flow };
    }
    match look {
        Ragged::Right => {
            let start = lines.iter().map(|l| l.rect[0]).fold(f32::MAX, f32::min);
            return if last.rect[0] - 0.25 * size - line.first_width() > start + 0.3 * size { Join::Break } else { Join::Flow };
        }
        Ragged::Center => {
            let fits = last.rect[2] - last.rect[0] + 0.25 * size + line.first_width() < place.right - place.left - 0.3 * size;
            let same = last.is_bold() == line.is_bold();
            return if !same { Join::New } else if fits { Join::Break } else { Join::Flow };
        }
        Ragged::Left => {}
    }
    if line.backward {
        let indented = line.rect[2] < last.rect[2] - 0.8 * size;
        return if broken || indented { Join::New } else { Join::Flow };
    }
    let first = &lines[start];
    let marker = first.marker();
    // Where lines after the first one start.
    let body = if i - start > 1 { lines[start + 1].rect[0] } else { marker.as_ref().map_or(first.rect[0], |m| m.text_x) };
    if let Some(m) = line.marker() {
        let bullet = matches!(m.kind, super::MarkerKind::Bullet(c) if !matches!(c, '-' | '\u{2013}' | '\u{2014}' | '\u{2212}' | '*' | '>'));
        let hangs = lines.get(i + 1).is_some_and(|n| (n.rect[0] - m.text_x).abs() < 1.5 && (m.text_x - m.x) > 0.5 * size);
        let out = i - start > 1 && line.rect[0] < body - 0.5 * size;
        let same = marker.as_ref().is_some_and(|f| (f.x - m.x).abs() < 2.0);
        if bullet || broken || hangs || out || same {
            return Join::New;
        }
    }
    if broken {
        return Join::New;
    }
    // Then by how they are indented.
    let shift = line.rect[0] - body;
    let indented = if i - start > 1 {
        shift.abs() > 0.45 * size
    } else {
        // The second line shows whether the first one is indented, or the others are.
        shift > 0.45 * size && lines.get(i + 1).is_some_and(|n| n.rect[0] < line.rect[0] - 0.45 * size) && marker.is_none()
    };
    if indented { Join::New } else { Join::Flow }
}

fn paragraph(lines: Vec<(Line, Join)>, above: Option<f32>, look: Ragged, edge: f32, place: Place, cx: &Context) -> (Paragraph, f32) {
    let first = &lines[0].0;
    let last = &lines[lines.len() - 1].0;
    let (size, backward) = (first.size, first.backward);
    let rect = lines.iter().map(|l| l.0.rect).reduce(union).unwrap_or_default();
    let count = lines.len();
    let leading = if count > 1 { (last.base - first.base) / (count - 1) as f32 } else { cx.leading(size) };
    let marker = first.marker();
    let start = marker.as_ref().map_or(first.rect[0], |m| m.x);
    let body = if count > 1 {
        lines[1..].iter().map(|l| l.0.rect[0]).fold(f32::MAX, f32::min)
    } else {
        marker.as_ref().map_or(start, |m| m.text_x)
    };
    let (before_x, after_x) = (rect[0] - place.left, place.right - rect[2]);
    let width = place.right - place.left;

    let full = lines[..count - 1].iter().filter(|l| l.1 != Join::Break).count();
    let ends = |tolerance: f32| lines[..count - 1].iter().filter(|l| (l.0.rect[2] - edge).abs() < tolerance).count();
    let mut align = match look {
        Ragged::Center => Align::Center,
        Ragged::Right => Align::Right,
        Ragged::Left if backward => Align::Left,
        Ragged::Left if marker.is_some() => Align::Left,
        Ragged::Left if count == 1 && !first.gaps.is_empty() => Align::Left,
        // A line by itself between equal gaps.
        Ragged::Left if count == 1 && (before_x - after_x).abs() < 0.02 * width + 1.0 && before_x > 2.0 * size
            || place.cell && count == 1 && (before_x - after_x).abs() < 1.5 && before_x > 2.0 =>
        {
            Align::Center
        }
        Ragged::Left if count == 1 && after_x.abs() < 1.5 && before_x > 0.25 * width => Align::Right,
        Ragged::Left => Align::Left,
    };
    if align == Align::Left && count > 1 && full > 0 && ends(1.2) == count - 1 && !backward {
        align = Align::Justify;
    }
    let (mut left, mut hang) = (0.0, 0.0);
    if matches!(align, Align::Left | Align::Justify) && !backward {
        left = body - place.left;
        hang = start - body;
        if left.abs() < 2.0 {
            (left, hang) = (0.0, hang + left);
        }
        if hang.abs() < 2.0 {
            hang = 0.0;
        }
    }
    if backward && count > 1 {
        let edge = lines[1..].iter().map(|l| l.0.rect[2]).fold(0.0, f32::max);
        hang = edge - first.rect[2];
        if hang.abs() < 2.0 {
            hang = 0.0;
        }
    }
    let far = place.right - edge;
    let right = if count > 2 && far > 1.5 * size && align == Align::Justify { far } else { 0.0 };

    let element = first.words.iter().find_map(|w| w.tag);
    let origin = Origin {
        page: place.page,
        rect,
        size,
        bold: lines.iter().all(|l| l.0.is_bold()),
        font: first.words.iter().max_by_key(|w| w.text.len()).map_or(0, |w| w.runs[0].style.font),
        lines: count,
        open: last.rect[2] > edge - 0.12 * width && last.gaps.is_empty() && look == Ragged::Left || backward && last.rect[0] < place.left + 0.12 * width,
        begins: hang > 2.0,
        marker: marker.clone(),
        role: element.map(|t| t.1),
        element: element.map(|t| t.0),
    };
    let gap = above.map_or(0.0, |a| first.base - a - leading);
    let before = if gap < 1.0 { 0.0 } else { gap.min(120.0) };
    let bottom = last.base;
    let shade = place.rules.area_behind(rect).filter(|_| !place.cell);
    let right = shade.map_or(right, |s| right.max(place.right - s.0[2] - 2.0).max(0.0));
    let shade = shade.map(|s| s.1);
    let (content, tabs) = content(lines, marker.is_some(), place, cx);
    let paragraph = Paragraph { content, align, left, first: hang, right, before, leading, tabs, shade, backward, origin, ..Default::default() };
    (paragraph, bottom)
}

/// Splits a line of a table of contents: what it says, and the number of the page at its end.
fn leader(line: &Line) -> Option<(usize, usize)> {
    let count = line.words.len();
    let last = &line.words[count - 1].text;
    if last.len() > 8 || last.contains("...") || count < 2 {
        return None;
    }
    let dotted = |w: &Word| !w.text.is_empty() && w.text.chars().all(|c| matches!(c, '.' | '\u{B7}' | '\u{2026}' | '_'));
    let from = count - 1 - line.words[..count - 1].iter().rev().take_while(|w| dotted(w)).count();
    let dots: usize = line.words[from..count - 1].iter().map(|w| w.text.chars().map(|c| if c == '\u{2026}' { 3 } else { 1 }).sum::<usize>()).sum();
    (from > 0 && dots >= 3).then_some((from, count - 1))
}

/// Takes the dots out of words such as `Introduction........12`.
fn undotted(line: &mut Line) {
    let mut words = Vec::with_capacity(line.words.len());
    let mut changed = false;
    for word in std::mem::take(&mut line.words) {
        let long = ["....", "\u{2026}\u{2026}"].iter().filter_map(|d| word.text.find(d)).min();
        let Some(at) = long.filter(|_| word.runs.len() < 50) else {
            words.push(word);
            continue;
        };
        let end = at + word.text[at..].find(|c| !matches!(c, '.' | '\u{2026}')).unwrap_or(word.text.len() - at);
        let part = |range: std::ops::Range<usize>| {
            let run = word.runs.iter().rev().find(|r| r.at <= range.start).unwrap_or(&word.runs[0]);
            Word { text: word.text[range].to_string(), runs: vec![super::words::Run { at: 0, ..run.clone() }], ..word.clone() }
        };
        changed = true;
        words.extend([0..at, at..end, end..word.text.len()].into_iter().filter(|r| !r.is_empty()).map(part));
    }
    line.words = words;
    if changed {
        line.gaps.clear();
    }
}

/// Joins the words of lines to text in as few parts as possible.
fn content(lines: Vec<(Line, Join)>, marked: bool, place: Place, cx: &Context) -> (Vec<Inline>, Vec<Tab>) {
    let mut out = Writer::default();
    let mut tabs = vec![];
    let count = lines.len();
    let mut before: Option<Word> = None;
    // Where a drawn line ends that fills a gap at the height of a line of text.
    let drawn = |from: f32, to: f32, base: f32| {
        let fits = |r: &&super::rules::Rule| r.at > base - 1.5 && r.at < base + 5.0 && r.from < from + 0.4 * (to - from) && r.to > to - 0.3 * (to - from) && r.from > from - 4.0;
        place.rules.across.iter().find(fits).map(|r| r.to)
    };
    for (number, (mut line, join)) in lines.into_iter().enumerate() {
        undotted(&mut line);
        let skip = (number == 0 && marked) as usize;
        let leader = leader(&line);
        let words = &line.words;
        for (i, word) in words.iter().enumerate().skip(skip) {
            if let Some((from, to)) = leader
                && i >= from
            {
                if i == to {
                    out.inline(Inline::Tab);
                    out.word(word);
                    tabs.push(Tab { at: place.right - place.left, right: true, leader: Leader::Dots });
                }
                continue;
            }
            if i == skip {
                if let Some(last) = &before {
                    match join {
                        Join::Break => out.inline(Inline::Break),
                        _ => out.between_lines(last, word, cx),
                    }
                }
            } else if line.gaps.contains(&i) && !line.backward {
                let end = words[i..].iter().zip(i..).take_while(|(_, n)| *n == i || !line.gaps.contains(n)).last().map_or(word.rect[2], |(w, _)| w.rect[2]);
                let at_end = (end - place.right).abs() < 3.0 && !line.gaps.iter().any(|g| *g > i);
                let leader = if drawn(words[i - 1].rect[2], word.rect[0], line.base).is_some() { Leader::Line } else { Leader::None };
                let tab = if at_end {
                    Tab { at: place.right - place.left, right: true, leader }
                } else {
                    Tab { at: word.rect[0] - place.left, right: false, leader }
                };
                out.inline(Inline::Tab);
                tabs.push(tab);
            } else if spaced(&words[i - 1], word) || line.gaps.contains(&i) {
                out.space(&words[i - 1], word);
            }
            out.word(word);
        }
        // A line to write on after the last word.
        if let Some(word) = words.last().filter(|_| !line.backward && number + 1 == count)
            && let Some(end) = drawn(word.rect[2], word.rect[2] + 2.0 * line.size, line.base)
            && end - word.rect[2] > 2.5 * line.size
        {
            out.inline(Inline::Tab);
            tabs.push(Tab { at: end.min(place.right) - place.left, right: true, leader: Leader::Line });
        }
        if number + 1 < count {
            before = words.last().cloned();
        }
    }
    (out.done, tabs)
}

#[derive(Default)]
struct Writer {
    done: Vec<Inline>,
}

impl Writer {
    fn inline(&mut self, inline: Inline) {
        self.done.push(inline);
    }

    fn text(&mut self, text: &str, style: Style) {
        match self.done.last_mut() {
            Some(Inline::Text(last, s)) if *s == style => last.push_str(text),
            _ if text.is_empty() => {}
            _ => self.done.push(Inline::Text(text.into(), style)),
        }
    }

    fn word(&mut self, word: &Word) {
        if let Some(picture) = &word.picture {
            return self.inline(inline((**picture).clone()));
        }
        for (i, run) in word.runs.iter().enumerate() {
            let end = word.runs.get(i + 1).map_or(word.text.len(), |r| r.at);
            self.text(&word.text[run.at..end], run.style);
        }
    }

    fn space(&mut self, a: &Word, b: &Word) {
        let (a, b) = (a.runs[a.runs.len() - 1].style, b.runs[0].style);
        // What is only below, behind or around one of them is not below the space.
        let mut style = if a.raised != 0 { b } else { a };
        style.raised = 0;
        style.underline = a.underline && b.underline;
        style.strike = a.strike && b.strike;
        style.highlight = a.highlight.filter(|_| a.highlight == b.highlight);
        style.link = a.link.filter(|_| a.link == b.link);
        style.comment = a.comment.filter(|_| a.comment == b.comment);
        self.text(" ", style);
    }

    fn between_lines(&mut self, a: &Word, b: &Word, cx: &Context) {
        let (Some(end), Some(start)) = (a.text.chars().last(), b.text.chars().next()) else { return self.space(a, b) };
        if is_wide(end) && is_wide(start) {
            return;
        }
        let hyphen = matches!(end, '-' | '\u{AD}' | '\u{2010}') && a.text.chars().count() > 1;
        if hyphen && !a.space {
            if cx.divided(&a.text, &b.text)
                && let Some(Inline::Text(text, _)) = self.done.last_mut()
            {
                text.pop();
            }
            return;
        }
        // An address that did not fit on the line.
        let link = a.runs[a.runs.len() - 1].style.link;
        if link.is_some() && link == b.runs[0].style.link && (a.text.contains("://") || a.text.contains("www.")) && !a.space {
            return;
        }
        self.space(a, b);
    }
}

/// Everything in a table's cell.
pub(crate) fn cell_blocks(words: Vec<Word>, pictures: Vec<Placed>, asides: Vec<Aside>, place: Place, cx: &Context) -> Vec<Block> {
    let segments = super::words::segments(words, &[]);
    let items = segments.into_iter().map(Item::Text).chain(pictures.into_iter().map(Item::Picture)).collect();
    let mut out = blocks(items, place, cx);
    for a in asides {
        out.extend(aside(a, place, cx));
    }
    out
}

