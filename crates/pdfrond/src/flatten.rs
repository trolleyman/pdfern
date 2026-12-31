//! Makes what was added to pages, and what forms are filled in with, a part of the pages themselves.
use crate::annotate::compressed;
use crate::object::{Dict, Object, Stream};
use crate::{Document, Error, Kind, interpret, running};
use std::collections::HashSet;
use std::fmt::Write;
use std::sync::Arc;

pub struct Flattened {
    pub document: Document,
    /// How many things are part of the pages now.
    pub count: usize,
    /// How many comments on highlights and the like are gone, as a page has no place for them.
    pub lost: usize,
}

/// What becomes part of the page. Notes stay, as only their icon could, and so do links and attached files.
const KINDS: [&str; 14] = [
    "Highlight", "Underline", "Squiggly", "StrikeOut", "FreeText", "Ink", "Stamp", "Square", "Circle", "Line", "Polygon", "PolyLine", "Caret", "Widget",
];

impl Document {
    /// None if there is nothing to flatten.
    pub fn flatten(&self) -> Result<Option<Flattened>, Error> {
        if !self.signatures().is_empty() {
            return Err(Error("the document is signed with a certificate, and the signature would no longer be valid".into()));
        }
        let (mut version, mut count, mut lost) = (self.with([]), 0, 0);
        for index in 0..self.page_count() {
            // With a look for the fields that have none yet.
            if let Some(complete) = version.completed(index) {
                version = complete.with([]);
            }
            if let Some((new, more, gone)) = version.flatten_page(index, None)? {
                (version, count, lost) = (new, count + more, lost + gone);
            }
        }
        if count == 0 {
            return Ok(None);
        }
        let mut document = version.change_root(|_, root| {
            // The makers of some forms allow Adobe Reader more with them, as long as nobody changes the file.
            let had = [root.0.remove("AcroForm"), root.0.remove("Perms")];
            had.iter().any(Option::is_some).then(Vec::new)
        });
        // What was in the fields must not stay in the file.
        document.file.anew = true;
        Ok(Some(Flattened { document, count, lost }))
    }

    /// With `only`, just these of its annotations.
    pub(crate) fn flatten_page(&self, index: usize, only: Option<&[usize]>) -> Result<Option<(Document, usize, usize)>, Error> {
        let file = &self.file;
        let page = self.page(index)?;
        let list = file.get(&page.dict, "Annots").array().unwrap_or_default().to_vec();
        let number = |o: &Object| if let Object::Ref(num, _) = o { Some(*num) } else { None };
        let kind = |d: &Dict| file.get(d, "Subtype").name().map(str::to_string).unwrap_or_default();
        let hidden = |d: &Dict| file.get(d, "F").int().unwrap_or(0) & (1 << 1 | 1 << 5) != 0;
        let goes = |d: &Dict| {
            let kind = kind(d);
            KINDS.contains(&kind.as_str()) && (kind == "Widget" || !hidden(d))
        };
        let dicts: Vec<Dict> = list.iter().map(|a| file.resolve(a).dict().cloned().unwrap_or_default()).collect();
        let mut leaving: HashSet<usize> = (0..list.len()).filter(|i| goes(&dicts[*i]) && only.is_none_or(|o| o.contains(i))).collect();
        if leaving.is_empty() {
            return Ok(None);
        }
        let num = page.num.ok_or_else(|| Error("a page is stored in a way that can't be edited".into()))?;
        let mut changes = vec![];
        let mut add = |object: Object| {
            let num = file.fresh_number();
            changes.push((num, object));
            Object::Ref(num, 0)
        };
        let mut resources = page.resources.dict().cloned().unwrap_or_default();
        let mut objects = file.get(&resources, "XObject").dict().cloned().unwrap_or_default();
        let mut names = (1..).map(|i| format!("Flat{i}")).filter(|n| page.resources.dict().is_none_or(|r| !file.get(r, "XObject").dict().is_some_and(|o| o.has(n))));
        let mut content = String::new();
        let mut count = 0;
        for a in (0..list.len()).filter(|i| leaving.contains(i)).map(|i| &dicts[i]) {
            let Some((look, place)) = interpret::look(file, a).filter(|_| !hidden(a)) else { continue };
            let mut form = Stream { dict: look.dict.clone(), data: look.data.clone() };
            form.dict.0.insert("Type".into(), Object::Name("XObject".into()));
            form.dict.0.insert("Subtype".into(), Object::Name("Form".into()));
            if a.has("OC") {
                form.dict.0.insert("OC".into(), a.raw("OC").clone());
            }
            let Some(name) = names.next() else { break };
            objects.0.insert(name.as_str().into(), add(Object::Stream(form.into())));
            let t = place;
            let _ = writeln!(content, "q {:.5} {:.5} {:.5} {:.5} {:.4} {:.4} cm /{name} Do Q", t.sx, t.ky, t.kx, t.sy, t.tx, t.ty);
            count += 1;
        }
        // Answers and windows of what goes have nothing to belong to.
        loop {
            let gone: HashSet<u32> = leaving.iter().filter_map(|i| number(&list[*i])).collect();
            let belongs = |d: &Dict| ["Parent", "IRT"].iter().any(|k| number(d.raw(k)).is_some_and(|n| gone.contains(&n)));
            let more: Vec<usize> = (0..list.len()).filter(|i| !leaving.contains(i) && belongs(&dicts[*i])).collect();
            if more.is_empty() {
                break;
            }
            leaving.extend(more);
        }
        let shown = self.annotations(index);
        let lost = shown.iter().filter(|a| leaving.contains(&a.id) && a.kind != Kind::Text && !a.text.trim().is_empty()).count();

        let mut dict = (*page.dict).clone();
        if !content.is_empty() {
            let mut streams = running::streams(file, page);
            running::wrap(file, &mut streams, &mut add);
            streams.push(add(compressed(Dict::default(), content.as_bytes())));
            resources.0.insert("XObject".into(), Object::Dict(objects.into()));
            dict.0.insert("Contents".into(), Object::Array(streams.into()));
            dict.0.insert("Resources".into(), Object::Dict(Arc::new(resources)));
        }
        let left: Vec<Object> = list.iter().enumerate().filter(|(i, _)| !leaving.contains(i)).map(|(_, a)| a.clone()).collect();
        if left.is_empty() {
            dict.0.remove("Annots");
        } else {
            dict.0.insert("Annots".into(), Object::Array(left.into()));
        }
        changes.push((num, Object::Dict(dict.into())));
        // Other parts of the file can still refer to them, such as what it says about its structure.
        changes.extend(leaving.iter().filter_map(|i| number(&list[*i])).map(|num| (num, Object::Null)));
        Ok(Some((self.with(changes), count, lost)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Fill, New};

    /// How much two versions of a page differ, in shares of its pixels.
    fn differs(a: &Document, b: &Document, page: usize) -> f32 {
        let [a, b] = [a, b].map(|d| d.render(page, 1.0).unwrap().rgba);
        let far = a.chunks(4).zip(b.chunks(4)).filter(|(a, b)| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > 40)).count();
        far as f32 / (a.len() / 4) as f32
    }

    #[test]
    fn pages_look_the_same() {
        let file = "%PDF-1.7\n1 0 obj <</Type/Catalog/Pages 2 0 R/AcroForm<</Fields[5 0 R]/NeedAppearances true>>>> endobj\n\
            2 0 obj <</Type/Pages/Count 1/Kids[3 0 R]>> endobj\n3 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 200 100]/Rotate 90/Contents 4 0 R/Annots[5 0 R \
            6 0 R]>> endobj\n4 0 obj <</Length 34>> stream\n.5 0 0 .5 9 9 cm 0 0 30 30 re f Q \nendstream endobj\n5 0 obj <</Type/Annot/Subtype/Widget/FT/Tx/T(Name)\
            /Rect[20 20 120 40]/DA(/Helv 12 Tf 0 g)>> endobj\n6 0 obj <</Type/Annot/Subtype/Link/Rect[1 1 9 9]>> endobj\ntrailer <</Root 1 0 R>>";
        let old = Document::open(file.as_bytes().to_vec()).unwrap();
        assert!(old.file.get(&old.file.trailer, "Root").dict().unwrap().has("AcroForm"));
        let filled = old.fill(0, 0, Fill::Text("Robin")).unwrap();
        let strokes = [vec![(10.0, 10.0), (60.0, 150.0)]];
        let (drawn, id) = filled.annotate(0, New::Drawing { strokes: &strokes, width: 6.0, color: [200, 0, 0] }).unwrap();
        let drawn = drawn.change_annotation(0, id, crate::Change::Opacity(0.5)).unwrap();
        let (noted, _) = drawn.annotate(0, New::Comment { at: (50.0, 50.0), text: "Stays", color: [0, 0, 200] }).unwrap();
        let flat = noted.flatten().unwrap().unwrap();
        assert_eq!((flat.count, flat.lost), (2, 0));
        let new = Document::open(flat.document.save()).unwrap();
        assert!(differs(&noted, &new, 0) < 0.002, "{}", differs(&noted, &new, 0));
        assert!(new.form_fields(0).is_empty() && new.page_text(0).slice(0..new.page_text(0).len()).contains("Robin"));
        assert!(new.annotations(0).iter().all(|a| a.kind == Kind::Comment) && new.annotations(0).len() == 1);
        assert!(!new.file.get(&new.file.trailer, "Root").dict().unwrap().has("AcroForm"));
        assert!(new.flatten().unwrap().is_none());
    }
}
