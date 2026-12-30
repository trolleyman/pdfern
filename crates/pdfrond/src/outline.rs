//! Changing bookmarks. Only what changes about them is written, so that the rest stays, such as colours and unknown actions.
use crate::annotate::{apply, dict, name, string};
use crate::links::{Bookmark, MAX_BOOKMARKS, MAX_DEPTH};
use crate::object::{Dict, Object};
use crate::{Document, Error, page_transform};
use std::collections::{BTreeMap, HashMap};

/// Where a bookmark goes: inside another one or on the outermost level, and before which one there, or at the end.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct BookmarkPlace {
    pub inside: Option<u32>,
    pub before: Option<u32>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct NewBookmark {
    pub title: String,
    /// How deep it is below the first of several. Each can only be one deeper than the one before.
    pub depth: usize,
    pub page: usize,
    /// In points from the top of the displayed page.
    pub height: f32,
}

/// With more new ones than this, those inside others are not shown at first.
const MOST_OPEN: usize = 40;

fn missing() -> Error {
    Error("it is not there any more".into())
}

/// The tree of bookmarks while it changes.
struct Outline<'a> {
    document: &'a Document,
    root: u32,
    parents: HashMap<u32, u32>,
    kids: HashMap<u32, Vec<u32>>,
    changes: BTreeMap<u32, Object>,
}

impl<'a> Outline<'a> {
    fn new(document: &'a Document) -> Result<Outline<'a>, Error> {
        let file = &document.file;
        let found = document.bookmarks();
        if found.len() >= MAX_BOOKMARKS {
            return Err(Error("there are too many".into()));
        }
        if file.next_number() > i32::MAX as u32 - 1000 {
            return Err(Error("the file has no numbers left for new objects".into()));
        }
        let damaged = || Error("the file is damaged".into());
        let Object::Ref(catalog, _) = *file.trailer.raw("Root") else { return Err(damaged()) };
        let mut entries = file.object(catalog).dict().cloned().ok_or_else(damaged)?;
        let mut changes = BTreeMap::new();
        let old = entries.raw("Outlines").clone();
        let known = if let Object::Ref(num, _) = old { file.object(num).dict().map(|_| num) } else { None };
        let root = known.unwrap_or_else(|| {
            let num = file.fresh_number();
            let outlines = old.dict().cloned().unwrap_or_else(|| dict([("Type", name("Outlines"))]));
            entries.0.insert("Outlines".into(), Object::Ref(num, 0));
            changes.extend([(num, Object::Dict(outlines.into())), (catalog, Object::Dict(entries.into()))]);
            num
        });
        let (mut parents, mut kids) = (HashMap::new(), HashMap::<u32, Vec<u32>>::new());
        let mut above: Vec<u32> = vec![];
        for Bookmark { id, depth, .. } in found {
            above.truncate(depth);
            let parent = above.last().copied().unwrap_or(root);
            parents.insert(id, parent);
            kids.entry(parent).or_default().push(id);
            above.push(id);
        }
        let mut outline = Outline { document, root, parents, kids, changes };
        if known.is_none() {
            outline.link(root);
        }
        Ok(outline)
    }

    fn dict(&self, num: u32) -> Dict {
        let object = self.changes.get(&num).cloned().unwrap_or_else(|| self.document.file.object(num));
        object.dict().cloned().unwrap_or_default()
    }

    fn set(&mut self, num: u32, new: Dict) {
        self.changes.insert(num, Object::Dict(new.into()));
    }

    /// Lets entries of a bookmark refer to others, or removes them.
    fn refer(&mut self, num: u32, entries: &[(&str, Option<u32>)]) {
        let mut dict = self.dict(num);
        let is_so = |(key, to): &(&str, Option<u32>)| match (dict.raw(key), to) {
            (Object::Ref(now, _), Some(to)) => now == to,
            (_, None) => !dict.has(key),
            _ => false,
        };
        if entries.iter().all(is_so) {
            return;
        }
        for (key, to) in entries {
            match to {
                Some(to) => dict.0.insert((*key).into(), Object::Ref(*to, self.document.file.generation(*to))),
                None => dict.0.remove(*key),
            };
        }
        self.set(num, dict);
    }

    /// Writes the order of those inside one.
    fn link(&mut self, parent: u32) {
        let kids = self.kids.get(&parent).cloned().unwrap_or_default();
        for (i, num) in kids.iter().enumerate() {
            let before = i.checked_sub(1).map(|i| kids[i]);
            self.refer(*num, &[("Parent", Some(parent)), ("Prev", before), ("Next", kids.get(i + 1).copied())]);
        }
        self.refer(parent, &[("First", kids.first().copied()), ("Last", kids.last().copied())]);
    }

    /// Writes how many show below one. The number is negative if they are folded away.
    fn count(&mut self, num: u32, open: bool) {
        let shown = |kid: &u32| 1 + self.document.file.get(&self.dict(*kid), "Count").int().unwrap_or(0).max(0);
        let count: i64 = self.kids.get(&num).into_iter().flatten().map(shown).sum();
        let mut dict = self.dict(num);
        if self.document.file.get(&dict, "Count").int().unwrap_or(0) == if open { count } else { -count } {
            return;
        }
        match count {
            0 => dict.0.remove("Count"),
            _ => dict.0.insert("Count".into(), Object::Int(if open { count } else { -count })),
        };
        self.set(num, dict);
    }

    /// Writes what changed inside one, and the numbers of those above it. One that had nothing inside before opens.
    fn update(&mut self, parent: u32) {
        let had_some = self.dict(parent).has("First");
        self.link(parent);
        let mut now = parent;
        loop {
            let was_open = self.document.file.get(&self.dict(now), "Count").int().unwrap_or(0) > 0;
            self.count(now, was_open || now == self.root || now == parent && !had_some);
            match self.parents.get(&now) {
                Some(above) => now = *above,
                None => break,
            }
        }
    }

    /// How many are above one, and itself. 0 for the root.
    fn depth(&self, mut num: u32) -> usize {
        let mut depth = 0;
        while let Some(above) = self.parents.get(&num) {
            (num, depth) = (*above, depth + 1);
        }
        depth
    }

    /// How many levels a bookmark has, with those inside.
    fn levels(&self, num: u32) -> usize {
        1 + self.kids.get(&num).into_iter().flatten().map(|k| self.levels(*k)).max().unwrap_or(0)
    }

    /// The number of the one that is to have some more inside, and where they go there.
    fn resolve(&self, place: BookmarkPlace, levels: usize) -> Result<(u32, usize), Error> {
        let parent = place.inside.unwrap_or(self.root);
        if parent != self.root && !self.parents.contains_key(&parent) {
            return Err(missing());
        }
        if self.depth(parent) + levels > MAX_DEPTH {
            return Err(Error("they would be nested too deeply".into()));
        }
        let kids = self.kids.get(&parent).map(Vec::as_slice).unwrap_or_default();
        let at = match place.before {
            Some(before) => kids.iter().position(|k| *k == before).ok_or_else(missing)?,
            None => kids.len(),
        };
        Ok((parent, at))
    }

    fn take_out(&mut self, num: u32) -> Result<u32, Error> {
        let parent = self.parents.remove(&num).ok_or_else(missing)?;
        self.kids.entry(parent).or_default().retain(|k| *k != num);
        Ok(parent)
    }

    fn done(self) -> Document {
        self.document.with(self.changes)
    }
}

impl Document {
    /// What leads to a height on a page, in points from the top as it is displayed. The zoom stays.
    pub(crate) fn destination(&self, page: usize, height: f32) -> Result<Object, Error> {
        let page = self.page(page)?;
        let num = page.num.ok_or_else(|| Error("the page is stored in a way that nothing can lead to it".into()))?;
        let (x, y) = apply(page_transform(page, 1.0).invert().unwrap_or_default(), (0.0, height.max(0.0)));
        let number = |v: f32| Object::Real((v as f64 * 1000.0).round() / 1000.0);
        let page = Object::Ref(num, self.file.generation(num));
        Ok(Object::Array(vec![page, name("XYZ"), number(x), number(y), Object::Null].into()))
    }

    /// A version with one more bookmark, and its id.
    pub fn add_bookmark(&self, new: NewBookmark, place: BookmarkPlace) -> Result<(Document, u32), Error> {
        let (document, ids) = self.add_bookmarks(&[NewBookmark { depth: 0, ..new }], place)?;
        Ok((document, ids[0]))
    }

    /// A version with several more, which can be inside each other, and their ids.
    pub fn add_bookmarks(&self, new: &[NewBookmark], place: BookmarkPlace) -> Result<(Document, Vec<u32>), Error> {
        let mut outline = Outline::new(self)?;
        let deepest = new.iter().map(|n| n.depth + 1).max().ok_or(Error("there are none".into()))?;
        let (parent, mut at) = outline.resolve(place, deepest)?;
        let (mut above, mut ids): (Vec<u32>, Vec<u32>) = (vec![], vec![]);
        for one in new {
            let num = self.file.fresh_number();
            outline.set(num, dict([("Title", string(&one.title)), ("Dest", self.destination(one.page, one.height)?)]));
            above.truncate(one.depth);
            match above.last() {
                Some(own) => outline.kids.entry(*own).or_default().push(num),
                None => {
                    outline.kids.entry(parent).or_default().insert(at, num);
                    at += 1;
                }
            }
            outline.parents.insert(num, above.last().copied().unwrap_or(parent));
            above.push(num);
            ids.push(num);
        }
        // The innermost first, as the others count them.
        for num in ids.iter().rev().filter(|_| ids.len() > 1) {
            outline.link(*num);
            outline.count(*num, ids.len() <= MOST_OPEN);
        }
        outline.update(parent);
        Ok((outline.done(), ids))
    }

    /// A version without a bookmark and those inside it.
    pub fn remove_bookmark(&self, id: u32) -> Result<Document, Error> {
        let mut outline = Outline::new(self)?;
        let parent = outline.take_out(id)?;
        outline.update(parent);
        Ok(outline.done())
    }

    /// The same for several, none of which is inside another.
    pub fn remove_bookmarks(&self, ids: &[u32]) -> Result<Document, Error> {
        let mut outline = Outline::new(self)?;
        for id in ids {
            let parent = outline.take_out(*id)?;
            outline.update(parent);
        }
        Ok(outline.done())
    }

    /// A version in which a bookmark is elsewhere, with those inside it.
    pub fn move_bookmark(&self, id: u32, place: BookmarkPlace) -> Result<Document, Error> {
        let mut outline = Outline::new(self)?;
        let mut above = place.inside;
        while let Some(num) = above {
            if num == id {
                return Err(Error("it can not be inside itself".into()));
            }
            above = outline.parents.get(&num).copied();
        }
        let levels = outline.levels(id);
        let from = outline.take_out(id)?;
        let (to, at) = outline.resolve(place, levels)?;
        outline.kids.entry(to).or_default().insert(at, id);
        outline.parents.insert(id, to);
        if from != to {
            outline.update(from);
        }
        outline.update(to);
        Ok(outline.done())
    }

    fn change_bookmark(&self, id: u32, change: impl FnOnce(&mut Dict)) -> Result<Document, Error> {
        if !self.bookmarks().iter().any(|b| b.id == id) {
            return Err(missing());
        }
        let mut new = self.file.object(id).dict().cloned().ok_or_else(missing)?;
        change(&mut new);
        Ok(self.with([(id, Object::Dict(new.into()))]))
    }

    pub fn rename_bookmark(&self, id: u32, title: &str) -> Result<Document, Error> {
        self.change_bookmark(id, |b| drop(b.0.insert("Title".into(), string(title))))
    }

    /// A version in which a bookmark leads to a height on a page.
    pub fn retarget_bookmark(&self, id: u32, page: usize, height: f32) -> Result<Document, Error> {
        let to = self.destination(page, height)?;
        self.change_bookmark(id, |b| {
            // Other ways to say where it leads, which would contradict this one.
            b.0.remove("A");
            b.0.remove("SE");
            b.0.insert("Dest".into(), to);
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Target;

    const FILE: &str = "%PDF-1.4
1 0 obj <</Type/Catalog /Pages 2 0 R /Outlines 5 0 R>> endobj
2 0 obj <</Type/Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 600 800]>> endobj
3 0 obj <</Type/Page /Parent 2 0 R>> endobj
4 0 obj <</Type/Page /Parent 2 0 R /Rotate 90>> endobj
5 0 obj <</Type/Outlines /First 6 0 R /Last 9 0 R /Count 4>> endobj
6 0 obj <</Title (A) /Parent 5 0 R /First 7 0 R /Last 8 0 R /Count 2 /Next 9 0 R /C [1 0 0] /F 2 /Dest [3 0 R /Fit]>> endobj
7 0 obj <</Title (A1) /Parent 6 0 R /Next 8 0 R /A <</S/JavaScript /JS (x)>>>> endobj
8 0 obj <</Title (A2) /Parent 6 0 R /Prev 7 0 R /Dest [4 0 R /Fit]>> endobj
9 0 obj <</Title (B) /Parent 5 0 R /Prev 6 0 R>> endobj
trailer <</Root 1 0 R>>";

    fn new(title: &str, depth: usize, page: usize, height: f32) -> NewBookmark {
        NewBookmark { title: title.into(), depth, page, height }
    }

    /// The titles, indented. Checks that everything refers to each other as it should.
    fn shown(document: &Document) -> String {
        let marks = document.bookmarks();
        let file = &document.file;
        let get = |num: u32, key: &str| if let Object::Ref(n, _) = file.object(num).dict()?.raw(key) { Some(*n) } else { None };
        let count = |num: u32| file.object(num).dict().and_then(|d| d.raw("Count").int()).unwrap_or(0);
        let Object::Ref(root, _) = *file.get(&file.trailer, "Root").dict().unwrap().raw("Outlines") else { panic!() };
        for (place, parent) in std::iter::once((None, root)).chain(marks.iter().enumerate().map(|(i, b)| (Some(i), b.id))) {
            let depth = place.map_or(0, |i| marks[i].depth + 1);
            let below: Vec<&Bookmark> = marks[place.map_or(0, |i| i + 1)..].iter().take_while(|b| b.depth >= depth).collect();
            let kids: Vec<u32> = below.iter().filter(|b| b.depth == depth).map(|b| b.id).collect();
            assert_eq!((get(parent, "First"), get(parent, "Last")), (kids.first().copied(), kids.last().copied()));
            for (i, kid) in kids.iter().enumerate() {
                assert_eq!(get(*kid, "Parent"), Some(parent));
                assert_eq!((get(*kid, "Prev"), get(*kid, "Next")), (i.checked_sub(1).map(|i| kids[i]), kids.get(i + 1).copied()));
            }
            assert_eq!(count(parent).abs(), kids.iter().map(|k| 1 + count(*k).max(0)).sum::<i64>());
        }
        marks.iter().map(|b| format!("{}{}", ".".repeat(b.depth), b.title)).collect::<Vec<_>>().join(" ")
    }

    fn again(document: &Document) -> Document {
        let new = Document::open(document.save()).unwrap();
        assert_eq!(shown(&new), shown(document));
        new
    }

    fn id(document: &Document, title: &str) -> u32 {
        document.bookmarks().into_iter().find(|b| b.title == title).unwrap().id
    }

    #[test]
    fn bookmarks_can_change() {
        let old = Document::open(FILE.into()).unwrap();
        assert_eq!(shown(&old), "A .A1 .A2 B");
        let [a, a1, a2, b] = ["A", "A1", "A2", "B"].map(|t| id(&old, t));
        let into = |inside, before| BookmarkPlace { inside, before };
        let (one, _) = old.add_bookmark(new("Zw\u{F6}lf", 0, 1, 120.0), into(Some(a), Some(a2))).unwrap();
        let one = again(&one);
        assert_eq!(shown(&one), "A .A1 .Zw\u{F6}lf .A2 B");
        assert_eq!(one.bookmarks()[2].target, Some(Target::Page(1, Some(120.0))), "on a page turned sideways");
        for (what, place, result) in [
            (b, into(None, Some(a)), "B A .A1 .A2"),
            (b, into(Some(a1), None), "A .A1 ..B .A2"),
            (a2, into(Some(a), Some(a1)), "A .A2 .A1 B"),
            (a1, into(None, None), "A .A2 B A1"),
            (a, into(Some(b), None), "B .A ..A1 ..A2"),
        ] {
            let moved = again(&old.move_bookmark(what, place).unwrap());
            assert_eq!(shown(&moved), result);
            // What is not known here stays.
            assert!(moved.dump(id(&moved, "A")).0.contains("\"C\"") && moved.dump(id(&moved, "A1")).0.contains("JavaScript"));
        }
        assert!(old.move_bookmark(a, into(Some(a1), None)).is_err());
        assert!(old.move_bookmark(a, into(Some(a), None)).is_err());
        assert_eq!(shown(&again(&old.remove_bookmark(a).unwrap())), "B");
        let renamed = again(&old.rename_bookmark(a, "C").unwrap());
        assert_eq!(shown(&renamed), "C .A1 .A2 B");
        let led = again(&old.retarget_bookmark(a1, 0, 50.0).unwrap());
        assert_eq!(led.bookmarks()[1].target, Some(Target::Page(0, Some(50.0))));
        assert!(!led.dump(a1).0.contains("JavaScript"));
        // Bookmarks follow their pages.
        assert_eq!(led.move_pages(&[1], 0).unwrap().bookmarks()[1].target, Some(Target::Page(1, Some(50.0))));
    }

    #[test]
    fn folded_ones_stay_folded() {
        let old = Document::open(FILE.replace("/Count 2 /Next", "/Count -2 /Next").replace("/Count 4>>", "/Count 2>>").into()).unwrap();
        let a = id(&old, "A");
        let (new, _) = old.add_bookmark(new("A3", 0, 0, 0.0), BookmarkPlace { inside: Some(a), before: None }).unwrap();
        assert_eq!((shown(&new).as_str(), new.bookmarks()[0].open), ("A .A1 .A2 .A3 B", false));
    }

    #[test]
    fn first_bookmarks() {
        // Without any, with a list that is not an object of its own, and locked.
        let none = FILE.replace("/Outlines 5 0 R", "");
        let direct = FILE.replace("/Outlines 5 0 R", "/Outlines <</First 6 0 R /Last 9 0 R /Count 4>>");
        for (file, before) in [(none, ""), (direct, "A .A1 .A2 B ")] {
            let old = Document::open(file.into()).unwrap();
            let headings = [new("1", 0, 0, 10.0), new("1.1", 1, 0, 20.0), new("1.1.1", 2, 1, 0.0), new("2", 0, 1, 30.0)];
            let (made, ids) = old.add_bookmarks(&headings, BookmarkPlace::default()).unwrap();
            assert_eq!((again(&made).bookmarks().len(), ids.len()), (old.bookmarks().len() + 4, 4));
            assert_eq!(shown(&made), format!("{before}1 .1.1 ..1.1.1 2"));
            let locked = made.with_password("secret").unwrap().save();
            let locked = Document::open_with_password(locked, "secret").unwrap();
            assert_eq!(shown(&locked), shown(&made));
            let first = locked.bookmarks()[0].id;
            let locked = locked.rename_bookmark(first, "\u{41B}").unwrap();
            assert_eq!(shown(&locked.reopen(locked.save()).unwrap()), shown(&locked));
        }
    }

    #[test]
    fn damaged_lists_are_mended() {
        let old = Document::open(FILE.replace("/Prev 6 0 R", "/Prev 8 0 R /Next 6 0 R").into()).unwrap();
        let (new, _) = old.add_bookmark(new("C", 0, 0, 0.0), BookmarkPlace::default()).unwrap();
        assert_eq!(shown(&again(&new)), "A .A1 .A2 B C");
    }
}
