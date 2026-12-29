//! Headers, footers and page numbers: what is at the same place on page after page.
use super::columns::Item;
use super::frame::{Rect, union};
use super::lines::{Line, roman};
use super::page::{Page, Placed};
use super::paragraphs::{Context, Place, blocks};
use super::words::Segment;
use super::{Align, Block, Float, Inline, Paragraph, Running};
use std::collections::{HashMap, HashSet};

/// A line near the top or bottom of a page.
struct Edge {
    page: usize,
    top: bool,
    /// Its place in the list of lines of that side, from the edge of the page.
    order: usize,
    base: f32,
    size: f32,
    /// With `#` for all numbers.
    text: String,
    /// The numbers in it.
    numbers: Vec<u32>,
    segments: Vec<usize>,
    /// The space between it and the text.
    apart: bool,
    artifact: bool,
}

pub(crate) struct Found {
    pub header: Running,
    pub footer: Running,
    pub plain_first: bool,
    /// A page and its number, from which on they are counted.
    pub first_number: Option<(usize, u32)>,
}

/// Without numbers, and what these are. Only text that is nothing but a roman number counts as one.
fn numbered(text: &str) -> (String, Vec<u32>) {
    let (mut out, mut numbers, mut digits) = (String::new(), vec![], String::new());
    for c in text.chars().chain(['\0']) {
        if c.is_ascii_digit() {
            digits.push(c);
            continue;
        }
        if !digits.is_empty() {
            out.push('#');
            numbers.push(digits.parse().unwrap_or(u32::MAX));
            digits.clear();
        }
        if c != '\0' && !c.is_whitespace() {
            out.push(c);
        }
    }
    if let Some(value) = roman(&text.trim().to_lowercase()) {
        return ("@".into(), vec![value]);
    }
    (out, numbers)
}

fn edges(index: usize, page: &Page) -> Vec<Edge> {
    let mut rows: Vec<(f32, Vec<usize>)> = vec![];
    let mut order: Vec<usize> = (0..page.segments.len()).collect();
    order.sort_by(|a, b| page.segments[*a].base.total_cmp(&page.segments[*b].base));
    for i in order {
        let s = &page.segments[i];
        match rows.last_mut() {
            Some(row) if s.base - row.0 < 0.35 * s.size => row.1.push(i),
            _ => rows.push((s.base, vec![i])),
        }
    }
    let high = page.size.1;
    let edge = |top: bool, order: usize, at: usize| {
        let (base, segments) = &rows[at];
        let pieces: Vec<Segment> = segments.iter().map(|i| page.segments[*i].clone()).collect();
        let line = Line::new(pieces);
        let (text, numbers) = numbered(&line.text());
        let near = if top { base / high < 0.2 } else { base / high > 0.8 };
        let next = if top { rows.get(at + 1) } else { at.checked_sub(1).and_then(|i| rows.get(i)) };
        let apart = next.is_none_or(|n| (n.0 - base).abs() > 1.5 * line.size);
        let artifact = line.words.iter().all(|w| w.artifact);
        near.then(|| Edge { page: index, top, order, base: *base, size: line.size, text, numbers, segments: segments.clone(), apart, artifact })
    };
    let tops = (0..rows.len().min(3)).filter_map(|i| edge(true, i, i));
    let bottoms = (0..rows.len().min(3)).filter_map(|i| edge(false, i, rows.len() - 1 - i));
    tops.chain(bottoms).collect()
}

/// Takes headers and footers out of the pages.
pub(crate) fn take(pages: &mut [Page], body: f32, edges_of: &dyn Fn(usize) -> (f32, f32)) -> Found {
    let count = pages.len();
    let mut all: Vec<Edge> = pages.iter().enumerate().flat_map(|(i, p)| edges(i, p)).collect();
    let mut by_page: Vec<Vec<usize>> = vec![vec![]; count];
    all.iter().enumerate().for_each(|(i, e)| by_page[e.page].push(i));
    let same = |a: &Edge, b: &Edge| {
        let step = |x: u32, y: u32| y as i64 - x as i64 == b.page as i64 - a.page as i64;
        let advances = || a.numbers.iter().zip(&b.numbers).any(|(x, y)| step(*x, *y));
        // Other numbers in it have to be the same, or it is a list of values.
        let sound = a.numbers.iter().zip(&b.numbers).all(|(x, y)| x == y || step(*x, *y));
        let bare = !a.text.chars().any(char::is_alphabetic) || a.text == "@";
        a.top == b.top && (a.base - b.base).abs() < 3.0 && a.text == b.text && (a.size - b.size).abs() < 0.6 && sound && (!bare || advances())
    };
    // How many pages say the same at the same place, also if they are far apart.
    let mut totals: HashMap<(bool, &str, i32), usize> = HashMap::new();
    for e in &all {
        *totals.entry((e.top, e.text.as_str(), (e.base / 3.0).round() as i32)).or_default() += 1;
    }
    let total = |e: &Edge| (-1..=1).filter_map(|i| totals.get(&(e.top, e.text.as_str(), (e.base / 3.0).round() as i32 + i))).sum::<usize>();
    let mut found: Vec<bool> = all.iter().map(|e| {
        let near = (e.page.saturating_sub(2)..(e.page + 3).min(count)).filter(|p| *p != e.page && pages[*p].size == pages[e.page].size);
        let alike = near.filter(|p| by_page[*p].iter().any(|o| same(e, &all[*o]))).count();
        let number = !e.text.chars().any(char::is_alphabetic) || e.text == "@" || e.text.to_lowercase().contains("page#");
        let small = e.size < 1.25 * body;
        small && !e.text.is_empty() && (alike >= if number || count <= 3 { 1 } else { 2 } || alike >= 1 && (e.artifact || total(e) >= 3))
    }).collect();
    // Lines closer to the edge than a header are none by chance, and the title of a chapter can change with every page.
    let mut slots: HashMap<(bool, i32), HashSet<usize>> = HashMap::new();
    for (e, _) in all.iter().zip(&found).filter(|(_, f)| **f) {
        slots.entry((e.top, (e.base / 2.0).round() as i32)).or_default().insert(e.page);
    }
    let first = found.clone();
    for (i, e) in all.iter().enumerate() {
        let at = (e.base / 2.0).round() as i32;
        let used: usize = (at - 1..=at + 1).filter_map(|a| slots.get(&(e.top, a))).map(HashSet::len).max().unwrap_or(0);
        let small = e.size < 1.15 * body;
        if !found[i] && small && e.apart && (0..e.order).all(|o| by_page[e.page].iter().any(|i| all[*i].top == e.top && all[*i].order == o && first[*i])) && (used * 10 >= count * 3 && used >= 3 || e.artifact && count > 1) {
            found[i] = true;
        }
    }
    // Everything further out has to be one as well, and few pages have to leave no doubt.
    let whole: Vec<bool> = all.iter().enumerate().map(|(i, e)| {
        let edge = if e.top { e.base / pages[e.page].size.1 } else { 1.0 - e.base / pages[e.page].size.1 };
        let outer = by_page[e.page].iter().filter(|o| all[**o].top == e.top && all[**o].order < e.order).all(|o| found[*o]);
        // Between them and the text there is a gap, which may be further on.
        let ends = by_page[e.page].iter().any(|o| found[*o] && all[*o].top == e.top && all[*o].order >= e.order && all[*o].apart);
        found[i] && outer && ends && (count > 3 || e.order < 2 && edge < 0.12 && (e.apart || e.order == 0 && by_page[e.page].iter().any(|o| found[*o] && all[*o].top == e.top && all[*o].order == 1 && all[*o].apart)))
    }).collect();
    let mut keep = whole.iter();
    all.retain(|_| *keep.next().unwrap_or(&false));

    // The number of a page, if they are counted from another one than the first.
    let mut shifts: HashMap<i64, usize> = HashMap::new();
    for e in all.iter().filter(|e| e.text != "@") {
        e.numbers.iter().for_each(|n| *shifts.entry(*n as i64 - e.page as i64).or_default() += 1);
    }
    let shift = shifts.into_iter().filter(|(_, n)| *n >= 2).max_by_key(|(s, n)| (*n, -s.abs())).map(|s| s.0);

    let mut header = side(pages, &all, true, shift, edges_of);
    let footer = side(pages, &all, false, shift, edges_of);
    let on_first = all.iter().any(|e| e.page == 0);
    let pictures = pictures(pages);
    if !pictures.is_empty() {
        // They hang from the first paragraph.
        for paragraphs in std::iter::once(&mut header.all).chain(&mut header.even) {
            if paragraphs.is_empty() {
                paragraphs.push(Paragraph::default());
            }
            for p in &pictures {
                let float = Some(Float { x: p.rect[0], y: p.rect[1], behind: true });
                paragraphs[0].content.insert(0, Inline::Picture { picture: p.picture.clone(), size: (p.rect[2] - p.rect[0], p.rect[3] - p.rect[1]), float });
            }
        }
    }
    let gone: HashSet<(usize, usize)> = all.iter().flat_map(|e| e.segments.iter().map(|s| (e.page, *s))).collect();
    for (i, page) in pages.iter_mut().enumerate() {
        // The line between a header and the text goes with it.
        for e in all.iter().filter(|e| e.page == i) {
            page.rules.across.retain(|r| (r.at - e.base).abs() > 1.8 * e.size);
        }
        let mut at = 0;
        page.segments.retain(|_| {
            at += 1;
            !gone.contains(&(i, at - 1))
        });
    }
    Found { header, footer, plain_first: count > 1 && !on_first && !all.is_empty() && pictures.is_empty(), first_number: shift.filter(|s| *s != 1).map(|s| if s >= 0 { (0, s as u32) } else { ((1 - s) as usize, 1) }) }
}

/// Pictures that most pages have at the same place, such as a logo or what is behind slides.
fn pictures(pages: &mut [Page]) -> Vec<Placed> {
    let mut places: HashMap<(u32, [i32; 4]), Vec<usize>> = HashMap::new();
    let key = |p: &Placed| p.id.map(|id| (id, p.rect.map(|v| (v / 2.0).round() as i32)));
    for (i, page) in pages.iter().enumerate() {
        page.pictures.iter().filter_map(key).for_each(|k| places.entry(k).or_default().push(i));
    }
    let count = pages.len();
    places.retain(|_, on| on.len() >= 3 && on.len() * 10 >= count * 7);
    let mut out: Vec<Placed> = vec![];
    for page in pages {
        page.pictures.retain(|p| {
            let common = key(p).is_some_and(|k| places.contains_key(&k));
            if common && !out.iter().any(|o| key(o) == key(p)) {
                out.push(p.clone());
            }
            !common
        });
    }
    out
}

/// The paragraphs at one side of the pages.
fn side(pages: &[Page], all: &[Edge], top: bool, shift: Option<i64>, edges_of: &dyn Fn(usize) -> (f32, f32)) -> Running {
    let mut on: HashMap<usize, Vec<&Edge>> = HashMap::new();
    all.iter().filter(|e| e.top == top).for_each(|e| on.entry(e.page).or_default().push(e));
    let rect = |e: &Edge| e.segments.iter().map(|s| pages[e.page].segments[*s].rect).reduce(union).unwrap_or_default();
    let far = |e: &&Edge| if top { rect(e)[1] } else { pages[e.page].size.1 - rect(e)[3] };
    let distance = all.iter().filter(|e| e.top == top).map(|e| far(&e)).fold(f32::MAX, f32::min);
    let mut one = |parity: usize| -> Option<(String, Vec<Paragraph>)> {
        let mut texts: HashMap<String, Vec<usize>> = HashMap::new();
        for (page, edges) in &mut on {
            if page % 2 == parity {
                edges.sort_by(|a, b| a.base.total_cmp(&b.base));
                texts.entry(edges.iter().map(|e| e.text.as_str()).collect::<Vec<_>>().join("\n")).or_default().push(*page);
            }
        }
        let total: usize = texts.values().map(Vec::len).sum();
        let (text, on_pages) = texts.into_iter().max_by_key(|(t, p)| (p.len(), std::cmp::Reverse(p[0]), t.clone()))?;
        let page = *on_pages.iter().min()?;
        let segments: Vec<Segment> = on[&page].iter().flat_map(|e| &e.segments).map(|s| pages[page].segments[*s].clone()).collect();
        let around: Rect = segments.iter().map(|s| s.rect).reduce(union)?;
        let (left, right) = edges_of(page);
        let rules = &pages[page].rules;
        let place = Place { left: left.min(around[0]), right: right.max(around[2]), page, cell: false, rules };
        let number = shift.map(|s| (page as i64 + s).to_string());
        let common = on_pages.len() * 2 > total || total <= 2;
        let mut paragraphs: Vec<Paragraph> = blocks(segments.into_iter().map(Item::Text).collect(), place, &Context::default())
            .into_iter()
            .filter_map(|b| if let Block::Paragraph(p) = b { Some(p) } else { None })
            .collect();
        // Which of the numbers goes up from page to page.
        let of = |page: usize| -> Vec<u32> { on.get(&page).iter().flat_map(|e| e.iter()).flat_map(|e| e.numbers.clone()).collect() };
        let all_numbers = of(page);
        let counts = |k: usize| on_pages.iter().filter(|p| of(**p).get(k).is_some_and(|n| shift.is_some_and(|s| *n as i64 == **p as i64 + s))).count();
        let which = (0..all_numbers.len()).find(|k| counts(*k) * 2 > on_pages.len() && counts(*k) > 1 || on_pages.len() == 1 && counts(*k) == 1);
        let mut passed = 0;
        for p in &mut paragraphs {
            super::finish::unmark(p);
            if let (Some(number), Some(which)) = (&number, which) {
                put_number(p, number, which, &mut passed);
            }
        }
        if !common {
            // The rest is different on each page, such as the title of a chapter.
            let has = |p: &Paragraph| p.content.iter().find(|i| matches!(i, Inline::PageNumber(_))).cloned();
            let number = paragraphs.iter().find_map(has)?;
            let align = if parity == 1 && around[0] < left + 5.0 { Align::Left } else { Align::Right };
            return Some(("#".into(), vec![Paragraph { content: vec![number], align, ..Default::default() }]));
        }
        Some((text, paragraphs))
    };
    let (odd, even) = (one(0), one(1));
    let distance = if distance == f32::MAX { 36.0 } else { distance.clamp(10.0, 200.0) };
    match (odd, even) {
        (Some(odd), Some(even)) if odd.0 == even.0 && odd.1.iter().map(|p| p.align).eq(even.1.iter().map(|p| p.align)) => Running { all: odd.1, even: None, distance },
        (Some(odd), Some(even)) => Running { all: odd.1, even: Some(even.1), distance },
        // With few pages, there may just be none for the other side.
        (Some(one), None) | (None, Some(one)) if pages.len() <= 3 => Running { all: one.1, even: None, distance },
        (Some(odd), None) => Running { all: odd.1, even: Some(vec![]), distance },
        (None, Some(even)) => Running { all: vec![], even: Some(even.1), distance },
        (None, None) => Running { all: vec![], even: None, distance },
    }
}

/// Puts the number of the page in place of one of the numbers in the text.
fn put_number(p: &mut Paragraph, number: &str, which: usize, passed: &mut usize) {
    for i in 0..p.content.len() {
        let Inline::Text(text, style) = &p.content[i] else { continue };
        let mut at = 0;
        while let Some(start) = text[at..].find(|c: char| c.is_ascii_digit()).map(|s| s + at) {
            let end = text[start..].find(|c: char| !c.is_ascii_digit()).map_or(text.len(), |e| e + start);
            *passed += 1;
            if *passed == which + 1 && &text[start..end] == number {
                let (before, after, style) = (text[..start].to_string(), text[end..].to_string(), *style);
                let parts = [Inline::Text(before, style), Inline::PageNumber(style), Inline::Text(after, style)];
                p.content.splice(i..=i, parts.into_iter().filter(|p| !matches!(p, Inline::Text(t, _) if t.is_empty())));
                return;
            }
            at = end;
        }
    }
}
