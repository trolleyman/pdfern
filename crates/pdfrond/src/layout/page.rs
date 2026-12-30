//! Reads what is on a single page: its words with how they look, its pictures and its tables.
use super::fonts::{FontName, font_name, symbol};
use super::frame::{Frame, Rect, grown, holds, middle, overlap, union};
use super::picture::{Known, Picture};
use super::rules::{self, Rules, Table};
use super::tags::{Tag, Tags};
use super::words::{self, Run, Segment, Style, Word};
use super::{Across, LINE};
use crate::collect::{Letter, Record};
use crate::{Annotation, Document, Kind, Mark, Target};

/// A picture and where it is.
#[derive(Clone, Debug)]
pub(crate) struct Placed {
    pub rect: Rect,
    pub picture: Picture,
    /// There is text on it.
    pub behind: bool,
    /// Its number in the file and place, to find those that every page has.
    pub id: Option<u32>,
}

/// Text that does not run like the rest of the page.
#[derive(Clone, Debug)]
pub(crate) struct Aside {
    /// On the page as it is read.
    pub rect: Rect,
    /// Which way it runs there, in quarter turns clockwise.
    pub turn: u8,
    /// Pieces of lines, as they are when the page is turned so that they run from left to right.
    pub segments: Vec<Segment>,
}

pub(crate) struct Page {
    pub size: (f32, f32),
    pub frame: Frame,
    pub segments: Vec<Segment>,
    pub asides: Vec<Aside>,
    /// Large slanted text around the middle, which may be a watermark, also as text of its own.
    pub across: Vec<(Across, Vec<Aside>)>,
    pub tables: Vec<Table>,
    pub pictures: Vec<Placed>,
    pub rules: Rules,
    /// Whether it has pictures but no letters at all.
    pub only_pictures: bool,
    /// The file does not say which letters it has, so there is only a picture of it.
    pub unreadable: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Comment {
    pub author: String,
    pub text: String,
}

/// What is collected from all pages.
#[derive(Default)]
pub(crate) struct Shared {
    pub fonts: Vec<FontName>,
    pub links: Vec<Target>,
    pub comments: Vec<Comment>,
    pub known: Known,
    pub tags: Tags,
}

impl Shared {
    fn font(&mut self, name: FontName) -> u16 {
        let at = self.fonts.iter().position(|f| f.name == name.name).unwrap_or_else(|| {
            self.fonts.push(name);
            self.fonts.len() - 1
        });
        at.min(u16::MAX as usize) as u16
    }
}

type Styled = (Letter, Style, Option<Tag>);

/// Annotations by what they mean for the text below them.
#[derive(Default)]
struct Marks {
    parts: Vec<(Rect, Mark, [u8; 3], Option<u32>)>,
    /// Comments at a place, which go to the nearest word.
    comments: Vec<((f32, f32), u32)>,
    links: Vec<(Rect, u32)>,
}

impl Marks {
    fn new(document: &Document, index: usize, annotations: &[Annotation], shared: &mut Shared) -> Marks {
        let mut marks = Marks::default();
        for a in annotations {
            let mut comment = |a: &Annotation| {
                (!a.text.trim().is_empty()).then(|| {
                    shared.comments.push(Comment { author: a.author.clone(), text: a.text.trim().to_string() });
                    shared.comments.len() as u32 - 1
                })
            };
            match a.kind {
                Kind::Mark(mark) => {
                    let note = comment(a);
                    let parts = if a.parts.is_empty() { vec![a.rect] } else { a.parts.clone() };
                    marks.parts.extend(parts.into_iter().map(|r| (r, mark, a.color, note)));
                }
                Kind::Comment => {
                    let at = (a.rect[0], (a.rect[1] + a.rect[3]) / 2.0);
                    marks.comments.extend(comment(a).map(|c| (at, c)));
                }
                Kind::Drawing | Kind::Figure(_) | Kind::Picture => {
                    marks.comments.extend(comment(a).map(|c| (middle(a.rect), c)));
                }
                _ => {}
            }
        }
        for link in document.links(index) {
            let at = shared.links.iter().rposition(|l| *l == link.target).unwrap_or_else(|| {
                shared.links.push(link.target);
                shared.links.len() - 1
            });
            marks.links.push((link.rect, at as u32));
        }
        marks
    }
}

/// Splits letters by how they run: with the page, or as something of their own.
fn groups(letters: Vec<Styled>, turn: u8) -> (Vec<Styled>, Vec<(u8, Vec<Styled>)>) {
    let (mut main, mut others): (Vec<Styled>, Vec<(u8, Vec<Styled>)>) = (vec![], vec![]);
    let mut ink: Vec<Rect> = vec![];
    let mut notes: Vec<(Option<usize>, Vec<Styled>)> = vec![];
    for letter in letters {
        let l = &letter.0;
        if l.askew || l.turn != turn || l.vertical {
            match others.iter_mut().find(|o| o.0 == l.turn) {
                Some(other) => other.1.push(letter),
                None => others.push((l.turn, vec![letter])),
            }
        } else if l.annotation.is_some() {
            match notes.iter_mut().find(|n| n.0 == l.annotation) {
                Some(note) => note.1.push(letter),
                None => notes.push((l.annotation, vec![letter])),
            }
        } else {
            ink.push(l.rect);
            main.push(letter);
        }
    }
    // Text boxes and form fields are read with the page, unless they cover its text.
    for (_, note) in notes {
        let hits = note.iter().filter(|l| ink.iter().any(|i| overlap(grown(*i, -1.0), l.0.rect))).count();
        if hits * 4 > note.len() { others.push((turn, note)) } else { main.extend(note) }
    }
    (main, others)
}

pub(crate) fn read(document: &Document, index: usize, shared: &mut Shared) -> Page {
    let size = document.page_size(index);
    let mut record = document.record(index).unwrap_or_default();
    let annotations = document.annotations(index);
    // Those that say something about the text are not drawn, but written down as such.
    let of = |id: Option<usize>| annotations.iter().find(|a| Some(a.id) == id).map(|a| a.kind);
    let left_out = |id: Option<usize>| matches!(of(id), Some(Kind::Mark(_) | Kind::Comment));
    record.drawn.retain(|d| !left_out(d.annotation));
    record.images.retain(|d| !left_out(d.annotation));
    record.letters.retain(|d| !left_out(d.annotation));

    cover(&mut record);
    // The words of a scan are there but not seen.
    let written = |seen: bool| record.letters.iter().filter(|l| l.seen == seen && !l.text.trim().is_empty()).count();
    let (seen, hidden) = (written(true), written(false));
    let scan = hidden > 3 * seen;
    record.letters.retain(|l| l.seen || scan);
    let letters = &record.letters;
    let count = |turn: u8| letters.iter().filter(|l| l.turn == turn && !l.askew && !l.vertical).count();
    let turn = (0..4).rev().max_by_key(|t| count(*t)).filter(|t| count(*t) > 0).unwrap_or(0);
    let frame = Frame { turn, page: size };
    let only_pictures = letters.is_empty() && !record.images.is_empty();

    let marks = Marks::new(document, index, &annotations, shared);
    let letters = styled(std::mem::take(&mut record), index, &marks, shared);
    let (letters, record) = letters;
    let mut rules = Rules::new(&record.drawn, &frame);
    // What is behind the whole page can not be taken along.
    rules.fills.retain(|f| (f.0[2] - f.0[0]) * (f.0[3] - f.0[1]) < 0.6 * size.0 * size.1);
    let (askew, letters) = letters.into_iter().partition(|l: &Styled| l.0.askew && !l.0.vertical);
    let (main, others) = groups(letters, turn);
    let mut words = words::words(&main, &frame, &rules.walls());
    underline(&mut words, &mut rules);

    let mut page = Page { size: frame.size(), frame, segments: vec![], asides: vec![], across: vec![], tables: vec![], pictures: vec![], rules: Rules::default(), only_pictures, unreadable: false };
    for (turn, letters) in others {
        page.asides.extend(asides(letters, turn, &frame));
    }
    for run in slanted(askew) {
        let (across, straight) = straightened(run, &frame);
        let (x, y) = (across.middle.0 / page.size.0, across.middle.1 / page.size.1);
        let central = (0.25..0.75).contains(&x) && (0.25..0.75).contains(&y);
        if central && across.size.1 > 20.0 { page.across.push((across, straight)) } else { page.asides.extend(straight) }
    }
    let unknown = words.iter().map(|w| w.text.matches('\u{FFFD}').count()).sum::<usize>();
    if unknown > 20 && unknown * 10 > words.iter().map(|w| w.text.chars().count()).sum::<usize>() * 3 {
        // What can be read is mostly at the edges, and stays for the header.
        let whole = words.iter().filter(|w| w.text.contains('\u{FFFD}')).map(|w| w.rect).reduce(union).unwrap_or_default();
        let whole = [whole[0].max(0.0), whole[1].max(0.0), whole[2].min(page.size.0), whole[3].min(page.size.1)];
        words.retain(|w| !holds(whole, middle(w.rect)));
        page.unreadable = true;
        page.pictures.extend(document.drawn_picture(index, whole, &frame).map(|picture| Placed { rect: whole, picture, behind: false, id: None }));
        page.segments = words::segments(words, &[]);
        return page;
    }
    pictures(document, index, &record, &mut words, &mut rules, &mut page, scan, shared);
    highlight(&mut words, &mut rules);
    // Finding the tables takes theirs away.
    let fills = Rules { fills: rules.fills.clone(), ..Default::default() };
    page.tables = rules::tables(&mut rules, page.size);
    fill_tables(&mut page, &mut words, &fills);
    dots(&mut words, &rules);
    page.segments = words::segments(words, &rules.walls());
    page.rules = rules;
    comments(&marks, &mut page);
    page
}

/// Notices letters that are below something that was drawn later, as in some scans.
fn cover(record: &mut Record) {
    let covers = std::mem::take(&mut record.covers);
    for (count, r) in covers.into_iter().take(500) {
        for letter in record.letters.iter_mut().take(count).filter(|l| l.seen && holds(r, middle(l.rect))) {
            letter.seen = false;
        }
    }
}

/// Gives each letter its style.
fn styled(mut record: Record, index: usize, marks: &Marks, shared: &mut Shared) -> (Vec<Styled>, Record) {
    let looks: Vec<(u16, bool, bool, String)> = record
        .fonts
        .iter()
        .map(|f| {
            let bold = f.look.bold;
            (shared.font(font_name(&f.look)), bold, f.look.italic, f.look.name.clone())
        })
        .collect();
    let out = std::mem::take(&mut record.letters)
        .into_iter()
        .map(|mut letter| {
            let (font, bold, italic, name) = &looks[letter.font];
            if let Some(c) = letter.text.chars().next().filter(|c| ('\u{F020}'..='\u{F0FF}').contains(c)) {
                letter.text = symbol(name, c).map(String::from).unwrap_or_default();
            }
            let at = middle(letter.rect);
            let mut style = Style {
                font: *font,
                size: ((letter.size * 2.0).round() as u16).clamp(2, 3276),
                bold: *bold || letter.heavy,
                italic: *italic || letter.leaning,
                underline: false,
                strike: false,
                color: letter.color,
                raised: 0,
                highlight: None,
                link: marks.links.iter().rev().find(|l| holds(l.0, at)).map(|l| l.1),
                comment: None,
            };
            for (_, mark, color, note) in marks.parts.iter().filter(|p| holds(p.0, at)) {
                match mark {
                    Mark::Highlight => style.highlight = Some(*color),
                    Mark::Underline => style.underline = true,
                    Mark::StrikeOut => style.strike = true,
                }
                style.comment = note.or(style.comment);
            }
            let tag = letter.tag.and_then(|t| shared.tags.get(index, t));
            (letter, style, tag)
        })
        .collect();
    (out, record)
}

/// Takes lines right below or through words as their look.
fn underline(words: &mut [Word], rules: &mut Rules) {
    if rules.across.len() > 2000 {
        return;
    }
    let down = std::mem::take(&mut rules.down);
    rules.across.retain(|rule| {
        if rule.width > 2.5 || down.iter().any(|d| d.at > rule.from - 2.5 && d.at < rule.to + 2.5 && rule.at > d.from - 2.5 && rule.at < d.to + 2.5) {
            return true;
        }
        let on = |w: &Word| {
            let up = (w.base - rule.at) / w.size;
            let inside = w.rect[0] > rule.from - 0.25 * w.size && w.rect[2] < rule.to + 0.25 * w.size;
            if !inside { None } else if (-0.3..0.02).contains(&up) { Some(false) } else if (0.15..0.45).contains(&up) { Some(true) } else { None }
        };
        let mut reach = (f32::MAX, f32::MIN);
        let mut size = 0.0f32;
        for w in words.iter().filter(|w| on(w).is_some()) {
            reach = (reach.0.min(w.rect[0]), reach.1.max(w.rect[2]));
            size = size.max(w.size);
        }
        // Lines of tables and around the text go further than its words.
        if reach.0 - rule.from > 0.4 * size || rule.to - reach.1 > 0.4 * size {
            return true;
        }
        for word in words.iter_mut() {
            match on(word) {
                Some(true) => word.runs.iter_mut().for_each(|r| r.style.strike = true),
                Some(false) => word.runs.iter_mut().for_each(|r| r.style.underline = true),
                None => {}
            }
        }
        false
    });
    rules.down = down;
}

/// Splits slanted letters into lines.
fn slanted(letters: Vec<Styled>) -> Vec<Vec<Styled>> {
    let mut out: Vec<Vec<Styled>> = vec![];
    let angle = |l: &Letter| (l.to.1 - l.from.1).atan2(l.to.0 - l.from.0);
    for letter in letters {
        let l = &letter.0;
        let goes_on = out.last().and_then(|o| o.last()).is_some_and(|(last, ..)| {
            let turned = (angle(l) - angle(last)).rem_euclid(std::f32::consts::TAU);
            let gap = (l.from.0 - last.to.0).hypot(l.from.1 - last.to.1);
            turned.min(std::f32::consts::TAU - turned) < 0.05 && (l.size - last.size).abs() < 0.1 * l.size && gap < 1.5 * l.size
        });
        match out.last_mut().filter(|_| goes_on) {
            Some(run) => run.push(letter),
            None => out.push(vec![letter]),
        }
    }
    out.retain(|run| run.iter().any(|l| !l.0.text.trim().is_empty()));
    out
}

/// What a slanted line is, and the same as text that is not slanted.
fn straightened(run: Vec<Styled>, frame: &Frame) -> (Across, Vec<Aside>) {
    let (first, last) = (&run[0].0, &run[run.len() - 1].0);
    let (start, end) = (frame.point(first.from), frame.point(last.to));
    let (dx, dy) = (end.0 - start.0, end.1 - start.1);
    let long = dx.hypot(dy).max(0.1);
    let along = (dx / long, dy / long);
    let size = first.size;
    // The middle of a line is above where its letters stand.
    let up = 0.35 * size;
    let across = Across {
        text: run.iter().map(|l| l.0.text.as_str()).collect::<String>().trim().into(),
        middle: ((start.0 + end.0) / 2.0 + along.1 * up, (start.1 + end.1) / 2.0 - along.0 * up),
        size: (long, LINE * size),
        angle: -dy.atan2(dx).to_degrees(),
        color: first.color,
        opacity: first.opacity,
    };
    let rect = run.iter().map(|l| frame.rect(l.0.rect)).reduce(union).unwrap_or_default();
    let far = |p: (f32, f32)| {
        let p = frame.point(p);
        rect[0] + (p.0 - start.0) * along.0 + (p.1 - start.1) * along.1
    };
    let base = (rect[1] + rect[3]) / 2.0;
    let upright = Frame { turn: 0, page: frame.size() };
    let straight = run.iter().map(|(l, style, role)| {
        let (from, to) = (far(l.from), far(l.to));
        let rect = [from, base - 0.8 * l.size, to, base + 0.2 * l.size];
        (Letter { rect, from: (from, base), to: (to, base), turn: 0, askew: false, ..l.clone() }, *style, *role)
    });
    let mut asides = asides(straight.collect(), 0, &upright);
    asides.iter_mut().for_each(|a| a.rect = rect);
    (across, asides)
}

/// Text that runs in another direction, as groups of lines that are close to each other.
fn asides(letters: Vec<Styled>, turn: u8, frame: &Frame) -> Vec<Aside> {
    let own = Frame { turn, page: frame.page };
    let words = words::words(&letters, &own, &[]);
    let segments = words::segments(words, &[]);
    let rects: Vec<Rect> = segments.iter().map(|s| s.rect).collect();
    let near = segments.iter().map(|s| s.size).fold(0.0, f32::max) * 0.6;
    let mut out: Vec<Aside> = rules::clusters(&rects, near)
        .into_iter()
        .map(|r| {
            let inside = segments.iter().filter(|s| holds(r, middle(s.rect))).cloned().collect();
            Aside { rect: frame.rect(own.back(r)), turn: (turn + 4 - frame.turn) % 4, segments: inside }
        })
        .collect();
    out.sort_by(|a, b| a.rect[1].total_cmp(&b.rect[1]));
    out
}

/// Whether words are sentences rather than the labels of a drawing.
fn is_prose(words: &[&Word]) -> bool {
    let inside: Vec<Word> = words.iter().map(|w| (*w).clone()).collect();
    let segments = words::segments(inside, &[]);
    segments.iter().map(|s| s.words.len()).filter(|n| *n >= 6).sum::<usize>() >= 20
}

/// Bars and the like: areas of different sizes with nothing written in them.
fn charts(rules: &Rules, words: &[Word]) -> Vec<Rect> {
    if rules.fills.len() < 3 || rules.fills.len() > 3000 {
        return vec![];
    }
    let blank = |r: &Rect| !words.iter().any(|w| holds(*r, middle(w.rect)));
    let bars: Vec<Rect> = rules.fills.iter().filter(|f| f.1 != [255; 3]).map(|f| f.0).filter(|r| blank(r)).collect();
    rules::clusters(&bars, 12.0)
        .into_iter()
        .filter(|c| {
            let inside: Vec<&Rect> = bars.iter().filter(|b| holds(*c, middle(**b))).collect();
            let kinds = |f: fn(&Rect) -> f32| {
                let mut all: Vec<i32> = inside.iter().map(|r| (f(r) / 2.0) as i32).collect();
                all.sort();
                all.dedup();
                all.len()
            };
            let all = rules.fills.iter().filter(|f| f.1 != [255; 3] && holds(*c, middle(f.0))).count();
            let mut colors: Vec<[u8; 3]> = rules.fills.iter().filter(|f| f.1 != [255; 3] && holds(*c, middle(f.0))).map(|f| f.1).collect();
            colors.sort();
            colors.dedup();
            let few = inside.len() >= 3 && colors.len() >= 3 && kinds(|r| r[2] - r[0]).max(kinds(|r| r[3] - r[1])) >= 3;
            // Rows of boxes to fill in are all of the same size.
            c[2] - c[0] > 60.0 && c[3] - c[1] > 40.0 && few && inside.len() == all || inside.len() >= 6 && c[2] - c[0] > 60.0 && c[3] - c[1] > 40.0 && kinds(|r| r[2] - r[0]).max(kinds(|r| r[3] - r[1])) >= 5 && inside.len() * 10 >= all * 7
        })
        .collect()
}

/// Short pieces of text right beside a drawing.
fn labels(words: &[Word], r: Rect, whole: Rect) -> Vec<Rect> {
    let near: Vec<Word> = words.iter().filter(|w| overlap(grown(r, 60.0), w.rect)).cloned().collect();
    words::segments(near, &[])
        .into_iter()
        .filter(|s| {
            let (x, y) = middle(s.rect);
            let gap = 0.6 * s.size;
            let beside = y > r[1] && y < r[3] && overlap([whole[0] - gap, r[1], whole[2] + gap, r[3]], s.rect);
            let below = x > r[0] && x < r[2] && overlap([r[0], whole[1] - 0.5 * gap, r[2], whole[3] + 0.5 * gap], s.rect);
            s.words.len() <= 4 && s.rect[2] - s.rect[0] < 0.4 * (r[2] - r[0]) + 20.0 && (beside || below)
        })
        .map(|s| s.rect)
        .collect()
}

/// Finds the pictures: those in the file, and drawings made of lines. The words in drawings are taken out.
#[allow(clippy::too_many_arguments)]
fn pictures(document: &Document, index: usize, record: &Record, words: &mut Vec<Word>, rules: &mut Rules, page: &mut Page, scan: bool, shared: &mut Shared) {
    let frame = page.frame;
    let (w, h) = page.size;
    let paper = [0.0, 0.0, w, h];
    let area = |r: Rect| (r[2] - r[0]).max(0.0) * (r[3] - r[1]).max(0.0);
    let cut = |r: Rect| [r[0].max(0.0), r[1].max(0.0), r[2].min(w), r[3].min(h)];
    let place = |i: &crate::collect::Image| {
        let b = crate::annotate::bounds([(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)].map(|p| crate::annotate::apply(i.ctm, p)));
        let c = i.clip;
        cut(frame.rect([b[0].max(c[0]), b[1].max(c[1]), b[2].min(c[2]), b[3].min(c[3])]))
    };
    let mut images: Vec<(usize, Rect)> = record.images.iter().map(place).enumerate().filter(|(_, r)| r.iter().all(|v| v.is_finite()) && area(*r) > 9.0).collect();

    // Drawings: shapes that are close to each other, with the pictures and lines among them.
    let mut shapes: Vec<Rect> = rules.shapes.iter().map(|r| cut(r.0)).collect();
    shapes.extend(record.shaded.iter().map(|r| cut(frame.rect(*r))).filter(|r| area(*r) < 0.5 * w * h));
    let figures: Vec<Rect> = record.figures.iter().map(|r| cut(frame.rect(*r))).chain(charts(rules, words)).collect();
    shapes.extend(&figures);
    let many = shapes.len();
    // Those that are huge are behind the page.
    shapes.retain(|r| area(*r) < 0.8 * w * h);
    let mut drawings = if many > 5000 { vec![shapes.iter().copied().reduce(union).unwrap_or(paper)] } else { rules::clusters(&shapes, 6.0) };
    // Lines, areas and pictures on or right beside a drawing belong to it.
    let lines = rules.across.iter().map(|l| [l.from, l.at - 0.1, l.to, l.at + 0.1]).chain(rules.down.iter().map(|l| [l.at - 0.1, l.from, l.at + 0.1, l.to]));
    let beside: Vec<Rect> = lines.chain(rules.fills.iter().map(|f| f.0)).chain(images.iter().map(|i| i.1)).filter(|r| area(*r) < 0.5 * w * h).collect();
    for drawing in &mut drawings {
        for _ in 0..3 {
            let before = *drawing;
            for r in &beside {
                if overlap(grown(*drawing, 2.0), grown(*r, 0.1)) && area(*drawing) > 100.0 {
                    *drawing = union(*drawing, *r);
                }
            }
            if before == *drawing {
                break;
            }
        }
    }
    let drawings = rules::clusters(&drawings, 1.0);
    let mut found: Vec<Placed> = vec![];
    for r in drawings.into_iter().map(cut) {
        let parts = shapes.iter().filter(|s| holds(r, middle(**s))).count();
        let (dw, dh) = (r[2] - r[0], r[3] - r[1]);
        if dw.min(dh) < 8.0 || dw.max(dh) < 20.0 || scan {
            continue;
        }
        let inside: Vec<&Word> = words.iter().filter(|word| holds(r, middle(word.rect))).collect();
        let known = figures.iter().any(|f| overlap(*f, r) && area(*f) > 0.5 * area(r));
        // A box with round corners around a few words is no more than that.
        if !known && parts <= 2 && !inside.is_empty() {
            let colors: Vec<(Rect, [u8; 3])> = rules.shapes.iter().filter(|s| holds(r, middle(s.0))).filter_map(|s| Some((s.0, s.1?))).collect();
            rules.fills.extend(colors);
            continue;
        }
        if !known && inside.len() > 60 && inside.len() > parts || is_prose(&inside) {
            continue;
        }
        // Labels stick out a little, or are right beside it.
        let mut whole = r;
        for word in &inside {
            whole = union(whole, word.rect);
        }
        let labels = labels(words, r, whole);
        whole = labels.iter().copied().fold(whole, union);
        let inside: Vec<Word> = words.extract_if(.., |word| holds(r, middle(word.rect)) || labels.iter().any(|l| holds(*l, middle(word.rect)))).collect();
        let whole = cut(grown(whole, 1.0));
        let Some(mut picture) = document.drawn_picture(index, whole, &frame) else {
            words.extend(inside);
            continue;
        };
        picture.about = inside.iter().map(|word| word.text.as_str()).collect::<Vec<_>>().join(" ").chars().take(2000).collect();
        page.asides.retain(|a| !holds(r, middle(a.rect)));
        images.retain(|i| !holds(whole, middle(i.1)));
        rules.clear(whole);
        found.push(Placed { rect: whole, picture, behind: false, id: None });
    }

    // Some programs cut pictures into strips or tiles.
    let mut groups: Vec<(Rect, Vec<usize>)> = vec![];
    for (i, r) in &images {
        let touching = |g: &&mut (Rect, Vec<usize>)| {
            let o = g.0;
            let along = |a: usize, b: usize| (o[a] - r[a]).abs() < 1.5 && (o[b] - r[b]).abs() < 1.5;
            let inside = holds(grown(o, 1.0), (r[0], r[1])) && holds(grown(o, 1.0), (r[2], r[3]));
            inside || overlap(grown(o, 0.6), *r) && (along(0, 2) || along(1, 3))
        };
        match groups.iter_mut().rev().take(50).find(touching) {
            Some(group) => {
                group.0 = union(group.0, *r);
                group.1.push(*i);
            }
            None => groups.push((*r, vec![*i])),
        }
    }
    for (r, members) in groups {
        if scan && area(r) > 0.3 * w * h {
            continue;
        }
        let on_it = words.iter().filter(|word| holds(r, middle(word.rect))).count();
        let one = |i: usize, shared: &mut Shared| document.picture_of(index, &record.images[i], &frame, &mut shared.known).map(|(p, rect)| (p, rect, record.images[i].id));
        let made = if members.len() == 1 {
            one(members[0], shared)
        } else if on_it > 0 {
            // Drawn as a whole, the text would be on it twice.
            members.iter().max_by(|a, b| area(place(&record.images[**a])).total_cmp(&area(place(&record.images[**b])))).and_then(|i| one(*i, shared))
        } else {
            document.drawn_picture(index, r, &frame).map(|p| (p, r, None))
        };
        if let Some((picture, rect, id)) = made {
            found.push(Placed { rect, picture, behind: on_it > 0, id });
        }
    }
    page.pictures = found;
}

/// Takes a bright area that is as high as a line and as wide as the words on it as their look.
fn highlight(words: &mut [Word], rules: &mut Rules) {
    if rules.fills.len() > 2000 {
        return;
    }
    rules.fills.retain(|(r, color)| {
        let on = |w: &Word| holds(*r, middle(w.rect)) && r[3] - r[1] < 1.7 * w.size && w.rect[0] > r[0] - 0.3 * w.size && w.rect[2] < r[2] + 0.3 * w.size;
        let (low, high) = (color.iter().min().copied().unwrap_or(0), color.iter().max().copied().unwrap_or(0));
        let reach = words.iter().filter(|w| on(w)).fold((f32::MAX, f32::MIN, 0.0f32), |(a, b, s), w| (a.min(w.rect[0]), b.max(w.rect[2]), s.max(w.size)));
        // Cells of tables are wider than what is in them.
        if high < 200 || high - low < 60 || reach.0 - r[0] > 0.35 * reach.2 || r[2] - reach.1 > 0.35 * reach.2 {
            return true;
        }
        words.iter_mut().filter(|w| on(w)).flat_map(|w| &mut w.runs).for_each(|run| run.style.highlight = Some(*color));
        false
    });
}

/// Splits a cell over several columns, if there is a piece of text for each of them.
fn split_columns(table: &mut Table, rules: &Rules) {
    for i in 0..table.cells.len() {
        let cell = &table.cells[i];
        if cell.columns < 2 || cell.rows > 1 || !cell.pictures.is_empty() || !cell.asides.is_empty() {
            continue;
        }
        let xs = table.xs[cell.column..=cell.column + cell.columns].to_vec();
        let of = |r: Rect| xs.windows(2).position(|x| r[0] > x[0] - 1.0 && r[2] < x[1] + 1.0);
        let segments = words::segments(cell.words.clone(), &[]);
        let columns: Option<Vec<usize>> = segments.iter().map(|s| of(s.rect)).collect();
        let Some(mut columns) = columns else { continue };
        columns.sort();
        columns.dedup();
        if columns.len() != cell.columns && !(cell.columns > 2 && columns.len() + 1 == cell.columns) {
            continue;
        }
        let (row, column, rect, borders) = (cell.row, cell.column, cell.rect, cell.borders);
        let mut words: Vec<Vec<Word>> = vec![vec![]; xs.len() - 1];
        for word in std::mem::take(&mut table.cells[i].words) {
            words[of(word.rect).unwrap_or(0)].push(word);
        }
        let last = words.len() - 1;
        for (n, words) in words.into_iter().enumerate() {
            let rect = [xs[n], rect[1], xs[n + 1], rect[3]];
            let borders = [borders[0].filter(|_| n == 0), borders[1], borders[2].filter(|_| n == last), borders[3]];
            let new = rules::Cell { row, column: column + n, rows: 1, columns: 1, rect, words, asides: vec![], pictures: vec![], fill: rules.behind(rect), borders };
            if n == 0 { table.cells[i] = new } else { table.cells.push(new) }
        }
    }
}

/// Splits rows without lines between them, if each line of one cell stands beside those of others.
fn split_rows(table: &mut Table) {
    for row in (0..table.ys.len() - 1).rev() {
        let cells: Vec<usize> = (0..table.cells.len()).filter(|i| table.cells[*i].row <= row && table.cells[*i].row + table.cells[*i].rows > row).collect();
        if cells.iter().any(|i| table.cells[*i].rows > 1 || !table.cells[*i].pictures.is_empty() || !table.cells[*i].asides.is_empty()) {
            continue;
        }
        // The lines of each cell: their height, and whether the next one could have been there too.
        let lines = |i: usize| -> Vec<(f32, bool)> {
            let mut segments = words::segments(table.cells[i].words.clone(), &[]);
            segments.sort_by(|a, b| a.base.total_cmp(&b.base));
            let mut lines: Vec<(f32, bool)> = vec![];
            for (n, s) in segments.iter().enumerate() {
                if lines.last().is_some_and(|l| (l.0 - s.base).abs() < 0.4 * s.size) {
                    continue;
                }
                let next = segments[n + 1..].iter().find(|o| o.base > s.base + 0.4 * s.size).map_or(0.0, |o| o.words[0].rect[2] - o.words[0].rect[0]);
                lines.push((s.base, s.rect[2] + next + 0.3 * s.size < table.cells[i].rect[2] - 4.0));
            }
            lines
        };
        let all: Vec<Vec<(f32, bool)>> = cells.iter().map(|i| lines(*i)).filter(|l| !l.is_empty()).collect();
        let Some(most) = all.iter().max_by_key(|l| l.len()).filter(|l| l.len() > 1 && l.len() < 60) else { continue };
        let level = |a: f32| most.iter().any(|m| (m.0 - a).abs() < 1.2);
        let sound = all.len() > 1 && all.iter().all(|l| l.iter().all(|a| level(a.0)));
        let equal = all.iter().filter(|l| l.len() == most.len()).count();
        let early = all.iter().filter(|l| l.len() > 1 && l[..l.len() - 1].iter().all(|a| a.1)).count();
        if !sound || equal * 2 <= all.len() || early * 2 <= all.len() {
            continue;
        }
        let size = table.cells[cells[0]].words.first().map_or(10.0, |w| w.size);
        let cuts: Vec<f32> = most.windows(2).map(|m| (m[0].0 + m[1].0) / 2.0 - 0.3 * size).collect();
        let count = cuts.len();
        for cell in &mut table.cells {
            if cell.row > row {
                cell.row += count;
            }
        }
        let mut added = vec![];
        for i in cells {
            let cell = &mut table.cells[i];
            let part = |w: &Word| cuts.iter().filter(|c| w.base - 0.3 * w.size > **c).count();
            let mut words: Vec<Vec<Word>> = vec![vec![]; count + 1];
            for w in std::mem::take(&mut cell.words) {
                words[part(&w)].push(w);
            }
            let (rect, borders) = (cell.rect, cell.borders);
            let (column, columns, fill) = (cell.column, cell.columns, cell.fill);
            for (n, words) in words.into_iter().enumerate() {
                let top = if n == 0 { rect[1] } else { cuts[n - 1] };
                let bottom = cuts.get(n).copied().unwrap_or(rect[3]);
                let new = rules::Cell {
                    row: row + n,
                    column,
                    rows: 1,
                    columns,
                    rect: [rect[0], top, rect[2], bottom],
                    words,
                    asides: vec![],
                    pictures: vec![],
                    fill,
                    borders: [borders[0], borders[1].filter(|_| n == 0), borders[2], borders[3].filter(|_| n == count)],
                };
                if n == 0 { *cell = new } else { added.push(new) }
            }
        }
        table.cells.extend(added);
        table.ys.splice(row + 1..row + 1, cuts);
    }
}

/// Puts words and pictures into the cells of the tables around them.
fn fill_tables(page: &mut Page, words: &mut Vec<Word>, fills: &Rules) {
    let mut tables = std::mem::take(&mut page.tables);
    for table in &mut tables {
        let r = grown(table.rect, 0.5);
        let (inside, outside) = std::mem::take(words).into_iter().partition(|w: &Word| holds(r, middle(w.rect)));
        *words = outside;
        let inside: Vec<Word> = inside;
        for word in inside {
            let at = middle(word.rect);
            let at = (at.0.clamp(table.rect[0] + 0.1, table.rect[2] - 0.1), (word.base - 0.3 * word.size).clamp(table.rect[1] + 0.1, table.rect[3] - 0.1));
            match table.cells.iter_mut().find(|c| holds(c.rect, at)) {
                Some(cell) => cell.words.push(word),
                None => words.push(word),
            }
        }
        let (inside, outside) = std::mem::take(&mut page.pictures).into_iter().partition(|p: &Placed| holds(r, middle(p.rect)) && !p.behind);
        page.pictures = outside;
        let inside: Vec<Placed> = inside;
        for picture in inside {
            match table.cells.iter_mut().find(|c| holds(c.rect, middle(picture.rect))) {
                Some(cell) => cell.pictures.push(picture),
                None => page.pictures.push(picture),
            }
        }
        let (inside, outside) = std::mem::take(&mut page.asides).into_iter().partition(|a: &Aside| holds(r, middle(a.rect)));
        page.asides = outside;
        let inside: Vec<Aside> = inside;
        for aside in inside {
            match table.cells.iter_mut().find(|c| holds(c.rect, middle(aside.rect))) {
                Some(cell) => cell.asides.push(aside),
                None => page.asides.push(aside),
            }
        }
    }
    let empty = |t: &Table| t.cells.iter().all(|c| c.words.is_empty() && c.pictures.is_empty() && c.asides.is_empty());
    tables.retain(|t| !empty(t));
    // A box around a word or two is more likely a field of a form than a table.
    let (keep, small): (Vec<Table>, Vec<Table>) = tables.into_iter().partition(|t| {
        t.cells.len() > 1 || t.cells[0].words.len() >= 4 && !t.cells[0].words.windows(2).all(|w| (w[0].base - w[1].base).abs() < 2.0)
    });
    for cell in small.into_iter().flat_map(|t| t.cells) {
        words.extend(cell.words);
        page.pictures.extend(cell.pictures);
        page.asides.extend(cell.asides);
    }
    page.tables = keep;
    page.tables.iter_mut().for_each(|t| split_columns(t, fills));
    page.tables.iter_mut().for_each(split_rows);
}

/// Turns small marks before a line into the letter that they look like.
fn dots(words: &mut Vec<Word>, rules: &Rules) {
    if rules.dots.len() > 300 {
        return;
    }
    let mut added = vec![];
    for dot in &rules.dots {
        let (x, y) = middle(*dot);
        let near = |w: &&Word| {
            let gap = w.rect[0] - dot[2];
            y > w.base - 0.75 * w.size && y < w.base + 0.05 * w.size && gap > 0.1 * w.size && gap < 3.5 * w.size && dot[3] - dot[1] < 0.8 * w.size
        };
        let Some(next) = words.iter().filter(near).min_by(|a, b| a.rect[0].total_cmp(&b.rect[0])) else { continue };
        // Nothing may be right before it, or it is a part of something else.
        if words.iter().any(|w| (w.base - next.base).abs() < 0.3 * next.size && w.rect[2] < x + 1.0 && w.rect[2] > x - 3.0 * next.size) {
            continue;
        }
        let mut style = next.runs[0].style;
        (style.underline, style.link) = (false, None);
        added.push(Word {
            text: "\u{2022}".into(),
            runs: vec![Run { at: 0, style, base: next.base, size: next.size }],
            rect: [dot[0], next.rect[1], dot[2], next.rect[3]],
            base: next.base,
            size: next.size,
            space: true,
            tag: next.tag,
            artifact: false,
            picture: None,
        });
    }
    words.extend(added);
}

/// Comments that are not about marked text go to the nearest word.
fn comments(marks: &Marks, page: &mut Page) {
    for (at, comment) in &marks.comments {
        let at = page.frame.point(*at);
        let cells = page.tables.iter_mut().flat_map(|t| &mut t.cells).flat_map(|c| &mut c.words);
        let words = page.segments.iter_mut().flat_map(|s| &mut s.words).chain(cells);
        let far = |r: Rect| (r[0] - at.0).max(at.0 - r[2]).max(0.0) + 3.0 * (r[1] - at.1).max(at.1 - r[3]).max(0.0);
        if let Some(word) = words.min_by(|a, b| far(a.rect).total_cmp(&far(b.rect))) {
            word.runs.iter_mut().for_each(|r| r.style.comment = r.style.comment.or(Some(*comment)));
        }
    }
}
