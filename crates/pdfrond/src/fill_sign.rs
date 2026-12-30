//! What was added with "Fill & Sign" of Acrobat. It is a part of the page, but in forms within forms that say what they are for,
//! so that each text and signature can be told apart.
use crate::annotate::compressed;
use crate::content::{Items, write_matrix};
use crate::document::Page;
use crate::edit_text::splice;
use crate::object::{Dict, Object};
use crate::{Document, Error};
use std::collections::BTreeMap;
use std::fmt::Write;
use tiny_skia::Transform;

/// Something that was added, and how it is placed by what is around it.
type Part = (Transform, Object);

impl Document {
    /// Whether a form only holds what was added, rather than being one of them.
    fn is_holder(&self, form: &Dict) -> bool {
        let about = self.file.get(form, "ADBE_FillSign");
        let kind = about.dict().map(|d| self.file.get(d, "Subtype"));
        kind.is_some_and(|k| matches!(k.name(), Some("page" | "fields" | "excludedFields")))
    }

    /// The forms that a form draws. None if it draws anything else, which would be lost.
    fn held_parts(&self, page: usize, items: &Items, step: usize, resources: &Dict, around: Transform, depth: usize, out: &mut Vec<Part>) -> Option<()> {
        let drawn = items.steps.get(step)?;
        let all = self.file.get(resources, "XObject");
        let named = all.dict()?.raw(drawn.name.as_deref()?).clone();
        let object = self.file.resolve(&named);
        let form = object.stream()?;
        if !self.is_holder(&form.dict) {
            out.push((around, named));
            return Some(());
        }
        let inner = self.items_of_form(page, items, step, form, resources).ok().filter(|_| depth < 5)?;
        let own = self.numbers::<6>(&form.dict, "Matrix").map_or(Transform::identity(), |m| Transform::from_row(m[0], m[1], m[2], m[3], m[4], m[5]));
        let own_resources = self.file.get(&form.dict, "Resources");
        for (i, step) in inner.steps.iter().enumerate() {
            match step.op() {
                b"Do" => self.held_parts(page, &inner, i, own_resources.dict().unwrap_or(resources), around.pre_concat(own), depth + 1, out)?,
                // Everything in there sets these for itself.
                b"q" | b"Q" | b"BMC" | b"BDC" | b"EMC" | b"Tc" | b"Tw" | b"Ts" | b"Tz" | b"Tr" | b"TL" => {}
                _ => return None,
            }
        }
        Some(())
    }

    /// A version in which everything that was added to a page with "Fill & Sign" is drawn by the page itself, which looks the same.
    /// None if there is no such thing. Acrobat takes it for a part of the page from then on.
    pub fn fill_sign_apart(&self, page: usize) -> Option<Document> {
        self.file.get(self.file.get(&self.file.trailer, "Root").dict()?, "ADBE_FillSignInfo").dict()?;
        self.taken_apart(page).ok()?
    }

    fn taken_apart(&self, index: usize) -> Result<Option<Document>, Error> {
        let page: &Page = self.page(index)?;
        let Some(number) = page.num else { return Ok(None) };
        let mut resources = page.resources.dict().cloned().unwrap_or_default();
        let mut all = self.file.get(&resources, "XObject").dict().cloned().unwrap_or_default();
        let items = self.items(index)?;
        let mut new = BTreeMap::new();
        for (i, _) in items.steps.iter().enumerate().filter(|(_, s)| s.op() == b"Do") {
            let named = items.steps[i].name.as_deref().map(|n| self.file.get(&all, n));
            if !named.is_some_and(|o| o.stream().is_some_and(|s| self.is_holder(&s.dict))) {
                continue;
            }
            let mut parts = vec![];
            if self.held_parts(index, &items, i, &resources, Transform::identity(), 0, &mut parts).is_none() {
                continue;
            }
            let mut drawn = String::new();
            for (place, form) in parts {
                let name = (1..).map(|n| format!("PfF{n}")).find(|n| !all.has(n)).unwrap_or_default();
                let place = if place.is_identity() { String::new() } else { format!("{} cm ", write_matrix(place)) };
                let _ = write!(drawn, "\nq {place}/{name} Do Q");
                all.0.insert(name.as_str().into(), form);
            }
            new.insert(i, drawn.into_bytes());
        }
        if new.is_empty() {
            return Ok(None);
        }
        resources.0.insert("XObject".into(), Object::Dict(all.into()));
        let stream = self.file.fresh_number();
        let mut dict = (*page.dict).clone();
        dict.0.insert("Contents".into(), Object::Ref(stream, 0));
        dict.0.insert("Resources".into(), Object::Dict(resources.into()));
        Ok(Some(self.with([(stream, compressed(Dict::default(), &splice(&items, new))), (number, Object::Dict(dict.into()))])))
    }
}

#[cfg(test)]
mod tests {
    use crate::Document;

    fn page(extra: &str) -> Document {
        let form = |about: &str, more: &str, content: &str| {
            format!("<</Type/XObject/Subtype/Form/BBox[0 0 300 200]/ADBE_FillSign<</Type/FillSignData/Subtype/{about}>>{more}/Length {}>> stream\n{content}\nendstream", content.len())
        };
        let text = "/Resources<</Font<</F 9 0 R>>>>";
        let file = format!(
            "%PDF-1.7\n1 0 obj <</Type/Catalog/Pages 2 0 R/ADBE_FillSignInfo<</Version 100>>>> endobj 2 0 obj <</Type/Pages/Count 1/Kids[3 0 R]>> endobj\n\
             3 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 300 200]/Contents 4 0 R/Resources<</XObject<</Fm0 5 0 R>>>>>> endobj\n\
             4 0 obj <</Length 48>> stream\n0 0 10 10 re f /ADBE_FillSign BMC q /Fm0 Do Q EMC\nendstream endobj\n\
             5 0 obj {} endobj 6 0 obj {} endobj 7 0 obj {} endobj 8 0 obj {} endobj\n\
             9 0 obj <</Type/Font/Subtype/Type1/BaseFont/Helvetica>> endobj\ntrailer <</Root 1 0 R/Size 10>>",
            form("page", "/Resources<</XObject<</Fm0 6 0 R>>>>", "q 0 Tc /Fm0 Do Q"),
            form("fields", "/Matrix[1 0 0 1 20 0]/Resources<</XObject<</Fm0 7 0 R/Fm1 8 0 R>>>>", &format!("0 TL q /Fm0 Do Q q /Fm1 Do Q {extra}")),
            form("text", text, "BT /F 20 Tf 10 150 Td (One) Tj ET"),
            form("text", &format!("/Matrix[1 0 0 1 0 -80]{text}"), "BT /F 20 Tf 10 150 Td (Two) Tj ET"),
        );
        Document::open(file.replace("/Length 48", "/Length 49").into_bytes()).unwrap()
    }

    #[test]
    fn what_was_filled_in_comes_apart() {
        let document = page("");
        assert_eq!(document.items(0).unwrap().list.len(), 2, "all in one, and the box");
        let apart = document.fill_sign_apart(0).unwrap();
        assert_eq!(apart.items(0).unwrap().list.len(), 3);
        assert_eq!(apart.render(0, 2.0).unwrap().rgba, document.render(0, 2.0).unwrap().rgba);
        assert!(apart.fill_sign_apart(0).is_none(), "only once");
        let saved = Document::open(apart.save()).unwrap();
        assert_eq!(saved.render(0, 2.0).unwrap().rgba, document.render(0, 2.0).unwrap().rgba);
    }

    #[test]
    fn nothing_is_lost() {
        assert!(page("5 5 50 50 re f").fill_sign_apart(0).is_none());
    }
}
