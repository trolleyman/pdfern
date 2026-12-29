//! Adding, changing and removing links.
use super::{Edit, dict, name, numbers};
use super::{bounds, corners};
use crate::object::{Dict, Object};
use crate::{Document, Error, Link, Target};

fn missing() -> Error {
    Error("it is not there any more".into())
}

/// Whether the second of two parts goes on with the text of the first on the next line.
fn goes_on(a: &Link, b: &Link) -> bool {
    let ([l, t, _, end], next) = (a.rect, b.rect);
    let high = (end - t).max(1.0);
    next[1] > t + 0.5 * high && next[1] < end + high && next[0] < l - 1.0
}

impl Edit<'_> {
    /// What makes an annotation lead somewhere, as an object of its own that several can share.
    fn link_target(&mut self, target: &Target) -> Result<(&'static str, Object), Error> {
        Ok(match target {
            Target::Address(address) => {
                let action = dict([("Type", name("Action")), ("S", name("URI")), ("URI", Object::Str(address.as_bytes().into()))]);
                ("A", self.add(Object::Dict(action.into())))
            }
            Target::Page(page, height) => {
                let place = self.document.destination(*page, height.unwrap_or(0.0))?;
                ("Dest", self.add(place))
            }
        })
    }
}

impl Document {
    /// The ids of all parts of a link, which can have one for each line of its text.
    fn link_parts(&self, page: usize, id: usize) -> Result<Vec<usize>, Error> {
        let links = self.links(page);
        let at = links.iter().position(|l| l.id == id).ok_or_else(missing)?;
        let list = Edit::new(self, page)?.annotations;
        let shared = |link: &Link| -> Option<u32> {
            let object = self.file.resolve(list.get(link.id)?);
            let dict = object.dict()?;
            let number = |key: &str| if let Object::Ref(num, _) = dict.raw(key) { Some(*num) } else { None };
            number("A").or(number("Dest"))
        };
        let one = |a: &Link, b: &Link| a.target == b.target && (shared(a).is_some() && shared(a) == shared(b) || goes_on(a, b));
        let (mut first, mut last) = (at, at);
        while first > 0 && one(&links[first - 1], &links[first]) {
            first -= 1;
        }
        while last + 1 < links.len() && one(&links[last], &links[last + 1]) {
            last += 1;
        }
        // Some files have the same link twice in the same place.
        let parts = &links[first..=last];
        let is_part = |l: &&Link| l.target == parts[0].target && parts.iter().any(|p| p.rect == l.rect);
        Ok(links.iter().filter(is_part).map(|l| l.id).collect())
    }

    /// The link with an id and the areas of all of its parts.
    pub fn whole_link(&self, page: usize, id: usize) -> Result<(Target, Vec<[f32; 4]>), Error> {
        let parts = self.link_parts(page, id)?;
        let links: Vec<Link> = self.links(page).into_iter().filter(|l| parts.contains(&l.id)).collect();
        Ok((links.first().ok_or_else(missing)?.target.clone(), links.iter().map(|l| l.rect).collect()))
    }

    /// A version with a link on some areas of a page, such as the lines of its text. It has no border.
    pub fn add_link(&self, page: usize, areas: &[[f32; 4]], target: &Target) -> Result<Document, Error> {
        let mut edit = Edit::new(self, page)?;
        if areas.is_empty() {
            return Err(Error("there is no area for it".into()));
        }
        let (key, to) = edit.link_target(target)?;
        for area in areas {
            let rect = bounds(corners(*area).map(|p| edit.to_page(p)));
            let link = dict([
                ("Type", name("Annot")),
                ("Subtype", name("Link")),
                ("Rect", numbers(rect)),
                // Without this, the standard asks for a black line around it.
                ("Border", Object::Array(vec![Object::Int(0); 3].into())),
                // Printed, which PDF/A wants of every annotation.
                ("F", Object::Int(4)),
                (key, to.clone()),
            ]);
            edit.put(None, link);
        }
        Ok(edit.done())
    }

    /// A version in which a link leads elsewhere. It looks as before.
    pub fn change_link(&self, page: usize, id: usize, target: &Target) -> Result<Document, Error> {
        let parts = self.link_parts(page, id)?;
        let mut edit = Edit::new(self, page)?;
        let (key, to) = edit.link_target(target)?;
        for id in parts {
            let object = self.file.resolve(&edit.annotations[id]);
            let mut link: Dict = object.dict().cloned().ok_or_else(missing)?;
            // The last one is an address that some programs prefer.
            for old in ["A", "Dest", "PA"] {
                link.0.remove(old);
            }
            link.0.insert(key.into(), to.clone());
            edit.put(Some(id), link);
        }
        Ok(edit.done())
    }

    pub fn remove_link(&self, page: usize, id: usize) -> Result<Document, Error> {
        self.remove_several(page, &self.link_parts(page, id)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blank(rotate: i32) -> Document {
        let one = Document::blank(400.0, 600.0).unwrap();
        let two = one.insert_pages(&one, 1).unwrap().insert_pages(&one, 2).unwrap();
        two.rotate_pages(&[0, 1], rotate).unwrap()
    }

    fn near(a: [f32; 4], b: [f32; 4]) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.01)
    }

    #[test]
    fn links_can_change() {
        let address = |text: &str| Target::Address(text.into());
        for turns in 0..4 {
            let areas = [[50.0, 100.0, 300.0, 112.0], [50.0, 114.0, 200.0, 126.0]];
            let one = blank(turns).add_link(0, &areas, &address("https://example.com/(a)")).unwrap();
            let one = one.add_link(0, &[[50.0, 200.0, 90.0, 212.0]], &Target::Page(1, Some(70.0))).unwrap();
            for one in [Document::open(one.save()).unwrap(), {
                let locked = one.with_password("secret").unwrap().save();
                Document::open_with_password(locked, "secret").unwrap()
            }] {
                let links = one.links(0);
                assert_eq!(links.len(), 3);
                assert!(near(links[0].rect, areas[0]) && near(links[1].rect, areas[1]), "{links:?}");
                assert_eq!((&links[0].target, &links[2].target), (&address("https://example.com/(a)"), &Target::Page(1, Some(70.0))));
                let (_, parts) = one.whole_link(0, links[1].id).unwrap();
                assert_eq!(parts.len(), 2);
                // It leads to the same page after that has moved or grown.
                let moved = one.move_pages(&[1], 3).unwrap();
                assert_eq!(moved.links(0)[2].target, Target::Page(2, Some(70.0)));
                // Both lines change, and nothing else.
                let changed = one.change_link(0, links[1].id, &Target::Page(2, None)).unwrap();
                let changed = one.reopen(changed.save()).unwrap().links(0);
                assert!(changed[..2].iter().all(|l| l.target == Target::Page(2, Some(0.0))));
                assert_eq!(changed[2], links[2]);
                let less = one.remove_link(0, links[0].id).unwrap().links(0);
                assert_eq!(less.len(), 1);
                assert_eq!(less[0].target, links[2].target);
                assert!(one.annotations(0).is_empty());
            }
        }
    }

    #[test]
    fn links_are_invisible() {
        let old = blank(0);
        let new = old.add_link(0, &[[50.0, 100.0, 300.0, 112.0]], &Target::Address("https://example.com".into())).unwrap();
        assert!(old.render(0, 1.0).unwrap().rgba == new.render(0, 1.0).unwrap().rgba);
    }

    #[test]
    fn lines_of_a_link_by_others() {
        let link = |rect: &str, to: &str| format!("<</Subtype/Link/Rect[{rect}]/C[1 0 0]/A<</S/URI/URI(https://{to}.com)>>>>");
        let places = [("200 700 300 712", "a"), ("50 686 120 698", "a"), ("50 600 90 612", "b"), ("50 586 90 598", "b")];
        let list = places.map(|(rect, to)| link(rect, to)).concat();
        let file = format!(
            "%PDF-1.4\n1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj\n\
             2 0 obj <</Type/Pages/Kids[3 0 R]/Count 1/MediaBox[0 0 400 800]>> endobj\n\
             3 0 obj <</Type/Page/Parent 2 0 R/Annots[{list}]>> endobj\ntrailer <</Root 1 0 R>>"
        );
        let document = Document::open(file.into()).unwrap();
        assert_eq!(document.link_parts(0, 1).unwrap(), [0, 1], "text that goes on");
        assert_eq!(document.link_parts(0, 2).unwrap(), [2], "a list of links");
        let new = document.change_link(0, 0, &Target::Address("https://c.com".into())).unwrap();
        assert!(new.dump_page(0).matches("https").count() <= 2);
        assert_eq!(new.links(0)[2..], document.links(0)[2..]);
    }
}
