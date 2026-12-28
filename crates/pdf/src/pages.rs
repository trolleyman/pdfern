//! Moving and deleting pages, and adding those of other documents.
use crate::object::{Data, Dict, Object, Stream};
use crate::{Document, Error};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::Arc;

/// What pages can leave to the nodes above them.
const INHERITED: [&str; 4] = ["Resources", "MediaBox", "CropBox", "Rotate"];
const DEEPEST: usize = 100;

fn dict(object: Object) -> Option<Dict> {
    if let Object::Dict(d) = object { Some((*d).clone()) } else { None }
}

fn is_ref(object: &Object, to: u32) -> bool {
    matches!(object, Object::Ref(num, _) if *num == to)
}

/// The page tree while it changes.
struct Tree<'a> {
    document: &'a Document,
    changes: BTreeMap<u32, Object>,
}

impl Tree<'_> {
    fn dict(&self, num: u32) -> Option<Dict> {
        dict(self.changes.get(&num).cloned().unwrap_or_else(|| self.document.file.object(num)))
    }

    fn set(&mut self, num: u32, new: Dict) {
        self.changes.insert(num, Object::Dict(new.into()));
    }

    fn kids(&self, node: &Dict) -> Vec<Object> {
        self.document.file.get(node, "Kids").array().unwrap_or_default().to_vec()
    }

    /// The node that has a page or another node, if both say so.
    fn above(&self, num: u32) -> Option<u32> {
        let Object::Ref(parent, _) = *self.dict(num)?.raw("Parent") else { return None };
        self.kids(&self.dict(parent)?).iter().any(|k| is_ref(k, num)).then_some(parent)
    }

    /// The nodes above, up to the root of the tree. `None` if the way there is broken.
    fn way_up(&self, num: u32) -> Option<Vec<u32>> {
        let root = self.document.root_node()?;
        let mut way = vec![];
        let mut now = num;
        while now != root {
            now = self.above(now)?;
            if way.len() > DEEPEST {
                return None;
            }
            way.push(now);
        }
        Some(way)
    }

    fn count(&mut self, nodes: &[u32], by: i64) {
        for num in nodes {
            if let Some(mut node) = self.dict(*num) {
                let count = self.document.file.get(&node, "Count").int().unwrap_or(0);
                node.0.insert("Count".into(), Object::Int((count + by).max(0)));
                self.set(*num, node);
            }
        }
    }

    /// Gives a page what it has from the nodes above, so that it can go anywhere.
    fn settle(&self, num: u32) -> Option<Dict> {
        let mut page = self.dict(num)?;
        for node in self.way_up(num)? {
            let node = self.dict(node)?;
            for key in INHERITED {
                if self.document.file.get(&page, key).is_null() && node.has(key) {
                    page.0.insert(key.into(), node.raw(key).clone());
                }
            }
        }
        Some(page)
    }

    fn take_out(&mut self, num: u32) -> Option<()> {
        let mut way = self.way_up(num)?;
        self.count(&way, -1);
        let mut gone = num;
        while !way.is_empty() {
            let above = way.remove(0);
            let mut node = self.dict(above)?;
            let mut kids = self.kids(&node);
            kids.retain(|k| !is_ref(k, gone));
            let empty = kids.is_empty();
            node.0.insert("Kids".into(), Object::Array(kids.into()));
            self.set(above, node);
            // Not every program can deal with nodes without pages.
            if !empty {
                break;
            }
            gone = above;
        }
        Some(())
    }

    /// Puts a page before or after another one.
    fn put_in(&mut self, num: u32, mut page: Dict, beside: u32, after: bool) -> Option<()> {
        let way = self.way_up(beside)?;
        let above = *way.first()?;
        let mut node = self.dict(above)?;
        let mut kids = self.kids(&node);
        let at = kids.iter().position(|k| is_ref(k, beside))? + after as usize;
        kids.insert(at, Object::Ref(num, self.document.file.generation(num)));
        node.0.insert("Kids".into(), Object::Array(kids.into()));
        self.set(above, node);
        self.count(&way, 1);
        page.0.insert("Parent".into(), Object::Ref(above, self.document.file.generation(above)));
        self.set(num, page);
        Some(())
    }
}

impl Document {
    fn root_node(&self) -> Option<u32> {
        let root = self.file.get(&self.file.trailer, "Root");
        if let Object::Ref(num, _) = root.dict()?.raw("Pages") { Some(*num) } else { None }
    }

    /// The numbers of the pages, if the page tree is as it should be.
    fn sound_tree(&self) -> Option<Vec<u32>> {
        let tree = Tree { document: self, changes: BTreeMap::new() };
        let pages: Vec<u32> = self.file.pages.iter().map(|p| p.num).collect::<Option<_>>()?;
        // The way up is the same for neighbours, so each node is only looked at once.
        let root = self.root_node()?;
        if pages.contains(&root) {
            return None;
        }
        let mut good: HashSet<u32> = HashSet::from([root]);
        let mut kids: HashMap<u32, HashSet<u32>> = HashMap::new();
        for page in &pages {
            let mut now = *page;
            for step in 0.. {
                if good.contains(&now) {
                    break;
                }
                let Object::Ref(parent, _) = *tree.dict(now)?.raw("Parent") else { return None };
                let all = match kids.entry(parent) {
                    std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                    std::collections::hash_map::Entry::Vacant(e) => {
                        let list = tree.kids(&tree.dict(parent)?);
                        let numbers: HashSet<u32> = list.iter().filter_map(|k| if let Object::Ref(n, _) = k { Some(*n) } else { None }).collect();
                        // The same page twice, or one that is not an object of its own.
                        if numbers.len() != list.len() {
                            return None;
                        }
                        e.insert(numbers)
                    }
                };
                if !all.contains(&now) || step > DEEPEST {
                    return None;
                }
                good.insert(now);
                now = parent;
            }
        }
        Some(pages)
    }

    /// This document, or if its page tree is broken, one with a new tree and the same pages.
    fn with_sound_tree(&self) -> Result<(Document, Vec<u32>), Error> {
        if let Some(pages) = self.sound_tree() {
            return Ok((self.clone_version(), pages));
        }
        let broken = || Error("the list of pages is damaged".into());
        let Object::Ref(root, _) = *self.file.trailer.raw("Root") else { return Err(broken()) };
        let mut catalog = dict(self.file.object(root)).ok_or_else(broken)?;
        let node = self.file.fresh_number();
        let mut changes = vec![];
        let mut kids = vec![];
        let mut used = HashSet::new();
        for page in &self.file.pages {
            let num = page.num.filter(|n| used.insert(*n)).unwrap_or_else(|| self.file.fresh_number());
            let mut new = (*page.dict).clone();
            let numbers = |v: &[f64]| Object::Array(Arc::new(v.iter().map(|v| Object::Real(*v)).collect()));
            if new.raw("Resources").is_null() {
                new.0.insert("Resources".into(), page.resources.clone());
            }
            if new.raw("MediaBox").is_null() {
                new.0.insert("MediaBox".into(), numbers(&page.crop));
            }
            new.0.insert("Rotate".into(), Object::Int(page.rotate as i64));
            new.0.insert("Type".into(), Object::Name("Page".into()));
            new.0.insert("Parent".into(), Object::Ref(node, 0));
            kids.push(Object::Ref(num, self.file.generation(num)));
            changes.push((num, Object::Dict(new.into())));
        }
        let entries = [
            ("Type", Object::Name("Pages".into())),
            ("Count", Object::Int(kids.len() as i64)),
            ("Kids", Object::Array(kids.into())),
        ];
        changes.push((node, Object::Dict(Arc::new(Dict(entries.map(|(k, v)| (k.into(), v)).into())))));
        catalog.0.insert("Pages".into(), Object::Ref(node, 0));
        changes.push((root, Object::Dict(catalog.into())));
        let new = self.with(changes);
        let pages = new.sound_tree().filter(|p| p.len() == self.page_count()).ok_or_else(broken)?;
        Ok((new, pages))
    }

    fn clone_version(&self) -> Document {
        Document { file: self.file.clone(), cache: self.cache.clone(), targets: Default::default(), completed: Default::default() }
    }

    /// Which page of an older or newer version each page is.
    pub fn pages_from(&self, other: &Document) -> Vec<Option<usize>> {
        let places: HashMap<u32, usize> = other.file.pages.iter().enumerate().filter_map(|(i, p)| Some((p.num?, i))).collect();
        let same = |(i, p): (usize, &crate::document::Page)| match p.num {
            Some(num) => places.get(&num).copied(),
            None => other.file.pages.get(i).filter(|o| o.num.is_none()).map(|_| i),
        };
        self.file.pages.iter().enumerate().map(same).collect()
    }

    /// A version without some pages. What they contained stays in the file if it is only added to.
    pub fn delete_pages(&self, pages: &[usize]) -> Result<Document, Error> {
        let pages: HashSet<usize> = pages.iter().copied().filter(|p| *p < self.page_count()).collect();
        if pages.len() >= self.page_count() {
            return Err(Error("a document needs at least one page".into()));
        }
        let (sound, numbers) = self.with_sound_tree()?;
        let mut tree = Tree { document: &sound, changes: BTreeMap::new() };
        for page in pages {
            tree.take_out(numbers[page]).ok_or_else(|| Error("the list of pages is damaged".into()))?;
        }
        Ok(sound.with(tree.changes))
    }

    /// A version with some pages, in their order, before the one that is now at `to`, or at the end.
    pub fn move_pages(&self, pages: &[usize], to: usize) -> Result<Document, Error> {
        let mut pages: Vec<usize> = pages.iter().copied().filter(|p| *p < self.page_count()).collect();
        pages.sort_unstable();
        pages.dedup();
        let (sound, numbers) = self.with_sound_tree()?;
        // The place is given by a page that stays.
        let stays = |p: &usize| pages.binary_search(p).is_err();
        let beside = match (to..numbers.len()).find(stays) {
            Some(next) => Some((numbers[next], false)),
            None => (0..numbers.len()).rev().find(stays).map(|last| (numbers[last], true)),
        };
        let Some((mut beside, mut after)) = beside else { return Ok(sound) };
        let mut tree = Tree { document: &sound, changes: BTreeMap::new() };
        let broken = || Error("the list of pages is damaged".into());
        for page in pages {
            let num = numbers[page];
            let dict = tree.settle(num).ok_or_else(broken)?;
            tree.take_out(num).ok_or_else(broken)?;
            tree.put_in(num, dict, beside, after).ok_or_else(broken)?;
            (beside, after) = (num, true);
        }
        Ok(sound.with(tree.changes))
    }

    /// A version with all pages of another document before the one that is now at `at`, or at the end.
    pub fn insert_pages(&self, other: &Document, at: usize) -> Result<Document, Error> {
        let (sound, numbers) = self.with_sound_tree()?;
        let (theirs, their_numbers) = other.with_sound_tree()?;
        let broken = || Error("the list of pages is damaged".into());
        if numbers.is_empty() || their_numbers.is_empty() {
            return Err(Error("it has no pages".into()));
        }
        let mut tree = Tree { document: &sound, changes: BTreeMap::new() };
        let mut copy = Copy { from: &theirs, to: &sound, numbers: HashMap::new(), queue: VecDeque::new() };
        // Pages first, so that links between them lead to the copies.
        for num in &their_numbers {
            let new = sound.file.fresh_number();
            copy.numbers.insert(*num, Some(new));
        }
        let from = Tree { document: &theirs, changes: BTreeMap::new() };
        let (mut beside, mut after) = match numbers.get(at) {
            Some(num) => (*num, false),
            None => (*numbers.last().ok_or_else(broken)?, true),
        };
        for num in &their_numbers {
            let mut page = from.settle(*num).ok_or_else(broken)?;
            // These belong to the structure of the whole document they come from.
            for key in ["Parent", "StructParents", "B"] {
                page.0.remove(key);
            }
            let page = copy.dict(&page);
            let new = copy.numbers[num].ok_or_else(broken)?;
            tree.put_in(new, page, beside, after).ok_or_else(broken)?;
            (beside, after) = (new, true);
        }
        let fields = copy.fields();
        while let Some((num, new)) = copy.queue.pop_front() {
            let object = theirs.file.object(num);
            let object = copy.object(&object);
            tree.changes.insert(new, object);
        }
        let copied = std::mem::take(&mut copy.numbers);
        sound.adopt_fields(&theirs, fields, &mut tree.changes);
        // Each of these changes the catalog, so it needs to see what the last one did.
        let new = sound.with(tree.changes);
        Ok(match new.with_layers(&theirs, &copied) {
            // Which layers are hidden is kept with the fonts and pictures.
            Some(change) => Document { cache: Default::default(), ..new.with(change) },
            None => new,
        })
    }

    /// Keeps copied layers hidden that were.
    fn with_layers(&self, from: &Document, copied: &HashMap<u32, Option<u32>>) -> Option<Vec<(u32, Object)>> {
        let numbers = |list: Object| -> Vec<u32> {
            list.array().unwrap_or_default().iter().filter_map(|o| if let Object::Ref(n, _) = o { Some(*n) } else { None }).collect()
        };
        let root = from.file.get(&from.file.trailer, "Root");
        let theirs = dict(from.file.get(root.dict()?, "OCProperties"))?;
        let config = dict(from.file.get(&theirs, "D")).unwrap_or_default();
        let mut hidden = numbers(from.file.get(&config, "OFF"));
        if from.file.get(&config, "BaseState").name() == Some("OFF") {
            let on = numbers(from.file.get(&config, "ON"));
            hidden.extend(numbers(from.file.get(&theirs, "OCGs")).into_iter().filter(|n| !on.contains(n)));
        }
        let new = |list: Vec<u32>| -> Vec<Object> {
            list.iter().filter_map(|n| Some(Object::Ref((*copied.get(n)?)?, 0))).collect()
        };
        let (all, hidden) = (new(numbers(from.file.get(&theirs, "OCGs"))), new(hidden));
        if all.is_empty() {
            return None;
        }
        let Object::Ref(root, _) = *self.file.trailer.raw("Root") else { return None };
        let mut catalog = dict(self.file.object(root))?;
        let mut layers = dict(self.file.get(&catalog, "OCProperties")).unwrap_or_default();
        let mut config = dict(self.file.get(&layers, "D")).unwrap_or_default();
        let extend = |d: &mut Dict, key: &str, more: Vec<Object>| {
            let mut list = self.file.get(d, key).array().unwrap_or_default().to_vec();
            list.extend(more);
            d.0.insert(key.into(), Object::Array(list.into()));
        };
        if self.file.get(&config, "BaseState").name() == Some("OFF") {
            extend(&mut config, "ON", all.iter().filter(|o| !hidden.iter().any(|h| matches!(h, Object::Ref(n, _) if is_ref(o, *n)))).cloned().collect());
        }
        extend(&mut config, "OFF", hidden);
        extend(&mut layers, "OCGs", all);
        layers.0.insert("D".into(), Object::Dict(config.into()));
        catalog.0.insert("OCProperties".into(), Object::Dict(layers.into()));
        Some(vec![(root, Object::Dict(catalog.into()))])
    }

    /// Adds copied fields to the form, which can only list each name once.
    fn adopt_fields(&self, from: &Document, fields: Vec<u32>, changes: &mut BTreeMap<u32, Object>) {
        let Object::Ref(root, _) = *self.file.trailer.raw("Root") else { return };
        let Some(mut catalog) = dict(self.file.object(root)) else { return };
        if fields.is_empty() {
            return;
        }
        let form_of = |d: &Document| -> Dict {
            let root = d.file.get(&d.file.trailer, "Root");
            root.dict().and_then(|r| dict(d.file.get(r, "AcroForm"))).unwrap_or_default()
        };
        let (mut form, theirs) = (form_of(self), form_of(from));
        let mut list = self.file.get(&form, "Fields").array().unwrap_or_default().to_vec();
        let name = |d: &Dict, file: &crate::document::File| file.get(d, "T").str().map(<[u8]>::to_vec);
        let mut names: HashSet<Vec<u8>> =
            list.iter().filter_map(|f| name(self.file.resolve(f).dict()?, &self.file)).collect();
        for num in fields {
            let Some(mut field) = changes.get(&num).cloned().and_then(dict) else { continue };
            if let Some(old) = field.raw("T").str().map(<[u8]>::to_vec) {
                let wide = old.starts_with(&[0xFE, 0xFF]);
                let mut new = old.clone();
                for i in 2.. {
                    if names.insert(new.clone()) {
                        break;
                    }
                    let more = format!("_{i}");
                    new = old.clone();
                    new.extend(more.bytes().flat_map(|b| if wide { vec![0, b] } else { vec![b] }));
                }
                field.0.insert("T".into(), Object::Str(new.into()));
            }
            // What the other form says for all its fields.
            for key in ["DA", "Q"] {
                let value = from.file.get(&theirs, key);
                if !field.has(key) && !value.is_null() {
                    field.0.insert(key.into(), value);
                }
            }
            changes.insert(num, Object::Dict(field.into()));
            list.push(Object::Ref(num, 0));
        }
        form.0.insert("Fields".into(), Object::Array(list.into()));
        form.0.remove("XFA");
        match catalog.raw("AcroForm") {
            Object::Ref(num, _) => drop(changes.insert(*num, Object::Dict(form.into()))),
            _ => {
                catalog.0.insert("AcroForm".into(), Object::Dict(form.into()));
                changes.insert(root, Object::Dict(catalog.into()));
            }
        }
    }
}

/// Copies objects from one document to another.
struct Copy<'a> {
    from: &'a Document,
    to: &'a Document,
    /// The new numbers, or `None` for what is left out.
    numbers: HashMap<u32, Option<u32>>,
    queue: VecDeque<(u32, u32)>,
}

impl Copy<'_> {
    fn object(&mut self, object: &Object) -> Object {
        match object {
            Object::Ref(num, _) => self.number(*num).map_or(Object::Null, |n| Object::Ref(n, 0)),
            Object::Array(a) => Object::Array(Arc::new(a.iter().map(|o| self.object(o)).collect())),
            Object::Dict(d) => Object::Dict(self.dict(d).into()),
            Object::Stream(s) => {
                let data = Data::Owned(self.from.file.bytes(s).into());
                Object::Stream(Arc::new(Stream { dict: self.dict(&s.dict), data }))
            }
            other => other.clone(),
        }
    }

    fn dict(&mut self, dict: &Dict) -> Dict {
        // Links by name would look for the name in the other document.
        let is_link = self.from.file.get(dict, "S").name() == Some("GoTo");
        let named = |key: &str| self.from.explicit_destination(dict.raw(key));
        let place = if dict.has("Dest") { named("Dest").map(|d| ("Dest", d)) } else { None };
        let place = place.or_else(|| if is_link { named("D").map(|d| ("D", d)) } else { None });
        let mut new = Dict::default();
        for (key, value) in &dict.0 {
            let value = match &place {
                Some((at, place)) if **at == **key => self.object(place),
                _ if &**key == "StructParent" => continue,
                _ => self.object(value),
            };
            new.0.insert(key.clone(), value);
        }
        new
    }

    fn number(&mut self, num: u32) -> Option<u32> {
        if let Some(known) = self.numbers.get(&num) {
            return *known;
        }
        let object = self.from.file.object(num);
        // The page tree and the structure of the text would bring the whole document along.
        let kind = object.dict().and_then(|d| self.from.file.get(d, "Type").name().map(str::to_string));
        let left_out = object.is_null() || matches!(kind.as_deref(), Some("Page" | "Pages" | "Catalog" | "StructElem" | "StructTreeRoot"));
        let new = (!left_out).then(|| self.to.file.fresh_number());
        self.numbers.insert(num, new);
        if let Some(new) = new {
            self.queue.push_back((num, new));
        }
        new
    }

    /// The new numbers of the topmost form fields that have a place on a copied page.
    fn fields(&mut self) -> Vec<u32> {
        let file = &self.from.file;
        let mut found = vec![];
        for page in &file.pages {
            for a in file.get(&page.dict, "Annots").array().unwrap_or_default() {
                let Object::Ref(mut num, _) = *a else { continue };
                let Some(mut now) = dict(file.object(num)) else { continue };
                if file.get(&now, "Subtype").name() != Some("Widget") {
                    continue;
                }
                for _ in 0..DEEPEST {
                    let Object::Ref(parent, _) = *now.raw("Parent") else { break };
                    let Some(above) = dict(file.object(parent)) else { break };
                    (num, now) = (parent, above);
                }
                if !found.contains(&num) {
                    found.push(num);
                }
            }
        }
        found.into_iter().filter_map(|num| self.number(num)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pages 100 wide and as high as the names say, in two nodes.
    fn four() -> Document {
        let file = "%PDF-1.7\n1 0 obj <</Type/Catalog/Pages 2 0 R/Names<</Dests<</Names[(there)[7 0 R/Fit]]>>>>/AcroForm<</Fields[8 0 R]/DA(/Helv 0 Tf)>>>> endobj\n\
            2 0 obj <</Type/Pages/Count 4/Kids[3 0 R 6 0 R]/MediaBox[0 0 100 110]>> endobj\n\
            3 0 obj <</Type/Pages/Parent 2 0 R/Count 2/Kids[4 0 R 5 0 R]/Rotate 180>> endobj\n\
            6 0 obj <</Type/Pages/Parent 2 0 R/Count 2/Kids[7 0 R 9 0 R]>> endobj\n\
            4 0 obj <</Type/Page/Parent 3 0 R>> endobj\n\
            5 0 obj <</Type/Page/Parent 3 0 R/MediaBox[0 0 100 120]/Annots[8 0 R <</Subtype/Link/Rect[0 0 9 9]/Dest(there)>>]>> endobj\n\
            7 0 obj <</Type/Page/Parent 6 0 R/MediaBox[0 0 100 130]>> endobj\n\
            9 0 obj <</Type/Page/Parent 6 0 R/MediaBox[0 0 100 140]>> endobj\n\
            8 0 obj <</Type/Annot/Subtype/Widget/FT/Tx/T(name)/V(x)/Rect[10 10 90 30]>> endobj\n\
            trailer <</Root 1 0 R/Size 10>>";
        Document::open(file.as_bytes().to_vec()).unwrap()
    }

    fn heights(document: &Document) -> Vec<f32> {
        // As others would read it.
        let again = Document::open(document.save()).unwrap();
        assert_eq!(again.page_count(), document.page_count());
        let tree = again.file.object(again.root_node().unwrap());
        assert_eq!(again.file.get(tree.dict().unwrap(), "Count").int(), Some(again.page_count() as i64));
        assert!(again.sound_tree().is_some());
        (0..again.page_count()).map(|i| again.page_size(i).1).collect()
    }

    #[test]
    fn moves_and_deletes() {
        let four = four();
        let moved = four.move_pages(&[0], 3).unwrap();
        assert_eq!(heights(&moved), [120.0, 130.0, 110.0, 140.0]);
        assert_eq!(moved.file.pages[2].rotate, 180);
        assert_eq!(moved.pages_from(&four), [Some(1), Some(2), Some(0), Some(3)]);
        assert_eq!(heights(&four.move_pages(&[1, 3], 0).unwrap()), [120.0, 140.0, 110.0, 130.0]);
        assert_eq!(heights(&four.move_pages(&[0, 1], 4).unwrap()), [130.0, 140.0, 110.0, 120.0]);
        assert_eq!(heights(&four.move_pages(&[1], 1).unwrap()), [110.0, 120.0, 130.0, 140.0]);
        assert_eq!(heights(&four.delete_pages(&[0, 1]).unwrap()), [130.0, 140.0]);
        assert_eq!(heights(&four.delete_pages(&[2]).unwrap()), [110.0, 120.0, 140.0]);
        assert!(four.delete_pages(&[0, 1, 2, 3]).is_err());
        assert!(moved.delete_pages(&[2]).unwrap().same_page(&moved, 0));
    }

    #[test]
    fn adds_other_documents() {
        let four = four();
        let twice = four.insert_pages(&four, 1).unwrap();
        assert_eq!(heights(&twice), [110.0, 110.0, 120.0, 130.0, 140.0, 120.0, 130.0, 140.0]);
        let twice = Document::open(twice.save()).unwrap();
        assert_eq!(twice.file.pages[1].rotate, 180);
        // Its links lead to its own pages.
        let to = |page: usize| match &twice.links(page)[0].target {
            crate::Target::Page(p, ..) => *p,
            _ => panic!(),
        };
        assert_eq!((to(2), to(5)), (3, 6));
        // Fields with the same name stay apart.
        let field = twice.form_fields(2).remove(0);
        let filled = twice.fill(2, field.id, crate::Fill::Text("new")).unwrap();
        assert_eq!((filled.form_fields(2)[0].text.as_str(), filled.form_fields(5)[0].text.as_str()), ("new", "x"));
    }

    #[test]
    fn copes_with_a_broken_tree() {
        let file = "%PDF-1.7\n1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj\n\
            2 0 obj <</Type/Pages/Count 9/Kids[3 0 R <</Type/Page/MediaBox[0 0 100 120]>> 4 0 R]/MediaBox[0 0 100 110]>> endobj\n\
            3 0 obj <</Type/Page>> endobj 4 0 obj <</Type/Page/MediaBox[0 0 100 130]>> endobj trailer <</Root 1 0 R/Size 5>>";
        let broken = Document::open(file.as_bytes().to_vec()).unwrap();
        assert_eq!(heights(&broken.move_pages(&[2], 0).unwrap()), [130.0, 110.0, 120.0]);
        assert_eq!(heights(&broken.delete_pages(&[1]).unwrap()), [110.0, 130.0]);
    }
}
