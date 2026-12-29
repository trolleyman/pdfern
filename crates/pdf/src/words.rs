//! Arranges positioned characters into lines for selecting, searching and copying.
use crate::TextChar;
use std::ops::Range;

/// x0, y0, x1, y1 in points from the top-left of the displayed page.
type Rect = [f32; 4];

struct Char {
    /// Where the character starts in the text.
    at: usize,
    rect: Rect,
}

struct Line {
    chars: Range<usize>,
    rect: Rect,
}

/// The text of a page. Positions are indices between characters, from 0 to `len()`.
#[derive(Default)]
pub struct PageText {
    text: String,
    chars: Vec<Char>,
    lines: Vec<Line>,
    /// Which way most of the text runs, in quarter turns clockwise. Inside here, everything is turned back.
    turn: u8,
}

/// Turns a point around the corner of the page, by quarters clockwise.
fn turn_point((x, y): (f32, f32), quarters: u8) -> (f32, f32) {
    match quarters % 4 {
        1 => (-y, x),
        2 => (-x, -y),
        3 => (y, -x),
        _ => (x, y),
    }
}

fn turn_rect(r: Rect, quarters: u8) -> Rect {
    let (a, b) = (turn_point((r[0], r[1]), quarters), turn_point((r[2], r[3]), quarters));
    [a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)]
}

fn union(a: Rect, b: Rect) -> Rect {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

impl PageText {
    pub fn new(source: Vec<TextChar>) -> PageText {
        let count = |turn: u8| source.iter().filter(|c| c.turn == turn).count();
        let turn = (0..4).rev().max_by_key(|t| count(*t)).unwrap_or(0);
        let mut page = PageText { turn, ..Default::default() };
        let mut start = 0;
        let mut last: Option<(Rect, String)> = None;
        for c in source {
            if c.text.is_empty() || !(c.x + c.y + c.width + c.height).is_finite() {
                continue;
            }
            let rect = turn_rect([c.x, c.y, c.x + c.width, c.y + c.height], 4 - turn);
            if let Some((l, text)) = &last {
                let height = (rect[3] - rect[1]).max(l[3] - l[1]);
                // The same character drawn twice, slightly shifted, to look bold.
                if *text == c.text && (l[0] - rect[0]).abs() < height * 0.1 && (l[1] - rect[1]).abs() < height * 0.1 {
                    continue;
                }
                let centre = |r: &Rect| (r[1] + r[3]) / 2.0;
                let new_line = (centre(l) - centre(&rect)).abs() > height * 0.5 || rect[2] < l[0] - height * 0.5;
                let blank = |t: &str| t.chars().all(char::is_whitespace);
                if new_line {
                    page.end_line(start, Some([l[2], l[1], l[2], l[3]]));
                    start = page.chars.len();
                } else if rect[0] - l[2] > height * 0.18 && !blank(text) && !blank(&c.text) {
                    page.push(" ", [l[2], l[1].min(rect[1]), rect[0], l[3].max(rect[3])]);
                }
            }
            page.push(&c.text, rect);
            last = Some((rect, c.text));
        }
        page.end_line(start, None);
        page
    }

    fn push(&mut self, text: &str, rect: Rect) {
        self.chars.push(Char { at: self.text.len(), rect });
        self.text.push_str(text);
    }

    /// Finishes the line starting at `start`, with a line break placed at `end` if given.
    fn end_line(&mut self, start: usize, end: Option<Rect>) {
        if let Some(rect) = self.chars[start..].iter().map(|c| c.rect).reduce(union) {
            if let Some(end) = end {
                self.push("\n", end);
            }
            self.lines.push(Line { chars: start..self.chars.len(), rect });
        }
    }

    /// Which way the text runs, in quarter turns clockwise from left to right.
    pub fn turn(&self) -> u8 {
        self.turn
    }

    pub fn len(&self) -> usize {
        self.chars.len()
    }

    pub fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }

    fn byte(&self, position: usize) -> usize {
        self.chars.get(position).map_or(self.text.len(), |c| c.at)
    }

    pub fn slice(&self, range: Range<usize>) -> &str {
        &self.text[self.byte(range.start)..self.byte(range.end)]
    }

    /// Whether the point is on a line of text.
    pub fn is_over(&self, x: f32, y: f32) -> bool {
        let (x, y) = turn_point((x, y), 4 - self.turn);
        self.lines.iter().any(|l| x >= l.rect[0] && x <= l.rect[2] && y >= l.rect[1] && y <= l.rect[3])
    }

    /// The line at or nearest to a point.
    fn line_near(&self, x: f32, y: f32) -> Option<&Line> {
        let outside = |v: f32, a: f32, b: f32| (a - v).max(v - b).max(0.0);
        // Being level with a line matters more than being close to its end.
        let distance = |l: &Line| outside(x, l.rect[0], l.rect[2]) + 10.0 * outside(y, l.rect[1], l.rect[3]);
        self.lines.iter().min_by(|a, b| distance(a).total_cmp(&distance(b)))
    }

    /// The position nearest to a point.
    pub fn position(&self, x: f32, y: f32) -> usize {
        let (x, y) = turn_point((x, y), 4 - self.turn);
        let Some(line) = self.line_near(x, y) else { return 0 };
        let end = line.chars.end - self.ends_with_break(line) as usize;
        line.chars.clone().take_while(|i| *i < end).find(|i| x < (self.chars[*i].rect[0] + self.chars[*i].rect[2]) / 2.0).unwrap_or(end)
    }

    fn ends_with_break(&self, line: &Line) -> bool {
        self.slice(line.chars.end - 1..line.chars.end) == "\n"
    }

    /// The word, or the run of other characters, at a point.
    pub fn word(&self, x: f32, y: f32) -> Range<usize> {
        let (x, y) = turn_point((x, y), 4 - self.turn);
        let Some(line) = self.line_near(x, y) else { return 0..0 };
        let at = line.chars.clone().rev().find(|i| self.chars[*i].rect[0] <= x).unwrap_or(line.chars.start);
        let kind = |i: usize| {
            let c = self.slice(i..i + 1).chars().next().unwrap_or(' ');
            if c.is_alphanumeric() || c == '_' || c == '\'' || c == '\u{2019}' { 0 } else if c.is_whitespace() { 1 } else { 2 }
        };
        let same = |i: &usize| kind(*i) == kind(at);
        let start = (line.chars.start..at).rev().take_while(same).last().unwrap_or(at);
        let end = (at..line.chars.end).take_while(same).last().unwrap_or(at) + 1;
        start..end
    }

    /// The whole line at a point.
    pub fn line(&self, x: f32, y: f32) -> Range<usize> {
        let (x, y) = turn_point((x, y), 4 - self.turn);
        self.line_near(x, y).map_or(0..0, |l| l.chars.clone())
    }

    /// One rectangle for each line the range covers.
    pub fn rects(&self, range: Range<usize>) -> Vec<Rect> {
        let lines = self.lines.iter().filter(|l| l.chars.start < range.end && l.chars.end > range.start);
        lines
            .filter_map(|l| {
                let part = l.chars.start.max(range.start)..l.chars.end.min(range.end);
                let r = self.chars[part].iter().map(|c| c.rect).reduce(union)?;
                // Take the line's full height so that rectangles do not vary along it.
                (r[2] > r[0]).then(|| turn_rect([r[0], l.rect[1], r[2], l.rect[3]], self.turn))
            })
            .collect()
    }

    /// The words under some rectangles, such as those of a highlight, on one line.
    pub fn under(&self, rects: &[Rect]) -> String {
        let rects: Vec<Rect> = rects.iter().map(|r| turn_rect(*r, 4 - self.turn)).collect();
        let mut out = String::new();
        let mut last = 0;
        for line in &self.lines {
            let near = |r: &&Rect| r[1] < line.rect[3] && r[3] > line.rect[1];
            let near: Vec<&Rect> = rects.iter().filter(near).collect();
            if near.is_empty() {
                continue;
            }
            for i in line.chars.clone() {
                let r = self.chars[i].rect;
                let (x, y) = ((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0);
                if near.iter().any(|n| x >= n[0] && x <= n[2] && y >= n[1] && y <= n[3]) {
                    if last != i {
                        out.push(' ');
                    }
                    out.push_str(self.slice(i..i + 1));
                    last = i + 1;
                }
            }
        }
        out.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// Finds `query` ignoring case, with any whitespace matching any other.
    pub fn find(&self, query: &str) -> Vec<Range<usize>> {
        let fold = |c: char| c.to_lowercase().map(|c| if c.is_whitespace() { ' ' } else { c }).collect::<Vec<_>>();
        let query: Vec<char> = query.chars().flat_map(fold).collect();
        if query.iter().all(|c| *c == ' ') {
            return vec![];
        }
        // Each folded character with the index of the character it came from.
        let text: Vec<(char, usize)> = (0..self.len())
            .flat_map(|i| self.slice(i..i + 1).chars().flat_map(fold).map(move |c| (c, i)).collect::<Vec<_>>())
            .collect();
        let mut found = Vec::new();
        let mut at = 0;
        while at + query.len() <= text.len() {
            let window = &text[at..at + query.len()];
            if window.iter().map(|t| t.0).eq(query.iter().copied()) {
                found.push(window[0].1..window[window.len() - 1].1 + 1);
                at += query.len();
            } else {
                at += 1;
            }
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lines of text, 10 points high, with 5 point wide characters.
    fn page(lines: &[&str]) -> PageText {
        let place = |(row, line): (usize, &&str)| -> Vec<TextChar> {
            let at = |(i, c): (usize, char)| TextChar {
                text: c.into(),
                x: i as f32 * 5.0,
                y: row as f32 * 12.0,
                width: 5.0,
                height: 10.0, turn: 0 };
            // Spaces are left out, as many PDFs do.
            line.chars().enumerate().filter(|(_, c)| *c != ' ').map(at).collect()
        };
        PageText::new(lines.iter().enumerate().flat_map(place).collect())
    }

    #[test]
    fn restores_spaces_and_lines() {
        let p = page(&["Hello big world", "again"]);
        assert_eq!(p.slice(0..p.len()), "Hello big world\nagain");
        assert_eq!(p.rects(0..p.len()), [[0.0, 0.0, 75.0, 10.0], [0.0, 12.0, 25.0, 22.0]]);
    }

    #[test]
    fn finds_across_lines_ignoring_case() {
        let p = page(&["one TWO", "three two"]);
        assert_eq!(p.find("two"), [4..7, 14..17]);
        assert_eq!(p.find("two  "), []);
        assert_eq!(p.find("two three"), [4..13]);
        assert_eq!(p.find(" "), []);
    }

    #[test]
    fn selects_by_point() {
        let p = page(&["Hello big world", "again"]);
        assert_eq!(p.position(11.0, 5.0), 2);
        assert_eq!(p.position(500.0, 5.0), 15);
        assert_eq!(p.position(500.0, 500.0), 21);
        assert_eq!(p.slice(p.word(33.0, 5.0)), "big");
        assert_eq!(p.slice(p.line(33.0, 15.0)), "again");
        assert_eq!(PageText::default().position(1.0, 1.0), 0);
    }

    #[test]
    fn words_under_marks() {
        let p = page(&["Hello big world", "again and on"]);
        assert_eq!(p.under(&[[29.0, 0.0, 75.0, 10.0], [0.0, 12.0, 26.0, 22.0]]), "big world again");
        assert_eq!(p.under(&[[0.0, 0.0, 26.0, 10.0], [50.0, 0.0, 75.0, 10.0]]), "Hello world");
        assert_eq!(p.under(&[[0.0, 40.0, 75.0, 50.0]]), "");
    }

    #[test]
    fn drops_doubled_bold() {
        let c = |x| TextChar { text: "a".into(), x, y: 0.0, width: 5.0, height: 10.0 , turn: 0 };
        let p = PageText::new(vec![c(0.0), c(0.3), c(5.0), c(5.3)]);
        assert_eq!(p.slice(0..p.len()), "aa");
    }

    #[test]
    fn reads_sideways_text() {
        // Down the right side of the page, then a second line to the left of it.
        let line = |text: &str, x: f32| -> Vec<TextChar> {
            let char = |(i, c): (usize, char)| TextChar { text: c.into(), x, y: 10.0 + 6.0 * i as f32, width: 10.0, height: 6.0, turn: 1 };
            text.chars().enumerate().map(char).collect()
        };
        let page = PageText::new([line("one two", 100.0), line("three", 85.0)].concat());
        assert_eq!(page.slice(0..page.len()), "one two\nthree");
        assert_eq!(page.turn(), 1);
        assert_eq!(page.slice(page.word(105.0, 36.0)), "two");
        assert_eq!(page.rects(page.word(90.0, 12.0)), [[85.0, 10.0, 95.0, 40.0]]);
        assert!(page.is_over(105.0, 12.0) && !page.is_over(12.0, 105.0));
    }
}
