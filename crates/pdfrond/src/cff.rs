//! Writes fonts in the Compact Font Format (Adobe Technical Notes 5176 and 5177), from the outlines of their letters.
use tiny_skia::{Path, PathSegment, Point};

/// A letter. Its outline and width are in thousandths of the size.
pub(crate) struct Letter<'a> {
    pub outline: Option<&'a Path>,
    pub width: f32,
}

/// What letters are found by.
pub(crate) enum Keys<'a> {
    /// None of them may be the name of one of the standard strings of the format, such as `A` or `space`.
    Names(&'a [String]),
    /// In rising order, without 0.
    Numbers(&'a [u16]),
}

/// Strings that every reader knows, so ours come after them.
const STANDARD_STRINGS: i32 = 391;

fn index(items: &[Vec<u8>]) -> Vec<u8> {
    let mut out = (items.len() as u16).to_be_bytes().to_vec();
    if items.is_empty() {
        return out;
    }
    out.push(4);
    let mut at = 1u32;
    out.extend(at.to_be_bytes());
    for item in items {
        at += item.len() as u32;
        out.extend(at.to_be_bytes());
    }
    out.extend(items.concat());
    out
}

/// A number in a dictionary. It always takes as many bytes, so that places are known before they are filled in.
fn entry(out: &mut Vec<u8>, numbers: &[i32], operator: &[u8]) {
    for n in numbers {
        out.push(29);
        out.extend(n.to_be_bytes());
    }
    out.extend(operator);
}

/// A number in an outline.
fn number(out: &mut Vec<u8>, v: f32) {
    if v.fract() != 0.0 {
        out.push(255);
        out.extend(((v * 65536.0) as i32).to_be_bytes());
        return;
    }
    match v as i32 {
        v @ -107..=107 => out.push((v + 139) as u8),
        v @ 108..=1131 => out.extend([((v - 108) >> 8) as u8 + 247, (v - 108) as u8]),
        v @ -1131..=-108 => out.extend([((-v - 108) >> 8) as u8 + 251, (-v - 108) as u8]),
        v => {
            out.push(28);
            out.extend((v as i16).to_be_bytes());
        }
    }
}

/// Close enough that nobody sees it, and far fewer bytes if it is a whole number.
fn rounded(v: f32) -> f32 {
    let v = (v * 64.0).round() / 64.0;
    v.clamp(-16000.0, 16000.0)
}

fn program(letter: &Letter) -> Vec<u8> {
    let mut out = vec![];
    // Private dictionaries here say nothing, so this is the difference from 0.
    number(&mut out, rounded(letter.width));
    let mut at = Point::zero();
    let mut last = Point::zero();
    let mut to = |out: &mut Vec<u8>, p: Point| {
        let p = Point::from_xy(rounded(p.x), rounded(p.y));
        number(out, p.x - at.x);
        number(out, p.y - at.y);
        at = p;
    };
    for segment in letter.outline.iter().flat_map(|o| o.segments()) {
        match segment {
            PathSegment::MoveTo(p) => {
                to(&mut out, p);
                out.push(21);
                last = p;
            }
            PathSegment::LineTo(p) => {
                to(&mut out, p);
                out.push(5);
                last = p;
            }
            PathSegment::QuadTo(c, p) => {
                let toward = |from: Point| Point::from_xy(from.x + (c.x - from.x) * 2.0 / 3.0, from.y + (c.y - from.y) * 2.0 / 3.0);
                [toward(last), toward(p), p].into_iter().for_each(|p| to(&mut out, p));
                out.push(8);
                last = p;
            }
            PathSegment::CubicTo(a, b, p) => {
                [a, b, p].into_iter().for_each(|p| to(&mut out, p));
                out.push(8);
                last = p;
            }
            PathSegment::Close => {}
        }
    }
    out.push(14);
    out
}

/// A font with these letters, after one for what is missing, which is blank.
pub(crate) fn font(name: &str, letters: &[Letter], keys: &Keys, bounds: [i32; 4]) -> Vec<u8> {
    let blank = Letter { outline: None, width: 0.0 };
    let programs: Vec<Vec<u8>> = std::iter::once(&blank).chain(letters).map(program).collect();
    let programs = index(&programs);
    let (strings, charset): (Vec<Vec<u8>>, Vec<u16>) = match keys {
        Keys::Names(names) => (names.iter().map(|n| n.as_bytes().to_vec()).collect(), (0..names.len()).map(|i| (STANDARD_STRINGS as usize + i) as u16).collect()),
        Keys::Numbers(numbers) => (vec![b"Adobe".to_vec(), b"Identity".to_vec()], numbers.to_vec()),
    };
    let numbered = matches!(keys, Keys::Numbers(_));
    let charset: Vec<u8> = std::iter::once(0).chain(charset.into_iter().flat_map(u16::to_be_bytes)).collect();
    let strings = index(&strings);
    // For fonts with numbers, all letters are of the same and only part.
    let select = if numbered { [&[3, 0, 1, 0, 0, 0][..], &(letters.len() as u16 + 1).to_be_bytes()].concat() } else { vec![] };
    let names = index(&[name.as_bytes().to_vec()]);

    // The places come after the dictionary, whose length does not depend on them.
    let part = |private: i32| {
        let mut dict = vec![];
        entry(&mut dict, &[0, private], &[18]);
        index(&[dict])
    };
    let top = |[charset, select, programs, parts, private]: [i32; 5]| {
        let mut dict = vec![];
        if numbered {
            entry(&mut dict, &[STANDARD_STRINGS, STANDARD_STRINGS + 1, 0], &[12, 30]);
        }
        entry(&mut dict, &bounds, &[5]);
        entry(&mut dict, &[charset], &[15]);
        entry(&mut dict, &[programs], &[17]);
        if numbered {
            let most = if let Keys::Numbers(n) = keys { n.last().map_or(1, |n| *n as i32 + 1) } else { 1 };
            entry(&mut dict, &[most], &[12, 34]);
            entry(&mut dict, &[parts], &[12, 36]);
            entry(&mut dict, &[select], &[12, 37]);
        } else {
            entry(&mut dict, &[0, private], &[18]);
        }
        index(&[dict])
    };
    let start = 4 + names.len() + top([0; 5]).len() + strings.len() + 2;
    let select_at = start + charset.len();
    let programs_at = select_at + select.len();
    let parts_at = programs_at + programs.len();
    let parts = if numbered { part(0) } else { vec![] };
    let end = (parts_at + parts.len()) as i32;
    let parts = if numbered { part(end) } else { vec![] };
    let top = top([start as i32, select_at as i32, programs_at as i32, parts_at as i32, end]);
    // At the end, a byte for the private dictionary to be at, as some readers refuse a place behind the file.
    [&[1, 0, 4, 4][..], &names, &top, &strings, &index(&[]), &charset, &select, &programs, &parts, &[0]].concat()
}
