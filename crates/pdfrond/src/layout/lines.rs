//! Lines of text, and what they start with.
use super::frame::{Rect, union};
use super::words::{Segment, Style, Word, is_backward, is_wide, spaced};

#[derive(Clone, Debug)]
pub(crate) struct Line {
    pub words: Vec<Word>,
    /// Before which words there is a wide gap.
    pub gaps: Vec<usize>,
    pub rect: Rect,
    pub base: f32,
    pub size: f32,
    /// Written from right to left.
    pub backward: bool,
}

/// How the parts of a list are numbered.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Numbers {
    Decimal,
    LowerLetter,
    UpperLetter,
    LowerRoman,
    UpperRoman,
}

#[derive(Clone, PartialEq, Debug)]
pub enum MarkerKind {
    Bullet(char),
    /// With what is before and after the number.
    Number { numbers: Numbers, value: u32, before: String, after: String },
}

/// What a line of a list starts with.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Marker {
    pub kind: MarkerKind,
    pub text: String,
    pub style: Style,
    pub x: f32,
    /// Where the text after it starts.
    pub text_x: f32,
}

const BULLETS: &str = "\u{2022}\u{25E6}\u{25AA}\u{25AB}\u{25A0}\u{25A1}\u{25CF}\u{25CB}\u{2023}\u{2043}\u{2219}\u{B7}\u{27A2}\u{2713}\u{2714}\u{2756}\u{27A4}\u{25BA}\u{25B6}\u{25C6}\u{2794}\u{29BF}";
/// These are only bullets if there is a gap after them.
const DASHES: &str = "-\u{2013}\u{2014}*o\u{2212}>";

impl Line {
    /// Puts pieces that stand on the same line next to each other.
    pub fn new(mut segments: Vec<Segment>) -> Line {
        segments.sort_by(|a, b| a.rect[0].total_cmp(&b.rect[0]));
        let letters = |s: &Segment| s.words.iter().map(|w| w.text.len()).sum::<usize>();
        let (base, size) = segments.iter().max_by_key(|s| letters(s)).map_or((0.0, 1.0), |s| (s.base, s.size));
        let rect = segments.iter().map(|s| s.rect).reduce(union).unwrap_or_default();
        let count = |f: fn(char) -> bool| segments.iter().flat_map(|s| &s.words).flat_map(|w| w.text.chars()).filter(|c| f(*c)).count();
        let backward = count(is_backward) * 2 > count(char::is_alphabetic);
        let (mut words, mut gaps): (Vec<Word>, Vec<usize>) = (vec![], vec![]);
        if backward {
            segments.reverse();
        }
        for mut segment in segments {
            if backward {
                turn_around(&mut segment.words);
            } else {
                segment.words.sort_by(|a, b| a.rect[0].total_cmp(&b.rect[0]));
            }
            if let (Some(last), Some(first)) = (words.last(), segment.words.first()) {
                let gap = if backward { last.rect[0] - first.rect[2] } else { first.rect[0] - last.rect[2] };
                if gap > 1.1 * size {
                    gaps.push(words.len());
                }
            }
            words.extend(segment.words);
        }
        // The words of a justified line can be far apart, but then all of them are.
        let apart = |w: &[Word]| if backward { w[0].rect[0] - w[1].rect[2] } else { w[1].rect[0] - w[0].rect[2] };
        let (least, most) = words.windows(2).map(apart).fold((f32::MAX, 0.0f32), |(l, m), g| (l.min(g), m.max(g)));
        if words.len() > 3 && least > 0.6 * most {
            gaps.clear();
        }
        Line { words, gaps, rect, base, size, backward }
    }

    /// The width of its first word, which decides whether it could have been on the line before.
    pub fn first_width(&self) -> f32 {
        let Some(word) = self.words.first() else { return 0.0 };
        match word.text.chars().next() {
            Some(c) if is_wide(c) => word.size,
            _ => word.rect[2] - word.rect[0],
        }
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

    /// Whether all letters of it are bold.
    pub fn is_bold(&self) -> bool {
        self.words.iter().all(|w| w.runs.iter().all(|r| r.style.bold)) && !self.words.is_empty()
    }

    /// The marker of a list, if it can be one, and how many words it takes.
    pub fn marker(&self) -> Option<Marker> {
        if self.backward {
            return None;
        }
        let first = self.words.first()?;
        let next = self.words.get(1)?;
        let style = first.runs[0].style;
        let made = |kind| Some(Marker { kind, text: first.text.clone(), style, x: first.rect[0], text_x: next.rect[0] });
        let mut letters = first.text.chars();
        let (c, single) = (letters.next()?, letters.next().is_none());
        if single && BULLETS.contains(c) {
            return made(MarkerKind::Bullet(c));
        }
        let gap = next.rect[0] - first.rect[2];
        if single && DASHES.contains(c) && gap > if c == 'o' { 0.8 } else { 0.2 } * first.size {
            return made(MarkerKind::Bullet(c));
        }
        if style.raised != 0 {
            return None;
        }
        let (before, rest) = if let Some(rest) = first.text.strip_prefix('(') { ("(", rest) } else { ("", first.text.as_str()) };
        // Of numbers such as `2.1.`, only the last one counts up.
        let (before, rest) = match rest.trim_end_matches('.').rfind('.') {
            Some(at) if rest[..at].split('.').all(|p| !p.is_empty() && p.len() < 4 && p.bytes().all(|b| b.is_ascii_digit())) => rest.split_at(at + 1),
            _ => (before, rest),
        };
        let legal = before.ends_with('.');
        let end = rest.find(|c: char| !c.is_ascii_alphanumeric()).or(legal.then_some(rest.len()))?;
        let (number, after) = rest.split_at(end);
        if !matches!(after, "." | ")") && !(legal && after.is_empty() && gap > 0.6 * first.size) || before == "(" && after != ")" {
            return None;
        }
        let (numbers, value) = value_of(number)?;
        made(MarkerKind::Number { numbers, value, before: before.into(), after: after.into() })
    }
}

/// The value of a number, a letter or a roman number.
pub(crate) fn value_of(text: &str) -> Option<(Numbers, u32)> {
    if text.is_empty() || text.len() > 5 {
        return None;
    }
    if text.bytes().all(|b| b.is_ascii_digit()) {
        let value = text.parse().ok().filter(|v| *v < 1000 && (text == "0" || !text.starts_with('0')))?;
        return Some((Numbers::Decimal, value));
    }
    let upper = text.bytes().all(|b| b.is_ascii_uppercase());
    if !upper && !text.bytes().all(|b| b.is_ascii_lowercase()) {
        return None;
    }
    // A single letter can be both, which what is around it decides. Only `i` is hardly ever the ninth letter.
    let lower = text.to_ascii_lowercase();
    if lower.len() == 1 && !matches!(lower.as_str(), "i" | "v" | "x") {
        let value = (lower.as_bytes()[0] - b'a') as u32 + 1;
        return Some((if upper { Numbers::UpperLetter } else { Numbers::LowerLetter }, value));
    }
    let value = roman(&lower)?;
    Some((if upper { Numbers::UpperRoman } else { Numbers::LowerRoman }, value))
}

pub(crate) fn roman(text: &str) -> Option<u32> {
    let digit = |c: char| Some(match c { 'i' => 1, 'v' => 5, 'x' => 10, 'l' => 50, 'c' => 100, 'd' => 500, 'm' => 1000, _ => return None });
    let values: Vec<i64> = text.chars().map(digit).collect::<Option<_>>()?;
    let sum: i64 = values.iter().enumerate().map(|(i, v)| if values.get(i + 1).is_some_and(|n| n > v) { -v } else { *v }).sum();
    // Only those that are written as they should be.
    let value = u32::try_from(sum).ok().filter(|v| *v > 0 && *v < 200)?;
    (to_roman(value) == text).then_some(value)
}

pub(crate) fn to_roman(mut value: u32) -> String {
    let mut out = String::new();
    for (n, s) in [(100, "c"), (90, "xc"), (50, "l"), (40, "xl"), (10, "x"), (9, "ix"), (5, "v"), (4, "iv"), (1, "i")] {
        while value >= n {
            out.push_str(s);
            value -= n;
        }
    }
    out
}

/// Puts the words of a line that is read from right to left in the order of reading.
fn turn_around(words: &mut [Word]) {
    words.sort_by(|a, b| b.rect[0].total_cmp(&a.rect[0]));
    // Numbers and words of other languages among them still run from left to right.
    let forward = |w: &Word| !w.text.chars().any(is_backward) && w.text.chars().any(char::is_alphanumeric);
    // The full stop after a number is to its left, and comes after it.
    for word in words.iter_mut().filter(|w| forward(w) && w.runs.len() == 1) {
        let count = word.text.chars().take_while(|c| matches!(c, '.' | ',' | ':' | ';' | '!')).map(char::len_utf8).sum::<usize>();
        let rest = word.text.split_off(count);
        word.text.insert_str(0, &rest);
    }
    let mut at = 0;
    while at < words.len() {
        let end = at + words[at..].iter().take_while(|w| forward(w)).count();
        words[at..end].reverse();
        at = end + 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_of_lists() {
        assert_eq!(value_of("12"), Some((Numbers::Decimal, 12)));
        assert_eq!(value_of("b"), Some((Numbers::LowerLetter, 2)));
        assert_eq!(value_of("iv"), Some((Numbers::LowerRoman, 4)));
        assert_eq!(value_of("XII"), Some((Numbers::UpperRoman, 12)));
        for none in ["iiii", "ab", "2x", "", "007"] {
            assert_eq!(value_of(none), None, "{none}");
        }
    }
}
