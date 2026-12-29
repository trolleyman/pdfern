//! Paragraphs with everything that office files have in them: indents, tab stops, and things among the text such as pictures.
//!
//! Parley finds the glyphs, but the lines are broken here, as it knows no tab stops, and breaks at other places than Office does.
use crate::text::{Align, Look, Page, Run, Spacing, Writer};
use krilla::text::{GlyphId, KrillaGlyph};
use std::ops::Range;

/// Stands in the text for a thing with a size of its own, of which `Format::objects` has one for each of these.
pub const OBJECT: char = '\u{fffc}';
/// Shows nothing, and keeps what is around it on one line.
pub const JOINER: char = '\u{2060}';

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Stop {
    #[default]
    Left,
    Center,
    Right,
    /// The decimal point is at the stop.
    Decimal,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Tab {
    /// From the left of the area, whatever the indent is.
    pub at: f32,
    pub stop: Stop,
    /// Fills the gap: `.`, `-` or `_`.
    pub leader: Option<char>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Format {
    /// Of the area that the paragraph is in.
    pub width: f32,
    pub left: f32,
    pub right: f32,
    /// How much further right the first line starts, or further left if negative. Then the text after a first tab starts at `left`.
    pub first: f32,
    /// In order.
    pub tabs: Vec<Tab>,
    /// How far apart the stops after those are.
    pub default_tab: f32,
    pub align: Align,
    pub spacing: Spacing,
    /// Whether the text goes from right to left as a whole, and then everything is counted from the right, also `left` and the tabs.
    /// Single words go that way by themselves.
    pub rtl: bool,
    /// Whether justified lines that end with a line break are left as they are, and not stretched as others.
    pub loose_breaks: bool,
    /// The width and height of each `OBJECT` in the text.
    pub objects: Vec<[f32; 2]>,
    /// Lines that start above these heights have less room on the left and on the right, as something is there.
    pub beside: Vec<Beside>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Beside {
    pub until: f32,
    pub left: f32,
    pub right: f32,
}

impl Default for Format {
    fn default() -> Format {
        Format {
            width: 0.0,
            left: 0.0,
            right: 0.0,
            first: 0.0,
            tabs: vec![],
            default_tab: 36.0,
            align: Align::Left,
            spacing: Spacing::Lines(1.0),
            rtl: false,
            loose_breaks: false,
            objects: vec![],
            beside: vec![],
        }
    }
}

/// A paragraph that was broken into lines.
#[derive(Clone)]
pub struct Lines {
    text: String,
    looks: Vec<Look>,
    fonts: Vec<Shaped>,
    clusters: Vec<Cluster>,
    glyphs: Vec<Glyph>,
    pub lines: Vec<Line>,
}

#[derive(Clone, Debug)]
pub struct Line {
    pub height: f32,
    /// How far the baseline is below the top.
    pub baseline: f32,
    /// How far the text starts from the left of the area, and how wide it is.
    pub left: f32,
    pub width: f32,
    /// Which part of the text is on it, in bytes.
    pub text: Range<usize>,
    /// Things among the text: which one it is, and how far it is from the left.
    pub objects: Vec<(usize, f32)>,
    /// From left to right: the cluster and where it is.
    placed: Vec<(u32, f32)>,
    gaps: Vec<Gap>,
}

/// Where a tab was.
#[derive(Clone, Debug)]
struct Gap {
    from: f32,
    to: f32,
    look: u32,
    leader: Option<char>,
}

/// Text in one font and size.
#[derive(Clone)]
struct Shaped {
    font: parley::FontData,
    size: f32,
    ascent: f32,
    descent: f32,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Text,
    Space,
    Tab,
    Newline,
    Object,
    /// Shows nothing.
    Nothing,
    /// A hyphen that only shows where a line ends.
    Hyphen,
}

#[derive(Clone, Debug)]
struct Cluster {
    text: Range<u32>,
    glyphs: Range<u32>,
    font: u32,
    look: u32,
    advance: f32,
    kind: Kind,
    /// Whether a line may end after it.
    ends: bool,
    rtl: bool,
}

#[derive(Clone, Copy)]
struct Glyph {
    id: u32,
    advance: f32,
    x: f32,
    y: f32,
}

/// How far the well known fonts go above and below the baseline, by which Office makes its lines. Another font may stand in for them.
fn metrics(font: &str) -> Option<(f32, f32)> {
    Some(match font.to_ascii_lowercase().as_str() {
        "calibri" | "calibri light" => (0.952, 0.269),
        "cambria" => (0.950, 0.222),
        "arial" | "helvetica" => (0.938, 0.212),
        "times new roman" | "times" => (0.933, 0.216),
        "courier new" => (0.833, 0.300),
        "segoe ui" => (1.079, 0.251),
        "tahoma" => (1.000, 0.207),
        "verdana" => (1.005, 0.210),
        "consolas" => (0.914, 0.257),
        "georgia" => (0.917, 0.219),
        // The fonts that stand in for these are much higher, which would push the lines of a list apart.
        "symbol" | "wingdings" | "wingdings 2" | "wingdings 3" | "webdings" => (0.950, 0.220),
        _ => return None,
    })
}

/// How much smaller the font that stands in for another one must be to look as large, and to need about as much room.
fn shrink(writer: &mut Writer, font: &str) -> f32 {
    match font.to_ascii_lowercase().as_str() {
        "calibri" | "calibri light" if !writer.has_font("Calibri") => 0.915,
        _ => 1.0,
    }
}

/// Small capitals: capital letters, those that stand for small ones being smaller.
pub fn small_caps(run: &Run) -> Vec<Run> {
    let mut all: Vec<(bool, Run)> = vec![];
    for c in run.text.chars() {
        let small = c.is_lowercase();
        if all.last().is_none_or(|(s, _)| *s != small) {
            let size = if small { run.look.size * 0.8 } else { run.look.size };
            all.push((small, Run { text: String::new(), look: Look { size, ..run.look.clone() } }));
        }
        if let Some((_, last)) = all.last_mut() {
            last.text.extend(c.to_uppercase());
        }
    }
    all.into_iter().map(|a| a.1).collect()
}

/// Breaks a paragraph into lines. There is always at least one, and its height comes from the first run, even if that is empty.
pub fn lay_out(writer: &mut Writer, runs: &[Run], format: &Format) -> Lines {
    let mut lines = shape(writer, runs);
    lines.fill(format);
    lines
}

/// How wide a paragraph is if it is not broken, and its widest word.
pub fn widths(writer: &mut Writer, runs: &[Run], format: &Format) -> (f32, f32) {
    let lines = shape(writer, runs);
    let (mut most, mut line, mut widest, mut word) = (0.0f32, 0.0, 0.0f32, 0.0);
    let mut objects = format.objects.iter();
    for c in &lines.clusters {
        let advance = match c.kind {
            Kind::Object => objects.next().map_or(0.0, |o| o[0]),
            Kind::Tab => format.default_tab,
            _ => c.advance,
        };
        line += advance;
        word = if c.kind == Kind::Space { word } else { word + advance };
        (most, widest) = (most.max(line), widest.max(word));
        if c.ends {
            word = 0.0;
        }
        if c.kind == Kind::Newline {
            line = 0.0;
        }
    }
    let more = format.left + format.right;
    (most + more + format.first.max(0.0), widest + more)
}

/// Finds the glyphs, still without lines.
fn shape(writer: &mut Writer, runs: &[Run]) -> Lines {
    let looks: Vec<Look> = runs.iter().map(|r| r.look.clone()).chain(runs.is_empty().then(Look::default)).collect();
    let mut scaled: Vec<Run> = runs.to_vec();
    for run in &mut scaled {
        run.look.size *= shrink(writer, &run.look.font);
    }
    if scaled.iter().all(|r| r.text.is_empty()) {
        // For its height. It shows nothing.
        scaled.truncate(1);
        let look = scaled.pop().map(|r| r.look).unwrap_or_default();
        scaled.push(Run { text: JOINER.into(), look });
    }
    let laid = writer.lay_out(&scaled, None, Align::Left, Spacing::Lines(1.0));
    let (mut fonts, mut clusters, mut glyphs) = (vec![], vec![], vec![]);
    let mut last: Option<(u64, u32, f32, u32)> = None;
    for run in laid.layout.lines().flat_map(|l| l.runs()) {
        let (font, m) = (run.font(), run.font_metrics());
        for cluster in run.clusters() {
            let look = (cluster.style().brush as u32).min(looks.len() as u32 - 1);
            let key = (font.data.id(), font.index, run.font_size(), look);
            if last != Some(key) {
                last = Some(key);
                let Look { font: name, size, .. } = &looks[look as usize];
                let (ascent, descent) = metrics(name).map_or((m.ascent + m.leading, m.descent), |(a, d)| (a * size, d * size));
                fonts.push(Shaped { font: font.clone(), size: run.font_size(), ascent, descent });
            }
            let range = cluster.text_range();
            let kind = match laid.text[range.clone()].chars().next() {
                Some('\t') => Kind::Tab,
                Some('\n' | '\r' | '\u{b}' | '\u{c}' | '\u{85}' | '\u{2028}' | '\u{2029}') => Kind::Newline,
                Some(' ' | '\u{2000}'..='\u{2006}' | '\u{2008}'..='\u{200a}' | '\u{3000}') => Kind::Space,
                Some(OBJECT) => Kind::Object,
                Some('\u{ad}') => Kind::Hyphen,
                Some(JOINER | '\u{200b}' | '\u{200d}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') => Kind::Nothing,
                Some(c) if c.is_control() => Kind::Nothing,
                _ => Kind::Text,
            };
            let from = glyphs.len() as u32;
            if matches!(kind, Kind::Text | Kind::Space | Kind::Hyphen) {
                glyphs.extend(cluster.glyphs().map(|g| Glyph { id: g.id as u32, advance: g.advance, x: g.x, y: g.y }));
            }
            let advance = if matches!(kind, Kind::Text | Kind::Space) { cluster.advance() } else { 0.0 };
            let (text, glyphs) = (range.start as u32..range.end as u32, from..glyphs.len() as u32);
            clusters.push(Cluster { text, glyphs, font: fonts.len() as u32 - 1, look, advance, kind, ends: false, rtl: cluster.is_rtl() });
        }
    }
    clusters.sort_by_key(|c| c.text.start);
    let mut before = None;
    for i in 0..clusters.len() {
        let here = &laid.text[clusters[i].text.start as usize..];
        let next = clusters.get(i + 1).and_then(|c| laid.text[c.text.start as usize..].chars().next());
        let last = laid.text[..clusters[i].text.end as usize].chars().next_back();
        clusters[i].ends = match (clusters[i].kind, last, next) {
            (_, _, None) => false,
            (Kind::Space, _, Some(b)) => !b.is_whitespace(),
            (Kind::Tab | Kind::Hyphen, ..) => true,
            (_, Some(a), Some(b)) => may_end(before, a, b),
            _ => false,
        };
        before = here.chars().next();
    }
    Lines { text: laid.text, looks, fonts, clusters, glyphs, lines: vec![] }
}

/// Whether a line may end between two characters that are no spaces.
fn may_end(before: Option<char>, a: char, b: char) -> bool {
    let wide = |c: char| matches!(c, '\u{2e80}'..='\u{a4cf}' | '\u{ac00}'..='\u{d7a3}' | '\u{f900}'..='\u{faff}' | '\u{ff00}'..='\u{ffef}' | '\u{20000}'..='\u{3ffff}');
    let closes = |c: char| ")]}!?,.:;%\u{3001}\u{3002}\u{3009}\u{300b}\u{300d}\u{300f}\u{3011}\u{3015}\u{ff01}\u{ff09}\u{ff0c}\u{ff0e}\u{ff1a}\u{ff1b}\u{ff1f}\u{30fc}".contains(c);
    let opens = |c: char| "([{\u{3008}\u{300a}\u{300c}\u{300e}\u{3010}\u{3014}\u{ff08}".contains(c);
    match a {
        _ if b == JOINER || a == JOINER || b.is_whitespace() => false,
        '\u{200b}' => true,
        // A minus sign stays with its number.
        '-' | '\u{2010}' | '\u{2013}' => before.is_some_and(|c| c.is_alphanumeric()) && b.is_alphanumeric(),
        '\u{2014}' => !closes(b),
        _ if a == OBJECT || b == OBJECT => true,
        _ => (wide(a) || wide(b)) && !opens(a) && !closes(b),
    }
}

/// How far a line got, and the tab that decides where its last part goes.
struct Pen {
    x: f32,
    tab: Option<Pending>,
}

struct Pending {
    from: f32,
    at: f32,
    stop: Stop,
    /// How wide the text after it is, and the part before its decimal point.
    width: f32,
    whole: Option<f32>,
}

impl Pending {
    fn start(&self) -> f32 {
        let back = match self.stop {
            Stop::Left => 0.0,
            Stop::Center => self.width / 2.0,
            Stop::Right => self.width,
            Stop::Decimal => self.whole.unwrap_or(self.width),
        };
        (self.at - back).max(self.from)
    }
}

impl Pen {
    fn at(&self) -> f32 {
        self.tab.as_ref().map_or(self.x, |t| t.start() + t.width)
    }
    fn go(&mut self, advance: f32) {
        match &mut self.tab {
            Some(tab) => tab.width += advance,
            None => self.x += advance,
        }
    }
}

impl Lines {
    pub fn height(&self) -> f32 {
        self.lines.iter().map(|l| l.height).sum()
    }

    fn fill(&mut self, format: &Format) {
        let (mut start, mut top, mut object) = (0, 0.0, 0);
        loop {
            let beside = format.beside.iter().filter(|b| b.until > top + 0.5);
            let (more_left, more_right) = beside.fold((0.0f32, 0.0f32), |(l, r), b| (l.max(b.left), r.max(b.right)));
            let first = if start == 0 { format.first } else { 0.0 };
            let low = format.left + first + more_left;
            // Damaged files can have indents that leave no room at all.
            let high = (format.width - format.right - more_right).max(low + 1.0);
            let objects = &format.objects[object.min(format.objects.len())..];
            let end = self.end_of_line(format, start, low, high, objects);
            let line = self.place(format, start..end, low, high, objects, object);
            object += line.objects.len();
            top += line.height;
            self.lines.push(line);
            let hard = end > start && self.clusters[end - 1].kind == Kind::Newline;
            start = end;
            // After a line break at the end there is another, empty line.
            if start >= self.clusters.len() && !hard {
                break;
            }
            if start >= self.clusters.len() {
                let line = self.place(format, start..start, format.left, high, &[], object);
                self.lines.push(line);
                break;
            }
        }
    }

    /// The next stop after a place, and whether it is one of the paragraph itself.
    fn next_stop(&self, format: &Format, x: f32) -> (Tab, bool) {
        let hanging = (format.first < 0.0 && x < format.left - 0.05).then_some(format.left);
        let own = format.tabs.iter().find(|t| t.at > x + 0.05).copied();
        match (own, hanging) {
            (Some(tab), Some(left)) if tab.at > left => (Tab { at: left, stop: Stop::Left, leader: None }, true),
            (Some(tab), _) => (tab, true),
            (None, Some(left)) => (Tab { at: left, stop: Stop::Left, leader: None }, true),
            (None, None) => {
                let step = format.default_tab.max(1.0);
                (Tab { at: (((x + 0.05) / step).floor() + 1.0) * step, stop: Stop::Left, leader: None }, false)
            }
        }
    }

    /// Goes over one cluster. Gives the tab if it was one.
    fn step(&self, format: &Format, pen: &mut Pen, cluster: &Cluster, high: f32, objects: &mut std::slice::Iter<[f32; 2]>) -> Option<(f32, Tab)> {
        match cluster.kind {
            Kind::Tab => {
                let from = pen.at();
                let (mut tab, own) = self.next_stop(format, from);
                if !own {
                    tab.at = tab.at.min(high).max(from);
                }
                *pen = Pen { x: from, tab: Some(Pending { from, at: tab.at, stop: tab.stop, width: 0.0, whole: None }) };
                return Some((from, tab));
            }
            Kind::Object => pen.go(objects.next().map_or(0.0, |o| o[0])),
            _ => {
                if let Some(tab) = pen.tab.as_mut().filter(|t| t.stop == Stop::Decimal && t.whole.is_none()) {
                    if matches!(&self.text[cluster.text.start as usize..cluster.text.end as usize], "." | ",") {
                        tab.whole = Some(tab.width);
                    }
                }
                pen.go(cluster.advance)
            }
        }
        None
    }

    /// The cluster that the next line starts with.
    fn end_of_line(&self, format: &Format, start: usize, low: f32, high: f32, objects: &[[f32; 2]]) -> usize {
        let mut pen = Pen { x: low, tab: None };
        let mut objects = objects.iter();
        let mut best = None;
        let mut limit = high;
        for (i, cluster) in self.clusters.iter().enumerate().skip(start) {
            if cluster.kind == Kind::Newline {
                return i + 1;
            }
            if cluster.kind == Kind::Tab && i > start && pen.at() >= limit - 0.05 {
                return i;
            }
            if let Some((_, tab)) = self.step(format, &mut pen, cluster, high, &mut objects) {
                // Text at a stop to the right of the margin may go there.
                limit = limit.max(tab.at);
            }
            let overflows = !matches!(cluster.kind, Kind::Space | Kind::Tab) && pen.at() > limit + 0.05;
            if overflows && i > start {
                return best.unwrap_or(i);
            }
            if cluster.ends {
                best = Some(i + 1);
            }
        }
        self.clusters.len()
    }

    /// Puts the clusters of one line next to each other. `number` is that of the first object on it.
    fn place(&self, format: &Format, range: Range<usize>, low: f32, high: f32, objects: &[[f32; 2]], number: usize) -> Line {
        let all = &self.clusters[range.clone()];
        let last = range.end >= self.clusters.len();
        let blank = |c: &Cluster| matches!(c.kind, Kind::Space | Kind::Newline | Kind::Nothing);
        // Spaces at the end do not count, except that underlined ones are often a line to write on.
        let keeps = |c: &Cluster| !blank(c) || (last && c.kind == Kind::Space && self.looks[c.look as usize].underline);
        let shown = all.iter().rposition(keeps).map_or(0, |i| i + 1);

        // Where each cluster goes, first without regard to the alignment.
        let mut pen = Pen { x: low, tab: None };
        let mut items = objects.iter();
        let mut widths = Vec::with_capacity(shown);
        let mut tabs: Vec<(usize, f32, Tab, f32)> = vec![];
        for (i, cluster) in all[..shown].iter().enumerate() {
            let before = pen.tab.as_ref().map_or(pen.x, |t| t.width);
            let hyphen = cluster.kind == Kind::Hyphen && i + 1 == shown && !last;
            if let Some((from, tab)) = self.step(format, &mut pen, cluster, high, &mut items) {
                if let Some(start) = tabs.last_mut() {
                    start.3 = self.start_after(format, start, &all[..i], objects, high);
                }
                tabs.push((i, from, tab, tab.at));
                widths.push(0.0);
            } else {
                let shy = if hyphen { self.glyphs_of(cluster).iter().map(|g| g.advance).sum() } else { 0.0 };
                widths.push(pen.tab.as_ref().map_or(pen.x, |t| t.width) - before + shy);
            }
        }
        if let Some(start) = tabs.last_mut() {
            start.3 = self.start_after(format, start, &all[..shown], objects, high);
        }
        for (i, from, _, to) in &tabs {
            widths[*i] = (to - from).max(0.0);
        }
        let width: f32 = widths.iter().sum();
        let free = high - low - width;
        let mut left = low;
        match format.align {
            Align::Left => {}
            Align::Center => left += free / 2.0,
            Align::Right => left += free,
            Align::Justify if last || (format.loose_breaks && all.last().is_some_and(|c| c.kind == Kind::Newline)) => {}
            Align::Justify => {
                let from = tabs.last().map_or(0, |t| t.0);
                let spaces: Vec<usize> = (from..shown).filter(|i| all[*i].kind == Kind::Space).collect();
                let more = free / spaces.len().max(1) as f32;
                if more > 0.0 {
                    spaces.iter().for_each(|i| widths[*i] += more);
                }
            }
        }
        // What is too wide starts where the others do.
        let left = if free < 0.0 { low } else { left };
        let left = if format.rtl { format.width - left - widths.iter().sum::<f32>() } else { left };
        let (mut x, mut placed, mut gaps, mut found) = (left, Vec::with_capacity(shown), vec![], vec![]);
        for i in self.visual(format.rtl, &all[..shown]) {
            match all[i].kind {
                Kind::Tab => {
                    let leader = tabs.iter().find(|t| t.0 == i).and_then(|t| t.2.leader);
                    gaps.push(Gap { from: x, to: x + widths[i], look: all[i].look, leader });
                }
                Kind::Object => {
                    let before = all[..i].iter().filter(|c| c.kind == Kind::Object).count();
                    found.push((number + before, x));
                }
                Kind::Hyphen if i + 1 < shown || last => {}
                Kind::Nothing | Kind::Newline => {}
                _ => placed.push(((range.start + i) as u32, x)),
            }
            x += widths[i];
        }
        let (height, baseline) = self.height_of(format, all, objects);
        let from = all.first().map_or(self.text.len(), |c| c.text.start as usize);
        let to = all.last().map_or(self.text.len(), |c| c.text.end as usize);
        Line { height, baseline, left, width: x - left, text: from..to, objects: found, placed, gaps }
    }

    /// Where the text after a tab starts, which depends on how wide that text is.
    fn start_after(&self, format: &Format, tab: &(usize, f32, Tab, f32), line: &[Cluster], objects: &[[f32; 2]], high: f32) -> f32 {
        let (i, from, stop, _) = tab;
        let before = line[..*i].iter().filter(|c| c.kind == Kind::Object).count();
        let mut items = objects[before.min(objects.len())..].iter();
        let mut pen = Pen { x: *from, tab: Some(Pending { from: *from, at: stop.at, stop: stop.stop, width: 0.0, whole: None }) };
        for cluster in &line[i + 1..] {
            self.step(format, &mut pen, cluster, high, &mut items);
        }
        pen.tab.map_or(*from, |t| t.start())
    }

    fn glyphs_of(&self, cluster: &Cluster) -> &[Glyph] {
        &self.glyphs[cluster.glyphs.start as usize..cluster.glyphs.end as usize]
    }

    /// The order from left to right of clusters that are in the order of reading.
    fn visual(&self, rtl: bool, line: &[Cluster]) -> Vec<usize> {
        let mut order: Vec<usize> = (0..line.len()).collect();
        if !rtl && line.iter().all(|c| !c.rtl) {
            return order;
        }
        let base = rtl as u8;
        let own = |c: &Cluster| if c.rtl { 1 } else { base * 2 };
        let blank = |c: &Cluster| !matches!(c.kind, Kind::Text);
        let mut levels: Vec<u8> = line.iter().map(own).collect();
        let mut i = 0;
        while i < line.len() {
            let from = i;
            while i < line.len() && blank(&line[i]) {
                i += 1;
            }
            // Spaces between words of the same direction go with these, and all others with the paragraph.
            if i > from {
                let sides = (from.checked_sub(1).map(|j| levels[j]), levels.get(i).copied());
                let tab = line[from..i].iter().any(|c| c.kind == Kind::Tab);
                let level = if let ((Some(a), Some(b)), false) = (sides, tab) { if a == b { a } else { base } } else { base };
                levels[from..i].fill(level);
            }
            i += 1;
        }
        // Numbers among words from right to left still go from left to right, in one piece.
        for level in [2, 1] {
            let mut i = 0;
            while i < line.len() {
                let from = i;
                while i < line.len() && levels[order[i]] >= level {
                    i += 1;
                }
                order[from..i].reverse();
                i += 1;
            }
        }
        order
    }

    fn height_of(&self, format: &Format, line: &[Cluster], objects: &[[f32; 2]]) -> (f32, f32) {
        let (mut up, mut down) = (0.0f32, 0.0f32);
        let last = self.clusters.len().saturating_sub(1);
        for c in if line.is_empty() { &self.clusters[last..] } else { line } {
            let (font, rise) = (&self.fonts[c.font as usize], self.looks[c.look as usize].rise);
            (up, down) = (up.max(font.ascent + rise), down.max(font.descent - rise));
        }
        let count = line.iter().filter(|c| c.kind == Kind::Object).count();
        let highest = objects.iter().take(count).map(|o| o[1]).fold(0.0, f32::max);
        let natural = up + down;
        let (height, baseline) = match format.spacing {
            // More room goes below the line, but if there is less, that is missing above.
            Spacing::Lines(v) if v >= 1.0 => (natural * v, up),
            Spacing::Lines(v) => (natural * v.max(0.1), up - natural * (1.0 - v.max(0.1))),
            Spacing::Exactly(v) => return (v.max(0.0), v.max(0.0) * 0.8),
            Spacing::AtLeast(v) => (natural.max(v), up + (v - natural).max(0.0)),
        };
        let more = (highest - baseline).max(0.0);
        (height + more, baseline + more)
    }

    /// Puts one line on a page, given by the left of the area and the top of the line.
    pub fn draw_line(&self, page: &mut Page, index: usize, x: f32, top: f32) {
        let Some(line) = self.lines.get(index) else { return };
        let baseline = top + line.baseline;
        let mut from = 0;
        while from < line.placed.len() {
            let first = &self.clusters[line.placed[from].0 as usize];
            let mut to = from;
            let mut glyphs = vec![];
            let mut end = line.placed[from].1;
            let shaped = &self.fonts[first.font as usize];
            while let Some((index, at)) = line.placed.get(to) {
                let cluster = &self.clusters[*index as usize];
                if cluster.font != first.font || cluster.look != first.look || (at - end).abs() > 0.02 {
                    break;
                }
                let natural: f32 = self.glyphs_of(cluster).iter().map(|g| g.advance).sum();
                let next = line.placed.get(to + 1).map(|p| p.1).filter(|_| cluster.kind == Kind::Space);
                let stretched = next.map(|n| n - at).filter(|w| (0.0..natural.max(1.0) * 100.0).contains(w)).unwrap_or(natural);
                let range = cluster.text.start as usize..cluster.text.end as usize;
                for g in self.glyphs_of(cluster) {
                    let advance = if natural > 0.0 { g.advance * stretched / natural } else { g.advance };
                    let (x, y, advance) = (g.x / shaped.size, g.y / shaped.size, advance / shaped.size);
                    glyphs.push(KrillaGlyph::new(GlyphId::new(g.id), advance, x, y, 0.0, range.clone(), None));
                }
                if cluster.glyphs.is_empty() {
                    // The end of a ligature, whose glyph came before.
                    if let Some(last) = glyphs.last_mut() {
                        last.text_range.end = last.text_range.end.max(range.end);
                        last.text_range.start = last.text_range.start.min(range.start);
                    }
                    end = at + cluster.advance;
                } else {
                    end = at + if cluster.kind == Kind::Space { stretched } else { cluster.advance.max(0.0) };
                }
                to += 1;
            }
            let look = &self.looks[first.look as usize];
            let base = baseline - look.rise;
            let font = page.font(&shaped.font);
            let area = [x + line.placed[from].1, base - shaped.ascent, x + end, base + shaped.descent];
            page.part(&self.text, look, font.as_ref(), shaped.size, &glyphs, area, base);
            from = to.max(from + 1);
        }
        for gap in &line.gaps {
            let look = &self.looks[gap.look as usize];
            let (from, to) = (x + gap.from, x + gap.to);
            let area = [from, baseline - look.size * 0.8, to, baseline + look.size * 0.2];
            page.part("", &Look { strike: false, ..look.clone() }, None, look.size, &[], area, baseline);
            let thick = (look.size / 18.0).max(0.4);
            match gap.leader {
                Some('_') => page.rect(from, baseline + look.size * 0.1, to - from, thick, look.color),
                Some(sign) => {
                    // Counted from the edge, so that those of several lines are below each other.
                    let step = (look.size * if sign == '-' { 0.4 } else { 0.27 }).max(0.01);
                    let (long, up) = if sign == '-' { (step * 0.6, look.size * 0.25) } else { (thick * 1.6, thick * 1.6) };
                    let mut n = ((gap.from + look.size * 0.15) / step).ceil();
                    for _ in 0..2000 {
                        if n * step + long > gap.to - look.size * 0.1 {
                            break;
                        }
                        page.rect(x + n * step, baseline - up, long, if sign == '-' { thick } else { long }, look.color);
                        n += 1.0;
                    }
                }
                None => {}
            }
        }
    }

    /// Puts all lines below each other.
    pub fn draw(&self, page: &mut Page, x: f32, y: f32) {
        let mut top = y;
        for (i, line) in self.lines.iter().enumerate() {
            self.draw_line(page, i, x, top);
            top += line.height;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lay(text: &str, format: Format) -> Lines {
        let look = Look { font: "Arial".into(), size: 10.0, ..Default::default() };
        lay_out(&mut Writer::new(&[]), &[Run { text: text.into(), look }], &format)
    }

    fn texts(lines: &Lines) -> Vec<&str> {
        lines.lines.iter().map(|l| &lines.text[l.text.clone()]).collect()
    }

    /// Where the text after the last tab of a line starts, and where it ends.
    fn last(line: &Line) -> (f32, f32) {
        (line.gaps.last().unwrap().to, line.left + line.width)
    }

    #[test]
    fn lines_break() {
        let lines = lay("Some well-known words, and\na break", Format { width: 60.0, left: 10.0, first: -10.0, ..Default::default() });
        assert_eq!(texts(&lines), ["Some well-", "known ", "words, and\n", "a break"]);
        assert_eq!(lines.lines.iter().map(|l| l.left).collect::<Vec<_>>(), [0.0, 10.0, 10.0, 10.0]);
        assert!(lines.lines.iter().all(|l| l.left + l.width <= 60.1));
        // Arial has lines of 1.15.
        assert!((lines.lines[0].height - 11.5).abs() < 0.01);
        assert_eq!(texts(&lay("a\n", Format { width: 60.0, ..Default::default() })), ["a\n", ""]);
        assert_eq!(lay("", Format { width: 60.0, ..Default::default() }).lines.len(), 1);
        // No room at all, and words that are too long.
        let lines = lay("Incomprehensibilities", Format { width: 30.0, ..Default::default() });
        assert!(lines.lines.len() > 2);
        assert_eq!(lay("abc", Format { width: 0.0, left: 1e6, right: 1e6, ..Default::default() }).lines.len(), 3);
    }

    #[test]
    fn tabs_stop() {
        let tab = |at, stop| Tab { at, stop, leader: Some('.') };
        let tabs = vec![tab(50.0, Stop::Center), tab(100.0, Stop::Decimal), tab(200.0, Stop::Right)];
        let format = Format { width: 200.0, tabs, ..Default::default() };
        let (from, to) = last(&lay("a\tmid", format.clone()).lines[0]);
        assert!(((from + to) / 2.0 - 50.0).abs() < 0.01);
        assert!((last(&lay("a\t\t\tend", format.clone()).lines[0]).1 - 200.0).abs() < 0.01);
        let (whole, part) = (last(&lay("a\t\t12", format.clone()).lines[0]), last(&lay("a\t\t12.5", format).lines[0]));
        assert!((whole.1 - 100.0).abs() < 0.01 && (part.0 - whole.0).abs() < 0.01);
        // Without stops there is one every so often. The indent of the other lines is one as well.
        assert_eq!(last(&lay("a\tb", Format { width: 200.0, ..Default::default() }).lines[0]).0, 36.0);
        let hanging = Format { width: 200.0, left: 20.0, first: -20.0, ..Default::default() };
        assert_eq!(last(&lay("1.\tb", hanging).lines[0]).0, 20.0);
    }

    #[test]
    fn lines_align() {
        let format = |align| Format { width: 100.0, align, ..Default::default() };
        let text = "Words that take some lines";
        let ends = |lines: &Lines| lines.lines.iter().map(|l| l.left + l.width).collect::<Vec<_>>();
        assert!(ends(&lay(text, format(Align::Right))).iter().all(|e| (e - 100.0).abs() < 0.01));
        let ends = ends(&lay(text, format(Align::Justify)));
        assert!((ends[0] - 100.0).abs() < 0.01 && ends[ends.len() - 1] < 99.0);
        let line = &lay("ab", format(Align::Center)).lines[0];
        assert!((line.left * 2.0 + line.width - 100.0).abs() < 0.01);
    }

    #[test]
    fn right_to_left() {
        // Two words, a number and a word, as they are read.
        let lines = lay("\u{5d0}\u{5d1} 12 \u{5d2}\u{5d3}", Format { width: 100.0, rtl: true, align: Align::Right, ..Default::default() });
        let order: Vec<u32> = lines.lines[0].placed.iter().map(|p| lines.clusters[p.0 as usize].text.start).collect();
        assert_eq!(order, [10, 8, 7, 5, 6, 4, 2, 0]);
    }

    #[test]
    fn small_capitals() {
        let look = Look { size: 10.0, ..Default::default() };
        let runs = small_caps(&Run { text: "Ab C".into(), look });
        assert_eq!(runs.iter().map(|r| (r.text.as_str(), r.look.size)).collect::<Vec<_>>(), [("A", 10.0), ("B", 8.0), (" C", 10.0)]);
    }
}
