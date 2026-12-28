//! Changing what a page itself draws: moving, resizing, turning and removing its text and pictures.
//! This rewrites only the operators involved, and leaves the rest of the page's content as it is.
use crate::annotate::{Shape, apply, bounds, compressed};
use crate::interpret::{self, Step, StepKind};
use crate::object::{Dict, Object};
use crate::{Document, Error, TextChar, page_transform};
use std::collections::{BTreeMap, HashSet};
use std::fmt::Write;
use tiny_skia::Transform;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ItemKind {
    Text,
    Picture,
}

/// Text or a picture that is part of the page.
#[derive(Clone, Debug)]
pub struct Item {
    pub kind: ItemKind,
    pub rect: [f32; 4],
    /// How a picture lies on the page. For text, its rectangle.
    pub shape: Shape,
    pub text: String,
    /// The operators that draw it, line by line, with where each line is.
    pub lines: Vec<([f32; 4], Vec<usize>)>,
}

/// What a page draws, in the order of drawing.
pub struct Items {
    pub list: Vec<Item>,
    data: Vec<u8>,
    steps: Vec<Step>,
    /// Where each operator draws something.
    rects: BTreeMap<usize, [f32; 4]>,
}

pub enum Rework {
    Move(f32, f32),
    /// From one shape to another.
    Shape(Shape, Shape),
    Remove,
}

/// Part of a line of text while lines and blocks are put together.
#[derive(Clone)]
struct Piece {
    turn: u8,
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

fn union(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

fn piece(chars: &[TextChar], step: usize) -> Option<Piece> {
    let seen: Vec<&TextChar> = chars.iter().filter(|c| !c.text.trim().is_empty()).collect();
    let first = seen.first()?;
    let rect = seen.iter().map(|c| [c.x, c.y, c.x + c.width, c.y + c.height]).reduce(union)?;
    let text = chars.iter().map(|c| c.text.as_str()).collect();
    rect.iter().all(|v| v.is_finite()).then_some(Piece { turn: first.turn, rect, text, steps: vec![step] })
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
            line.turn == piece.turn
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
            last.turn == line.turn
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

fn write_matrix(t: Transform) -> String {
    [t.sx, t.ky, t.kx, t.sy, t.tx, t.ty].map(|v| if v.abs() < 1e-7 { "0".to_string() } else { format!("{v:.7}") }).join(" ")
}

impl Document {
    /// The text and pictures that the page itself draws. Those inside of a form are one picture with it.
    pub fn items(&self, index: usize) -> Result<Items, Error> {
        let page = self.page(index)?;
        let (w, h) = self.page_size(index);
        let size = (w.ceil() as u32, h.ceil() as u32);
        let mut run = interpret::Interpreter::new(&self.file, &self.cache, size, page_transform(page, 1.0));
        run.text = Some(vec![]);
        run.steps = Some(vec![]);
        let data = run.trace(page);
        let (chars, steps) = (run.text.unwrap_or_default(), run.steps.unwrap_or_default());

        let mut pieces = vec![];
        let mut list = vec![];
        let mut rects = BTreeMap::new();
        let mut unseen: Vec<(usize, [f32; 4])> = vec![];
        for (i, step) in steps.iter().enumerate() {
            match &step.kind {
                StepKind::Show { chars: range, mode, .. } => {
                    let piece = piece(chars.get(range.clone()).unwrap_or_default(), i);
                    match mode {
                        // The words of a scan, which go with it.
                        3 => unseen.extend(piece.map(|p| (i, p.rect))),
                        // It cuts out something else, which would show in full without it.
                        4.. => {}
                        _ => pieces.extend(piece),
                    }
                }
                StepKind::Picture { ctm, bbox: area, .. } => {
                    let corners = [(area[0], area[1]), (area[2], area[1]), (area[2], area[3]), (area[0], area[3])];
                    let rect = bounds(corners.map(|p| apply(*ctm, p)));
                    let rect = [rect[0].max(0.0), rect[1].max(0.0), rect[2].min(w), rect[3].min(h)];
                    if rect.iter().any(|v| !v.is_finite()) || rect[2] - rect[0] < 1.0 || rect[3] - rect[1] < 1.0 {
                        continue;
                    }
                    rects.insert(i, rect);
                    let is_unit = *area == [0.0, 0.0, 1.0, 1.0];
                    let shape = shape_of(*ctm).filter(|_| is_unit).unwrap_or(Shape::new(rect));
                    list.push(Item { kind: ItemKind::Picture, rect, shape, text: String::new(), lines: vec![(rect, vec![i])] });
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
        rects.extend(pieces.iter().map(|p: &Piece| (p.steps[0], p.rect)));
        for block in blocks(lines(pieces)) {
            let Some(rect) = block.iter().map(|l| l.rect).reduce(union) else { continue };
            let text = block.iter().map(|l| l.text.trim()).collect::<Vec<_>>().join("\n");
            let lines = block.into_iter().map(|l| (l.rect, l.steps)).collect();
            list.push(Item { kind: ItemKind::Text, rect, shape: Shape::new(rect), text, lines });
        }
        Ok(Items { list, data, steps, rects })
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
        let num = page.num.ok_or_else(|| Error("this page is not an object of its own".into()))?;
        let bad = || Error("there is no such place".into());
        let effect = effect(change);
        if let Some(t) = effect
            && ![t.sx, t.kx, t.ky, t.sy, t.tx, t.ty].iter().all(|v| v.is_finite() && v.abs() < 1e6)
        {
            return Err(bad());
        }
        let content = items
            .rewritten(&chosen.iter().copied().collect(), effect)
            .ok_or_else(|| Error("the way it is written in the file does not allow it".into()))?;
        let stream = self.file.fresh_number();
        let mut new = (*page.dict).clone();
        new.0.insert("Contents".into(), Object::Ref(stream, 0));
        Ok(self.with([(stream, compressed(Dict::default(), &content)), (num, Object::Dict(new.into()))]))
    }
}

impl Items {
    /// The same operators in what is on the page after they were changed, and where they draw now.
    pub fn follow(&self, chosen: &[usize], new: &Items) -> Option<(Vec<usize>, [f32; 4])> {
        // Changing them neither adds nor removes any, nor does it change their order.
        let drawing = |items: &Items| -> Vec<usize> {
            let draws = |s: &Step| matches!(s.kind, StepKind::Show { .. } | StepKind::Picture { .. });
            items.steps.iter().enumerate().filter(|(_, s)| draws(s)).map(|(i, _)| i).collect()
        };
        let (before, after) = (drawing(self), drawing(new));
        if before.len() != after.len() {
            return None;
        }
        let steps: Vec<usize> = chosen.iter().filter_map(|s| Some(after[before.binary_search(s).ok()?])).collect();
        let rect = steps.iter().filter_map(|s| new.rects.get(s).copied()).reduce(union)?;
        Some((steps, rect))
    }

    fn rewritten(&self, chosen: &HashSet<usize>, effect: Option<Transform>) -> Option<Vec<u8>> {
        // Which part of the content becomes what.
        let mut new: BTreeMap<usize, (usize, Vec<u8>)> = BTreeMap::new();
        let mut done: HashSet<usize> = HashSet::new();

        // What has a graphics state of its own moves with its clip, which would hide it in its new place.
        if let Some(effect) = effect {
            for (from, to, ctm) in self.groups(chosen) {
                let (start, end) = (self.steps[from].start, self.steps[to].end);
                let mut part = format!("\nq {} cm\n", write_matrix(within(ctm, effect)?)).into_bytes();
                part.extend(&self.data[start..end]);
                part.extend(b"\nQ\n");
                new.insert(start, (end, part));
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
                let part = self.rewritten_text(from, to, chosen, effect)?;
                new.insert(self.steps[from].start, (self.steps[to].end, part));
                done.extend(from..=to);
            }
        }
        for (i, step) in self.steps.iter().enumerate() {
            match &step.kind {
                StepKind::Picture { ctm, .. } if chosen.contains(&i) && !done.contains(&i) => {
                    let part = match effect {
                        Some(effect) => {
                            let mut part = format!("\nq {} cm\n", write_matrix(within(*ctm, effect)?)).into_bytes();
                            part.extend(&self.data[step.start..step.end]);
                            part.extend(b"\nQ\n");
                            part
                        }
                        None => b"\n".to_vec(),
                    };
                    new.insert(step.start, (step.end, part));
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
                StepKind::Show { .. } | StepKind::Picture { .. } | StepKind::Paint => {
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
    fn rewritten_text(&self, from: usize, to: usize, chosen: &HashSet<usize>, effect: Option<Transform>) -> Option<Vec<u8>> {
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
                }
                StepKind::Picture { ctm, .. } if chosen.contains(&i) => {
                    if let Some(effect) = effect {
                        out.extend(format!("\nq {} cm\n", write_matrix(within(*ctm, effect)?)).bytes());
                        out.extend(raw);
                        out.extend(b"\nQ\n");
                    }
                }
                _ => out.extend(raw),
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
                    assert!(near(new.rect, want), "{rotate} {i} {j}: {:?} {want:?}", new.rect);
                    assert_eq!(old.text, new.text);
                }
                let (steps, rect) = items.follow(&steps(item), &new).unwrap();
                assert!(near(rect, new.list[i].rect) && steps == super::tests::steps(&new.list[i]));
            }
        }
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
        let char = |text: &str, x: f32, y: f32, size: f32| TextChar { text: text.into(), x, y, width: size / 2.0, height: size, turn: 0 };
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
}
