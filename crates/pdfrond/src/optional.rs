//! Layers, which the format calls optional content: parts of pages that can be shown and hidden.
//!
//! What is shown by choice is kept beside the document rather than in it, and is the same for all of its versions. So it is no change
//! that would have to be saved, and undoing something else does not touch it.
use crate::document::File;
use crate::links::decode_text;
use crate::object::{Dict, Object};
use crate::{Document, Error};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, RwLock};

/// The layers that somebody chose to show or hide, by number.
pub(crate) type Chosen = Arc<RwLock<HashMap<u32, bool>>>;

/// How deep the list of layers can go.
const DEEPEST: usize = 16;

#[derive(Clone, PartialEq, Debug)]
pub struct Layer {
    /// `None` for a mere heading.
    pub id: Option<u32>,
    pub name: String,
    /// How far in it is, with 0 for the outermost.
    pub level: usize,
    pub shown: bool,
    /// The document asks for this one to stay as it is.
    pub locked: bool,
}

fn refs(list: &Object) -> Vec<u32> {
    let list = list.array().unwrap_or_default().iter();
    list.filter_map(|o| if let Object::Ref(n, _) = o { Some(*n) } else { None }).collect()
}

/// What the document says about its layers, and how they are to be at the start.
fn properties(file: &File) -> Option<(Dict, Dict)> {
    let root = file.get(&file.trailer, "Root");
    let properties = file.get(root.dict()?, "OCProperties").dict()?.clone();
    let config = file.get(&properties, "D").dict().cloned().unwrap_or_default();
    Some((properties, config))
}

/// The layers that are hidden at the start.
pub(crate) fn hidden_at_first(file: &File) -> HashSet<u32> {
    let Some((properties, config)) = properties(file) else { return HashSet::new() };
    let mut out = HashSet::new();
    if file.get(&config, "BaseState").name() == Some("OFF") {
        out.extend(refs(&file.get(&properties, "OCGs")));
        for shown in refs(&file.get(&config, "ON")) {
            out.remove(&shown);
        }
    }
    out.extend(refs(&file.get(&config, "OFF")));
    out
}

/// The layers that are hidden now.
pub(crate) fn hidden_now(file: &File, at_first: &Arc<HashSet<u32>>) -> Arc<HashSet<u32>> {
    let chosen = file.layers.read().unwrap();
    if chosen.is_empty() {
        return at_first.clone();
    }
    let mut out = (**at_first).clone();
    for (id, shown) in chosen.iter() {
        if *shown { out.remove(id) } else { out.insert(*id) };
    }
    out.into()
}

/// Whether what belongs to `content` is hidden: a layer, or a rule about some.
pub(crate) fn is_hidden(file: &File, content: &Object, hidden: &HashSet<u32>) -> bool {
    if content.is_null() {
        return false;
    }
    let is_off = |o: &Object| matches!(o, Object::Ref(n, _) if hidden.contains(n));
    if is_off(content) {
        return true;
    }
    let object = file.resolve(content);
    let Some(rule) = object.dict().filter(|d| d.has("OCGs") || d.has("VE")) else { return false };
    if let Some(shown) = is_met(file, rule.raw("VE"), hidden, 0) {
        return !shown;
    }
    let groups = match rule.raw("OCGs") {
        r @ Object::Ref(..) if file.resolve(r).array().is_none() => vec![r.clone()],
        o => file.resolve(o).array().unwrap_or_default().to_vec(),
    };
    if groups.is_empty() {
        return false;
    }
    let mut states = groups.iter().map(is_off);
    match file.get(rule, "P").name() {
        Some("AllOn") => states.any(|h| h),
        Some("AnyOff") => !states.any(|h| h),
        Some("AllOff") => !states.all(|h| h),
        _ => states.all(|h| h),
    }
}

/// What an expression such as `[/Or 5 0 R [/Not 6 0 R]]` comes to, or `None` if it is not one.
fn is_met(file: &File, expression: &Object, hidden: &HashSet<u32>, depth: usize) -> Option<bool> {
    if depth > DEEPEST {
        return None;
    }
    let resolved = file.resolve(expression);
    let Some(parts) = resolved.array() else {
        return if let Object::Ref(n, _) = expression { resolved.dict().map(|_| !hidden.contains(n)) } else { None };
    };
    let (how, rest) = parts.split_first()?;
    let mut rest = rest.iter().filter_map(|part| is_met(file, part, hidden, depth + 1));
    match file.resolve(how).name()? {
        "And" => Some(rest.all(|met| met)),
        "Or" => Some(rest.any(|met| met)),
        "Not" => rest.next().map(|met| !met),
        _ => None,
    }
}

/// Goes through the list in the order that the document gives it.
struct Listing<'a> {
    file: &'a File,
    all: HashSet<u32>,
    hidden: HashSet<u32>,
    locked: HashSet<u32>,
    seen: HashSet<u32>,
    out: Vec<Layer>,
}

impl Listing<'_> {
    fn add(&mut self, id: u32, level: usize) {
        // One that is listed twice would be two rows that do the same.
        if !self.all.contains(&id) || !self.seen.insert(id) {
            return;
        }
        let group = self.file.object(id);
        let name = group.dict().map(|d| self.file.get(d, "Name")).and_then(|n| n.str().map(decode_text)).unwrap_or_default();
        let name = if name.trim().is_empty() { "Layer".into() } else { name.trim().into() };
        self.out.push(Layer { id: Some(id), name, level, shown: !self.hidden.contains(&id), locked: self.locked.contains(&id) });
    }

    fn list(&mut self, list: &Object, level: usize) {
        if level > DEEPEST {
            return;
        }
        for entry in list.array().unwrap_or_default() {
            let resolved = self.file.resolve(entry);
            if let Some(inner) = resolved.array() {
                // A list belongs to the layer before it, or starts with a heading of its own.
                let heading = inner.first().map(|o| self.file.resolve(o)).and_then(|o| o.str().map(decode_text));
                let from = self.out.len();
                if let Some(name) = heading {
                    self.out.push(Layer { id: None, name: name.trim().into(), level, shown: true, locked: true });
                }
                self.list(&resolved, level + 1);
                if self.out.len() == from + 1 && self.out[from].id.is_none() {
                    // Nothing is below it.
                    self.out.pop();
                }
            } else if let Object::Ref(id, _) = entry {
                self.add(*id, level);
            }
        }
    }
}

impl Document {
    pub(crate) fn hidden_layers(&self) -> Arc<HashSet<u32>> {
        self.cache.hidden_layers(&self.file)
    }

    /// Whether something with this rule about layers is hidden now.
    pub(crate) fn is_layer_hidden(&self, rule: &Object) -> bool {
        !rule.is_null() && is_hidden(&self.file, rule, &self.hidden_layers())
    }

    /// The layers that the document lists, in its order.
    pub fn layers(&self) -> Vec<Layer> {
        let file = &self.file;
        let Some((properties, config)) = properties(file) else { return vec![] };
        let all = refs(&file.get(&properties, "OCGs"));
        let mut listing = Listing {
            file,
            all: all.iter().copied().collect(),
            hidden: (*self.hidden_layers()).clone(),
            locked: refs(&file.get(&config, "Locked")).into_iter().collect(),
            seen: HashSet::new(),
            out: vec![],
        };
        let order = file.get(&config, "Order");
        if order.array().is_some_and(|o| !o.is_empty()) {
            listing.list(&order, 0);
        } else {
            all.into_iter().for_each(|id| listing.add(id, 0));
        }
        listing.out
    }

    /// Shows or hides a layer, in all versions of this document. It is not part of what is saved.
    pub fn show_layer(&self, id: u32, shown: bool) {
        let mut others = vec![];
        if shown && let Some((_, config)) = properties(&self.file) {
            // Of some groups, only one shows at a time.
            for group in self.file.get(&config, "RBGroups").array().unwrap_or_default() {
                let group = refs(&self.file.resolve(group));
                if group.contains(&id) {
                    others.extend(group.into_iter().filter(|o| *o != id));
                }
            }
        }
        let mut chosen = self.file.layers.write().unwrap();
        chosen.extend(others.into_iter().map(|o| (o, false)));
        chosen.insert(id, shown);
    }

    /// Shows the layers as the document has them.
    pub fn reset_layers(&self) {
        self.file.layers.write().unwrap().clear();
    }

    /// Whether some layers are not as the document has them.
    pub fn has_changed_layers(&self) -> bool {
        self.hidden_layers() != self.cache.hidden_at_first(&self.file)
    }

    /// A version for other programs that has the layers as they are shown here, such as for printing.
    pub fn with_layers_as_shown(&self) -> Result<Document, Error> {
        if !self.has_changed_layers() {
            return Ok(self.clone_version());
        }
        let stuck = || Error("the layers of this document can't be changed".into());
        let (mut properties, mut config) = properties(&self.file).ok_or_else(stuck)?;
        let Object::Ref(root, _) = *self.file.trailer.raw("Root") else { return Err(stuck()) };
        let mut catalog = self.file.object(root).dict().cloned().ok_or_else(stuck)?;
        let mut hidden: Vec<u32> = self.hidden_layers().iter().copied().collect();
        hidden.sort_unstable();
        // The last one is for layers that change by themselves, such as when printing.
        for key in ["BaseState", "ON", "AS"] {
            config.0.remove(key);
        }
        config.0.insert("OFF".into(), Object::Array(hidden.into_iter().map(|n| Object::Ref(n, 0)).collect::<Vec<_>>().into()));
        properties.0.insert("D".into(), Object::Dict(config.into()));
        catalog.0.insert("OCProperties".into(), Object::Dict(properties.into()));
        let mut new = self.with([(root, Object::Dict(catalog.into()))]);
        new.cache = Default::default();
        new.file.layers = Default::default();
        Ok(new)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two squares, one of a layer that shows and one of a layer that does not.
    fn sample(config: &str) -> Document {
        let content = "/OC /A BDC 0 0 50 50 re f EMC /OC /B BDC 50 50 50 50 re f EMC";
        let file = format!(
            "%PDF-1.7\n1 0 obj <</Type/Catalog/Pages 2 0 R/OCProperties<</OCGs[5 0 R 6 0 R 7 0 R]/D<<{config}>>>>>> endobj\n\
            2 0 obj <</Type/Pages/Count 1/Kids[3 0 R]>> endobj\n\
            3 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 100 100]/Contents 4 0 R/Resources<</Properties<</A 5 0 R/B 6 0 R>>>>>> endobj\n\
            4 0 obj <</Length {}>> stream\n{content}\nendstream endobj\n\
            5 0 obj <</Type/OCG/Name(Ground)>> endobj\n6 0 obj <</Type/OCG/Name(Pipes)>> endobj\n7 0 obj <</Type/OCG/Name(Notes)>> endobj\n\
            trailer <</Root 1 0 R>>",
            content.len()
        );
        Document::open(file.into_bytes()).unwrap()
    }

    /// Whether the square of each of the first two layers is there.
    fn seen(document: &Document) -> (bool, bool) {
        let r = document.render(0, 1.0).unwrap();
        let dark = |x: usize, y: usize| r.rgba[(y * r.width as usize + x) * 4] < 100;
        (dark(25, 75), dark(75, 25))
    }

    #[test]
    fn layers_show_and_hide_without_a_change() {
        let old = sample("/OFF[6 0 R]");
        let names = |d: &Document| d.layers().iter().map(|l| (l.name.clone(), l.shown)).collect::<Vec<_>>();
        assert_eq!(names(&old), [("Ground".into(), true), ("Pipes".into(), false), ("Notes".into(), true)]);
        assert_eq!((seen(&old), old.has_changed_layers()), ((true, false), false));
        let before = old.save();
        old.show_layer(5, false);
        old.show_layer(6, true);
        assert_eq!((seen(&old), old.has_changed_layers()), ((false, true), true));
        // Other versions follow, and files do not.
        assert_eq!(seen(&old.rotate_page(0, 4).unwrap()), (false, true));
        assert_eq!(old.save(), before);
        let printed = Document::open(old.with_layers_as_shown().unwrap().save()).unwrap();
        assert_eq!((seen(&printed), printed.has_changed_layers()), ((false, true), false));
        old.reset_layers();
        assert_eq!(seen(&old), (true, false));
    }

    #[test]
    fn printing_leaves_nothing_to_chance() {
        let old = sample("/BaseState/OFF/ON[6 0 R]/AS[<</Event/Print/Category[/Print]/OCGs[5 0 R]>>]");
        assert_eq!(seen(&old), (false, true));
        old.show_layer(5, true);
        let printed = Document::open(old.with_layers_as_shown().unwrap().save()).unwrap();
        assert_eq!(seen(&printed), (true, true));
        assert_eq!(printed.layers().iter().map(|l| l.shown).collect::<Vec<_>>(), [true, true, false]);
        assert!(!properties(&printed.file).unwrap().1.has("AS"));
    }

    #[test]
    fn the_list_has_headings_and_levels() {
        let old = sample("/Order[5 0 R[6 0 R][(Office)7 0 R][(Empty)]5 0 R]/Locked[7 0 R]");
        let all: Vec<_> = old.layers().into_iter().map(|l| (l.id, l.name, l.level, l.locked)).collect();
        assert_eq!(all, [
            (Some(5), "Ground".into(), 0, false),
            (Some(6), "Pipes".into(), 1, false),
            (None, "Office".into(), 0, true),
            (Some(7), "Notes".into(), 1, true),
        ]);
        assert!(Document::blank(9.0, 9.0).unwrap().layers().is_empty());
    }

    #[test]
    fn rules_about_layers_hold() {
        let document = sample("");
        let hidden = |rule: &str, off: &[u32]| {
            let rule = crate::parser::Parser::new(rule.as_bytes(), 0).object();
            is_hidden(&document.file, &rule, &off.iter().copied().collect())
        };
        assert!(hidden("<</OCGs 5 0 R/P/AllOff>>", &[]));
        assert!(!hidden("<</OCGs[5 0 R 6 0 R]/P/AnyOff>>", &[6]));
        assert!(!hidden("<</OCGs[5 0 R 6 0 R]>>", &[6]));
        let rule = "<</OCGs 5 0 R/VE[/And 5 0 R[/Not 6 0 R]]>>";
        assert_eq!([hidden(rule, &[]), hidden(rule, &[6]), hidden(rule, &[5, 6])], [true, false, true]);
        // What makes no sense is left aside.
        assert!(!hidden("<</OCGs 5 0 R/VE[/Maybe 6 0 R]>>", &[6]));
    }

    #[test]
    fn one_of_a_group_replaces_the_others() {
        let old = sample("/OFF[6 0 R]/RBGroups[[5 0 R 6 0 R]]");
        old.show_layer(6, true);
        assert_eq!(seen(&old), (false, true));
        old.show_layer(6, false);
        assert_eq!(seen(&old), (false, false));
    }
}
