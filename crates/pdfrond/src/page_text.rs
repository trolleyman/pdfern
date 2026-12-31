//! New text that is part of a page, rather than a text box on top of it.
use crate::object::{Dict, Object};
use crate::{Document, Error, Kind, interpret, running};
use std::collections::HashMap;
use std::sync::Arc;
use tiny_skia::Transform;

/// What the streams are marked with, so that the next text needs no more around it.
const TEXT: &str = "Text";

fn matrix(t: Transform) -> String {
    format!("{:.5} {:.5} {:.5} {:.5} {:.4} {:.4} cm", t.sx, t.ky, t.kx, t.sy, t.tx, t.ty)
}

impl Document {
    /// A version in which the page draws the text of a text box itself, and the box is gone. It looks the same, and `passage` finds it for
    /// changing it. None if it has letters that the usual fonts do not have: only their outlines could go on the page, which are no text.
    pub fn text_onto_page(&self, index: usize, id: usize) -> Result<Option<Document>, Error> {
        let file = &self.file;
        let page = self.page(index)?;
        let missing = || Error("this text box is not there any more".into());
        self.annotations(index).iter().find(|a| a.id == id && a.kind == Kind::Text).ok_or_else(missing)?;
        let list = file.get(&page.dict, "Annots").array().unwrap_or_default().to_vec();
        let a = list.get(id).map(|a| file.resolve(a)).and_then(|a| a.dict().cloned()).ok_or_else(missing)?;
        let (form, place) = interpret::look(file, &a).ok_or_else(missing)?;
        let num = page.num.ok_or_else(|| Error("a page is stored in a way that can't be edited".into()))?;
        let data = file.decode(&form);
        let mut drawn = false;
        running::operators(&data, |op, _, _, _| drawn |= matches!(op, b"f" | b"f*" | b"S" | b"B" | b"Do"));
        if drawn {
            return Ok(None);
        }

        let mut changes = vec![];
        let mut add = |object: Object| {
            let num = file.fresh_number();
            changes.push((num, object));
            Object::Ref(num, 0)
        };
        // Its fonts and the like get names that the page does not have yet, unless it has the same ones.
        let own = file.get(&form.dict, "Resources").dict().cloned().unwrap_or_default();
        let mut resources = page.resources.dict().cloned().unwrap_or_default();
        let mut names: HashMap<String, String> = HashMap::new();
        for kind in ["Font", "ExtGState"] {
            let Some(from) = file.get(&own, kind).dict().cloned() else { continue };
            let mut all = file.get(&resources, kind).dict().cloned().unwrap_or_default();
            for (name, value) in &from.0 {
                let wanted = file.resolve(value);
                let same = all.0.iter().find(|(_, v)| format!("{:?}", file.resolve(v)) == format!("{wanted:?}")).map(|(n, _)| n.to_string());
                let new = same.unwrap_or_else(|| {
                    let new = (1..).map(|i| format!("Added{i}")).find(|n| !all.has(n)).unwrap_or_default();
                    all.0.insert(new.as_str().into(), value.clone());
                    new
                });
                names.insert(format!("/{name}"), format!("/{new}"));
            }
            resources.0.insert(kind.into(), Object::Dict(Arc::new(all)));
        }
        // The text is written as numbers, so a slash only starts a name.
        let content = String::from_utf8_lossy(&data);
        let content: String = content
            .split_inclusive([' ', '\n'])
            .map(|part| {
                let word = part.trim_end();
                names.get(word).map_or(part.to_string(), |new| new.clone() + &part[word.len()..])
            })
            .collect();
        let turned = file.numbers(form.dict.raw("Matrix"));
        let turned = if let [a, b, c, d, e, f] = turned[..] { Transform::from_row(a as f32, b as f32, c as f32, d as f32, e as f32, f as f32) } else { Transform::identity() };
        let content = format!("\nq {}\n{}\n{content}\nQ\n", matrix(place), matrix(turned));

        let mut streams = running::streams(file, page);
        let kind = |o: Option<&Object>| o.and_then(|o| running::layer(file, o));
        let is_wrapped = kind(streams.first()).as_deref() == Some("Open") && matches!(kind(streams.last()).as_deref(), Some("Close" | TEXT));
        if !is_wrapped {
            running::wrap(file, &mut streams, &mut add);
        }
        streams.push(add(running::layer_stream(TEXT, &content)));
        let mut dict: Dict = (*page.dict).clone();
        dict.0.insert("Contents".into(), Object::Array(streams.into()));
        dict.0.insert("Resources".into(), Object::Dict(Arc::new(resources)));
        changes.push((num, Object::Dict(dict.into())));
        self.with(changes).remove_several(index, &[id]).map(Some)
    }
}

#[cfg(test)]
mod tests {
    use crate::{Document, Face, New, Shape};

    fn with_text(document: &Document, top: f32, text: &str, angle: f32, faces: &[(usize, Face)]) -> (Document, usize) {
        let shape = Shape { angle, ..Shape::new([20.0, top, 150.0, top + 20.0]) };
        document.annotate(0, New::Text { shape, text, faces, size: 10.0, color: [31, 95, 191], grows: false }).unwrap()
    }

    #[test]
    fn it_looks_the_same_and_can_be_typed_in() {
        let bold = [(4, Face { bold: true, ..Face::default() }), (8, Face::default())];
        for (turns, angle) in [(0, 0.0), (0, 30.0), (1, 0.0), (2, 0.0)] {
            let blank = Document::blank(200.0, 200.0).unwrap().rotate_page(0, turns).unwrap();
            let (boxed, id) = with_text(&blank, 30.0, "one two three", angle, &bold);
            let page = boxed.text_onto_page(0, id).unwrap().unwrap();
            assert!(page.annotations(0).is_empty());
            let looks = |d: &Document| d.render(0, 2.0).unwrap().rgba;
            let far = looks(&boxed).iter().zip(looks(&page)).filter(|(a, b)| a.abs_diff(*b) > 40).count();
            assert!(far < 40, "{far} at {turns} and {angle}");
            let page = Document::open(page.save()).unwrap();
            let text = page.page_text(0);
            assert_eq!(text.slice(0..text.len()).trim(), "one two three");
            let items = std::sync::Arc::new(page.items(0).unwrap());
            let at = Shape { angle, ..Shape::new([20.0, 30.0, 150.0, 50.0]) }.to_page((-60.0, 0.0));
            let mut passage = page.passage(0, &items, at).unwrap().expect("text there");
            assert!(!passage.is_in_form());
            passage.retype(&page, "one two threes", 14);
            let typed = passage.written(&page).unwrap().page_text(0);
            assert_eq!(typed.slice(0..typed.len()).trim(), "one two threes");
        }
    }

    #[test]
    fn several_share_what_they_need() {
        let mut page = Document::blank(200.0, 200.0).unwrap();
        for (i, text) in ["first", "second", "third"].into_iter().enumerate() {
            let (boxed, id) = with_text(&page, 20.0 + 50.0 * i as f32, text, 0.0, &[]);
            page = boxed.text_onto_page(0, id).unwrap().unwrap();
        }
        let file = &page.file;
        let one = page.page(0).unwrap();
        assert_eq!(file.get(one.resources.dict().unwrap(), "Font").dict().unwrap().0.len(), 1);
        // The start and end of what was there, and the three.
        assert_eq!(crate::running::streams(file, one).len(), 5);
        let text = page.page_text(0);
        assert_eq!(text.slice(0..text.len()).split_whitespace().collect::<Vec<_>>(), ["first", "second", "third"]);
    }
}
