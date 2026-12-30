//! What a tagged document says about its text: which of it is a heading, a paragraph or a part of a list.
use crate::Document;
use crate::object::Object;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Role {
    Title,
    /// With its level, or 0 if it does not say.
    Heading(u8),
    Item,
    /// Text in a table.
    Cell,
    Text,
}

/// The number of an element, and what it is.
pub(crate) type Tag = (u32, Role);

const MOST: usize = 1_000_000;

#[derive(Default)]
pub(crate) struct Tags {
    /// By page and number of the marked content.
    found: HashMap<(usize, i64), Tag>,
    elements: u32,
}

impl Tags {
    pub fn new(document: &Document) -> Tags {
        let mut tags = Tags::default();
        let file = &document.file;
        let root = file.get(&file.trailer, "Root");
        let tree = root.dict().map(|r| file.get(r, "StructTreeRoot")).unwrap_or_default();
        let Some(tree) = tree.dict() else { return tags };
        let names = file.get(tree, "RoleMap");
        let mut roles: HashMap<String, String> = HashMap::new();
        for (from, to) in names.dict().iter().flat_map(|d| &d.0) {
            roles.extend(file.resolve(to).name().map(|to| (from.to_string(), to.to_string())));
        }
        let pages: HashMap<u32, usize> = file.pages.iter().enumerate().filter_map(|(i, p)| Some((p.num?, i))).collect();
        // Not by calling itself, as damaged files can be nested very deeply.
        let mut waiting = vec![(tree.raw("K").clone(), None::<usize>, None::<Tag>)];
        let mut seen = HashSet::new();
        while let Some((node, page, tag)) = waiting.pop() {
            if tags.found.len() > MOST || seen.len() > MOST {
                break;
            }
            if let Object::Ref(num, _) = node
                && !seen.insert(num)
            {
                continue;
            }
            let node = file.resolve(&node);
            let page_of = |dict: &crate::object::Dict| if let Object::Ref(n, _) = dict.raw("Pg") { pages.get(n).copied() } else { None };
            match &node {
                Object::Array(all) => waiting.extend(all.iter().rev().take(MOST).map(|o| (o.clone(), page, tag))),
                Object::Int(number) => {
                    if let (Some(page), Some(tag)) = (page, tag) {
                        tags.found.insert((page, *number), tag);
                    }
                }
                Object::Dict(dict) => {
                    let page = page_of(dict).or(page);
                    if let Some(number) = file.get(dict, "MCID").int() {
                        if let (Some(page), Some(tag)) = (page, tag) {
                            tags.found.insert((page, number), tag);
                        }
                        continue;
                    }
                    let name = file.get(dict, "S");
                    let mut name = name.name().unwrap_or_default();
                    for _ in 0..8 {
                        match roles.get(name) {
                            Some(other) if role(name).is_none() => name = other,
                            _ => break,
                        }
                    }
                    tags.elements += 1;
                    let inherited = tag.map(|t| t.1);
                    let tag = match (role(name), inherited) {
                        // A paragraph in a list or a table is still a part of that.
                        (Some(Role::Text), Some(outer @ (Role::Item | Role::Cell))) => Some((tags.elements, outer)),
                        (Some(role), _) => Some((tags.elements, role)),
                        (None, _) => tag,
                    };
                    waiting.push((dict.raw("K").clone(), page, tag));
                }
                _ => {}
            }
        }
        tags
    }

    pub fn get(&self, page: usize, number: i64) -> Option<Tag> {
        self.found.get(&(page, number)).copied()
    }
}

fn role(name: &str) -> Option<Role> {
    Some(match name {
        "Title" => Role::Title,
        "H" => Role::Heading(0),
        "H1" | "H2" | "H3" | "H4" | "H5" | "H6" => Role::Heading(name.as_bytes()[1] - b'0'),
        "LI" => Role::Item,
        "TD" | "TH" => Role::Cell,
        "P" | "Caption" | "BlockQuote" | "TOCI" | "Note" | "Code" | "BibEntry" => Role::Text,
        _ => return None,
    })
}
