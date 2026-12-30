//! Finding where a page wants something filled in: on lines, in empty boxes and on small squares. Also the words beside a field,
//! which make a good name for it.
use crate::annotate::bounds;
use crate::{Document, Error, FieldKind, FieldSetup, ItemKind, TextChar};

/// The longest name taken from the page.
const LONGEST: usize = 40;
/// How high a field on a line is, if there is room.
const HIGH: f32 = 16.0;

fn middle(c: &TextChar) -> f32 {
    c.y + c.height / 2.0
}

fn touches(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[2] && a[2] > b[0] && a[1] < b[3] && a[3] > b[1]
}

/// The words that start at the first of these characters, which go away from a field to the right or to the left.
fn words(mut chars: Vec<&TextChar>, from: f32, reach: f32, leftwards: bool) -> Option<String> {
    chars.sort_by(|a, b| if leftwards { b.x.total_cmp(&a.x) } else { a.x.total_cmp(&b.x) });
    let first = *chars.iter().find(|c| c.text != "_")?;
    let mut edge = from;
    let mut taken: Vec<String> = vec![];
    for c in chars.into_iter().filter(|c| (middle(c) - middle(first)).abs() < first.height * 0.4) {
        let gap = if leftwards { edge - (c.x + c.width) } else { c.x - edge };
        let is_line = c.text == "_";
        if gap > if taken.is_empty() { reach } else { 1.2 * c.height } || is_line && !taken.is_empty() {
            break;
        }
        edge = if leftwards { c.x } else { c.x + c.width };
        if is_line {
            continue;
        }
        if !taken.is_empty() && gap > 0.15 * c.height {
            taken.push(" ".into());
        }
        taken.push(c.text.clone());
    }
    if leftwards {
        taken.reverse();
    }
    let text = taken.concat();
    let text = text.trim_matches(|c: char| !c.is_alphanumeric() && !matches!(c, '(' | ')' | '%'));
    // At the end of a word, if it is too long.
    let mut short = String::new();
    for word in text.split_whitespace() {
        if !short.is_empty() && short.chars().count() + word.chars().count() >= LONGEST {
            break;
        }
        if !short.is_empty() {
            short.push(' ');
        }
        short.extend(word.chars().filter(|c| !c.is_control()).take(LONGEST));
    }
    short.chars().any(char::is_alphabetic).then_some(short)
}

/// What the page says about a field: after a box to tick, and before or above others.
fn label(chars: &[TextChar], [l, t, r, b]: [f32; 4], kind: FieldKind) -> Option<String> {
    let upright = || chars.iter().filter(|c| c.turn == 0 && !c.text.trim().is_empty() && c.height > 0.0);
    // Of a high one, its first line.
    let line = (t - 3.0, b.min(t + 20.0) + 3.0);
    let beside = || upright().filter(|c| (line.0..=line.1).contains(&middle(c)));
    let after = || words(beside().filter(|c| c.x >= r - 1.0).collect(), r, 24.0, false);
    let before = || words(beside().filter(|c| c.x + c.width <= l + 2.0).collect(), l, 120.0, true);
    let above = || {
        let near = |c: &&TextChar| (t - 32.0..t + 1.0).contains(&middle(c)) && c.x >= l - 4.0 && c.x < r;
        // Of several lines, the last one.
        let last = upright().filter(near).max_by(|a, b| middle(a).total_cmp(&middle(b)))?;
        words(upright().filter(near).filter(|c| (middle(c) - middle(last)).abs() < last.height * 0.4).collect(), l, 24.0, false)
    };
    match kind {
        FieldKind::Tick | FieldKind::Radio => after().or_else(before),
        _ => before().or_else(above),
    }
}

/// A line from left to right, or a box, among what a shape draws.
fn straight(line: &[(f32, f32)]) -> Option<[f32; 4]> {
    let around = bounds(line.iter().copied());
    let near = |a: f32, b: f32| (a - b).abs() < 0.8;
    // Each point is on a corner.
    let fits = line.len() >= 2 && line.iter().all(|p| (near(p.0, around[0]) || near(p.0, around[2])) && (near(p.1, around[1]) || near(p.1, around[3])));
    // And no line goes across.
    let along = line.windows(2).all(|w| near(w[0].0, w[1].0) || near(w[0].1, w[1].1));
    (fits && along).then_some(around)
}

impl Document {
    pub(crate) fn label_beside(&self, index: usize, rect: [f32; 4], kind: FieldKind) -> Option<String> {
        label(&self.text(index).ok()?, rect, kind)
    }

    /// Places on a page that look as if something should be filled in there, and that have no field yet.
    pub fn find_fields(&self, index: usize) -> Result<Vec<FieldSetup>, Error> {
        let (items, chars) = (self.items(index)?, self.text(index)?);
        let (wide, _) = self.page_size(index);
        let mut taken: Vec<[f32; 4]> = self.field_setups(index).iter().map(|f| f.rect).collect();
        let (mut boxes, mut lines): (Vec<[f32; 4]>, Vec<[f32; 4]>) = (vec![], vec![]);
        for item in items.list.iter().filter(|i| i.kind == ItemKind::Shape) {
            let (parts, filled) = item.drawn();
            for around in parts.iter().filter_map(|l| straight(l)) {
                let (w, h) = (around[2] - around[0], around[3] - around[1]);
                if h < 1.6 && w >= 36.0 {
                    lines.push(around);
                } else if (7.0..=22.0).contains(&w) && (w / h - 1.0).abs() < 0.2 {
                    // Filled ones are the points of a list.
                    boxes.extend(Some(around).filter(|_| !filled));
                } else if w >= 30.0 && (11.0..=160.0).contains(&h) && w < 0.95 * wide {
                    boxes.push(around);
                }
            }
        }
        // Lines made of characters.
        let mut run: Option<[f32; 4]> = None;
        for c in chars.iter().filter(|c| c.turn == 0) {
            let rect = [c.x, c.y + c.height * 0.9, c.x + c.width, c.y + c.height];
            run = match run {
                Some(r) if c.text == "_" && (c.x - r[2]).abs() < 2.0 && (rect[3] - r[3]).abs() < 2.0 => Some([r[0], r[1], rect[2], r[3]]),
                old => {
                    lines.extend(old.filter(|r| r[2] - r[0] >= 24.0));
                    (c.text == "_").then_some(rect)
                }
            };
        }
        lines.extend(run.filter(|r| r[2] - r[0] >= 24.0));

        let is_empty = |r: [f32; 4]| {
            let inner = [r[0] + 1.0, r[1] + 1.0, r[2] - 1.0, r[3] - 1.0];
            !chars.iter().any(|c| c.text != "_" && !c.text.trim().is_empty() && touches([c.x, c.y + c.height * 0.2, c.x + c.width, c.y + c.height * 0.8], inner))
        };
        let mut found = vec![];
        // The smallest first, as a box can have others in it.
        boxes.sort_by(|a, b| ((a[2] - a[0]) * (a[3] - a[1])).total_cmp(&((b[2] - b[0]) * (b[3] - b[1]))));
        for r in boxes.iter().copied().filter(|r| is_empty(*r)) {
            let small = r[2] - r[0] <= 22.0;
            if !taken.iter().any(|t| touches(*t, r)) {
                taken.push(r);
                let rect = [r[0] + 0.5, r[1] + 0.5, r[2] - 0.5, r[3] - 0.5];
                let multiline = !small && r[3] - r[1] > 40.0;
                let setup = FieldSetup::new(if small { FieldKind::Tick } else { FieldKind::Text }, rect);
                found.push(FieldSetup { multiline, outline: false, ..setup });
            }
        }
        for line in lines {
            let rect = [line[0], line[1] - HIGH, line[2], line[1]];
            // The sides of a box are not for writing on, and neither is a line below text or across the page.
            let near = |a: f32, b: f32| (a - b).abs() < 1.5;
            let is_side = boxes.iter().any(|b| (near(line[1], b[1]) || near(line[1], b[3])) && line[0] > b[0] - 2.0 && line[2] < b[2] + 2.0);
            let divides = line[2] - line[0] > 0.6 * wide && label(&chars, rect, FieldKind::Tick).or(label(&chars, rect, FieldKind::Text)).is_none();
            if rect[1] > 0.0 && !is_side && !divides && is_empty(rect) && !taken.iter().any(|t| touches(*t, rect)) {
                taken.push(rect);
                let signs = label(&chars, rect, FieldKind::Text).is_some_and(|l| l.to_lowercase().contains("signature"));
                let kind = if signs { FieldKind::Signature } else { FieldKind::Text };
                found.push(FieldSetup { outline: false, ..FieldSetup::new(kind, rect) });
            }
        }
        Ok(found)
    }

    /// A version with fields wherever some page wants one, and how many there are.
    pub fn with_found_fields(&self) -> Result<(Document, usize), Error> {
        let mut new: Option<Document> = None;
        let mut count = 0;
        for page in 0..self.page_count() {
            for field in self.find_fields(page).unwrap_or_default() {
                new = Some(new.as_ref().unwrap_or(self).add_field(page, &field)?.0);
                count += 1;
            }
        }
        Ok((new.ok_or_else(|| Error("there is nothing that looks like one".into()))?, count))
    }
}
