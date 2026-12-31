//! Changing what a page itself draws: moving, resizing, turning and removing its text, pictures and shapes, and taking them to other pages.
//! This rewrites only the operators involved, and leaves the rest of the page's content as it is.
use crate::annotate::{Shape, apply, bounds, compressed};
use crate::edit_text::direction;
use crate::interpret::{self, Shown, Step, StepKind};
use crate::object::{Dict, Object, Stream};
use crate::{Document, Error, TextChar, page_transform};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write;
use std::sync::Arc;
use tiny_skia::Transform;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ItemKind {
    Text,
    Picture,
    /// Lines or an area.
    Shape,
}

/// Something that is part of the page.
#[derive(Clone, Debug)]
pub struct Item {
    pub kind: ItemKind,
    pub rect: [f32; 4],
    /// How a picture lies on the page, and text that is neither upright nor turned by quarters. For the rest, its rectangle.
    pub shape: Shape,
    /// Which way text runs, in degrees clockwise from left to right.
    pub angle: f32,
    pub text: String,
    /// The operators that draw it, line by line, with where each line is.
    pub lines: Vec<([f32; 4], Vec<usize>)>,
    /// Of a shape: its lines, whether it is filled, and how wide the lines are.
    outline: (Vec<Vec<(f32, f32)>>, bool, f32),
    /// Of tilted text: how each line lies on the page, as their rectangles cover each other.
    tilted: Vec<Shape>,
}

impl Item {
    /// The lines of a shape, and whether it is only an area.
    pub(crate) fn drawn(&self) -> (&[Vec<(f32, f32)>], bool) {
        (&self.outline.0, self.outline.1 && self.outline.2 == 0.0)
    }

    /// Which line of a text is at a point, or not further away than `reach`.
    pub(crate) fn line_at(&self, at: (f32, f32), reach: f32) -> Option<usize> {
        if self.tilted.is_empty() {
            let (x, y) = at;
            return self.lines.iter().position(|(r, _)| x >= r[0] - reach && x <= r[2] + reach && y >= r[1] - reach && y <= r[3] + reach);
        }
        self.tilted.iter().position(|s| s.is_near(at, reach))
    }

    /// Whether it is at a point, or not further away than `reach`.
    pub fn is_at(&self, (x, y): (f32, f32), reach: f32) -> bool {
        let [l, t, r, b] = self.rect;
        if x < l - reach || x > r + reach || y < t - reach || y > b + reach {
            return false;
        }
        let (lines, filled, width) = &self.outline;
        match self.kind {
            ItemKind::Text => self.shape.is_near((x, y), reach),
            ItemKind::Picture => self.shape.contains((x, y)),
            ItemKind::Shape => {
                let near = |a: (f32, f32), b: (f32, f32)| {
                    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                    let along = (((x - a.0) * dx + (y - a.1) * dy) / (dx * dx + dy * dy).max(1e-9)).clamp(0.0, 1.0);
                    (a.0 + along * dx - x).hypot(a.1 + along * dy - y) <= width / 2.0 + reach
                };
                // How often a line to the left crosses it.
                let crosses = |a: (f32, f32), b: (f32, f32)| (a.1 > y) != (b.1 > y) && x > a.0 + (y - a.1) / (b.1 - a.1) * (b.0 - a.0);
                let sides = |line: &Vec<(f32, f32)>| line.windows(2).filter(|w| crosses(w[0], w[1])).count() + crosses(line[line.len() - 1], line[0]) as usize;
                lines.iter().any(|l| l.windows(2).any(|w| near(w[0], w[1]))) || *filled && lines.iter().map(sides).sum::<usize>() % 2 == 1
            }
        }
    }
}

/// What a page draws, in the order of drawing.
pub struct Items {
    pub list: Vec<Item>,
    pub(crate) data: Vec<u8>,
    pub(crate) steps: Vec<Step>,
    /// The glyphs of these operators, and the characters that they and what is within forms stand for.
    pub(crate) shown: Vec<Shown>,
    pub(crate) chars: Vec<TextChar>,
    /// Where each operator draws something.
    rects: BTreeMap<usize, [f32; 4]>,
}

pub enum Rework {
    Move(f32, f32),
    /// From one shape to another.
    Shape(Shape, Shape),
    Remove,
    /// Stays where it is, but each line of text is something of its own from then on.
    Split,
}

/// The tag of marked content around text that was moved, with a number after it. Such text is not joined to what is close to it now.
const PART: &str = "PdfrondPart";

/// Part of a line of text while lines and blocks are put together.
#[derive(Clone)]
struct Piece {
    /// The number of the part that it was made with a change, or 0.
    part: u32,
    turn: u8,
    /// Its angle if that is no quarter turn. Then `rect` is as if it was turned back around the corner of the page.
    tilt: f32,
    rect: [f32; 4],
    text: String,
    steps: Vec<usize>,
}

impl Piece {
    /// As the reader of the text sees it: start, top, end and bottom.
    fn upright(&self) -> [f32; 4] {
        let [l, t, r, b] = self.rect;
        match self.turn {
            1 => [t, -r, b, -l],
            2 => [-r, -b, -l, -t],
            3 => [-b, l, -t, r],
            _ => self.rect,
        }
    }
}

pub(crate) fn union(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

fn piece(chars: &[TextChar], step: usize) -> Option<Piece> {
    let seen: Vec<&TextChar> = chars.iter().filter(|c| !c.text.trim().is_empty()).collect();
    let first = seen.first()?;
    let rect = seen.iter().map(|c| [c.x, c.y, c.x + c.width, c.y + c.height]).reduce(union)?;
    let text = chars.iter().map(|c| c.text.as_str()).collect();
    rect.iter().all(|v| v.is_finite()).then_some(Piece { part: 0, turn: first.turn, tilt: 0.0, rect, text, steps: vec![step] })
}

/// The same for text at an angle that is no quarter turn, whose characters have rectangles that are too large.
fn tilted_piece(chars: &[TextChar], shown: &[Shown], ctm: Transform, tm: Transform, look: &interpret::Look, step: usize) -> Option<Piece> {
    let ((x, y), unit, size) = direction(ctm, tm, look).filter(|_| !look.font.is_vertical())?;
    let tilt = y.atan2(x).to_degrees().rem_euclid(360.0);
    if (tilt - (tilt / 90.0).round() * 90.0).abs() < 0.5 {
        return None;
    }
    let from = apply(Transform::from_rotate(-tilt), apply(ctm.pre_concat(tm), (0.0, 0.0)));
    let seen = |s: &&Shown| chars.get(s.char).is_some_and(|c| !c.text.trim().is_empty());
    let ends = shown.iter().filter(seen).map(|s| (s.x * unit, (s.x + s.wide) * unit)).reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))?;
    let rect = [from.0 + ends.0, from.1 - 0.8 * size, from.0 + ends.1, from.1 + 0.2 * size];
    let text = shown.iter().filter_map(|s| chars.get(s.char)).map(|c| c.text.as_str()).collect();
    rect.iter().all(|v| v.is_finite()).then_some(Piece { part: 0, turn: 0, tilt, rect, text, steps: vec![step] })
}

/// How a rectangle lies on the page that was turned back by an angle.
fn tilted(rect: [f32; 4], angle: f32) -> Shape {
    let flat = Shape::new(rect);
    Shape { center: apply(Transform::from_rotate(angle), flat.center), angle, ..flat }
}

/// Joins what was drawn in several steps to lines.
fn lines(pieces: Vec<Piece>) -> Vec<Piece> {
    let mut lines: Vec<Piece> = vec![];
    for piece in pieces {
        let [start, top, end, bottom] = piece.upright();
        let height = bottom - top;
        // Mostly it goes on with the last one.
        let fits = |line: &&mut Piece| {
            let [s, t, e, b] = line.upright();
            let high = height.max(b - t);
            let (big, small) = if height > b - t { ((top, bottom), (t, b)) } else { ((t, b), (top, bottom)) };
            let center = (small.0 + small.1) / 2.0;
            let on_line = (bottom - b).abs() < 0.35 * high && height.min(b - t) > 0.45 * high;
            // Raised and lowered marks are small and close.
            let beside = big.0 - 0.15 * high < center && center < big.1 + 0.15 * high && start < e + 0.4 * high && end > s - 0.4 * high;
            line.part == piece.part
                && line.turn == piece.turn
                && (line.tilt - piece.tilt).abs() < 0.5
                && (on_line || beside)
                && start < e + 1.2 * high
                && end > s - 1.2 * high
                // Text on top of other text does not belong to it.
                && end.min(e) - start.max(s) < 0.4 * high
        };
        match lines.iter_mut().rev().take(200).find(fits) {
            Some(line) => {
                let gap = start - line.upright()[2];
                if gap > 0.15 * height && !line.text.ends_with(' ') && !piece.text.starts_with(' ') {
                    line.text.push(' ');
                }
                line.rect = union(line.rect, piece.rect);
                line.text.push_str(&piece.text);
                line.steps.extend(piece.steps);
            }
            None => lines.push(piece),
        }
    }
    lines
}

/// Joins lines to paragraphs.
fn blocks(lines: Vec<Piece>) -> Vec<Vec<Piece>> {
    let mut blocks: Vec<Vec<Piece>> = vec![];
    for line in lines {
        let [start, top, end, bottom] = line.upright();
        let height = bottom - top;
        let fits = |block: &&mut Vec<Piece>| {
            let last = &block[block.len() - 1];
            let [s, t, e, b] = last.upright();
            let (low, high) = (height.min(b - t), height.max(b - t));
            let shared = end.min(e) - start.max(s);
            last.part == line.part
                && last.turn == line.turn
                && (last.tilt - line.tilt).abs() < 0.5
                && low > 0.75 * high
                && top - t > 0.6 * low
                && top - b < 0.55 * high
                && shared > 0.3 * (end - start).min(e - s)
        };
        match blocks.iter_mut().rev().take(100).find(fits) {
            Some(block) => block.push(line),
            None => blocks.push(vec![line]),
        }
    }
    blocks
}

/// The place of a picture that is only stretched and turned, not slanted.
fn shape_of(ctm: Transform) -> Option<Shape> {
    let at = |x: f32, y: f32| apply(ctm, (x, y));
    let (origin, right, up, middle) = (at(0.0, 0.0), at(1.0, 0.0), at(0.0, 1.0), at(0.5, 0.5));
    let (across, along) = ((right.0 - origin.0, right.1 - origin.1), (up.0 - origin.0, up.1 - origin.1));
    let (w, h) = (across.0.hypot(across.1), along.0.hypot(along.1));
    let square = (across.0 * along.0 + across.1 * along.1).abs() < 0.01 * w * h;
    // Up in the picture is up on the page, so a mirrored one is left out.
    let mirrored = across.0 * along.1 - across.1 * along.0 > 0.0;
    let angle = across.1.atan2(across.0).to_degrees().rem_euclid(360.0);
    (square && !mirrored && w > 0.01 && h > 0.01).then_some(Shape { center: middle, size: (w, h), angle, crop: [0.0, 0.0, 1.0, 1.0] })
}

/// What a change does to points on the displayed page.
fn effect(change: &Rework) -> Option<Transform> {
    Some(match change {
        Rework::Remove => return None,
        Rework::Split => Transform::identity(),
        Rework::Move(x, y) => Transform::from_translate(*x, *y),
        Rework::Shape(from, to) => {
            let place = |s: &Shape| {
                Transform::from_translate(s.center.0, s.center.1).pre_concat(Transform::from_rotate(s.angle)).pre_scale(s.size.0, s.size.1)
            };
            place(to).pre_concat(place(from).invert()?)
        }
    })
}

/// The same effect for something drawn with this transform.
fn within(ctm: Transform, effect: Transform) -> Option<Transform> {
    Some(ctm.invert()?.pre_concat(effect).pre_concat(ctm))
}

pub(crate) fn write_matrix(t: Transform) -> String {
    [t.sx, t.ky, t.kx, t.sy, t.tx, t.ty].map(|v| if v.abs() < 1e-7 { "0".to_string() } else { format!("{v:.7}") }).join(" ")
}

/// Which part each operator belongs to that is in one: the innermost.
fn parts_of(steps: &[Step]) -> HashMap<usize, u32> {
    let mut open: Vec<Option<u32>> = vec![];
    let mut out = HashMap::new();
    for (i, step) in steps.iter().enumerate() {
        match step.op() {
            b"BMC" | b"BDC" => open.push(part_number(step)),
            b"EMC" => {
                open.pop();
            }
            _ => out.extend(open.iter().rev().find_map(|p| *p).map(|p| (i, p))),
        }
    }
    out
}

fn part_number(step: &Step) -> Option<u32> {
    step.name.as_deref()?.strip_prefix(PART)?.parse().ok()
}

impl Items {
    fn next_part(&self) -> u32 {
        self.steps.iter().filter_map(part_number).max().unwrap_or(0).saturating_add(1)
    }

    /// The numbers that text gets which is moved or split. Empty if it is a part already.
    fn new_parts(&self, chosen: &HashSet<usize>, split: bool) -> HashMap<usize, u32> {
        let next = self.next_part();
        let texts = self.list.iter().filter(|i| i.kind == ItemKind::Text);
        if split {
            let lines = texts.flat_map(|i| &i.lines).filter(|l| l.1.iter().any(|s| chosen.contains(s)));
            return lines.zip(next..).flat_map(|(l, part)| l.1.iter().map(move |s| (*s, part))).collect();
        }
        let known = parts_of(&self.steps);
        let ours: HashSet<usize> = texts.flat_map(|i| &i.lines).flat_map(|l| &l.1).copied().filter(|s| chosen.contains(s)).collect();
        let first = ours.iter().next().and_then(|s| known.get(s));
        let is_one = first.is_some_and(|part| {
            let shows = |s: &&usize| matches!(self.steps[**s].kind, StepKind::Show { .. });
            ours.iter().all(|s| known.get(s) == Some(part)) && known.iter().filter(|k| k.1 == part).map(|k| k.0).filter(shows).all(|s| ours.contains(s))
        });
        if is_one { HashMap::new() } else { ours.into_iter().map(|s| (s, next)).collect() }
    }

    /// The colour of a text, unless it is a pattern.
    pub(crate) fn color_of(&self, item: &Item) -> Option<[u8; 3]> {
        let step = self.steps.get(*item.lines.first()?.1.first()?)?;
        let StepKind::Show { look: Some(look), .. } = &step.kind else { return None };
        look.color.map(|c| c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8))
    }

    /// The size of a text in points on the page.
    pub(crate) fn size_of(&self, item: &Item) -> Option<f32> {
        let step = self.steps.get(*item.lines.first()?.1.first()?)?;
        let StepKind::Show { look: Some(look), ctm, tm, .. } = &step.kind else { return None };
        direction(*ctm, *tm, look).map(|d| d.2)
    }
}

impl Document {
    /// The text, pictures and shapes that the page itself draws. Those inside of a form are one picture with it.
    pub fn items(&self, index: usize) -> Result<Items, Error> {
        let page = self.page(index)?;
        self.items_from(index, |run| run.trace(page))
    }

    /// The same with headers, footers and watermarks, which are pictures then.
    pub(crate) fn items_and_running(&self, index: usize) -> Result<Items, Error> {
        let page = self.page(index)?;
        self.items_from(index, |run| {
            run.with_running = true;
            run.trace(page)
        })
    }

    /// The same for what a form draws, which is there because of an operator of what is around it.
    pub(crate) fn items_of_form(&self, index: usize, around: &Items, step: usize, form: &Stream, outer: &Dict) -> Result<Items, Error> {
        let StepKind::Picture { ctm, .. } = around.steps[step].kind else { return Err(refused()) };
        self.items_from(index, |run| run.trace_form(form, ctm, outer))
    }

    /// The same for a form that is drawn in the coordinates of the page.
    pub(crate) fn items_of_form_on(&self, index: usize, form: &Stream, outer: &Dict) -> Result<Items, Error> {
        let place = page_transform(self.page(index)?, 1.0);
        self.items_from(index, |run| run.trace_form(form, place, outer))
    }

    fn items_from(&self, index: usize, trace: impl FnOnce(&mut interpret::Interpreter) -> Vec<u8>) -> Result<Items, Error> {
        let page = self.page(index)?;
        let (w, h) = self.page_size(index);
        let size = (w.ceil() as u32, h.ceil() as u32);
        let mut run = interpret::Interpreter::new(&self.file, &self.cache, size, page_transform(page, 1.0));
        run.text = Some(vec![]);
        run.steps = Some(vec![]);
        let data = trace(&mut run);
        let (chars, steps, shown) = (run.text.unwrap_or_default(), run.steps.unwrap_or_default(), run.shown);

        let mut pieces = vec![];
        let mut list = vec![];
        let mut rects = BTreeMap::new();
        let mut unseen: Vec<(usize, [f32; 4])> = vec![];
        let mut shapes: Vec<([f32; 4], Item)> = vec![];
        let parts = parts_of(&steps);
        for (i, step) in steps.iter().enumerate() {
            match &step.kind {
                StepKind::Show { chars: range, mode, ctm, tm, glyphs, look, .. } => {
                    let drawn = shown.get(glyphs.clone()).unwrap_or_default();
                    let tilted = look.as_ref().and_then(|look| tilted_piece(&chars, drawn, *ctm, *tm, look, i));
                    // What nobody sees goes by where it is on the page.
                    let tilted = tilted.filter(|_| *mode < 3);
                    let piece = tilted.or_else(|| piece(chars.get(range.clone()).unwrap_or_default(), i));
                    match mode {
                        // The words of a scan, which go with it.
                        3 => unseen.extend(piece.map(|p| (i, p.rect))),
                        // It cuts out something else, which would show in full without it.
                        4.. => {}
                        _ => pieces.extend(piece.map(|p| Piece { part: parts.get(&i).copied().unwrap_or(0), ..p })),
                    }
                }
                StepKind::Picture { ctm, bbox: area, .. } => {
                    let corners = [(area[0], area[1]), (area[2], area[1]), (area[2], area[3]), (area[0], area[3])];
                    let whole = bounds(corners.map(|p| apply(*ctm, p)));
                    let rect = whole;
                    let rect = [rect[0].max(0.0), rect[1].max(0.0), rect[2].min(w), rect[3].min(h)];
                    if rect.iter().any(|v| !v.is_finite()) || rect[2] - rect[0] < 1.0 || rect[3] - rect[1] < 1.0 {
                        continue;
                    }
                    rects.insert(i, rect);
                    let is_unit = *area == [0.0, 0.0, 1.0, 1.0];
                    // A form that reaches over the edge of the page is still as large as it is. Some say that they are larger than any page.
                    let fits = whole[2] - whole[0] <= 1.01 * w && whole[3] - whole[1] <= 1.01 * h;
                    let shape = shape_of(*ctm).filter(|_| is_unit).unwrap_or(Shape::new(if fits { whole } else { rect }));
                    list.push(Item { kind: ItemKind::Picture, rect, shape, text: String::new(), lines: vec![(rect, vec![i])], outline: Default::default(), angle: 0.0, tilted: vec![] });
                }
                StepKind::Paint(Some(drawn)) => {
                    let outer = bounds(drawn.lines.iter().flatten().copied());
                    // Thin lines get some size, so that they can have a frame.
                    let more = (drawn.width / 2.0).max(0.5);
                    let clip = drawn.clip;
                    let rect = [outer[0] - more, outer[1] - more, outer[2] + more, outer[3] + more];
                    let rect = [rect[0].max(clip[0]), rect[1].max(clip[1]), rect[2].min(clip[2]), rect[3].min(clip[3])];
                    let (wide, high) = (rect[2] - rect[0], rect[3] - rect[1]);
                    // The background of a page would be in the way of everything else.
                    if drawn.lines.is_empty() || !rect.iter().all(|v| v.is_finite()) || wide <= 0.0 || high <= 0.0 || wide > 0.95 * w && high > 0.95 * h {
                        continue;
                    }
                    rects.insert(i, rect);
                    // An area and the line around it often come one after the other.
                    if let Some((last, item)) = shapes.last_mut().filter(|s: &&mut ([f32; 4], Item)| (0..4).all(|k| (s.0[k] - outer[k]).abs() < 0.2)) {
                        *last = outer;
                        item.rect = union(item.rect, rect);
                        item.shape = Shape::new(item.rect);
                        item.lines[0].0 = item.rect;
                        item.lines[0].1.push(i);
                        item.outline.1 |= drawn.filled;
                        item.outline.2 = item.outline.2.max(drawn.width);
                        continue;
                    }
                    // The head of an arrow comes after its line, at one of its ends.
                    let is_head = |(_, item): &&mut ([f32; 4], Item)| {
                        let (lines, filled, width) = &item.outline;
                        let small = (outer[2] - outer[0]).max(outer[3] - outer[1]) < 12.0 * width.max(0.5);
                        let near = |p: &(f32, f32)| (rect[0]..=rect[2]).contains(&p.0) && (rect[1]..=rect[3]).contains(&p.1);
                        let ends = lines.first().is_some_and(|l| l.first() != l.last() && [l.first(), l.last()].into_iter().flatten().any(near));
                        !filled && small && ends
                    };
                    if let Some((all, item)) = shapes.last_mut().filter(is_head) {
                        *all = union(*all, outer);
                        item.rect = union(item.rect, rect);
                        item.shape = Shape::new(item.rect);
                        item.lines[0].0 = item.rect;
                        item.lines[0].1.push(i);
                        item.outline.0.extend(drawn.lines.iter().cloned());
                        continue;
                    }
                    let outline = (drawn.lines.clone(), drawn.filled, drawn.width);
                    let item = Item { kind: ItemKind::Shape, rect, shape: Shape::new(rect), text: String::new(), lines: vec![(rect, vec![i])], outline, angle: 0.0, tilted: vec![] };
                    shapes.push((outer, item));
                }
                _ => {}
            }
        }
        for (step, rect) in unseen {
            let middle = ((rect[0] + rect[2]) / 2.0, (rect[1] + rect[3]) / 2.0);
            let area = |i: &Item| (i.rect[2] - i.rect[0]) * (i.rect[3] - i.rect[1]);
            let below = list.iter_mut().filter(|i: &&mut Item| i.shape.contains(middle));
            if let Some(picture) = below.min_by(|a, b| area(a).total_cmp(&area(b))) {
                picture.lines[0].1.push(step);
            }
        }
        let on_page = |p: &Piece| if p.tilt == 0.0 { p.rect } else { bounds(tilted(p.rect, p.tilt).corners()) };
        rects.extend(pieces.iter().map(|p: &Piece| (p.steps[0], on_page(p))));
        for block in blocks(lines(pieces)) {
            let Some(rect) = block.iter().map(|l| l.rect).reduce(union) else { continue };
            let text = block.iter().map(|l| l.text.trim()).collect::<Vec<_>>().join("\n");
            let (tilt, turn) = (block[0].tilt, block[0].turn);
            let shape = if tilt == 0.0 { Shape::new(rect) } else { tilted(rect, tilt) };
            let rect = if tilt == 0.0 { rect } else { bounds(shape.corners()) };
            let rows = if tilt == 0.0 { vec![] } else { block.iter().map(|l| tilted(l.rect, tilt)).collect() };
            let lines = block.into_iter().map(|l| (on_page(&l), l.steps)).collect();
            let angle = if tilt == 0.0 { turn as f32 * 90.0 } else { tilt };
            list.push(Item { kind: ItemKind::Text, rect, shape, text, lines, outline: Default::default(), angle, tilted: rows });
        }
        list.extend(shapes.into_iter().map(|s| s.1));
        Ok(Items { list, data, steps, rects, shown, chars })
    }

    /// Whether a page is a picture of text rather than text: a scan, which nobody has recognised yet.
    pub fn is_scan(&self, index: usize) -> bool {
        let Ok(page) = self.page(index) else { return false };
        let fonts = page.resources.dict().map(|r| self.file.get(r, "Font")).unwrap_or_default();
        if fonts.dict().is_some_and(|f| f.has(crate::layer::FONT)) {
            return false;
        }
        let Ok(items) = self.items(index) else { return false };
        let (mut seen, mut unseen) = (0, 0);
        for step in &items.steps {
            if let StepKind::Show { chars, mode, .. } = &step.kind {
                *(if *mode == 3 { &mut unseen } else { &mut seen }) += chars.len();
            }
        }
        let (w, h) = self.page_size(index);
        let covers = |i: &Item| (i.rect[2] - i.rect[0]) * (i.rect[3] - i.rect[1]) > 0.5 * w * h;
        // A stamp on a scan is not its text.
        unseen < 20 && (seen == 0 || seen < 200 && items.list.iter().any(|i| i.kind == ItemKind::Picture && covers(i)))
    }

    /// A version in which some of what `items` found on the page is different. `chosen` are numbers of its operators.
    pub fn rework(&self, index: usize, items: &Items, chosen: &[usize], change: &Rework) -> Result<Document, Error> {
        let page = self.page(index)?;
        let num = page.num.ok_or_else(|| Error("this page is stored in a way that can't be edited".into()))?;
        let effect = effect(change);
        if let Some(t) = effect
            && !is_sound(t)
        {
            return Err(Error("it can't go there".into()));
        }
        let mut names = Names::new(self, page.resources.dict(), page.resources.dict());
        // Colour gradients and the like stay with the page, unless they are told where to go.
        names.patterns = effect.and_then(|e| within(page_transform(page, 1.0), e));
        let chosen: HashSet<usize> = chosen.iter().copied().collect();
        names.is_split = matches!(change, Rework::Split);
        if effect.is_some() {
            names.parts = items.new_parts(&chosen, names.is_split);
        }
        let content = items.rewritten(&chosen, effect, &mut names).ok_or_else(refused)?;
        let stream = self.file.fresh_number();
        let mut new = (*page.dict).clone();
        new.0.insert("Contents".into(), Object::Ref(stream, 0));
        if names.added {
            new.0.insert("Resources".into(), Object::Dict(names.resources().into()));
        }
        let own = [(stream, compressed(Dict::default(), &content)), (num, Object::Dict(new.into()))];
        Ok(self.with(own.into_iter().chain(names.objects)))
    }

    /// A version in which some of what a page draws is on another page instead, as far away as `by` from its place on the old one.
    /// `there` is what the other page draws.
    pub fn transfer_items(&self, from: usize, items: &Items, chosen: &[usize], to: usize, there: &Items, by: (f32, f32)) -> Result<Document, Error> {
        let (old, new) = (self.page(from)?, self.page(to)?);
        let num = new.num.ok_or_else(|| Error("this page is stored in a way that can't be edited".into()))?;
        let bad = || Error("it can't go there".into());
        let back = page_transform(new, 1.0).invert().ok_or_else(bad)?;
        // From the coordinates of the one page to those of the other, which may be turned.
        let place = back.pre_concat(Transform::from_translate(by.0, by.1)).pre_concat(page_transform(old, 1.0));
        if !is_sound(place) {
            return Err(bad());
        }
        let mut names = Names::new(self, old.resources.dict(), new.resources.dict());
        names.patterns = Some(place);
        let part = items.only(&chosen.iter().copied().collect(), &mut names).ok_or_else(refused)?;

        // What the other page left open would change what comes after it.
        let (missing, open) = there.balance();
        let mut content = b"\n".to_vec();
        content.extend(b"Q ".repeat(open));
        let tag = there.next_part();
        content.extend(format!("/{PART}{tag} BMC q {} cm\n", write_matrix(place)).bytes());
        content.extend(part);
        content.extend(b"\nQ EMC\n");
        let mut changes = vec![];
        let mut add = |data: &[u8]| {
            let num = self.file.fresh_number();
            changes.push((num, compressed(Dict::default(), data)));
            Object::Ref(num, 0)
        };
        let mut contents = vec![];
        // Together with the `q` that lets it change its state as it likes.
        contents.push(add(&b"q ".repeat(missing + 1)));
        let mut dict = (*new.dict).clone();
        match self.file.resolve(dict.raw("Contents")) {
            Object::Array(all) => contents.extend(all.iter().cloned()),
            Object::Null => {}
            _ => contents.push(dict.raw("Contents").clone()),
        }
        content.splice(0..0, *b"\nQ ");
        contents.push(add(&content));
        dict.0.insert("Contents".into(), Object::Array(contents.into()));
        dict.0.insert("Resources".into(), Object::Dict(names.resources().into()));
        changes.push((num, Object::Dict(dict.into())));
        changes.extend(names.objects);
        self.with(changes).rework(from, items, chosen, &Rework::Remove)
    }
}

pub(crate) fn refused() -> Error {
    Error("it is stored in a way that can't be edited".into())
}

fn is_sound(t: Transform) -> bool {
    [t.sx, t.kx, t.ky, t.sy, t.tx, t.ty].iter().all(|v| v.is_finite() && v.abs() < 1e6)
}

/// What the names in the operators stand for, when these go elsewhere.
struct Names<'a> {
    document: &'a Document,
    /// Where the names come from.
    old: Dict,
    /// Where they go to. The same for a change within a page.
    new: Dict,
    is_same: bool,
    /// How patterns move, in the coordinates of the page, as the transform in force does not change them.
    patterns: Option<Transform>,
    known: HashMap<(&'static str, Arc<str>), Arc<str>>,
    added: bool,
    /// The number of the part that each operator with text gets.
    parts: HashMap<usize, u32>,
    is_split: bool,
    /// Patterns that were copied.
    objects: Vec<(u32, Object)>,
}

impl<'a> Names<'a> {
    fn new(document: &'a Document, old: Option<&Dict>, new: Option<&Dict>) -> Self {
        let is_same = match (old, new) {
            (Some(a), Some(b)) => std::ptr::eq(a, b),
            _ => false,
        };
        let (old, new) = (old.cloned().unwrap_or_default(), new.cloned().unwrap_or_default());
        Names { document, old, new, is_same, patterns: None, known: HashMap::new(), added: false, parts: HashMap::new(), is_split: false, objects: vec![] }
    }

    fn resources(&self) -> Dict {
        self.new.clone()
    }

    /// The name for the same thing in its new place.
    fn follow(&mut self, kind: &'static str, name: &Arc<str>) -> Arc<str> {
        if let Some(known) = self.known.get(&(kind, name.clone())) {
            return known.clone();
        }
        let file = &self.document.file;
        let object = file.get(&self.old, kind).dict().map(|d| d.raw(name).clone()).unwrap_or_default();
        let mut now = name.clone();
        // Others are known without the resources, like `DeviceRGB`.
        if !object.is_null() && (!self.is_same || kind == "Pattern") {
            let object = if kind == "Pattern" { self.moved_pattern(&object) } else { object };
            let mut all = file.get(&self.new, kind).dict().cloned().unwrap_or_default();
            let same = |a: &Object| matches!((a, &object), (Object::Ref(a, _), Object::Ref(b, _)) if a == b);
            let mut count = 1;
            while all.has(&now) && !same(all.raw(&now)) {
                count += 1;
                now = format!("{name}_{count}").into();
            }
            all.0.insert(now.clone(), object);
            self.new.0.insert(kind.into(), Object::Dict(all.into()));
            self.added = true;
        }
        self.known.insert((kind, name.clone()), now.clone());
        now
    }

    fn moved_pattern(&mut self, pattern: &Object) -> Object {
        let Some(by) = self.patterns else { return pattern.clone() };
        let object = self.document.file.resolve(pattern);
        let Some(dict) = object.dict() else { return pattern.clone() };
        let own = match self.document.file.numbers(dict.raw("Matrix"))[..] {
            [a, b, c, d, e, f] => Transform::from_row(a as f32, b as f32, c as f32, d as f32, e as f32, f as f32),
            _ => Transform::identity(),
        };
        let t = by.pre_concat(own);
        let mut dict = dict.clone();
        let matrix = [t.sx, t.ky, t.kx, t.sy, t.tx, t.ty].map(|v| Object::Real(v as f64)).to_vec();
        dict.0.insert("Matrix".into(), Object::Array(matrix.into()));
        let moved = match &object {
            Object::Stream(s) => Object::Stream(Stream { dict, data: s.data.clone() }.into()),
            _ => Object::Dict(dict.into()),
        };
        let num = self.document.file.fresh_number();
        self.objects.push((num, moved));
        Object::Ref(num, 0)
    }
}

/// In which resources the name of an operator is.
fn kind_of(op: &[u8]) -> Option<&'static str> {
    Some(match op {
        b"Tf" => "Font",
        b"gs" => "ExtGState",
        b"cs" | b"CS" => "ColorSpace",
        b"scn" | b"SCN" => "Pattern",
        b"sh" => "Shading",
        b"Do" => "XObject",
        _ => return None,
    })
}

impl Items {
    /// Whether text that is not drawn is at a point, like the words of a scan.
    pub(crate) fn is_unseen_at(&self, (x, y): (f32, f32)) -> bool {
        self.steps.iter().any(|s| match &s.kind {
            StepKind::Show { chars, mode: 3, .. } => {
                let at = |c: &TextChar| x >= c.x && x <= c.x + c.width && y >= c.y && y <= c.y + c.height;
                self.chars.get(chars.clone()).unwrap_or_default().iter().any(at)
            }
            _ => false,
        })
    }

    /// The same operators in what is on the page after they were changed, and where they draw now.
    pub fn follow(&self, chosen: &[usize], new: &Items) -> Option<(Vec<usize>, [f32; 4])> {
        // Changing them neither adds nor removes any, nor does it change their order.
        let (before, after) = (self.drawing(), new.drawing());
        if before.len() != after.len() {
            return None;
        }
        let steps: Vec<usize> = chosen.iter().filter_map(|s| Some(after[before.binary_search(s).ok()?])).collect();
        let rect = steps.iter().filter_map(|s| new.rects.get(s).copied()).reduce(union)?;
        Some((steps, rect))
    }

    /// What came to this page from another one, compared to what was there before: its operators, and where they draw.
    pub fn added(&self, before: &Items) -> Option<(Vec<usize>, [f32; 4])> {
        let steps = self.drawing().split_off(before.drawing().len().min(self.drawing().len()));
        let rect = steps.iter().filter_map(|s| self.rects.get(s).copied()).reduce(union)?;
        Some((steps, rect))
    }

    /// The operators that draw something.
    fn drawing(&self) -> Vec<usize> {
        let draws = |s: &Step| matches!(s.kind, StepKind::Show { .. } | StepKind::Picture { .. } | StepKind::Paint(_));
        self.steps.iter().enumerate().filter(|(_, s)| draws(s)).map(|(i, _)| i).collect()
    }

    /// How many saved states it goes back to that nobody saved, and how many it leaves behind.
    fn balance(&self) -> (usize, usize) {
        self.steps.iter().fold((0, 0), |(missing, open), step| match step.kind {
            StepKind::Save(_) => (missing, open + 1),
            StepKind::Restore if open == 0 => (missing + 1, 0),
            StepKind::Restore => (missing, open - 1),
            _ => (missing, open),
        })
    }

    /// An operator with its operands as they are in the file, but with the name that it has in its new place.
    fn raw(&self, step: usize, names: &mut Names) -> Vec<u8> {
        let step = &self.steps[step];
        let raw = &self.data[step.start..step.end];
        let (Some(kind), Some(name)) = (kind_of(step.op()), &step.name) else { return raw.to_vec() };
        let new = names.follow(kind, name);
        let Some(from) = raw.iter().position(|b| *b == b'/').filter(|_| new != *name) else { return raw.to_vec() };
        let ends = |b: &u8| b.is_ascii_whitespace() || *b == 0 || b"()<>[]{}/%".contains(b);
        let to = raw[from + 1..].iter().position(ends).map_or(raw.len(), |n| from + 1 + n);
        let mut out = raw[..from].to_vec();
        crate::save::write_name(&mut out, &new);
        out.extend(&raw[to..]);
        out
    }

    /// The operators that chose the patterns in force before a step, for areas and for lines.
    fn patterns_before(&self, step: usize) -> Vec<usize> {
        let mut now: [Option<usize>; 2] = [None, None];
        let mut saved = vec![];
        for (i, step) in self.steps[..step].iter().enumerate() {
            match step.op() {
                b"q" => saved.push(now),
                b"Q" => now = saved.pop().unwrap_or(now),
                b"scn" => now[0] = step.name.as_ref().map(|_| i),
                b"SCN" => now[1] = step.name.as_ref().map(|_| i),
                b"cs" | b"g" | b"rg" | b"k" | b"sc" => now[0] = None,
                b"CS" | b"G" | b"RG" | b"K" | b"SC" => now[1] = None,
                _ => {}
            }
        }
        now.into_iter().flatten().collect()
    }

    /// Some operators in a state of their own, drawn elsewhere.
    fn moved_part(&self, from: usize, to: usize, ctm: Transform, effect: Transform, names: &mut Names) -> Option<Vec<u8>> {
        let tag = (from..=to).find_map(|i| names.parts.get(&i).copied());
        let mut part = tag.map(|tag| format!("\n/{PART}{tag} BMC").into_bytes()).unwrap_or_default();
        part.extend(format!("\nq {} cm\n", write_matrix(within(ctm, effect)?)).bytes());
        for i in self.patterns_before(from) {
            part.extend(self.raw(i, names));
            part.push(b'\n');
        }
        (from..=to).for_each(|i| part.extend(self.raw(i, names)));
        part.extend(if tag.is_some() { &b"\nQ EMC\n"[..] } else { &b"\nQ\n"[..] });
        Some(part)
    }

    /// Only the chosen, with everything that has an effect on them.
    fn only(&self, chosen: &HashSet<usize>, names: &mut Names) -> Option<Vec<u8>> {
        let others: HashSet<usize> = self.drawing().into_iter().filter(|s| !chosen.contains(s)).collect();
        // Whole parts that only draw something else.
        let skipped: HashMap<usize, usize> = self.groups(&others).into_iter().map(|(from, to, _)| (from, to)).collect();
        let mut out = vec![];
        let mut open = 0;
        let mut i = 0;
        let mut found = 0;
        while i < self.steps.len() {
            if let Some(to) = skipped.get(&i) {
                i = to + 1;
                continue;
            }
            let step = &self.steps[i];
            match &step.kind {
                StepKind::Save(_) => {
                    open += 1;
                    out.extend(b"\nq");
                }
                // One without its `q` would undo the place it gets on the other page.
                StepKind::Restore => {
                    if open > 0 {
                        open -= 1;
                        out.extend(b"\nQ");
                    }
                }
                StepKind::Begin => {
                    let next = |s: &Step| matches!(s.kind, StepKind::Begin | StepKind::End);
                    let after = self.steps[i + 1..].iter().position(next).map(|n| i + 1 + n);
                    let to = match after {
                        Some(n) if matches!(self.steps[n].kind, StepKind::End) => n,
                        Some(n) => n - 1,
                        None => self.steps.len() - 1,
                    };
                    out.extend(self.rewritten_text(i, to, &others, None, names)?);
                    found += (i..=to).filter(|s| chosen.contains(s)).count();
                    i = to;
                }
                StepKind::Show { .. } => {
                    if chosen.contains(&i) {
                        return None;
                    }
                }
                StepKind::Picture { .. } => {
                    if chosen.contains(&i) {
                        found += 1;
                        out.extend(self.raw(i, names));
                    }
                }
                StepKind::Paint(_) if chosen.contains(&i) => {
                    found += 1;
                    out.extend(self.raw(i, names));
                }
                // The path may be there to cut out what comes after it.
                StepKind::Paint(_) => out.extend(if step.op() == b"sh" { &b"\n"[..] } else { &b"\nn"[..] }),
                // Layers and the structure of the document do not go along. What is hidden stays where it is.
                StepKind::Other if matches!(step.op(), b"BMC" | b"BDC" | b"EMC" | b"MP" | b"DP" | b"Do" | b"BI") => {}
                _ => out.extend(self.raw(i, names)),
            }
            out.push(b'\n');
            i += 1;
        }
        out.extend(b"\nQ".repeat(open));
        (found == chosen.len()).then_some(out)
    }

    fn rewritten(&self, chosen: &HashSet<usize>, effect: Option<Transform>, names: &mut Names) -> Option<Vec<u8>> {
        // Which part of the content becomes what.
        let mut new: BTreeMap<usize, (usize, Vec<u8>)> = BTreeMap::new();
        let mut done: HashSet<usize> = HashSet::new();

        // What has a graphics state of its own moves with its clip, which would hide it in its new place.
        if let Some(effect) = effect.filter(|_| !names.is_split) {
            for (from, to, ctm) in self.groups(chosen) {
                let (start, end) = (self.steps[from].start, self.steps[to].end);
                new.insert(start, (end, self.moved_part(from, to, ctm, effect, names)?));
                done.extend(from..=to);
            }
        }

        // Some files do not end their text before they go on.
        let mut texts: Vec<(usize, usize)> = vec![];
        let mut open = None;
        for (i, step) in self.steps.iter().enumerate() {
            match &step.kind {
                StepKind::Begin => texts.extend(open.replace(i).map(|from| (from, i - 1))),
                StepKind::End => texts.extend(open.take().map(|from| (from, i))),
                _ => {}
            }
        }
        texts.extend(open.map(|from| (from, self.steps.len() - 1)));
        for (from, to) in texts {
            if (from..=to).any(|s| chosen.contains(&s) && !done.contains(&s)) {
                let part = self.rewritten_text(from, to, chosen, effect, names)?;
                new.insert(self.steps[from].start, (self.steps[to].end, part));
                done.extend(from..=to);
            }
        }
        for (i, step) in self.steps.iter().enumerate() {
            match &step.kind {
                StepKind::Picture { ctm, .. } if chosen.contains(&i) && !done.contains(&i) => {
                    let part = match effect {
                        Some(effect) => self.moved_part(i, i, *ctm, effect, names)?,
                        None => b"\n".to_vec(),
                    };
                    new.insert(step.start, (step.end, part));
                    done.insert(i);
                }
                // Together with its path.
                StepKind::Paint(Some(drawn)) if chosen.contains(&i) && !done.contains(&i) => {
                    let part = match effect {
                        Some(effect) => self.moved_part(drawn.from, i, drawn.ctm, effect, names)?,
                        None => b"\n".to_vec(),
                    };
                    new.insert(self.steps[drawn.from].start, (step.end, part));
                    done.insert(i);
                }
                _ => {}
            }
        }

        // Such as text outside of any `BT`.
        if !chosen.is_subset(&done) {
            return None;
        }

        let mut out = Vec::with_capacity(self.data.len() + 256);
        let mut at = 0;
        for (start, (end, part)) in new {
            if start < at {
                continue;
            }
            out.extend(&self.data[at..start]);
            out.extend(part);
            at = end;
        }
        out.extend(&self.data[at..]);
        Some(out)
    }

    /// The largest saved states in which nothing but the chosen is drawn, with the transform outside of them.
    fn groups(&self, chosen: &HashSet<usize>) -> Vec<(usize, usize, Transform)> {
        struct Open {
            at: usize,
            ctm: Transform,
            ours: bool,
            others: bool,
        }
        let mut open: Vec<Open> = vec![];
        let mut found: Vec<(usize, usize, Transform)> = vec![];
        let mut in_text = false;
        for (i, step) in self.steps.iter().enumerate() {
            match &step.kind {
                StepKind::Save(ctm) => open.push(Open { at: i, ctm: *ctm, ours: false, others: in_text }),
                StepKind::Restore => {
                    let Some(group) = open.pop() else { continue };
                    if group.ours && !group.others {
                        // Those inside are part of it.
                        found.retain(|f| f.0 < group.at);
                        found.push((group.at, i, group.ctm));
                    }
                    if let Some(outer) = open.last_mut() {
                        outer.ours |= group.ours;
                        outer.others |= group.others;
                    }
                }
                StepKind::Begin => in_text = true,
                StepKind::End => in_text = false,
                // Nothing shows there, like the blanks that some programs put after the text of a table cell.
                StepKind::Show { mode, .. } if !chosen.contains(&i) && (*mode == 3 || *mode < 3 && !self.rects.contains_key(&i)) => {}
                StepKind::Show { .. } | StepKind::Picture { .. } | StepKind::Paint(_) => {
                    if let Some(group) = open.last_mut() {
                        if chosen.contains(&i) { group.ours = true } else { group.others = true }
                    }
                }
                _ => {}
            }
        }
        found
    }

    /// Text from `BT` to `ET` with a place of its own for each part, so that one can change without the others.
    fn rewritten_text(&self, from: usize, to: usize, chosen: &HashSet<usize>, effect: Option<Transform>, names: &mut Names) -> Option<Vec<u8>> {
        let mut out = vec![];
        for (i, step) in self.steps.iter().enumerate().take(to + 1).skip(from) {
            let raw = &self.data[step.start..step.end];
            match &step.kind {
                StepKind::Place { leading } => {
                    if let Some(leading) = leading {
                        out.extend(format!("\n{leading} TL").bytes());
                    }
                }
                StepKind::Show { ctm, tm, quoted, .. } => {
                    if let Some((_, Some((word, char)))) = quoted {
                        out.extend(format!("\n{word} Tw {char} Tc").bytes());
                    }
                    let place = match effect {
                        _ if !chosen.contains(&i) => *tm,
                        Some(effect) => within(*ctm, effect)?.pre_concat(*tm),
                        None => continue,
                    };
                    let tag = names.parts.get(&i).filter(|_| effect.is_some());
                    if let Some(tag) = tag {
                        out.extend(format!("\n/{PART}{tag} BMC").bytes());
                    }
                    out.extend(format!("\n{} Tm ", write_matrix(place)).bytes());
                    match quoted {
                        Some((text, _)) => {
                            let hex = text.iter().fold(String::new(), |mut hex, b| {
                                let _ = write!(hex, "{b:02X}");
                                hex
                            });
                            out.extend(format!("<{hex}> Tj").bytes());
                        }
                        None => out.extend(raw),
                    }
                    if tag.is_some() {
                        out.extend(b" EMC");
                    }
                }
                StepKind::Paint(_) if chosen.contains(&i) => {
                    // Lines within text are not allowed, but there are such files.
                    if effect.is_some() {
                        return None;
                    }
                    out.extend(if step.op() == b"sh" { &b"\n"[..] } else { &b"\nn"[..] });
                }
                StepKind::Picture { ctm, .. } if chosen.contains(&i) => {
                    if let Some(effect) = effect {
                        out.extend(format!("\nq {} cm\n", write_matrix(within(*ctm, effect)?)).bytes());
                        out.extend(raw);
                        out.extend(b"\nQ\n");
                    }
                }
                // Only when something goes to another page.
                StepKind::Other if !names.is_same && matches!(step.op(), b"BMC" | b"BDC" | b"EMC" | b"MP" | b"DP" | b"Do" | b"BI") => {}
                _ if names.is_same => out.extend(raw),
                _ => out.extend(self.raw(i, names)),
            }
        }
        out.push(b'\n');
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONTENT: &str = "1 0 0 rg 0 0 300 10 re f\n\
        BT /F 12 Tf 14 TL 20 150 Td (First line of it) Tj T* (second line) Tj 0 -14 Td [(thi) -20 (rd line)] TJ ET\n\
        BT /F 12 Tf 1 0 0 1 180 60 Tm (Else) Tj (where) ' ET\n\
        q 200 100 50 40 re W n q 50 0 0 40 200 100 cm /I Do Q Q\n\
        20 0 0 20 100 20 cm /I Do";

    fn page(rotate: u16) -> Document {
        let file = format!(
            "%PDF-1.7\n1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj 2 0 obj <</Type/Pages/Count 1/Kids[3 0 R]>> endobj\n\
             3 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 300 200]/Rotate {rotate}/Contents 4 0 R/Resources<</Font<</F 5 0 R>>/XObject<</I 6 0 R>>>>>> endobj\n\
             4 0 obj <</Length {}>> stream\n{CONTENT}\nendstream endobj\n\
             5 0 obj <</Type/Font/Subtype/Type1/BaseFont/Helvetica>> endobj\n\
             6 0 obj <</Type/XObject/Subtype/Image/Width 1/Height 1/BitsPerComponent 8/ColorSpace/DeviceRGB/Length 3>> stream\n\u{0}\u{0}z\nendstream endobj\n\
             trailer <</Root 1 0 R/Size 7>>",
            CONTENT.len()
        );
        Document::open(file.into_bytes()).unwrap()
    }

    fn find(items: &Items, text: &str) -> usize {
        items.list.iter().position(|i| i.text.starts_with(text)).unwrap()
    }

    fn steps(item: &Item) -> Vec<usize> {
        item.lines.iter().flat_map(|l| l.1.clone()).collect()
    }

    fn near(a: [f32; 4], b: [f32; 4]) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.1)
    }

    #[test]
    fn finds_paragraphs_and_pictures() {
        let items = page(0).items(0).unwrap();
        let texts: Vec<&str> = items.list.iter().filter(|i| i.kind == ItemKind::Text).map(|i| i.text.as_str()).collect();
        assert_eq!(texts, ["First line of it\nsecond line\nthird line", "Else\nwhere"]);
        let pictures: Vec<&Item> = items.list.iter().filter(|i| i.kind == ItemKind::Picture).collect();
        assert!(near(pictures[0].rect, [200.0, 60.0, 250.0, 100.0]) && near(pictures[1].rect, [100.0, 160.0, 120.0, 180.0]));
    }

    #[test]
    fn moves_only_what_is_chosen() {
        for rotate in [0, 90, 180, 270] {
            let page = page(rotate);
            let items = page.items(0).unwrap();
            for (i, item) in items.list.iter().enumerate() {
                let new = page.rework(0, &items, &steps(item), &Rework::Move(7.0, -5.0)).unwrap();
                let new = Document::open(new.save()).unwrap().items(0).unwrap();
                assert_eq!(new.list.len(), items.list.len(), "{rotate}");
                for (j, (old, new)) in items.list.iter().zip(&new.list).enumerate() {
                    let [l, t, r, b] = old.rect;
                    let want = if i == j { [l + 7.0, t - 5.0, r + 7.0, b - 5.0] } else { old.rect };
                    // The edges of the page cut off a little of the shape.
                    let is_near = near(new.rect, want) || old.kind == ItemKind::Shape && new.rect.iter().zip(want).all(|(a, b)| (a - b).abs() < 8.0);
                    assert!(is_near, "{rotate} {i} {j}: {:?} {want:?}", new.rect);
                    assert_eq!(old.text, new.text);
                }
                let (steps, rect) = items.follow(&steps(item), &new).unwrap();
                assert!((near(rect, new.list[i].rect) || item.kind == ItemKind::Shape) && steps == super::tests::steps(&new.list[i]));
            }
        }
    }

    #[test]
    fn text_can_be_turned() {
        for rotate in [0, 90] {
            let page = page(rotate);
            let items = page.items(0).unwrap();
            let first = &items.list[find(&items, "First")];
            assert_eq!((first.shape.angle, first.angle), (0.0, if rotate == 90 { 90.0 } else { 0.0 }));
            let to = Shape { angle: 30.0, ..first.shape };
            let new = page.rework(0, &items, &steps(first), &Rework::Shape(first.shape, to)).unwrap();
            let new = Document::open(new.save()).unwrap();
            let now = new.items(0).unwrap();
            // It is still one paragraph, and known to be tilted.
            assert_eq!(now.list.len(), items.list.len());
            let turned = &now.list[find(&now, "First")];
            assert_eq!((turned.text.as_str(), turned.lines.len()), (first.text.as_str(), 3));
            let angle = if rotate == 90 { 120.0 } else { 30.0 };
            assert!((turned.shape.angle - angle).abs() < 0.1 && (turned.angle - angle).abs() < 0.1, "{}", turned.shape.angle);
            let (a, b) = (turned.shape.center, to.center);
            assert!((a.0 - b.0).hypot(a.1 - b.1) < 1.0, "{a:?} {b:?}");
            // Each of its lines is where it seems to be, although their rectangles overlap.
            for (i, row) in turned.tilted.iter().enumerate() {
                assert_eq!(turned.line_at(row.center, 0.0), Some(i));
            }
            let corner = turned.rect;
            assert!(!turned.is_at((corner[0] + 1.0, corner[1] + 1.0), 1.0));
            // And back.
            let back = new.rework(0, &now, &steps(turned), &Rework::Shape(to, first.shape)).unwrap().items(0).unwrap();
            assert!(near(back.list[find(&back, "First")].rect, first.rect), "{rotate}");
        }
    }

    #[test]
    fn a_form_keeps_its_size_over_the_edge() {
        let file = |bbox: &str| {
            let form = format!("5 0 obj <</Type/XObject/Subtype/Form/BBox[{bbox}]/Length 14>> stream\n0 0 80 60 re f\nendstream endobj\n");
            let content = "q 1 0 0 1 20 30 cm /X Do Q";
            Document::open(format!("%PDF-1.7\n1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj\n2 0 obj <</Type/Pages/Count 1/Kids[3 0 R]>> endobj\n\
                3 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 200 100]/Contents 4 0 R/Resources<</XObject<</X 5 0 R>>>>>> endobj\n\
                4 0 obj <</Length {}>> stream\n{content}\nendstream endobj\n{form}trailer <</Root 1 0 R>>", content.len()).into_bytes()).unwrap()
        };
        let old = file("0 0 80 60");
        let items = old.items(0).unwrap();
        let away = old.rework(0, &items, &items.list[0].lines[0].1, &Rework::Move(-50.0, 0.0)).unwrap();
        let there = away.items(0).unwrap();
        assert_eq!((there.list[0].shape.size, there.list[0].rect), ((80.0, 60.0), [0.0, 10.0, 50.0, 70.0]));
        let back = away.rework(0, &there, &there.list[0].lines[0].1, &Rework::Move(50.0, 0.0)).unwrap();
        assert_eq!(back.items(0).unwrap().list[0].rect, items.list[0].rect);
        // One that says it is larger than any page only shows on this one.
        assert_eq!(file("-9999 -9999 9999 9999").items(0).unwrap().list[0].shape.size, (200.0, 100.0));
    }

    #[test]
    fn a_picture_moves_with_its_clip() {
        let page = page(0);
        let items = page.items(0).unwrap();
        let picture = &items.list[0];
        let to = Shape { center: (60.0, 120.0), size: (100.0, 80.0), angle: 0.0, ..picture.shape };
        let new = page.rework(0, &items, &steps(picture), &Rework::Shape(picture.shape, to)).unwrap();
        let image = new.render(0, 1.0).unwrap();
        let blue = |x: usize, y: usize| image.rgba[(y * 300 + x) * 4..][..3] == [0, 0, b'z'];
        assert!(blue(15, 85) && blue(105, 155) && !blue(225, 80));
        let gone = page.rework(0, &items, &steps(picture), &Rework::Remove).unwrap().items(0).unwrap();
        assert_eq!(gone.list.len(), items.list.len() - 1);
    }

    fn with_content(content: &str) -> Document {
        let page = page(0);
        let stream = compressed(Dict::default(), content.as_bytes());
        Document::open(page.with([(4, stream)]).save()).unwrap()
    }

    #[test]
    fn finds_and_moves_shapes() {
        // A filled box with a line around it, a slanted line, a clip that must stay, and the background.
        let page = with_content(
            "1 g 0 0 300 200 re f 0 0 300 190 re W f q 1 0 0 rg 20 20 60 40 re f 0 0 1 RG 2 w 20 20 60 40 re S Q \
             100 20 m 200 120 l S 0 1 0 rg 220 20 30 30 re f",
        );
        let items = page.items(0).unwrap();
        assert_eq!(items.list.iter().filter(|i| i.kind == ItemKind::Shape).count(), 3);
        let (square, line) = (&items.list[0], &items.list[1]);
        assert!(near(square.rect, [19.0, 139.0, 81.0, 181.0]) && square.lines[0].1.len() == 2, "{:?}", square.rect);
        assert!(square.is_at((50.0, 160.0), 0.0) && line.is_at((151.0, 130.0), 2.0) && !line.is_at((110.0, 100.0), 2.0));
        let moved = page.rework(0, &items, &steps(square), &Rework::Move(0.0, -100.0)).unwrap();
        let image = moved.render(0, 1.0).unwrap();
        let at = |x: usize, y: usize| [image.rgba[(y * 300 + x) * 4], image.rgba[(y * 300 + x) * 4 + 1], image.rgba[(y * 300 + x) * 4 + 2]];
        assert_eq!((at(50, 60), at(50, 160), at(230, 160)), ([255, 0, 0], [255; 3], [0, 255, 0]));
        let gone = page.rework(0, &items, &steps(line), &Rework::Remove).unwrap().items(0).unwrap();
        assert_eq!(gone.list.iter().filter(|i| i.kind == ItemKind::Shape).count(), 2);
    }

    #[test]
    fn arrows_keep_their_heads() {
        let page = with_content("2 w 50 50 m 150 50 l S 150 45 m 160 50 l 150 55 l f 200 50 m 250 50 l S 210 100 30 30 re f");
        let items = page.items(0).unwrap();
        let counts: Vec<usize> = items.list.iter().map(|i| steps(i).len()).collect();
        assert_eq!(counts, [2, 1, 1]);
        assert!(near(items.list[0].rect, [49.0, 144.5, 160.5, 155.5]) && !items.list[0].is_at((100.0, 145.5), 1.0));
    }

    /// The first page once more after itself, with other content and a font of the same name.
    fn two_pages(rotate: u16, content: &str) -> Document {
        let page = page(0);
        let mut dict = (*page.page(0).unwrap().dict).clone();
        dict.0.insert("Rotate".into(), Object::Int(rotate as i64));
        dict.0.insert("Contents".into(), Object::Ref(21, 0));
        let font = crate::annotate::dict([("F", Object::Ref(22, 0))]);
        dict.0.insert("Resources".into(), Object::Dict(crate::annotate::dict([("Font", Object::Dict(font.into()))]).into()));
        let courier = [("Type", "Font"), ("Subtype", "Type1"), ("BaseFont", "Courier")].map(|(k, v)| (k, crate::annotate::name(v)));
        let mut pages = page.file.resolve(&Object::Ref(2, 0)).dict().unwrap().clone();
        pages.0.insert("Kids".into(), Object::Array(vec![Object::Ref(3, 0), Object::Ref(20, 0)].into()));
        pages.0.insert("Count".into(), Object::Int(2));
        let changes = [
            (2, Object::Dict(pages.into())),
            (20, Object::Dict(dict.into())),
            (21, compressed(Dict::default(), content.as_bytes())),
            (22, Object::Dict(crate::annotate::dict(courier).into())),
        ];
        Document::open(page.with(changes).save()).unwrap()
    }

    #[test]
    fn things_go_to_other_pages() {
        for rotate in [0, 90, 180, 270] {
            // It leaves a state behind that would change what comes after it, and undoes one that nobody saved.
            let document = two_pages(rotate, "Q BT /F 9 Tf 1 0 0 1 10 10 Tm (There) Tj ET q 3 0 0 3 5 5 cm");
            let (items, there) = (document.items(0).unwrap(), document.items(1).unwrap());
            for item in &items.list {
                // To the middle of the page.
                let (w, h) = document.page_size(1);
                let by = ((w - item.rect[0] - item.rect[2]) / 2.0, (h - item.rect[1] - item.rect[3]) / 2.0);
                let new = document.transfer_items(0, &items, &steps(item), 1, &there, by).unwrap();
                let new = Document::open(new.save()).unwrap();
                assert_eq!(new.items(0).unwrap().list.len(), items.list.len() - 1);
                let now = new.items(1).unwrap();
                assert_eq!(now.list.len(), there.list.len() + 1, "{rotate} {:?}", item.kind);
                assert!(now.list.iter().any(|i| i.text == "There"));
                let (found, rect) = now.added(&there).unwrap();
                let [l, t, r, b] = item.rect;
                let want = [l + by.0, t + by.1, r + by.0, b + by.1];
                assert!(item.kind != ItemKind::Text || near(rect, want), "{rotate} {rect:?} {want:?}");
                assert!(now.list.iter().any(|i| i.text == item.text && i.kind == item.kind && steps(i) == found));
                // Its letters are still as wide as they were, so it has its own font.
                let back = new.transfer_items(1, &now, &found, 0, &new.items(0).unwrap(), (-by.0, -by.1)).unwrap();
                assert_eq!(back.items(1).unwrap().list.len(), there.list.len());
                assert!(back.items(0).unwrap().list.iter().any(|i| near(i.rect, item.rect) || i.kind != ItemKind::Text));
            }
        }
    }

    #[test]
    fn gradients_move_with_their_shape() {
        let page = page(0);
        let mut dict = (*page.page(0).unwrap().dict).clone();
        let pattern = "<</Type/Pattern/PatternType 2/Shading<</ShadingType 2/ColorSpace/DeviceRGB/Coords[20 0 80 0]/Function<</FunctionType 2/Domain[0 1]/C0[1 0 0]/C1[0 0 1]/N 1>>>>>>";
        let resources = crate::parser::Parser::content(format!("<</Pattern<</P {pattern}>>>>").as_bytes()).object();
        dict.0.insert("Resources".into(), resources);
        let content = compressed(Dict::default(), b"/Pattern cs /P scn 20 20 60 40 re f");
        let page = Document::open(page.with([(3, Object::Dict(dict.into())), (4, content)]).save()).unwrap();
        let items = page.items(0).unwrap();
        let row = |d: &Document, from: usize, y: usize| d.render(0, 1.0).unwrap().rgba[(y * 300 + from) * 4..][..60 * 4].to_vec();
        let before = row(&page, 20, 160);
        assert!(before[0] > 200 && before[59 * 4 + 2] > 200);
        let moved = page.rework(0, &items, &steps(&items.list[0]), &Rework::Move(150.0, -50.0)).unwrap();
        let moved = Document::open(moved.save()).unwrap();
        assert_eq!(row(&moved, 170, 110), before);
    }

    #[test]
    fn copes_with_unusual_content() {
        // A cell of a table with a blank after its text, both in the clip of the cell.
        let cell = with_content("q 20 100 60 20 re W n q 20 100 60 20 re W n BT /F 12 Tf 22 105 Td (Cell) Tj ET Q q BT /F 12 Tf 50 105 Td ( ) Tj ET Q Q");
        let items = cell.items(0).unwrap();
        let moved = cell.rework(0, &items, &steps(&items.list[0]), &Rework::Move(0.0, 60.0)).unwrap();
        let dark = |d: &Document| d.render(0, 1.0).unwrap().rgba.chunks_exact(4).filter(|p| p[0] < 128).count();
        assert!(dark(&moved) > 20);
        // Text that does not end.
        let open = with_content("BT /F 12 Tf 20 100 Td (One) Tj BT 20 50 Td (Two) Tj 20 0 0 20 100 20 cm /I Do");
        let items = open.items(0).unwrap();
        assert_eq!(items.list.len(), 3);
        for item in &items.list {
            let new = open.rework(0, &items, &steps(item), &Rework::Move(5.0, 5.0)).unwrap().items(0).unwrap();
            assert!(new.list.iter().any(|n| (n.rect[0] - item.rect[0] - 5.0).abs() < 0.1), "{:?}", item.text);
        }
        // Without any `BT`, it says that it does not work.
        let bare = with_content("/F 12 Tf (Bare) Tj");
        let items = bare.items(0).unwrap();
        assert!(items.list.is_empty() || bare.rework(0, &items, &steps(&items.list[0]), &Rework::Move(5.0, 5.0)).is_err());
    }

    #[test]
    fn unseen_words_go_with_their_picture() {
        let scan = with_content("q 280 0 0 180 10 10 cm /I Do Q");
        assert!(scan.is_scan(0) && !page(0).is_scan(0));
        let words = [crate::Word { text: "Hello".into(), rect: [50.0, 50.0, 90.0, 62.0] }];
        let read = scan.add_words(0, &words).unwrap();
        assert!(!read.is_scan(0));
        let items = read.items(0).unwrap();
        assert_eq!(items.list.len(), 1);
        let moved = read.rework(0, &items, &steps(&items.list[0]), &Rework::Move(10.0, 20.0)).unwrap();
        let first = &moved.text(0).unwrap()[0];
        assert!((first.x - 60.0).abs() < 0.5, "{first:?}");
    }

    #[test]
    fn raised_marks_belong_to_their_line() {
        let char = |text: &str, x: f32, y: f32, size: f32| TextChar { text: text.into(), x, y, width: size / 2.0, height: size, turn: 0, slant: None };
        let pieces = [char("a", 10.0, 100.0, 12.0), char("1", 16.0, 98.0, 6.0), char("b", 19.0, 100.0, 12.0), char("2", 25.5, 109.0, 5.0)];
        let lines = lines(pieces.iter().enumerate().filter_map(|(i, c)| piece(std::slice::from_ref(c), i)).collect());
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].steps, [0, 1, 2, 3]);
    }

    #[test]
    fn one_line_can_go() {
        let page = page(0);
        let items = page.items(0).unwrap();
        let block = &items.list[find(&items, "First")];
        let new = page.rework(0, &items, &block.lines[1].1, &Rework::Remove).unwrap().items(0).unwrap();
        assert!(!new.list.iter().any(|i| i.text.contains("second")));
        let texts: Vec<&str> = new.list.iter().map(|i| i.text.as_str()).collect();
        assert!(texts.contains(&"First line of it") && texts.contains(&"third line"), "{texts:?}");
    }

    fn again(document: &Document) -> Document {
        Document::open(document.save()).unwrap()
    }

    #[test]
    fn moved_text_stays_apart() {
        for rotate in [0, 90] {
            let old = page(rotate);
            let items = old.items(0).unwrap();
            let texts = |items: &Items| items.list.iter().filter(|i| i.kind == ItemKind::Text).map(|i| i.text.clone()).collect::<Vec<_>>();
            assert_eq!(texts(&items).len(), 2);
            // Right below the paragraph, where it would be another line of it.
            let find = |items: &Items, text: &str| items.list.iter().find(|i| i.text.contains(text)).cloned().unwrap();
            let steps = |i: &Item| i.lines.iter().flat_map(|l| l.1.clone()).collect::<Vec<_>>();
            let (block, other) = (find(&items, "First"), find(&items, "Else"));
            let last = block.lines[block.lines.len() - 1].0;
            let by = if rotate == 0 { (last[0] - other.rect[0], last[3] - other.rect[1]) } else { (last[0] - other.rect[2], last[1] - other.rect[1]) };
            let new = again(&old.rework(0, &items, &steps(&other), &Rework::Move(by.0, by.1)).unwrap());
            let items = new.items(0).unwrap();
            assert!(texts(&items).contains(&block.text), "{:?}", texts(&items));
            // Moving it again makes no more marks.
            let other = find(&items, "Else");
            let more = again(&new.rework(0, &items, &steps(&other), &Rework::Move(1.0, 1.0)).unwrap());
            let items = more.items(0).unwrap();
            assert_eq!(items.steps.iter().filter_map(part_number).collect::<HashSet<_>>().len(), 1);
            // Its lines one by one.
            let block = find(&items, "First");
            let split = again(&more.rework(0, &items, &steps(&block), &Rework::Split).unwrap());
            assert_eq!(split.render(0, 1.0).unwrap().rgba, more.render(0, 1.0).unwrap().rgba);
            assert_eq!(texts(&split.items(0).unwrap()).len(), texts(&items).len() + block.lines.len() - 1);
        }
    }
}
