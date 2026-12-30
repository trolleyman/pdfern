//! Puts the pages together: paragraphs that go on over the end of a page, headings, lists and where links lead.
use super::columns::{self, Item, around};
use super::frame::Rect;
use super::lines::Marker;
use super::page::{Page, Shared};
use super::paragraphs::{Context, Place, aside, blocks};
use super::tags::Role;
use super::words::{Style, is_backward, is_wide};
use super::{Across, Block, Destination, Inline, Kind, Layout, Level, MarkerKind, Numbers, Paragraph, Section, Table};
use crate::{Document, Target};
use std::collections::{HashMap, HashSet};

/// The style of most letters, and the size of most in points.
fn body(pages: &[Page]) -> Option<Style> {
    let mut counts: HashMap<Style, usize> = HashMap::new();
    let cells = pages.iter().flat_map(|p| &p.tables).flat_map(|t| &t.cells).flat_map(|c| &c.words);
    let asides = pages.iter().flat_map(|p| &p.asides).flat_map(|a| &a.segments).flat_map(|s| &s.words);
    let mut count = |word: &super::words::Word, weight: usize| {
        for (i, run) in word.runs.iter().enumerate().filter(|(_, r)| r.style.raised == 0) {
            let end = word.runs.get(i + 1).map_or(word.text.len(), |r| r.at);
            let style = Style { underline: false, strike: false, highlight: None, link: None, comment: None, ..run.style };
            *counts.entry(style).or_default() += (end - run.at) * weight;
        }
    };
    pages.iter().flat_map(|p| &p.segments).flat_map(|s| &s.words).for_each(|w| count(w, 4));
    // What is in tables is often smaller, and only counts if there is little else.
    cells.chain(asides).for_each(|w| count(w, 1));
    counts.into_iter().max_by_key(|(s, n)| (*n, s.size, s.font)).map(|c| c.0)
}

fn context(pages: &[Page]) -> Context {
    let mut cx = Context::default();
    let mut gaps: HashMap<u16, HashMap<i32, (usize, f32)>> = HashMap::new();
    let clean = |t: &str| t.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
    let mut divided: Vec<(String, String)> = vec![];
    let (mut elements, mut tagged, mut all): (HashMap<u32, HashSet<(usize, i32)>>, usize, usize) = Default::default();
    for (number, page) in pages.iter().enumerate() {
        let mut lines: Vec<&super::words::Segment> = page.segments.iter().collect();
        lines.sort_by(|a, b| a.base.total_cmp(&b.base));
        for (i, line) in lines.iter().enumerate() {
            let below = lines[i + 1..].iter().take(60).find(|b| {
                let shared = b.rect[2].min(line.rect[2]) - b.rect[0].max(line.rect[0]);
                b.base > line.base + 0.5 * line.size && shared > 0.5 * (b.rect[2] - b.rect[0]).min(line.rect[2] - line.rect[0])
            });
            if let Some(below) = below {
                let gap = below.base - line.base;
                if (below.size - line.size).abs() < 0.05 * line.size && gap < 3.2 * line.size {
                    let entry = gaps.entry((line.size * 2.0).round() as u16).or_default().entry((gap * 2.0).round() as i32).or_default();
                    entry.0 += 1;
                    entry.1 += gap;
                }
                let (a, b) = (&line.words[line.words.len() - 1].text, &below.words[0].text);
                if a.ends_with(['-', '\u{AD}', '\u{2010}']) && b.chars().next().is_some_and(char::is_lowercase) {
                    divided.push((clean(a), clean(b)));
                }
            }
            let last = line.words.len() - 1;
            for (n, word) in line.words.iter().enumerate() {
                all += 1;
                if let Some((element, _)) = word.tag {
                    tagged += 1;
                    elements.entry(element).or_default().insert((number, word.base as i32));
                }
                // The first and last ones can be parts of divided words.
                if n > 0 && n < last && cx.words.len() < 500_000 {
                    cx.words.insert(clean(&word.text));
                }
            }
        }
    }
    for (size, gaps) in gaps {
        if let Some((count, sum)) = gaps.values().copied().max_by_key(|g| (g.0, -(g.1 / g.0 as f32) as i64)) {
            cx.leading.insert(size, sum / count as f32);
        }
    }
    let sure = divided.iter().filter(|(a, b)| cx.words.contains(&format!("{a}{b}"))).count();
    cx.hyphenates = sure >= 2 || divided.len() >= 5 && sure >= 1 || divided.len() > 15;
    let long = elements.values().filter(|l| l.len() > 1).count();
    cx.tagged = tagged * 2 > all && long * 12 > elements.len() && elements.len() > pages.len() * 2;
    cx
}

/// Where the text of pages starts and ends: left, top, right and bottom, from the edges of the page.
struct Margins {
    even: [f32; 4],
    odd: [f32; 4],
    mirrored: bool,
}

fn margins(pages: &[&Page], slides: bool) -> Margins {
    let of = |pages: &[&Page]| -> Option<[f32; 4]> {
        let mut sides: [Vec<f32>; 4] = Default::default();
        for page in pages {
            let text = page.segments.iter().map(|s| s.rect).chain(page.tables.iter().map(|t| t.rect));
            let floating = page.pictures.iter().filter(|p| !p.behind).map(|p| p.rect);
            let content: Vec<Rect> = text.collect();
            let content = if content.is_empty() { floating.collect() } else { content };
            let Some(r) = content.into_iter().reduce(super::frame::union) else { continue };
            for (i, v) in [r[0], r[1], page.size.0 - r[2], page.size.1 - r[3]].into_iter().enumerate() {
                sides[i].push(v);
            }
        }
        if sides[0].is_empty() {
            return None;
        }
        // Single pages with something wide or nearly nothing on them do not count.
        let pick = |values: &mut Vec<f32>| {
            values.sort_by(f32::total_cmp);
            values[if slides { 0 } else { values.len() / 5 }]
        };
        let [left, top, right, bottom] = &mut sides;
        let (left, top, mut right, bottom) = (pick(left), pick(top), pick(right), pick(bottom));
        // The lines of text that is not justified end before the margin, which is mostly as wide as the other one.
        if right > left && right - left < 0.08 * pages[0].size.0 {
            right = left;
        }
        Some([left.max(9.0), top.max(9.0), right.max(9.0), bottom.max(9.0)])
    };
    let every = of(pages).unwrap_or([72.0; 4]);
    let half = |n: usize| pages.iter().skip(n).step_by(2).copied().collect::<Vec<_>>();
    if pages.len() >= 6
        && let (Some(even), Some(odd)) = (of(&half(0)), of(&half(1)))
        && (even[0] - odd[0]).abs() > 6.0
        && (even[0] - odd[2]).abs() < 12.0
        && (even[2] - odd[0]).abs() < 12.0
    {
        return Margins { even, odd, mirrored: true };
    }
    Margins { even: every, odd: every, mirrored: false }
}

/// Takes the text across the pages out of them. What is not on most of them stays as text, and so does what covers a single page fully.
fn watermarks(pages: &mut [Page]) -> Vec<Across> {
    // The same words can be there twice at different angles.
    let key = |a: &Across| (a.text.clone(), (a.angle / 5.0).round() as i32);
    let mut counts: HashMap<(String, i32), usize> = HashMap::new();
    for page in pages.iter() {
        let all: HashSet<_> = page.across.iter().map(|a| key(&a.0)).collect();
        all.into_iter().for_each(|k| *counts.entry(k).or_default() += 1);
    }
    let count = pages.len();
    let mut found: Vec<Across> = vec![];
    for page in pages {
        for (across, text) in std::mem::take(&mut page.across) {
            if counts[&key(&across)] * 4 < count * 3 || count == 1 && across.opacity > 0.95 {
                page.asides.extend(text);
            } else if !found.iter().any(|f| key(f) == key(&across)) {
                found.push(across);
            }
        }
    }
    found
}

pub(crate) fn finish(document: &Document, mut pages: Vec<Page>, shared: Shared, own: Option<Across>) -> Layout {
    let watermarks = own.into_iter().chain(watermarks(&mut pages)).collect();
    let look = body(&pages);
    let size = look.map_or(10.0, |s| s.size as f32 / 2.0);
    let key = |p: &Page| (p.size.0.round() as i32, p.size.1.round() as i32);
    let slides = pages.len() > 1 && pages.iter().all(|p| p.size.0 > p.size.1);
    let all_margins = |pages: &[Page]| {
        let mut groups: HashMap<(i32, i32), Vec<&Page>> = HashMap::new();
        pages.iter().for_each(|p| groups.entry(key(p)).or_default().push(p));
        groups.into_iter().map(|(k, pages)| (k, margins(&pages, slides))).collect::<HashMap<_, _>>()
    };
    let first = all_margins(&pages);
    let heights: Vec<f32> = pages.iter().map(|p| p.size.1).collect();
    let sizes: Vec<_> = pages.iter().map(|p| (key(p), p.size.0)).collect();
    let edges = |i: usize| {
        let m = &first[&sizes[i].0];
        let m = if i % 2 == 0 { m.even } else { m.odd };
        (m[0], sizes[i].1 - m[2])
    };
    let running = super::running::take(&mut pages, size, &edges);
    let margins = all_margins(&pages);
    let mut cx = context(&pages);
    cx.mono = (0..).zip(&shared.fonts).filter(|(_, f)| f.generic == super::Generic::Mono).map(|(i, _)| i).collect();
    let letters = pages.iter().flat_map(|p| &p.segments).flat_map(|s| &s.words).flat_map(|w| w.text.chars());
    let (backward, total) = letters.fold((0, 0), |(b, t), c| (b + is_backward(c) as usize, t + c.is_alphabetic() as usize));
    let backward = backward * 2 > total;

    let mut out = Layout {
        title: document.title(),
        pages: pages.len(),
        only_pictures: pages.iter().filter(|p| p.only_pictures).count(),
        unreadable: pages.iter().filter(|p| p.unreadable).count(),
        body: look,
        body_leading: cx.leading(size),
        fonts: shared.fonts,
        comments: shared.comments,
        header: running.header,
        footer: running.footer,
        plain_first: running.plain_first,
        watermarks,
        mirrored: margins.values().any(|m| m.mirrored),
        ..Default::default()
    };
    // How much room was left at the end of the last page.
    let mut room = 0.0;
    // Pages with a picture behind their text, which can be of any colour.
    let mut covered: HashSet<usize> = HashSet::new();
    let mut frames = vec![];
    for (index, page) in pages.into_iter().enumerate() {
        frames.push(page.frame);
        let m = &margins[&key(&page)];
        let own = if index % 2 == 0 { m.even } else { m.odd };
        let (left, right, bottom) = (own[0], page.size.0 - own[2], page.size.1 - own[3]);
        if page.pictures.iter().any(|p| p.behind) {
            covered.insert(index);
        }
        let place = Place { left, right, page: index, cell: false, rules: &page.rules };
        let items = page.segments.into_iter().map(Item::Text);
        let items = items.chain(page.tables.into_iter().map(Item::Table)).chain(page.pictures.into_iter().map(Item::Picture)).collect();
        let mut zones = columns::zones(items, size, backward);
        let mut end: f32 = 0.0;
        let mut floor: Option<f32> = None;
        if zones.is_empty() {
            zones.push(columns::Zone { columns: vec![vec![vec![]]] });
        }
        let mut asides = Some(page.asides);
        let zone_count = zones.len();
        for (number, zone) in zones.into_iter().enumerate() {
            let columns = places(&zone, left, right);
            let spec: Vec<(f32, f32)> = if columns.len() < 2 {
                vec![]
            } else {
                columns.iter().enumerate().map(|(i, c)| (c.1 - c.0, columns.get(i + 1).map_or(0.0, |n| (n.0 - c.1).max(1.0)))).collect()
            };
            let bottoms: Vec<f32> = zone.columns.iter().map(|c| c.iter().filter_map(|l| around(l)).map(|r| r[3]).fold(0.0, f32::max)).collect();
            let top = zone.columns.iter().flatten().filter_map(|l| around(l)).map(|r| r[1]).fold(f32::MAX, f32::min);
            let lowest = bottoms.iter().copied().fold(0.0, f32::max);
            end = end.max(if spec.is_empty() { lowest } else { bottoms[bottoms.len() - 1] });
            let mut parts: Vec<Vec<Block>> = vec![];
            for (column, (from, to)) in zone.columns.into_iter().zip(&columns) {
                let place = Place { left: *from, right: *to, ..place };
                let mut made: Vec<Block> = vec![];
                let mut above: Option<f32> = None;
                for leaf in column {
                    let rect = around(&leaf);
                    let mut new = blocks(leaf, place, &cx);
                    if let (Some(above), Some(rect), Some(Block::Paragraph(p))) = (above, rect, new.first_mut()) {
                        p.before = (rect[1] - above - 0.2 * size).clamp(0.0, 60.0);
                    }
                    above = rect.map(|r| r[3]).or(above);
                    made.extend(new);
                }
                parts.push(made);
            }
            if number + 1 == zone_count
                && let Some(last) = parts.last_mut()
            {
                asides.take().into_iter().flatten().for_each(|a| last.extend(aside(a, place, &cx)));
            }

            let starts_page = number == 0;
            let height = |b: &Block| match b {
                Block::Paragraph(p) => p.origin.rect[3] - p.origin.rect[1],
                Block::Table(t) => t.rect[3] - t.rect[1],
            };
            let next = parts.iter().flatten().next().map_or(0.0, height);
            // What comes next would have fitted on the last page.
            let breaks = starts_page && index > 0 && (slides || room > 0.12 * page.size.1 && room > next.min(0.4 * page.size.1) + 2.5 * size);
            let margin = [m.even[0], own[1].min(m.even[1]), m.even[2], (m.even[3] - 0.8 * size).max(12.0)];
            let counted = running.first_number.filter(|n| n.0 == index && starts_page).map(|n| n.1);
            let same = counted.is_none() && out.sections.last().is_some_and(|s| {
                let close = |a: &[(f32, f32)], b: &[(f32, f32)]| a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a.0 - b.0).abs() < 15.0 && (a.1 - b.1).abs() < 15.0);
                s.size == page.size && close(&s.columns, &spec)
            });
            if let (Some(floor), Some(Block::Paragraph(p))) = (floor, out.sections.last_mut().and_then(|s| s.blocks.last_mut())) {
                p.after = (top - floor - 0.2 * size).clamp(0.0, 100.0);
            }
            floor = Some(lowest);
            let mut fresh = false;
            if !same {
                let resized = out.sections.last().is_none_or(|s| s.size != page.size);
                out.sections.push(Section { size: page.size, margins: margin, columns: spec.clone(), new_page: resized || breaks || counted.is_some(), first_number: counted, blocks: vec![] });
                fresh = true;
            }
            for (i, mut part) in parts.into_iter().enumerate() {
                let page_break = breaks && i == 0 && !fresh;
                if page_break && matches!(part.first(), Some(Block::Table(_))) {
                    // Only paragraphs can start a page, so there is one that can hardly be seen.
                    part.insert(0, Block::Paragraph(Paragraph { leading: 1.0, ..Default::default() }));
                }
                if let Some(Block::Paragraph(first)) = part.first_mut() {
                    first.page_break = page_break;
                    first.column_break = i > 0 && bottoms[i - 1] < lowest - 4.0 * size && bottoms[i - 1] < bottom - 4.0 * size;
                }
                if part.is_empty() && breaks && !fresh {
                    // An empty page stays one.
                    part.push(Block::Paragraph(Paragraph { page_break: true, ..Default::default() }));
                }
                let stops = breaks && i == 0 || counted.is_some();
                append(&mut out.sections, part, stops, &cx);
            }
        }
        room = bottom - end;
    }
    out.sections.retain(|s| !s.blocks.is_empty());
    headings(document, &mut out, &cx);
    super::notes::notes(&mut out, &heights);
    lists(&mut out);
    out.sections.retain(|s| !s.blocks.is_empty());
    // Word has no comments in headers, and those in notes would only be in the way.
    let running = [&mut out.header, &mut out.footer].into_iter().flat_map(|r| r.all.iter_mut().chain(r.even.iter_mut().flatten()));
    for p in running.chain(out.notes.iter_mut().flat_map(|n| &mut n.paragraphs)) {
        p.content.iter_mut().for_each(|i| if let Inline::Text(_, s) | Inline::PageNumber(s) = i { s.comment = None });
    }
    if out.sections.is_empty() {
        // Nothing on it, but still a page.
        out.sections.push(Section { size: document.page_size(0), margins: [72.0; 4], blocks: vec![Block::Paragraph(Paragraph::default())], ..Default::default() });
    }
    let light = out.header.all.iter().flat_map(|p| &p.content).any(|i| matches!(i, Inline::Picture { .. }));
    for section in &mut out.sections {
        darken(&mut section.blocks, &|p| light || covered.contains(&p.origin.page), false);
    }
    links(&mut out, &shared.links, &frames);
    out
}

/// Where the columns of a zone start and end.
fn places(zone: &columns::Zone, left: f32, right: f32) -> Vec<(f32, f32)> {
    if zone.columns.len() < 2 {
        return vec![(left, right)];
    }
    let mut out: Vec<(f32, f32)> = zone
        .columns
        .iter()
        .map(|column| {
            let rects = column.iter().flatten().filter(|i| !matches!(i, Item::Picture(p) if p.behind)).map(Item::rect);
            rects.fold((f32::MAX, f32::MIN), |(l, r), b| (l.min(b[0]), r.max(b[2])))
        })
        .collect();
    let widest = out.iter().map(|c| c.1 - c.0).fold(0.0, f32::max);
    let starts: Vec<f32> = out.iter().map(|c| c.0).collect();
    for column in &mut out {
        // Columns are as wide as their longest line, and mostly all the same.
        let limit = starts.iter().copied().filter(|s| *s > column.0 + 1.0).fold(right.max(column.1), f32::min);
        if column.1 - column.0 > 0.8 * widest && column.0 + widest < limit - 4.0 {
            column.1 = column.0 + widest;
        }
    }
    out
}

/// Adds what is in the next column or page, joining a paragraph or table that goes on there.
fn append(sections: &mut [Section], mut part: Vec<Block>, stops: bool, cx: &Context) {
    let Some(count) = sections.len().checked_sub(1) else { return };
    // The last section with something in it.
    let last = if sections[count].blocks.is_empty() && count > 0 { count - 1 } else { count };
    let blocks = &mut sections[last].blocks;
    if !stops && !part.is_empty() && !blocks.is_empty() {
        // Notes at the end of a page come in between.
        let at = blocks.len();
        let small = |b: &Block, size: f32| matches!(b, Block::Paragraph(p) if p.origin.size < 0.93 * size);
        match &part[0] {
            Block::Paragraph(first) => {
                let before = (0..at).rev().take(12).find(|i| !small(&blocks[*i], first.origin.size));
                if let Some(Block::Paragraph(p)) = before.map(|i| &mut blocks[i]) {
                    // Figures at the top come after the paragraph that they are in the middle of.
                    let starts = |b: &Block| matches!(b, Block::Paragraph(n) if goes_on(p, n) && text(n).starts_with(char::is_lowercase));
                    let next = if goes_on(p, first) { Some(0) } else { part.iter().take(12).position(starts) };
                    if let Some(next) = next
                        && let Block::Paragraph(next) = part.remove(next)
                    {
                        join(p, next, cx);
                    }
                }
            }
            Block::Table(next) => {
                if let Some(Block::Table(table)) = blocks.last_mut()
                    && next.page == table.page + 1
                    && next.columns.len() == table.columns.len()
                    && next.columns.iter().zip(&table.columns).all(|(a, b)| (a - b).abs() < 4.0)
                    && let Block::Table(next) = part.remove(0)
                {
                    join_tables(table, next);
                }
            }
        }
    }
    sections[count].blocks.extend(part);
}

/// Whether a paragraph goes on with another one, at the start of the next column or page.
fn goes_on(p: &Paragraph, next: &Paragraph) -> bool {
    let (a, b) = (&p.origin, &next.origin);
    let (end, start) = (text(p), text(next));
    let (Some(end), Some(start)) = (end.trim_end().chars().last(), start.trim_start().chars().next()) else { return false };
    let alike = (a.size - b.size).abs() < 0.3 && a.bold == b.bold && a.font == b.font && p.backward == next.backward;
    if let (Some(a), Some(b)) = (a.element, b.element)
        && a == b
    {
        return alike;
    }
    let stops = matches!(end, '.' | '!' | '?' | ':' | ';' | '"' | '\u{201D}' | '\u{3002}');
    alike && a.open && (a.lines > 1 || b.lines > 1 || start.is_lowercase()) && !b.begins && b.marker.is_none() && next.tabs.is_empty() && (!stops || start.is_lowercase())
}

fn join(p: &mut Paragraph, next: Paragraph, cx: &Context) {
    let (end, start) = (text(p), text(&next));
    let (a, b) = (end.split_whitespace().last().unwrap_or_default(), start.split_whitespace().next().unwrap_or_default());
    let hyphen = a.ends_with(['-', '\u{AD}', '\u{2010}']) && a.chars().count() > 1;
    let wide = a.chars().last().is_some_and(is_wide) && b.chars().next().is_some_and(is_wide);
    if hyphen && cx.divided(a, b) {
        if let Some(Inline::Text(text, _)) = p.content.iter_mut().rev().find(|i| matches!(i, Inline::Text(..))) {
            text.pop();
        }
    } else if !hyphen
        && !wide
        && let Some(Inline::Text(text, _)) = p.content.iter_mut().rev().find(|i| matches!(i, Inline::Text(..)))
        && !text.ends_with(' ')
    {
        text.push(' ');
    }
    for inline in next.content {
        match (p.content.last_mut(), inline) {
            (Some(Inline::Text(a, s)), Inline::Text(b, t)) if *s == t => a.push_str(&b),
            (_, inline) => p.content.push(inline),
        }
    }
    p.origin.open = next.origin.open;
    p.origin.lines += next.origin.lines;
    if next.origin.lines > 1 && next.align == super::Align::Justify {
        p.align = next.align;
    }
}

fn join_tables(table: &mut Table, mut next: Table) {
    let words = |row: &super::Row| -> String { row.cells.iter().flat_map(|c| &c.blocks).map(|b| if let Block::Paragraph(p) = b { text(p) } else { String::new() }).collect() };
    let (a, b) = (words(&table.rows[0]), next.rows.first().map(words).unwrap_or_default());
    if a == b && !a.is_empty() {
        table.rows[0].header = true;
        next.rows.remove(0);
    }
    next.rows.iter_mut().for_each(|r| r.header = false);
    table.rows.extend(next.rows);
    (table.page, table.rect) = (next.page, next.rect);
}

/// What a paragraph says, with the marker that it starts with.
pub(crate) fn text(p: &Paragraph) -> String {
    let mut out = String::new();
    if let Some(m) = &p.origin.marker {
        out.push_str(&m.text);
        out.push(' ');
    }
    for inline in &p.content {
        match inline {
            Inline::Text(t, _) => out.push_str(t),
            Inline::Tab | Inline::Break => out.push(' '),
            _ => {}
        }
    }
    out
}

/// Puts the marker back into the text.
pub(crate) fn unmark(p: &mut Paragraph) {
    if let Some(m) = p.origin.marker.take() {
        let hangs = p.first < -2.0;
        p.content.insert(0, if hangs { Inline::Tab } else { Inline::Text(" ".into(), m.style) });
        p.content.insert(0, Inline::Text(m.text, m.style));
    }
}

/// How most of a paragraph looks.
fn look(p: &Paragraph) -> Option<Style> {
    let mut counts: Vec<(Style, usize)> = vec![];
    for inline in &p.content {
        if let Inline::Text(text, style) = inline {
            let style = Style { underline: false, strike: false, highlight: None, link: None, comment: None, raised: 0, ..*style };
            match counts.iter_mut().find(|c| c.0 == style) {
                Some(c) => c.1 += text.len(),
                None => counts.push((style, text.len())),
            }
        }
    }
    counts.into_iter().max_by_key(|c| c.1).map(|c| c.0)
}

/// How deep a heading is by its number: 2 for `3.1 Method`.
fn number_depth(text: &str) -> Option<usize> {
    let first = text.split_whitespace().next()?;
    let parts: Vec<&str> = first.trim_end_matches(['.', ':']).split('.').collect();
    let number = |t: &&str| !t.is_empty() && t.len() < 4 && t.bytes().all(|b| b.is_ascii_digit());
    let lettered = parts[0].len() == 1 && parts[0].bytes().all(|b| b.is_ascii_uppercase()) && (parts.len() > 1 || first.ends_with('.'));
    let sound = (number(&parts[0]) || lettered) && parts[1..].iter().all(number) && first.len() < text.trim().len();
    sound.then_some(parts.len())
}

/// Finds the headings by their size and weight, by bookmarks with the same words, or by what the structure of the document says.
fn headings(document: &Document, out: &mut Layout, _: &Context) {
    let Some(body) = out.body else { return };
    let size = body.size as f32;
    let plain = |t: &str| t.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
    let mut marks: HashMap<String, Vec<(usize, u8)>> = HashMap::new();
    for mark in document.bookmarks() {
        if let Some(Target::Page(page, _)) = mark.target {
            marks.entry(plain(&mark.title)).or_default().push((page, mark.depth as u8 + 1));
        }
    }
    struct Found {
        at: (usize, usize),
        size: u16,
        bold: bool,
        marked: Option<u8>,
        depth: Option<usize>,
        page: usize,
    }
    let mut found: Vec<Found> = vec![];
    let mut by_tag: Vec<((usize, usize), Kind)> = vec![];
    let mut texts = 0;
    for (s, section) in out.sections.iter().enumerate() {
        for (i, block) in section.blocks.iter().enumerate() {
            let Block::Paragraph(p) = block else { continue };
            let words = text(p);
            let words = words.trim();
            let Some(style) = look(p).filter(|_| words.chars().filter(|c| c.is_alphabetic()).count() >= 2) else { continue };
            texts += 1;
            match p.origin.role {
                Some(Role::Heading(n)) => by_tag.push(((s, i), Kind::Heading(n.clamp(1, 6)))),
                Some(Role::Title) => by_tag.push(((s, i), Kind::Title)),
                _ => {}
            }
            let length = words.chars().count();
            if length > 200 || p.origin.lines > 4 || words.contains("___") || p.tabs.iter().any(|t| t.leader == super::Leader::Dots) {
                continue;
            }
            // Bookmarks sometimes leave out the number, or the words before it.
            let key = plain(words);
            let near = |all: &Vec<(usize, u8)>| all.iter().find(|m| m.0.abs_diff(p.origin.page) <= 1).map(|m| m.1);
            let without = plain(words.split_once(' ').map_or("", |w| w.1));
            let marked = marks.get(&key).and_then(near).or_else(|| if number_depth(words).is_some() { marks.get(&without).and_then(near) } else { None });
            let bigger = style.size as f32 >= 1.09 * size && !words.ends_with([',', ';']) && !(words.ends_with('.') && length > 80);
            let next = section.blocks.get(i + 1);
            let alone = match next {
                Some(Block::Paragraph(n)) => !n.origin.bold && n.origin.lines > 0 && !text(n).trim().is_empty(),
                Some(Block::Table(_)) => true,
                None => s + 1 < out.sections.len(),
            };
            let numbered = number_depth(words).is_some();
            let room = p.before > 1.0 || i == 0 || numbered;
            let bold = p.origin.bold && !body.bold && style.size as f32 >= 0.95 * size && alone && room && !words.ends_with(['.', ',', ';', ':']) && p.tabs.is_empty() && length < 120;
            if marked.is_some() || bigger || bold {
                found.push(Found { at: (s, i), size: style.size, bold: style.bold, marked, depth: number_depth(words), page: p.origin.page });
            }
        }
    }
    let mut kinds: Vec<((usize, usize), Kind)> = vec![];
    if by_tag.len() >= 3 || by_tag.len() * 8 > texts && !by_tag.is_empty() {
        kinds = by_tag;
    } else {
        // Those that look the same are of the same level.
        let mut groups: Vec<(u16, bool, Vec<Found>)> = vec![];
        for f in found {
            match groups.iter_mut().find(|g| g.0.abs_diff(f.size) <= 1 && g.1 == f.bold) {
                Some(g) => g.2.push(f),
                None => groups.push((f.size, f.bold, vec![f])),
            }
        }
        groups.sort_by_key(|g| std::cmp::Reverse((g.0, g.1)));
        let mut deepest = 0u8;
        let count = groups.len();
        for (n, (group_size, _, members)) in groups.into_iter().enumerate() {
            let most = |values: Vec<usize>| {
                let mut counts: HashMap<usize, usize> = HashMap::new();
                values.iter().for_each(|v| *counts.entry(*v).or_default() += 1);
                counts.into_iter().max_by_key(|(v, c)| (*c, std::cmp::Reverse(*v)))
            };
            let small = (group_size as f32) < 1.09 * size;
            if small && members.iter().all(|m| m.marked.is_none()) && members.len() * 5 > texts * 2 {
                continue;
            }
            let title = n == 0 && members.len() <= 2 && members[0].page == 0 && members.iter().all(|m| m.depth.is_none() && m.marked.is_none()) && (count > 1 || group_size as f32 > 1.3 * size);
            if title && members.windows(2).all(|m| m[1].at.0 == m[0].at.0 && m[1].at.1 == m[0].at.1 + 1) {
                kinds.extend(members.iter().map(|m| (m.at, Kind::Title)));
                continue;
            }
            let marked = most(members.iter().filter_map(|m| m.marked).map(usize::from).collect());
            let depths = most(members.iter().filter_map(|m| m.depth).collect()).filter(|d| d.1 * 10 >= members.len() * 6);
            let level = marked.or(depths).map_or(deepest + 1, |l| l.0 as u8).clamp(1, 6);
            deepest = deepest.max(level).min(5);
            kinds.extend(members.iter().map(|m| (m.at, Kind::Heading(m.marked.unwrap_or(level).clamp(1, 6)))));
        }
    }
    let mut looks: HashMap<Kind, HashMap<Style, usize>> = HashMap::new();
    for ((s, i), kind) in kinds {
        let Block::Paragraph(p) = &mut out.sections[s].blocks[i] else { continue };
        p.kind = kind;
        unmark(p);
        if let Some(style) = look(p) {
            *looks.entry(kind).or_default().entry(style).or_default() += 1;
        }
    }
    out.headings = looks.into_iter().filter_map(|(k, l)| Some((k, l.into_iter().max_by_key(|(s, n)| (*n, s.size, s.font))?.0))).collect();
    out.headings.sort_by_key(|h| if let Kind::Heading(n) = h.0 { n } else { 0 });
}

/// A list that can go on: for each of its levels where the marker is, and the next number.
struct Open {
    id: usize,
    levels: Vec<(f32, u32)>,
}

fn lists(out: &mut Layout) {
    let mut made: Vec<Vec<Level>> = vec![];
    let mut all: Vec<&mut Paragraph> = vec![];
    let mut cells: Vec<Vec<&mut Paragraph>> = vec![];
    for block in out.sections.iter_mut().flat_map(|s| &mut s.blocks) {
        match block {
            Block::Paragraph(p) => all.push(p),
            Block::Table(t) => {
                for cell in t.rows.iter_mut().flat_map(|r| &mut r.cells) {
                    cells.push(cell.blocks.iter_mut().filter_map(|b| if let Block::Paragraph(p) = b { Some(p) } else { None }).collect());
                }
            }
        }
    }
    number(&mut all, &mut made);
    for cell in &mut cells {
        number(cell, &mut made);
    }
    out.lists = made;
}

/// How a marker reads when a single letter such as `v` is one of the alphabet and no roman number.
fn as_letter(m: &Marker) -> Option<MarkerKind> {
    let MarkerKind::Number { numbers, before, after, .. } = &m.kind else { return None };
    let letter = m.text.chars().find(|c| c.is_ascii_alphabetic()).filter(|_| m.text.chars().filter(|c| c.is_ascii_alphabetic()).count() == 1)?;
    let numbers = match numbers {
        Numbers::LowerRoman => Numbers::LowerLetter,
        Numbers::UpperRoman => Numbers::UpperLetter,
        _ => return None,
    };
    let value = letter.to_ascii_lowercase() as u32 - 'a' as u32 + 1;
    Some(MarkerKind::Number { numbers, value, before: before.clone(), after: after.clone() })
}

/// The same marker without its number.
fn shape(kind: &MarkerKind) -> MarkerKind {
    match kind {
        MarkerKind::Bullet(c) => MarkerKind::Bullet(*c),
        MarkerKind::Number { numbers, before, after, .. } => MarkerKind::Number { numbers: *numbers, value: 0, before: before.clone(), after: after.clone() },
    }
}

fn value(kind: &MarkerKind) -> u32 {
    if let MarkerKind::Number { value, .. } = kind { *value } else { 0 }
}

fn number(paragraphs: &mut [&mut Paragraph], lists: &mut Vec<Vec<Level>>) {
    // Letters that are part of the alphabet after all.
    let found: Vec<Option<(MarkerKind, f32, bool)>> = paragraphs
        .iter()
        .map(|p| p.origin.marker.as_ref().filter(|_| p.kind == Kind::Text).map(|m| (m.kind.clone(), p.left + p.first, p.first < -2.0 && p.origin.lines > 1)))
        .collect();
    let mut kinds: Vec<Option<(MarkerKind, f32, bool)>> = found.clone();
    for i in 0..kinds.len() {
        let Some(letter) = paragraphs[i].origin.marker.as_ref().and_then(as_letter) else { continue };
        let last = kinds[..i].iter().rev().flatten().take(20).find(|k| shape(&k.0) == shape(&letter));
        if last.is_some_and(|l| value(&l.0) + 1 == value(&letter))
            && let Some(kind) = &mut kinds[i]
        {
            kind.0 = letter;
        }
    }
    // Whether another marker makes it likely that this is one, as text can start with a dash or a number as well.
    let sure = |i: usize| {
        let Some((kind, x, hangs)) = &kinds[i] else { return false };
        // The first of a level of its own, with a gap after it that nobody makes with a space.
        let wide = paragraphs[i].first < -0.9 * paragraphs[i].origin.size.max(6.0);
        let beside = || kinds[..i].iter().rev().take(2).chain(kinds[i + 1..].iter().take(2)).flatten().next().is_some();
        let matches = |other: &(MarkerKind, f32, bool), step: i64| {
            shape(&other.0) == shape(kind) && (other.1 - x).abs() < 6.0 && (matches!(kind, MarkerKind::Bullet(_)) || value(&other.0) as i64 - value(kind) as i64 == step)
        };
        match kind {
            MarkerKind::Bullet(c) if !matches!(c, '-' | '\u{2013}' | '\u{2014}' | '\u{2212}' | '*' | 'o' | '>') => true,
            MarkerKind::Bullet(_) => {
                *hangs || wide && beside() || kinds[..i].iter().rev().take(3).flatten().any(|o| matches(o, 0)) || kinds[i + 1..].iter().take(3).flatten().any(|o| matches(o, 0))
            }
            _ => {
                (*hangs || wide && beside()) && value(kind) == 1
                    || kinds[..i].iter().rev().flatten().take(60).any(|o| matches(o, -1))
                    || kinds[i + 1..].iter().flatten().take(60).any(|o| matches(o, 1))
            }
        }
    };
    let sure: Vec<bool> = (0..kinds.len()).map(sure).collect();
    let mut open: Vec<Open> = vec![];
    for (i, p) in paragraphs.iter_mut().enumerate() {
        let Some((kind, x, _)) = kinds[i].clone().filter(|_| sure[i]) else {
            unmark(p);
            continue;
        };
        let v = value(&kind);
        let level = |p: &Paragraph, m: &Marker| Level { marker: kind.clone(), style: m.style, left: p.left, hang: -p.first };
        let Some(marker) = p.origin.marker.take() else { continue };
        let mut place = None;
        for o in open.iter_mut().rev().take(4) {
            let same = |l: &Level| shape(&l.marker) == shape(&kind);
            if let Some(at) = o.levels.iter().position(|l| (l.0 - x).abs() < 5.0) {
                let goes_on = matches!(kind, MarkerKind::Bullet(_)) || o.levels[at].1 == v;
                if same(&lists[o.id][at]) && goes_on {
                    o.levels.truncate(at + 1);
                    o.levels[at].1 = v + 1;
                    place = Some((o.id, at));
                    break;
                }
            } else if o.levels.last().is_some_and(|l| x > l.0) && o.levels.len() < 9 {
                let at = o.levels.len();
                match lists[o.id].get(at) {
                    // Word starts it anew with the number that it had first.
                    Some(l) if !same(l) || value(&l.marker) != v => continue,
                    Some(_) => {}
                    None => lists[o.id].push(level(p, &marker)),
                }
                o.levels.push((x, v + 1));
                place = Some((o.id, at));
                break;
            }
        }
        let place = place.unwrap_or_else(|| {
            lists.push(vec![level(p, &marker)]);
            open.push(Open { id: lists.len() - 1, levels: vec![(x, v + 1)] });
            (lists.len() - 1, 0)
        });
        // The one that went on is the last one now.
        if let Some(at) = open.iter().position(|o| o.id == place.0) {
            let o = open.remove(at);
            open.push(o);
        }
        p.list = Some(place);
    }
}

/// Makes white text dark if what was behind it is not there any more.
fn darken(blocks: &mut [Block], covered: &dyn Fn(&Paragraph) -> bool, filled: bool) {
    let light = |c: [u8; 3]| (c[0] as u32 * 3 + c[1] as u32 * 6 + c[2] as u32) / 10;
    for block in blocks {
        match block {
            Block::Paragraph(p) => {
                if filled || p.shade.is_some() || covered(p) {
                    continue;
                }
                for inline in &mut p.content {
                    if let Inline::Text(_, style) = inline
                        && light(style.color) > 215
                    {
                        style.color = [0; 3];
                    }
                }
            }
            Block::Table(t) => t.rows.iter_mut().flat_map(|r| &mut r.cells).for_each(|c| {
                let filled = c.fill.is_some();
                darken(&mut c.blocks, covered, filled)
            }),
        }
    }
}

/// Finds the paragraphs that links lead to.
fn links(out: &mut Layout, targets: &[Target], frames: &[super::frame::Frame]) {
    let mut places: Vec<(usize, f32, usize, usize)> = vec![];
    for (s, section) in out.sections.iter().enumerate() {
        for (i, block) in section.blocks.iter().enumerate() {
            if let Block::Paragraph(p) = block {
                places.push((p.origin.page, p.origin.rect[3], s, i));
            }
        }
    }
    let mut known: HashMap<(usize, usize), usize> = HashMap::new();
    for target in targets {
        let made = super::address(target).or_else(|| {
            let Target::Page(page, height) = target else { return None };
            let height = height.filter(|_| frames.get(*page).is_some_and(|f| f.turn == 0)).unwrap_or(0.0);
            // The first one that ends below it, or else the last one of the page.
            let on = || places.iter().filter(|p| p.0 == *page);
            let place = on().filter(|p| p.1 > height + 2.0).min_by(|a, b| a.1.total_cmp(&b.1)).or_else(|| on().next_back());
            let (_, _, s, i) = place.or_else(|| places.iter().find(|p| p.0 > *page))?;
            let next = known.len();
            let anchor = *known.entry((*s, *i)).or_insert(next);
            if let Block::Paragraph(p) = &mut out.sections[*s].blocks[*i]
                && !p.anchors.contains(&anchor)
            {
                p.anchors.push(anchor);
            }
            Some(Destination::Anchor(anchor))
        });
        out.links.push(made.unwrap_or(Destination::None));
    }
}
