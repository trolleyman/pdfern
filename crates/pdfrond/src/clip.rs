//! Copies things from a page to another one, also of another document.
use crate::annotate::compressed;
use crate::page_transform;
use crate::object::{Dict, Object};
use crate::{Document, Error, Items, Kind, Rework, running};
use std::collections::HashSet;
use std::sync::Arc;

/// What is part of a page, for copying it.
pub struct Part<'a> {
    pub items: &'a Items,
    /// The numbers of its operators.
    pub steps: &'a [usize],
    /// Where it is on the displayed page.
    pub rect: [f32; 4],
}

impl Document {
    /// A document with one page that has nothing but the annotations `ids`, and a part of the page as a picture below them.
    pub fn copied(&self, page: usize, ids: &[usize], part: Option<Part>) -> Result<Document, Error> {
        let list = self.file.get(&self.page(page)?.dict, "Annots").array().unwrap_or_default().to_vec();
        let number = |o: &Object| if let Object::Ref(num, _) = o { Some(*num) } else { None };
        // Pop-ups and answers come along.
        let mut kept: HashSet<usize> = ids.iter().copied().collect();
        loop {
            let owners: HashSet<u32> = kept.iter().filter_map(|id| number(list.get(*id)?)).collect();
            let belongs = |a: &Object| {
                let a = self.file.resolve(a);
                a.dict().is_some_and(|d| ["Parent", "IRT"].iter().any(|k| number(d.raw(k)).is_some_and(|n| owners.contains(&n))))
            };
            let more: Vec<usize> = (0..list.len()).filter(|id| !kept.contains(id) && belongs(&list[*id])).collect();
            if more.is_empty() {
                break;
            }
            kept.extend(more);
        }
        let mut annotations: Vec<Object> = list.into_iter().enumerate().filter(|(id, _)| kept.contains(id)).map(|(_, a)| a).collect();

        let mut base = self.with([]);
        if let Some(part) = &part {
            let others = part.items.list.iter().flat_map(|i| i.lines.iter().flat_map(|l| l.1.iter().copied()));
            let mut others: Vec<usize> = others.filter(|s| !part.steps.contains(s)).collect();
            others.sort();
            others.dedup();
            if !others.is_empty() {
                base = base.rework(page, part.items, &others, &Rework::Remove)?;
            }
        }
        let now = base.page(page)?;
        let num = now.num.ok_or_else(|| Error("this page is stored in a way that can't be edited".into()))?;
        let mut changes = vec![];
        if let Some(part) = part {
            let back = page_transform(now, 1.0).invert().ok_or_else(|| Error("the page has no size".into()))?;
            let [l, t, r, b] = part.rect;
            // A little more, for the edges of letters and lines.
            let mut corners = [(l - 1.0, t - 1.0), (r + 1.0, b + 1.0)].map(|(x, y)| tiny_skia::Point::from_xy(x, y));
            back.map_points(&mut corners);
            let [p, q] = corners;
            let area = [p.x.min(q.x), p.y.min(q.y), p.x.max(q.x), p.y.max(q.y)];
            let area = Object::Array(Arc::new(area.map(|v| Object::Real(v as f64)).to_vec()));
            let mut data = vec![];
            for stream in running::streams(&base.file, now) {
                if let Some(s) = base.file.resolve(&stream).stream() {
                    data.extend(base.file.decode(s));
                    data.push(b'\n');
                }
            }
            let name = |n: &str| Object::Name(n.into());
            let mut form = Dict::default();
            form.0.insert("Type".into(), name("XObject"));
            form.0.insert("Subtype".into(), name("Form"));
            form.0.insert("BBox".into(), area.clone());
            form.0.insert("Resources".into(), now.resources.clone());
            let form_num = base.file.fresh_number();
            changes.push((form_num, compressed(form, &data)));
            let mut looks = Dict::default();
            looks.0.insert("N".into(), Object::Ref(form_num, 0));
            let mut stamp = Dict::default();
            stamp.0.insert("Type".into(), name("Annot"));
            stamp.0.insert("Subtype".into(), name("Stamp"));
            stamp.0.insert("Rect".into(), area);
            stamp.0.insert("F".into(), Object::Int(4));
            stamp.0.insert("AP".into(), Object::Dict(looks.into()));
            let stamp_num = base.file.fresh_number();
            changes.push((stamp_num, Object::Dict(stamp.into())));
            annotations.insert(0, Object::Ref(stamp_num, 0));
        }
        let mut dict = (*now.dict).clone();
        for key in ["Contents", "Annots", "Resources", "Thumb", "Group", "AA"] {
            dict.0.remove(key);
        }
        dict.0.insert("Resources".into(), Object::Dict(Dict::default().into()));
        dict.0.insert("Annots".into(), Object::Array(annotations.into()));
        changes.push((num, Object::Dict(dict.into())));
        base.with(changes).only_pages(&[page])
    }

    /// A version with everything of what `copied` returned on a page, moved by `by`, and the ids that it has there.
    pub fn paste(&self, copied: &Document, page: usize, by: (f32, f32)) -> Result<(Document, Vec<usize>), Error> {
        // On a page of its own first, from where it is moved.
        let last = self.page_count();
        let mut new = self.insert_pages(copied, last)?;
        let (w, h) = self.page_size(page);
        let all = copied.annotations(0);
        let area = all.iter().map(|a| a.rect).reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]);
        let [l, t, r, b] = area.ok_or_else(|| Error("there is nothing to paste".into()))?;
        // All of it stays on the page, if it fits there.
        let on = |by: f32, from: f32, to: f32, side: f32| by.min(side - to).max(-from);
        let by = (on(by.0, l, r, w), on(by.1, t, b, h));
        let mut ids = vec![];
        for _ in 0..all.len() {
            let Some(next) = new.annotations(last).into_iter().next() else { break };
            let middle = match next.kind {
                Kind::Text | Kind::Picture | Kind::Figure(_) => next.shape.center,
                _ => ((next.rect[0] + next.rect[2]) / 2.0, (next.rect[1] + next.rect[3]) / 2.0),
            };
            let id;
            (new, id) = new.transfer(last, next.id, page, (middle.0 + by.0, middle.1 + by.1))?;
            ids.push(id);
        }
        Ok((new.delete_pages(&[last])?, ids))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::New;

    const FILE: &str = "%PDF-1.7\n1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj\n2 0 obj <</Type/Pages/Count 1/Kids[3 0 R]>> endobj\n\
        3 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 200 200]/Contents 4 0 R/Resources<<>>>> endobj\n\
        4 0 obj <</Length 58>> stream\n1 0 0 rg 20 150 30 30 re f 0 0 1 rg 120 20 30 30 re f     \nendstream endobj\ntrailer <</Root 1 0 R>>";

    fn color(d: &Document, page: usize, x: usize, y: usize) -> [u8; 3] {
        let p = d.render(page, 1.0).unwrap();
        let i = (y * p.width as usize + x) * 4;
        [p.rgba[i], p.rgba[i + 1], p.rgba[i + 2]]
    }

    #[test]
    fn things_go_to_another_document() {
        let old = Document::open(FILE.as_bytes().to_vec()).unwrap();
        let strokes = [vec![(60.0, 60.0), (90.0, 90.0)]];
        let (old, drawn) = old.annotate(0, New::Drawing { strokes: &strokes, width: 4.0, color: [0, 128, 0] }).unwrap();
        let (old, _) = old.annotate(0, New::Comment { at: (10.0, 100.0), text: "Not this", color: [9, 9, 9] }).unwrap();
        let items = old.items(0).unwrap();
        let red = items.list.iter().find(|i| i.rect[0] < 30.0).unwrap();
        let steps: Vec<usize> = red.lines.iter().flat_map(|l| l.1.clone()).collect();
        let copy = old.copied(0, &[drawn], Some(Part { items: &items, steps: &steps, rect: red.rect })).unwrap();
        assert_eq!((copy.page_count(), copy.annotations(0).len()), (1, 2));

        let blank = Document::blank(200.0, 200.0).unwrap();
        let (new, ids) = blank.paste(&copy, 0, (10.0, 10.0)).unwrap();
        let new = Document::open(new.save()).unwrap();
        assert_eq!((new.page_count(), ids.len(), new.annotations(0).len()), (1, 2, 2));
        assert_eq!(color(&new, 0, 45, 45), [255, 0, 0]);
        assert_eq!(color(&new, 0, 85, 85), [0, 128, 0]);
        // The blue one and the comment stay behind.
        assert_eq!(color(&new, 0, 145, 175), [255; 3]);
        // Never beside the page.
        let (far, ids) = blank.paste(&copy, 0, (900.0, 0.0)).unwrap();
        assert!(far.annotations(0).iter().filter(|a| ids.contains(&a.id)).all(|a| a.rect[2] <= 201.0));
        // The same document, and again.
        let (twice, _) = old.paste(&copy, 0, (20.0, 0.0)).unwrap();
        assert_eq!(twice.annotations(0).len(), 4);
    }
}
