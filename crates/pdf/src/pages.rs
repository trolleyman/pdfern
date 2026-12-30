//! Moving and deleting pages, and adding those of other documents.
use crate::annotate::string;
use crate::links::decode_text;
use crate::object::{Data, Dict, Object, Stream};
use crate::save::without_crypt;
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
        // What it does not have, it must not get from its new place either.
        let numbers = |v: [i64; 4]| Object::Array(Arc::new(v.map(Object::Int).to_vec()));
        let media = if page.raw("MediaBox").is_null() { numbers([0, 0, 612, 792]) } else { page.raw("MediaBox").clone() };
        for (key, value) in [
            ("CropBox", media.clone()),
            ("MediaBox", media),
            ("Rotate", Object::Int(0)),
            ("Resources", Object::Dict(Default::default())),
        ] {
            if page.raw(key).is_null() {
                page.0.insert(key.into(), value);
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

    /// The numbers of the pages, if the page tree is as it should be. Other programs rely on all of this.
    fn sound_tree(&self) -> Option<Vec<u32>> {
        let tree = Tree { document: self, changes: BTreeMap::new() };
        let (mut pages, mut seen) = (vec![], HashSet::new());
        self.check_node(&tree, self.root_node()?, 0, &mut pages, &mut seen)?;
        let same = pages.len() == self.page_count() && self.file.pages.iter().zip(&pages).all(|(p, num)| p.num == Some(*num));
        same.then_some(pages)
    }

    /// Whether everything below a node belongs there, once, and is counted.
    fn check_node(&self, tree: &Tree, num: u32, depth: usize, pages: &mut Vec<u32>, seen: &mut HashSet<u32>) -> Option<()> {
        let node = tree.dict(num)?;
        let kids = self.file.get(&node, "Kids");
        if depth > DEEPEST || !seen.insert(num) || kids.array().is_none() {
            return None;
        }
        let before = pages.len();
        for kid in kids.array()? {
            let Object::Ref(kid, _) = *kid else { return None };
            let below = tree.dict(kid)?;
            if !is_ref(below.raw("Parent"), num) {
                return None;
            }
            if below.has("Kids") && self.file.get(&below, "Type").name() != Some("Page") {
                self.check_node(tree, kid, depth + 1, pages, seen)?;
            } else {
                if !seen.insert(kid) {
                    return None;
                }
                pages.push(kid);
            }
        }
        (self.file.get(&node, "Count").int() == Some((pages.len() - before) as i64)).then_some(())
    }

    /// This document, or if its page tree is broken, one with a new tree and the same pages.
    pub(crate) fn with_sound_tree(&self) -> Result<(Document, Vec<u32>), Error> {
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
            new.0.insert("CropBox".into(), numbers(&page.crop));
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

    pub(crate) fn clone_version(&self) -> Document {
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
        for page in &pages {
            tree.take_out(numbers[*page]).ok_or_else(|| Error("the list of pages is damaged".into()))?;
        }
        let new = sound.with(tree.changes);
        let new = new.with_changes(new.without_fields_of(&sound, &pages));
        Ok(new.with_changes(new.moved_labels(&sound)))
    }

    /// A version with only some pages, to pass on. Nothing leads to the others any more, so `save_anew` leaves them out.
    pub fn only_pages(&self, pages: &[usize]) -> Result<Document, Error> {
        let others: Vec<usize> = (0..self.page_count()).filter(|p| !pages.contains(p)).collect();
        if others.is_empty() {
            return Ok(self.clone_version());
        }
        let new = self.delete_pages(&others)?;
        let kept: HashSet<u32> = new.file.pages.iter().filter_map(|p| p.num).collect();
        // Links and bookmarks can still lead to them.
        let gone = others.iter().filter_map(|p| self.file.pages[*p].num).filter(|num| !kept.contains(num));
        Ok(new.with(gone.map(|num| (num, Object::Null))))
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
        let new = sound.with(tree.changes);
        Ok(new.with_changes(new.moved_labels(&sound)))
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
        let mut copy =
            Copy { from: &theirs, to: &sound, numbers: HashMap::new(), queue: VecDeque::new(), fonts: sound.names_for_fonts(&theirs) };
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
            for key in ["Parent", "B"] {
                page.0.remove(key);
            }
            let page = copy.dict(&page);
            let new = copy.numbers[num].ok_or_else(broken)?;
            tree.put_in(new, page, beside, after).ok_or_else(broken)?;
            (beside, after) = (new, true);
        }
        let fields = copy.fields();
        let fonts = if fields.is_empty() { vec![] } else { copy.form_fonts() };
        let order = theirs.form_dict();
        let order = theirs.file.get(&order, "CO").array().unwrap_or_default().to_vec();
        let order: Vec<Object> = order.iter().map(|o| copy.object(o)).filter(|o| !fields.is_empty() && !o.is_null()).collect();
        while let Some((num, new)) = copy.queue.pop_front() {
            let object = theirs.file.object(num);
            let object = copy.object(&object);
            tree.changes.insert(new, object);
        }
        let copied = std::mem::take(&mut copy.numbers);
        sound.adopt_fields(&theirs, fields, fonts, order, &copy.fonts, &mut tree.changes);
        // Each of these changes the catalog, so it needs to see what the last one did.
        let new = sound.with(tree.changes);
        let new = match new.with_layers(&theirs, &copied) {
            // Which layers are hidden is kept with the fonts and pictures.
            Some(change) => Document { cache: Default::default(), ..new.with(change) },
            None => new,
        };
        Ok(new.with_changes(new.moved_labels(&sound)))
    }

    fn with_changes(&self, changes: Option<Vec<(u32, Object)>>) -> Document {
        match changes {
            Some(changes) => Document { cache: self.cache.clone(), ..self.with(changes) },
            None => self.clone_version(),
        }
    }

    pub(crate) fn form_dict(&self) -> Dict {
        let root = self.file.get(&self.file.trailer, "Root");
        root.dict().and_then(|r| dict(self.file.get(r, "AcroForm"))).unwrap_or_default()
    }

    /// The change that puts a new form in the catalog.
    pub(crate) fn form_change(&self, form: Dict) -> Option<(u32, Object)> {
        let Object::Ref(root, _) = *self.file.trailer.raw("Root") else { return None };
        let mut catalog = dict(self.file.object(root))?;
        if let Object::Ref(num, _) = *catalog.raw("AcroForm") {
            return Some((num, Object::Dict(form.into())));
        }
        catalog.0.insert("AcroForm".into(), Object::Dict(form.into()));
        Some((root, Object::Dict(catalog.into())))
    }

    /// Takes fields off the form that only were on deleted pages.
    fn without_fields_of(&self, old: &Document, deleted: &HashSet<usize>) -> Option<Vec<(u32, Object)>> {
        let on = |document: &Document, page: usize| -> Vec<u32> {
            let list = document.file.get(&document.file.pages[page].dict, "Annots");
            list.array().unwrap_or_default().iter().filter_map(|a| if let Object::Ref(n, _) = a { Some(*n) } else { None }).collect()
        };
        let mut gone: HashSet<u32> = deleted.iter().flat_map(|p| on(old, *p)).collect();
        let mut form = self.form_dict();
        let list = self.file.get(&form, "Fields");
        if gone.is_empty() || list.array().is_none_or(<[Object]>::is_empty) {
            return None;
        }
        (0..self.page_count()).flat_map(|p| on(self, p)).for_each(|n| {
            gone.remove(&n);
        });
        // Whether all places of a field are gone.
        fn all_gone(document: &Document, field: &Object, gone: &HashSet<u32>, depth: usize) -> bool {
            let Object::Ref(num, _) = field else { return false };
            let object = document.file.object(*num);
            let kids = object.dict().map(|d| document.file.get(d, "Kids")).unwrap_or_default();
            match kids.array().filter(|k| !k.is_empty() && depth < DEEPEST) {
                Some(kids) => kids.iter().all(|k| all_gone(document, k, gone, depth + 1)),
                None => gone.contains(num),
            }
        }
        let fields: Vec<Object> = list.array()?.iter().filter(|f| !all_gone(self, f, &gone, 0)).cloned().collect();
        if fields.len() == list.array()?.len() {
            return None;
        }
        form.0.insert("Fields".into(), Object::Array(fields.into()));
        Some(vec![self.form_change(form)?])
    }

    /// Page labels go by position, so they have to follow their pages.
    fn moved_labels(&self, old: &Document) -> Option<Vec<(u32, Object)>> {
        fn read(document: &Document, node: &Object, found: &mut BTreeMap<usize, Dict>, depth: usize) {
            let node = document.file.resolve(node);
            let Some(node) = node.dict().filter(|_| depth < DEEPEST) else { return };
            for pair in document.file.get(node, "Nums").array().unwrap_or_default().chunks_exact(2) {
                let start = document.file.resolve(&pair[0]).int().and_then(|n| usize::try_from(n).ok());
                if let (Some(start), Some(label)) = (start, document.file.resolve(&pair[1]).dict()) {
                    found.insert(start, label.clone());
                }
            }
            for kid in document.file.get(node, "Kids").array().unwrap_or_default() {
                read(document, kid, found, depth + 1);
            }
        }
        let Object::Ref(root, _) = *self.file.trailer.raw("Root") else { return None };
        let mut catalog = dict(self.file.object(root))?;
        let mut labels = BTreeMap::new();
        read(old, catalog.raw("PageLabels"), &mut labels, 0);
        if labels.is_empty() {
            return None;
        }
        let mut list: Vec<Object> = vec![];
        // The label that would come next by itself: which one it continues, and its number.
        let mut next: Option<(Option<usize>, i64)> = None;
        for (page, was) in self.pages_from(old).into_iter().enumerate() {
            let label = was.and_then(|was| labels.range(..=was).next_back().map(|(start, l)| (*start, l, (was - start) as i64)));
            let first = |l: &Dict| old.file.get(l, "St").int().unwrap_or(1);
            let now = match label {
                Some((start, l, more)) => (Some(start), first(l) + more),
                // Pages from elsewhere are numbered by where they are.
                None => (None, page as i64 + 1),
            };
            if next != Some(now) {
                let mut new = label.map(|(_, l, _)| l.clone()).unwrap_or_else(|| {
                    Dict([("S".into(), Object::Name("D".into()))].into())
                });
                new.0.insert("St".into(), Object::Int(now.1));
                list.extend([Object::Int(page as i64), Object::Dict(new.into())]);
            }
            next = Some((now.0, now.1 + 1));
        }
        let tree = Dict([("Nums".into(), Object::Array(list.into()))].into());
        catalog.0.insert("PageLabels".into(), Object::Dict(tree.into()));
        Some(vec![(root, Object::Dict(catalog.into()))])
    }

    /// New names for the fonts of another form, where this one has other fonts by the same names.
    fn names_for_fonts(&self, from: &Document) -> HashMap<String, String> {
        let fonts = |d: &Document| -> Vec<String> {
            let form = d.form_dict();
            let resources = d.file.get(&form, "DR");
            let fonts = resources.dict().map(|r| d.file.get(r, "Font")).unwrap_or_default();
            fonts.dict().map(|f| f.0.keys().map(|k| k.to_string()).collect()).unwrap_or_default()
        };
        let mut taken: HashSet<String> = fonts(self).into_iter().collect();
        let mut names = HashMap::new();
        for name in fonts(from) {
            let mut new = name.clone();
            for i in 2.. {
                if taken.insert(new.clone()) {
                    break;
                }
                new = format!("{name}_{i}");
            }
            names.insert(name, new);
        }
        names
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
        if config.has("Order") {
            extend(&mut config, "Order", all.clone());
        }
        extend(&mut layers, "OCGs", all);
        layers.0.insert("D".into(), Object::Dict(config.into()));
        catalog.0.insert("OCProperties".into(), Object::Dict(layers.into()));
        Some(vec![(root, Object::Dict(catalog.into()))])
    }

    /// Adds copied fields to the form, which can only list each name once.
    fn adopt_fields(
        &self,
        from: &Document,
        fields: Vec<u32>,
        fonts: Vec<(String, Object)>,
        order: Vec<Object>,
        renamed: &HashMap<String, String>,
        changes: &mut BTreeMap<u32, Object>,
    ) {
        if fields.is_empty() {
            return;
        }
        let (mut form, theirs) = (self.form_dict(), from.form_dict());
        let mut list = self.file.get(&form, "Fields").array().unwrap_or_default().to_vec();
        let mut names: HashSet<String> =
            list.iter().filter_map(|f| Some(decode_text(self.file.get(self.file.resolve(f).dict()?, "T").str()?))).collect();
        for num in fields {
            let Some(mut field) = changes.get(&num).cloned().and_then(dict) else { continue };
            let own = match field.raw("T") {
                Object::Ref(num, _) => changes.get(num).cloned().unwrap_or_default(),
                own => own.clone(),
            };
            if let Some(old) = own.str().map(decode_text) {
                let mut new = old.clone();
                for i in 2.. {
                    if names.insert(new.clone()) {
                        break;
                    }
                    new = format!("{old}_{i}");
                }
                field.0.insert("T".into(), string(&new));
            }
            // What the other form says for all its fields.
            for key in ["DA", "Q"] {
                let value = match from.file.get(&theirs, key) {
                    Object::Str(text) if key == "DA" => rename_font(&text, renamed),
                    value => value,
                };
                if !field.has(key) && !value.is_null() {
                    field.0.insert(key.into(), value);
                }
            }
            changes.insert(num, Object::Dict(field.into()));
            list.push(Object::Ref(num, 0));
        }
        form.0.insert("Fields".into(), Object::Array(list.into()));
        form.0.remove("XFA");
        if !fonts.is_empty() {
            let mut resources = dict(self.file.get(&form, "DR")).unwrap_or_default();
            let mut all = dict(self.file.get(&resources, "Font")).unwrap_or_default();
            all.0.extend(fonts.into_iter().map(|(name, font)| (name.into(), font)));
            resources.0.insert("Font".into(), Object::Dict(all.into()));
            form.0.insert("DR".into(), Object::Dict(resources.into()));
        }
        if !order.is_empty() {
            let mut all = self.file.get(&form, "CO").array().unwrap_or_default().to_vec();
            all.extend(order);
            form.0.insert("CO".into(), Object::Array(all.into()));
        }
        changes.extend(self.form_change(form));
    }
}

/// Copies objects from one document to another.
struct Copy<'a> {
    from: &'a Document,
    to: &'a Document,
    /// The new numbers, or `None` for what is left out.
    numbers: HashMap<u32, Option<u32>>,
    queue: VecDeque<(u32, u32)>,
    /// New names of the fonts of the form.
    fonts: HashMap<String, String>,
}

/// Changes the name of the font in a string like `/Helv 12 Tf 0 g`.
fn rename_font(text: &[u8], names: &HashMap<String, String>) -> Object {
    let text = String::from_utf8_lossy(text);
    let words = text.split_whitespace().map(|w| match w.strip_prefix('/').and_then(|name| names.get(name)) {
        Some(new) => format!("/{new}"),
        None => w.to_string(),
    });
    Object::Str(words.collect::<Vec<_>>().join(" ").into_bytes().into())
}

impl Copy<'_> {
    fn object(&mut self, object: &Object) -> Object {
        match object {
            Object::Ref(num, _) => self.number(*num).map_or(Object::Null, |n| Object::Ref(n, 0)),
            Object::Array(a) => Object::Array(Arc::new(a.iter().map(|o| self.object(o)).collect())),
            Object::Dict(d) => Object::Dict(self.dict(d).into()),
            Object::Stream(s) => {
                let data = Data::Owned(self.from.file.bytes(s).into());
                let mut about = s.dict.clone();
                if self.from.file.crypt.is_some() {
                    // It is decrypted by now.
                    without_crypt(&self.from.file, &mut about);
                }
                Object::Stream(Arc::new(Stream { dict: self.dict(&about), data }))
            }
            other => other.clone(),
        }
    }

    fn dict(&mut self, dict: &Dict) -> Dict {
        let file = &self.from.file;
        let is_link = file.get(dict, "S").name() == Some("GoTo");
        let is_signature = file.get(dict, "FT").name() == Some("Sig");
        let mut new = Dict::default();
        for (key, value) in &dict.0 {
            let value = match &**key {
                // These belong to the structure of the text of the other document.
                "StructParent" | "StructParents" => continue,
                // It was for the other document as a whole.
                "V" if is_signature => continue,
                "DA" => match file.resolve(value) {
                    Object::Str(text) => rename_font(&text, &self.fonts),
                    _ => continue,
                },
                "Dest" | "D" if &**key == "Dest" || is_link => match self.place(value) {
                    Some(place) => self.object(&place),
                    // It would lead anywhere here.
                    None => continue,
                },
                _ => self.object(value),
            };
            new.0.insert(key.clone(), value);
        }
        new
    }

    /// Where a link leads, by the page itself rather than by a name or number.
    fn place(&self, destination: &Object) -> Option<Object> {
        let Object::Array(mut place) = self.from.explicit_destination(destination)? else { return None };
        if let Some(index) = place.first().and_then(|p| self.from.file.resolve(p).int()) {
            let page = self.from.file.pages.get(usize::try_from(index).ok()?)?;
            Arc::make_mut(&mut place)[0] = Object::Ref(page.num?, 0);
        }
        Some(Object::Array(place))
    }

    fn form_fonts(&mut self) -> Vec<(String, Object)> {
        let form = self.from.form_dict();
        let resources = self.from.file.get(&form, "DR");
        let fonts = resources.dict().map(|r| self.from.file.get(r, "Font")).unwrap_or_default();
        let Some(fonts) = fonts.dict() else { return vec![] };
        fonts.0.iter().map(|(name, font)| (self.fonts.get(&**name).cloned().unwrap_or_else(|| name.to_string()), self.object(font))).collect()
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
    fn some_pages_are_all_there_is() {
        let only = four().only_pages(&[1, 3]).unwrap();
        assert_eq!(heights(&only), [120.0, 140.0]);
        let saved = only.save_anew();
        assert_eq!(heights(&Document::open(saved.clone()).unwrap()), [120.0, 140.0]);
        // A name still leads to the third page.
        let has = |data: &[u8], what: &[u8]| data.windows(what.len()).any(|w| w == what);
        assert!(has(&four().delete_pages(&[0, 2]).unwrap().save_anew(), b"130"));
        assert!(!has(&saved, b"130") && has(&saved, b"140"));
        assert_eq!(heights(&four().only_pages(&[0, 1, 2, 3]).unwrap()), [110.0, 120.0, 130.0, 140.0]);
        assert!(four().only_pages(&[]).is_err());
    }

    #[test]
    fn the_title_can_change() {
        let four = four();
        assert_eq!(four.title(), None);
        let named = Document::open(four.with_title("Zwölf (12) Farne").unwrap().save()).unwrap();
        assert_eq!(named.title().as_deref(), Some("Zwölf (12) Farne"));
        let bare = Document::open(named.with_title("").unwrap().save()).unwrap();
        assert_eq!(bare.title(), None);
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
    fn pages_keep_their_look_anywhere() {
        let file = "%PDF-1.7\n1 0 obj <</Type/Catalog/Pages 2 0 R/PageLabels<</Nums[0 <</S/r>> 2 <</S/D>>]>>>> endobj\n\
            2 0 obj <</Type/Pages/Count 4/Kids[3 0 R 6 0 R]>> endobj\n\
            3 0 obj <</Type/Pages/Parent 2 0 R/Count 2/Kids[4 0 R 5 0 R]/Rotate 90/CropBox[0 0 100 50]/MediaBox[0 0 100 100]>> endobj\n\
            6 0 obj <</Type/Pages/Parent 2 0 R/Count 2/Kids[7 0 R 9 0 R]>> endobj\n\
            4 0 obj <</Type/Page/Parent 3 0 R>> endobj 5 0 obj <</Type/Page/Parent 3 0 R>> endobj\n\
            7 0 obj <</Type/Page/Parent 6 0 R/MediaBox[0 0 100 130]>> endobj 9 0 obj <</Type/Page/Parent 6 0 R>> endobj\n\
            trailer <</Root 1 0 R/Size 10>>";
        let document = Document::open(file.as_bytes().to_vec()).unwrap();
        let moved = document.move_pages(&[2, 3], 1).unwrap();
        let sizes: Vec<_> = (0..4).map(|i| moved.page_size(i)).collect();
        assert_eq!(sizes, [(50.0, 100.0), (100.0, 130.0), (612.0, 792.0), (50.0, 100.0)]);
        // Labels i, 1, 2, ii.
        let root = moved.file.get(&moved.file.trailer, "Root");
        let labels = moved.file.get(root.dict().unwrap(), "PageLabels");
        let list = moved.file.get(labels.dict().unwrap(), "Nums");
        let list: Vec<_> = list.array().unwrap().chunks_exact(2).map(|p| {
            let label = p[1].dict().unwrap();
            (p[0].int().unwrap(), label.raw("S").name().unwrap().to_string(), label.raw("St").int().unwrap())
        }).collect();
        assert_eq!(list, [(0, "r".into(), 1), (1, "D".into(), 1), (3, "r".into(), 2)]);
        let turned = document.rotate_pages(&[0, 2], 1).unwrap();
        assert_eq!((turned.page_turn(0), turned.page_turn(1), turned.page_turn(2)), (180, 90, 90));
        // Fields go with their pages.
        let without = four().delete_pages(&[1]).unwrap();
        assert!(without.file.get(&without.form_dict(), "Fields").array().unwrap().is_empty());
    }

    #[test]
    fn copes_with_wrong_counts_and_pages_listed_twice() {
        for (count, kids) in [(1, "4 0 R"), (9, "4 0 R"), (3, "4 0 R 3 0 R")] {
            let file = format!(
                "%PDF-1.7\n1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj\n\
                 2 0 obj <</Type/Pages/Count {count}/Kids[3 0 R 6 0 R]/MediaBox[0 0 100 110]>> endobj\n\
                 6 0 obj <</Type/Pages/Parent 2 0 R/Count 2/Kids[{kids} 5 0 R]>> endobj 3 0 obj <</Type/Page/Parent 2 0 R>> endobj\n\
                 4 0 obj <</Type/Page/Parent 6 0 R/MediaBox[0 0 100 120]>> endobj\n\
                 5 0 obj <</Type/Page/Parent 6 0 R/MediaBox[0 0 100 130]>> endobj trailer <</Root 1 0 R/Size 7>>"
            );
            let document = Document::open(file.into_bytes()).unwrap();
            assert_eq!(heights(&document.delete_pages(&[0]).unwrap()), [120.0, 130.0], "{count} {kids}");
            assert_eq!(heights(&document.move_pages(&[0], 3).unwrap()), [120.0, 130.0, 110.0], "{count} {kids}");
        }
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
