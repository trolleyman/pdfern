//! Rubbing out parts of drawings.
use crate::annotate::Kind;
use crate::{Document, Error};

type Spot = (f32, f32);

/// What is left of a line that is shorter than this, in points, goes too.
const CRUMB: f32 = 0.4;

/// The part of the line from `a` to `b` that is within `reach` of the one from `c` to `d`, as shares of its length.
fn touched(a: Spot, b: Spot, c: Spot, d: Spot, reach: f32) -> Option<(f32, f32)> {
    let mut span: Option<(f32, f32)> = None;
    let mut add = |from: f32, to: f32| {
        let (from, to) = (from.max(0.0), to.min(1.0));
        if from <= to {
            // What is near a line has no dents, so all of it is one part.
            span = Some(span.map_or((from, to), |s| (s.0.min(from), s.1.max(to))));
        }
    };
    let way = (b.0 - a.0, b.1 - a.1);
    let square = way.0 * way.0 + way.1 * way.1;
    // Around both ends.
    for end in [c, d] {
        let off = (a.0 - end.0, a.1 - end.1);
        let (half, rest) = (off.0 * way.0 + off.1 * way.1, off.0 * off.0 + off.1 * off.1 - reach * reach);
        if square < 1e-9 {
            if rest <= 0.0 {
                add(0.0, 1.0);
            }
            continue;
        }
        let inner = half * half - square * rest;
        if inner >= 0.0 {
            add((-half - inner.sqrt()) / square, (-half + inner.sqrt()) / square);
        }
    }
    // And between them: along it from 0 to its length, and across it up to the reach.
    let (ex, ey) = (d.0 - c.0, d.1 - c.1);
    let long = ex.hypot(ey);
    if long > 1e-6 {
        let seen = |p: Spot| (((p.0 - c.0) * ex + (p.1 - c.1) * ey) / long, ((p.1 - c.1) * ex - (p.0 - c.0) * ey) / long);
        let (p, q) = (seen(a), seen(b));
        let (mut from, mut to) = (0.0f32, 1.0f32);
        for (start, end, least, most) in [(p.0, q.0, 0.0, long), (p.1, q.1, -reach, reach)] {
            let by = end - start;
            if by.abs() < 1e-9 {
                if start < least || start > most {
                    to = -1.0;
                }
                continue;
            }
            let (one, two) = ((least - start) / by, (most - start) / by);
            (from, to) = (from.max(one.min(two)), to.min(one.max(two)));
        }
        if from <= to {
            add(from, to);
        }
    }
    span
}

fn length(line: &[Spot]) -> f32 {
    line.windows(2).map(|p| (p[1].0 - p[0].0).hypot(p[1].1 - p[0].1)).sum()
}

/// What is left of a line after rubbing from `c` to `d`, or `None` if that does not touch it.
fn cut(line: &[Spot], c: Spot, d: Spot, reach: f32) -> Option<Vec<Vec<Spot>>> {
    if let [dot] = line {
        return touched(*dot, *dot, c, d, reach).map(|_| vec![]);
    }
    let mut left = vec![];
    let mut now: Vec<Spot> = line.first().copied().into_iter().collect();
    let mut any = false;
    for p in line.windows(2) {
        let (a, b) = (p[0], p[1]);
        let Some((from, to)) = touched(a, b, c, d, reach) else {
            now.push(b);
            continue;
        };
        any = true;
        let at = |t: f32| (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
        if from > 0.0 {
            now.push(at(from));
        }
        left.push(std::mem::take(&mut now));
        if to < 1.0 {
            now.extend([at(to), b]);
        }
    }
    left.push(now);
    left.retain(|l| l.len() > 1 && length(l) > CRUMB);
    any.then_some(left)
}

impl crate::Annotation {
    /// Which of the strokes of a drawing an eraser of this radius touches at a point. The last one is on top.
    pub fn stroke_at(&self, at: Spot, radius: f32) -> Option<usize> {
        let reach = radius + self.width / 2.0;
        let touches = |s: &Vec<Spot>| cut(s, at, at, reach).is_some();
        (self.kind == Kind::Drawing && !self.locked).then(|| self.strokes.iter().rposition(touches))?
    }
}

impl Document {
    /// A version without one stroke of a drawing, or without the drawing if that was the last one.
    pub fn remove_stroke(&self, page: usize, id: usize, stroke: usize) -> Result<Document, Error> {
        let missing = || Error("this stroke is not there any more".into());
        let drawing = self.annotations(page).into_iter().find(|a| a.id == id && !a.locked).ok_or_else(missing)?;
        let mut strokes = (*drawing.strokes).clone();
        if stroke >= strokes.len() {
            return Err(missing());
        }
        strokes.remove(stroke);
        if strokes.is_empty() { self.remove_several(page, &[id]) } else { self.redraw(page, id, &strokes) }
    }

    /// A version without what an eraser touches of the drawings on a page, or `None` if there is nothing. It goes along `path`, and
    /// takes away everything up to `radius` from it.
    pub fn erase(&self, page: usize, path: &[Spot], radius: f32) -> Result<Option<Document>, Error> {
        let mut new: Option<Document> = None;
        let mut gone = vec![];
        for drawing in self.annotations(page).into_iter().filter(|a| a.kind == Kind::Drawing && !a.locked) {
            let mut strokes = (*drawing.strokes).clone();
            let mut any = false;
            // The ends are round, and reach as far as the line is wide.
            let reach = radius + drawing.width / 2.0;
            let steps: Vec<(Spot, Spot)> = if let [one] = path { vec![(*one, *one)] } else { path.windows(2).map(|p| (p[0], p[1])).collect() };
            for (from, to) in steps {
                let mut left = Vec::with_capacity(strokes.len());
                for stroke in strokes {
                    match cut(&stroke, from, to, reach) {
                        Some(parts) => {
                            any = true;
                            left.extend(parts);
                        }
                        None => left.push(stroke),
                    }
                }
                strokes = left;
            }
            if !any {
                continue;
            }
            if strokes.iter().all(|s| s.is_empty()) {
                gone.push(drawing.id);
            } else {
                new = Some(new.as_ref().unwrap_or(self).redraw(page, drawing.id, &strokes)?);
            }
        }
        if !gone.is_empty() {
            new = Some(new.as_ref().unwrap_or(self).remove_several(page, &gone)?);
        }
        Ok(new)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::New;

    const RED: [u8; 3] = [255, 0, 0];

    fn drawn(strokes: &[Vec<Spot>]) -> Document {
        let page = Document::blank(200.0, 200.0).unwrap();
        page.annotate(0, New::Drawing { strokes, width: 4.0, color: RED }).unwrap().0
    }

    fn is_red(d: &Document, x: usize, y: usize) -> bool {
        let r = d.render(0, 1.0).unwrap();
        r.rgba[(y * r.width as usize + x) * 4 + 1] < 128
    }

    #[test]
    fn a_line_is_cut_in_two() {
        for turns in 0..4 {
            let page = drawn(&[vec![(20.0, 100.0), (180.0, 100.0)]]).rotate_page(0, turns).unwrap();
            let across = if turns % 2 == 0 { [(100.0, 50.0), (100.0, 150.0)] } else { [(50.0, 100.0), (150.0, 100.0)] };
            let new = page.erase(0, &across, 10.0).unwrap().unwrap();
            let new = Document::open(new.save()).unwrap();
            let all = new.annotations(0);
            assert_eq!((all.len(), all[0].strokes.len(), all[0].width), (1, 2, 4.0), "{turns}");
            // It ends at the edge of the eraser, with its round ends.
            let upright = new.rotate_page(0, -turns).unwrap();
            let seen = [86, 92, 100, 108, 114].map(|x| is_red(&upright, x, 100));
            assert_eq!(seen, [true, false, false, false, true], "{turns}");
        }
    }

    #[test]
    fn only_what_is_touched_goes() {
        let page = drawn(&[vec![(20.0, 50.0), (60.0, 50.0)], vec![(100.0, 50.0)], vec![(20.0, 150.0), (60.0, 150.0)]]);
        assert!(page.erase(0, &[(150.0, 100.0)], 10.0).unwrap().is_none());
        let dotless = page.erase(0, &[(105.0, 50.0)], 5.0).unwrap().unwrap();
        assert_eq!(dotless.annotations(0)[0].strokes.len(), 2);
        // All that is left of the first line, and then the other one with it.
        let one = dotless.erase(0, &[(10.0, 50.0), (70.0, 50.0)], 3.0).unwrap().unwrap();
        assert_eq!(one.annotations(0)[0].strokes.len(), 1);
        let none = one.erase(0, &[(10.0, 150.0), (70.0, 150.0)], 3.0).unwrap().unwrap();
        assert!(none.annotations(0).is_empty());
    }

    #[test]
    fn one_stroke_goes_as_a_whole() {
        let page = drawn(&[vec![(20.0, 50.0), (60.0, 50.0)], vec![(40.0, 20.0), (40.0, 80.0)]]);
        let drawing = page.annotations(0).remove(0);
        // Where they cross, the upper one.
        assert_eq!([(40.0, 50.0), (25.0, 52.0), (40.0, 75.0), (90.0, 90.0)].map(|at| drawing.stroke_at(at, 3.0)), [Some(1), Some(0), Some(1), None]);
        let one = page.remove_stroke(0, drawing.id, 0).unwrap();
        assert_eq!(*one.annotations(0)[0].strokes, [vec![(40.0, 20.0), (40.0, 80.0)]]);
        assert!(one.remove_stroke(0, drawing.id, 0).unwrap().annotations(0).is_empty() && one.remove_stroke(0, drawing.id, 1).is_err());
    }

    #[test]
    fn other_things_stay_and_so_do_locked_ones() {
        let page = drawn(&[vec![(20.0, 50.0), (60.0, 50.0)]]);
        let page = page.annotate(0, New::Comment { at: (30.0, 40.0), text: "stays", color: RED }).unwrap().0;
        let new = page.erase(0, &[(10.0, 50.0), (70.0, 50.0)], 10.0).unwrap().unwrap();
        assert_eq!(new.annotations(0).iter().map(|a| a.kind).collect::<Vec<_>>(), [Kind::Comment]);
        let file = "%PDF-1.7\n1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj\n2 0 obj <</Type/Pages/Count 1/Kids[3 0 R]>> endobj\n\
            3 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 99 99]/Annots[<</Subtype/Ink/F 128/Rect[9 9 60 60]/InkList[[10 50 50 50]]>>]>> endobj\n\
            trailer <</Root 1 0 R>>";
        let locked = Document::open(file.as_bytes().to_vec()).unwrap();
        assert!(locked.annotations(0)[0].locked && locked.erase(0, &[(30.0, 49.0)], 10.0).unwrap().is_none());
    }

    #[test]
    fn long_steps_miss_nothing() {
        // Through the middle of a short line, with both ends of the step far away.
        assert!(touched((50.0, 50.0), (52.0, 50.0), (51.0, 0.0), (51.0, 100.0), 1.0).is_some());
        assert_eq!(touched((0.0, 0.0), (10.0, 0.0), (5.0, 0.0), (5.0, 0.0), 1.0), Some((0.4, 0.6)));
        assert!(touched((0.0, 0.0), (10.0, 0.0), (5.0, 3.0), (20.0, 3.0), 2.0).is_none());
    }

    #[test]
    fn strokes_apart_and_together() {
        let blank = Document::blank(200.0, 200.0).unwrap();
        let strokes = [vec![(20.0, 20.0), (80.0, 20.0)], vec![(20.0, 60.0), (80.0, 60.0)], vec![(20.0, 90.0), (80.0, 95.0)]];
        let (old, id) = blank.annotate(0, New::Drawing { strokes: &strokes, width: 4.0, color: [200, 0, 0] }).unwrap();
        let (apart, ids) = old.split_drawing(0, id).unwrap();
        let all = apart.annotations(0);
        assert!(ids.len() == 3 && all.len() == 3 && all.iter().all(|a| a.strokes.len() == 1 && a.width == 4.0 && a.color == [200, 0, 0]));
        assert_eq!(apart.render(0, 1.0).unwrap().rgba, old.render(0, 1.0).unwrap().rgba);
        let (one, id) = apart.join_drawings(0, &ids).unwrap();
        let all = one.annotations(0);
        assert!(all.len() == 1 && all[0].id == id && all[0].strokes.len() == 3);
        assert_eq!(one.render(0, 1.0).unwrap().rgba, old.render(0, 1.0).unwrap().rgba);
        let thick = apart.change_annotation(0, ids[1], crate::Change::Width(8.0)).unwrap();
        assert!(thick.join_drawings(0, &ids).is_err());
    }
}
