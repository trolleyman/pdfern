//! Joins letters to words, and words to pieces of lines.
use super::frame::{Frame, Rect, union};
use super::tags::Tag;
use crate::collect::Letter;
use std::collections::HashMap;

/// How text looks.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Style {
    /// Its place in the list of fonts.
    pub font: u16,
    /// In half points.
    pub size: u16,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub color: [u8; 3],
    /// 1 for small and raised, -1 for small and lowered.
    pub raised: i8,
    pub highlight: Option<[u8; 3]>,
    /// Its place in the list of links.
    pub link: Option<u32>,
    /// Its place in the list of comments.
    pub comment: Option<u32>,
}

/// A part of a word in one style.
#[derive(Clone, Debug)]
pub(crate) struct Run {
    /// Where it starts in the word.
    pub at: usize,
    pub style: Style,
    pub base: f32,
    pub size: f32,
}

#[derive(Clone, Debug)]
pub(crate) struct Word {
    pub text: String,
    pub runs: Vec<Run>,
    pub rect: Rect,
    /// The height of the line it stands on.
    pub base: f32,
    pub size: f32,
    /// The file has a space after it.
    pub space: bool,
    pub tag: Option<Tag>,
    pub artifact: bool,
    /// A small picture in place of a word.
    pub picture: Option<Box<super::page::Placed>>,
}

/// Words that follow each other on a line.
#[derive(Clone, Debug)]
pub(crate) struct Segment {
    pub words: Vec<Word>,
    pub rect: Rect,
    pub base: f32,
    pub size: f32,
}

/// Letters closer than this belong to a word, in parts of the text size.
const JOINED: f32 = 0.17;
/// A gap that is no space between words any more.
const APART: f32 = 0.95;

/// Letters that fonts draw as one, but that nobody types.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\u{FB00}' => out.push_str("ff"),
            '\u{FB01}' => out.push_str("fi"),
            '\u{FB02}' => out.push_str("fl"),
            '\u{FB03}' => out.push_str("ffi"),
            '\u{FB04}' => out.push_str("ffl"),
            '\u{FB05}' | '\u{FB06}' => out.push_str("st"),
            '\u{200B}' | '\u{FEFF}' | '\u{FFFE}' | '\u{FFFF}' => {}
            c if c.is_control() && !c.is_whitespace() => {}
            '\u{FE80}'..='\u{FEFC}' => arabic(c, &mut out),
            c => out.push(c),
        }
    }
    out
}

/// A letter with an accent that is drawn by itself.
fn accented(accent: char, letter: char) -> Option<char> {
    const ALL: [(char, &str, &str); 9] = [
        ('\u{A8}', "aeiouyAEIOU\u{131}", "\u{E4}\u{EB}\u{EF}\u{F6}\u{FC}\u{FF}\u{C4}\u{CB}\u{CF}\u{D6}\u{DC}\u{EF}"),
        ('\u{B4}', "aeiouycnszAEIOU\u{131}", "\u{E1}\u{E9}\u{ED}\u{F3}\u{FA}\u{FD}\u{107}\u{144}\u{15B}\u{17A}\u{C1}\u{C9}\u{CD}\u{D3}\u{DA}\u{ED}"),
        ('`', "aeiouAEIOU\u{131}", "\u{E0}\u{E8}\u{EC}\u{F2}\u{F9}\u{C0}\u{C8}\u{CC}\u{D2}\u{D9}\u{EC}"),
        ('\u{2C6}', "aeiouAEIOU\u{131}", "\u{E2}\u{EA}\u{EE}\u{F4}\u{FB}\u{C2}\u{CA}\u{CE}\u{D4}\u{DB}\u{EE}"),
        ('\u{2DC}', "anoANO", "\u{E3}\u{F1}\u{F5}\u{C3}\u{D1}\u{D5}"),
        ('\u{2C7}', "cszrenCSZRE", "\u{10D}\u{161}\u{17E}\u{159}\u{11B}\u{148}\u{10C}\u{160}\u{17D}\u{158}\u{11A}"),
        ('\u{B8}', "csCS", "\u{E7}\u{15F}\u{C7}\u{15E}"),
        ('\u{2DA}', "auAU", "\u{E5}\u{16F}\u{C5}\u{16E}"),
        ('\u{2D8}', "agAG", "\u{103}\u{11F}\u{102}\u{11E}"),
    ];
    let (_, from, to) = ALL.iter().find(|a| a.0 == accent)?;
    to.chars().nth(from.chars().position(|c| c == letter)?)
}

/// The letter itself for one of its shapes at the start, middle or end of a word, as nobody types those either.
fn arabic(c: char, out: &mut String) {
    // Where the shapes of each letter start.
    const STARTS: [(u32, &str); 40] = [
        (0xFE80, "\u{621}"), (0xFE81, "\u{622}"), (0xFE83, "\u{623}"), (0xFE85, "\u{624}"), (0xFE87, "\u{625}"), (0xFE89, "\u{626}"),
        (0xFE8D, "\u{627}"), (0xFE8F, "\u{628}"), (0xFE93, "\u{629}"), (0xFE95, "\u{62A}"), (0xFE99, "\u{62B}"), (0xFE9D, "\u{62C}"),
        (0xFEA1, "\u{62D}"), (0xFEA5, "\u{62E}"), (0xFEA9, "\u{62F}"), (0xFEAB, "\u{630}"), (0xFEAD, "\u{631}"), (0xFEAF, "\u{632}"),
        (0xFEB1, "\u{633}"), (0xFEB5, "\u{634}"), (0xFEB9, "\u{635}"), (0xFEBD, "\u{636}"), (0xFEC1, "\u{637}"), (0xFEC5, "\u{638}"),
        (0xFEC9, "\u{639}"), (0xFECD, "\u{63A}"), (0xFED1, "\u{641}"), (0xFED5, "\u{642}"), (0xFED9, "\u{643}"), (0xFEDD, "\u{644}"),
        (0xFEE1, "\u{645}"), (0xFEE5, "\u{646}"), (0xFEE9, "\u{647}"), (0xFEED, "\u{648}"), (0xFEEF, "\u{649}"), (0xFEF1, "\u{64A}"),
        (0xFEF5, "\u{644}\u{622}"), (0xFEF7, "\u{644}\u{623}"), (0xFEF9, "\u{644}\u{625}"), (0xFEFB, "\u{644}\u{627}"),
    ];
    let at = STARTS.partition_point(|s| s.0 <= c as u32);
    out.push_str(STARTS[at.max(1) - 1].1);
}

pub(crate) fn is_wide(c: char) -> bool {
    matches!(c as u32, 0x2E80..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFFEF | 0x20000..=0x3FFFF)
}

/// Whether a letter is written from right to left.
pub(crate) fn is_backward(c: char) -> bool {
    matches!(c as u32, 0x590..=0x8FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFC | 0x10800..=0x10FFF | 0x1E800..=0x1EFFF)
}

/// Joins letters to words, in the order in which they are drawn. `walls` are upright lines that no word goes through.
pub(crate) fn words(letters: &[(Letter, Style, Option<Tag>)], frame: &Frame, walls: &[(f32, f32, f32)]) -> Vec<Word> {
    let mut words: Vec<Word> = vec![];
    let mut open = false;
    // The letters of the last word, for those that are read from right to left.
    let mut parts: Vec<(f32, String, Run)> = vec![];
    // Where the last letter ends.
    let mut edge = 0.0f32;
    // Where each letter is, to notice those that are drawn twice to look bold, or with a shadow.
    let mut places: HashMap<(i32, i32), Vec<(f32, f32, usize)>> = HashMap::new();
    let mut texts: Vec<&str> = vec![];
    for (letter, style, tag) in letters {
        if letter.text.is_empty() {
            continue;
        }
        if letter.text.chars().all(char::is_whitespace) {
            if let Some(last) = words.last_mut() {
                last.space = true;
            }
            open = false;
            continue;
        }
        let (from, to) = (frame.point(letter.from), frame.point(letter.to));
        let (x0, x1, base, size) = (from.0.min(to.0), from.0.max(to.0), (from.1 + to.1) / 2.0, letter.size.max(0.5));
        let cell = ((from.0 / 4.0).floor() as i32, (base / 4.0).floor() as i32);
        let near = (size * 0.12).min(3.0);
        let twice = (-1..=1).flat_map(|i| (-1..=1).map(move |j| (cell.0 + i, cell.1 + j))).any(|c| {
            let there = places.get(&c).map_or(&[][..], Vec::as_slice);
            there.iter().any(|(x, y, t)| (x - from.0).abs() < near && (y - base).abs() < near && texts[*t] == letter.text)
        });
        if twice {
            continue;
        }
        places.entry(cell).or_default().push((from.0, base, texts.len()));
        texts.push(&letter.text);

        let text = plain(&letter.text);
        if text.is_empty() {
            continue;
        }
        let rect = [x0, base - 0.8 * size, x1, base + 0.2 * size];
        let run = Run { at: 0, style: *style, base, size };
        if let Some(last) = words.last_mut().filter(|_| open) {
            let end = &last.runs[last.runs.len() - 1];
            let high = size.max(end.size);
            let back = text.chars().chain(last.text.chars()).any(is_backward);
            // Some files draw these letters in the order of reading, and others from left to right.
            let gap = if back && x1 < last.rect[0] + 0.3 * size { last.rect[0] - x1 } else { x0 - last.rect[2] };
            let level = (base - end.base).abs() < 0.08 * high;
            // Raised and lowered letters are smaller, or go back to the line of the word.
            let beside = (base - end.base).abs() < 0.65 * high && (size < 0.9 * end.size || end.size < 0.9 * size || (base - last.base).abs() < 0.08 * high);
            let wall = walls.iter().any(|(x, top, bottom)| *x > last.rect[2] - 0.2 * size && *x < x0 + 0.2 * size && *top < base - 0.3 * size && *bottom > base - 0.3 * size);
            if (level || beside) && gap < JOINED * high && gap > -0.35 * high && !wall && last.artifact == letter.artifact {
                parts.push((x0, text.clone(), run.clone()));
                if end.style != *style || !level || (end.size - size).abs() > 0.02 * high {
                    last.runs.push(Run { at: last.text.len(), ..run });
                }
                // Some files draw the dots or accent of a letter by themselves, before it.
                let whole = last.text.chars().last().filter(|_| x0 < edge - 0.12 * size).zip(text.chars().next()).and_then(|(a, c)| accented(a, c));
                if let Some(whole) = whole {
                    last.text.pop();
                    last.text.push(whole);
                    let at = last.text.len() - whole.len_utf8();
                    last.runs.iter_mut().for_each(|r| r.at = r.at.min(at));
                } else {
                    last.text.push_str(&text);
                }
                last.rect = union(last.rect, rect);
                edge = x1;
                continue;
            }
        }
        edge = x1;
        backwards(&mut words, &mut parts);
        parts.push((x0, text.clone(), run.clone()));
        words.push(Word { text, runs: vec![run], rect, base, size, space: false, tag: *tag, artifact: letter.artifact, picture: None });
        open = true;
    }
    backwards(&mut words, &mut parts);
    for word in &mut words {
        settle(word);
    }
    words
}

/// Puts the letters of the last word in the order of reading, if it is written from right to left.
fn backwards(words: &mut [Word], parts: &mut Vec<(f32, String, Run)>) {
    let mut parts = std::mem::take(parts);
    let Some(word) = words.last_mut().filter(|w| w.text.chars().any(is_backward)) else { return };
    // Numbers and other letters within it still run from left to right.
    parts.sort_by(|a, b| b.0.total_cmp(&a.0));
    let forward = |p: &(f32, String, Run)| p.1.chars().all(|c| c.is_alphanumeric() && !is_backward(c));
    let mut at = 0;
    while at < parts.len() {
        let end = at + parts[at..].iter().take_while(|p| forward(p)).count();
        parts[at..end].reverse();
        at = end + 1;
    }
    (word.text, word.runs) = (String::new(), vec![]);
    for (_, text, run) in parts {
        if word.runs.last().is_none_or(|r| r.style != run.style || r.base != run.base) {
            word.runs.push(Run { at: word.text.len(), ..run });
        }
        word.text.push_str(&text);
    }
}

/// Gives a word the line and size that most of it has.
fn settle(word: &mut Word) {
    let end = |i: usize| word.runs.get(i + 1).map_or(word.text.len(), |r| r.at);
    let weight = |i: usize| (word.runs[i].size * 8.0) as usize * 100 + word.text[word.runs[i].at..end(i)].chars().count();
    if let Some(best) = (0..word.runs.len()).max_by_key(|i| weight(*i)) {
        (word.base, word.size) = (word.runs[best].base, word.runs[best].size);
    }
}

impl Segment {
    fn new(word: Word) -> Segment {
        Segment { rect: word.rect, base: word.base, size: word.size, words: vec![word] }
    }

    fn join(&mut self, other: Segment) {
        self.rect = union(self.rect, other.rect);
        let letters = |s: &Segment| s.words.iter().map(|w| w.text.len()).sum::<usize>();
        // The larger letters say where the line is, as small ones may be raised.
        if other.size > self.size * 1.1 || other.size > self.size * 0.9 && letters(&other) > letters(self) {
            (self.base, self.size) = (other.base, other.size);
        }
        self.words.extend(other.words);
    }

    pub fn text(&self) -> String {
        let mut out = String::new();
        for (i, word) in self.words.iter().enumerate() {
            if i > 0 && spaced(&self.words[i - 1], word) {
                out.push(' ');
            }
            out.push_str(&word.text);
        }
        out
    }
}

/// Whether there is a space between two words that follow each other.
pub(crate) fn spaced(a: &Word, b: &Word) -> bool {
    let gap = if b.rect[0] >= a.rect[0] { b.rect[0] - a.rect[2] } else { a.rect[0] - b.rect[2] };
    // A raised number is right behind its word, and the space comes after it.
    let raised = b.size < 0.86 * a.size && b.base < a.base && gap < 0.12 * a.size;
    (a.space || gap > JOINED * a.size.max(b.size)) && !raised
}

/// Joins words to pieces of lines. Those far apart stay apart, as they can belong to other columns.
pub(crate) fn segments(words: Vec<Word>, walls: &[(f32, f32, f32)]) -> Vec<Segment> {
    let wall = |a: &Rect, b: &Rect, y: f32| {
        let (l, r) = if a[0] < b[0] { (a[2], b[0]) } else { (b[2], a[0]) };
        walls.iter().any(|(x, top, bottom)| *x > l - 1.0 && *x < r + 1.0 && *top < y && *bottom > y)
    };
    let mut all: Vec<Segment> = vec![];
    for word in words {
        // Mostly it goes on with the last one.
        if let Some(last) = all.last_mut() {
            let end = &last.words[last.words.len() - 1];
            let high = last.size.max(word.size);
            let back = |w: &Word| w.text.chars().any(is_backward);
            let gap = if word.rect[0] < last.rect[0] && (back(&word) || back(end)) { last.rect[0] - word.rect[2] } else { word.rect[0] - last.rect[2] };
            let near = if end.space { APART } else { 0.7 };
            let level = (word.base - last.base).abs() < 0.1 * high || (word.base - last.base).abs() < 0.55 * high && word.size.min(last.size) < 0.85 * high && gap < 0.45 * high;
            let small = word.size > 0.4 * last.size && last.size > 0.4 * word.size;
            if level && small && gap < near * high && gap > -0.35 * high && last.words[0].artifact == word.artifact && !wall(&last.rect, &word.rect, word.base - 0.3 * word.size) {
                last.join(Segment::new(word));
                continue;
            }
        }
        all.push(Segment::new(word));
    }
    // Then by where they are, as some files draw the parts of a line in any order.
    all.sort_by(|a, b| a.base.total_cmp(&b.base));
    let mut done: Vec<Segment> = vec![];
    'next: for piece in all {
        for i in (0..done.len()).rev().take(60) {
            let other = &done[i];
            let high = other.size.max(piece.size);
            if piece.base - other.base > 3.0 * high {
                break;
            }
            let low = other.size.min(piece.size);
            let (first, second) = if other.rect[0] <= piece.rect[0] { (other, &piece) } else { (&piece, other) };
            let gap = second.rect[0] - first.rect[2];
            let apart = (piece.base - other.base).abs();
            let level = apart < 0.08 * high && low > 0.6 * high || apart < 0.55 * high && low < 0.85 * high && low > 0.4 * high && gap < 0.25 * high;
            // Small letters can be drawn into a gap that was left for them.
            let (small, large) = if other.size < piece.size { (other, &piece) } else { (&piece, other) };
            let into = apart < 0.55 * high && low < 0.85 * high && low > 0.4 * high && small.rect[0] > large.rect[0] && small.rect[2] < large.rect[2] && {
                let over = |w: &Word| (w.rect[2].min(small.rect[2]) - w.rect[0].max(small.rect[0])).max(0.0);
                large.words.iter().all(|w| over(w) < 0.3 * (small.rect[2] - small.rect[0]))
            };
            if (into || level && gap < 0.45 * high && gap > -0.3 * low) && first.words[0].artifact == second.words[0].artifact && !wall(&first.rect, &second.rect, piece.base - 0.3 * low) {
                let other = done.remove(i);
                let (mut first, second) = if other.rect[0] <= piece.rect[0] { (other, piece) } else { (piece, other) };
                first.join(second);
                // What joined can now touch something else, but that is rare enough.
                done.push(first);
                continue 'next;
            }
        }
        done.push(piece);
    }
    done.iter_mut().for_each(tidy);
    done
}

/// Marks small letters above or below the line, and joins words that are spaced out letter by letter.
fn tidy(segment: &mut Segment) {
    let (base, size) = (segment.base, segment.size);
    for run in segment.words.iter_mut().flat_map(|w| &mut w.runs) {
        let up = base - run.base;
        if run.size < 0.86 * size && up.abs() > 0.08 * size {
            run.style.raised = if up > 0.0 { 1 } else { -1 };
            run.style.size = (size * 2.0).round() as u16;
        }
    }
    let words = &segment.words;
    let single = |w: &Word| w.text.chars().count() == 1 && !w.space && w.text.chars().all(|c| c.is_alphabetic() && !is_wide(c));
    if words.len() >= 5 && words[..words.len() - 1].iter().all(single) {
        let gaps: Vec<f32> = words.windows(2).map(|w| w[1].rect[0] - w[0].rect[2]).collect();
        let (low, high) = gaps.iter().fold((f32::MAX, 0.0f32), |(l, h), g| (l.min(*g), h.max(*g)));
        if high - low < 0.15 * size {
            let mut words = std::mem::take(&mut segment.words).into_iter();
            let Some(mut whole) = words.next() else { return };
            for word in words {
                append(&mut whole, word);
            }
            segment.words = vec![whole];
        }
    }
}

/// Puts a word right behind another.
pub(crate) fn append(whole: &mut Word, word: Word) {
    let at = whole.text.len();
    whole.text.push_str(&word.text);
    whole.runs.extend(word.runs.into_iter().map(|r| Run { at: r.at + at, ..r }));
    whole.rect = union(whole.rect, word.rect);
    whole.space = word.space;
}
