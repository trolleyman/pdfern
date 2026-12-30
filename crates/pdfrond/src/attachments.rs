//! Files within a document: those that belong to it as a whole, and those that are pinned to a page.
use crate::annotate::{compressed, string};
use crate::document::File;
use crate::links::decode_text;
use crate::object::{Dict, Object};
use crate::{Document, Error};
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

/// Which one it is.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum AttachmentId {
    /// By its key in the list of the document.
    Listed(Vec<u8>),
    /// By its page and its place among the annotations there.
    Pinned(usize, usize),
}

#[derive(Clone, PartialEq, Debug)]
pub struct Attachment {
    pub id: AttachmentId,
    /// Never with folders.
    pub name: String,
    /// In bytes, as far as the file says.
    pub size: Option<usize>,
    pub description: String,
}

impl Attachment {
    pub fn page(&self) -> Option<usize> {
        if let AttachmentId::Pinned(page, _) = self.id { Some(page) } else { None }
    }
}

type Listed = BTreeMap<Vec<u8>, Object>;

fn read_tree(file: &File, node: &Object, seen: &mut HashSet<u32>, depth: usize, found: &mut Listed) {
    if depth > 32 || matches!(node, Object::Ref(n, _) if !seen.insert(*n)) {
        return;
    }
    let node = file.resolve(node);
    let Some(node) = node.dict() else { return };
    for pair in file.get(node, "Names").array().unwrap_or_default().chunks_exact(2) {
        if let Some(key) = file.resolve(&pair[0]).str() {
            found.entry(key.to_vec()).or_insert_with(|| pair[1].clone());
        }
    }
    for kid in file.get(node, "Kids").array().unwrap_or_default() {
        read_tree(file, kid, seen, depth + 1, found);
    }
}

/// What a file is called, whatever the document says about folders.
fn plain_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let clean: String = last.chars().filter(|c| !c.is_control()).collect();
    let clean = clean.trim();
    if clean.is_empty() || clean.chars().all(|c| c == '.') { "Attachment".into() } else { clean.into() }
}

impl Document {
    fn names(&self) -> Dict {
        let root = self.file.get(&self.file.trailer, "Root");
        root.dict().map(|r| self.file.get(r, "Names")).and_then(|n| n.dict().cloned()).unwrap_or_default()
    }

    fn listed(&self) -> Listed {
        let mut found = Listed::new();
        read_tree(&self.file, self.names().raw("EmbeddedFiles"), &mut HashSet::new(), 0, &mut found);
        found
    }

    /// The stream with the contents.
    fn embedded(&self, spec: &Dict) -> Option<Object> {
        let files = self.file.get(spec, "EF");
        let files = files.dict()?;
        ["UF", "F", "Unix", "Mac", "DOS"].into_iter().map(|k| files.raw(k)).find(|o| self.file.resolve(o).stream().is_some()).cloned()
    }

    fn describe(&self, id: AttachmentId, spec: &Object) -> Option<Attachment> {
        let spec = self.file.resolve(spec);
        let spec = spec.dict()?;
        let stream = self.file.resolve(&self.embedded(spec)?);
        let text = |key: &str| self.file.get(spec, key).str().map(decode_text).filter(|t| !t.trim().is_empty());
        let params = self.file.get(&stream.stream()?.dict, "Params");
        let size = params.dict().and_then(|p| self.file.get(p, "Size").int()).and_then(|s| usize::try_from(s).ok());
        Some(Attachment { id, name: plain_name(&text("UF").or(text("F")).unwrap_or_default()), size, description: text("Desc").unwrap_or_default() })
    }

    /// All of them: first those of the document, then those on its pages.
    pub fn attachments(&self) -> Vec<Attachment> {
        let mut found: Vec<Attachment> = self.listed().into_iter().filter_map(|(key, spec)| self.describe(AttachmentId::Listed(key), &spec)).collect();
        found.sort_by_key(|a| a.name.to_lowercase());
        for page in 0..self.page_count() {
            let Some(dict) = self.file.pages.get(page).map(|p| p.dict.clone()) else { continue };
            for (at, a) in self.file.get(&dict, "Annots").array().unwrap_or_default().iter().enumerate() {
                let a = self.file.resolve(a);
                let Some(a) = a.dict().filter(|a| self.file.get(a, "Subtype").name() == Some("FileAttachment")) else { continue };
                found.extend(self.describe(AttachmentId::Pinned(page, at), a.raw("FS")));
            }
        }
        found
    }

    fn spec_of(&self, id: &AttachmentId) -> Result<Object, Error> {
        let missing = || Error("it is not there any more".into());
        match id {
            AttachmentId::Listed(key) => self.listed().remove(key).ok_or_else(missing),
            AttachmentId::Pinned(page, at) => {
                let list = self.file.get(&self.page(*page)?.dict, "Annots");
                let a = self.file.resolve(list.array().and_then(|l| l.get(*at)).ok_or_else(missing)?);
                Ok(a.dict().ok_or_else(missing)?.raw("FS").clone())
            }
        }
    }

    pub fn attachment_data(&self, id: &AttachmentId) -> Result<Vec<u8>, Error> {
        let spec = self.file.resolve(&self.spec_of(id)?);
        let stream = spec.dict().and_then(|s| self.embedded(s)).map(|s| self.file.resolve(&s));
        let stream = stream.as_ref().and_then(|s| s.stream()).ok_or(Error("it has no contents".into()))?;
        Ok(self.file.decode(stream))
    }

    /// With another list, as a tree of a single part.
    fn with_listed(&self, all: Listed, mut changes: Vec<(u32, Object)>) -> Document {
        let mut names = self.names();
        if all.is_empty() {
            names.0.remove("EmbeddedFiles");
        } else {
            let pairs = all.into_iter().flat_map(|(key, spec)| [Object::Str(key.into()), spec]).collect::<Vec<_>>();
            let mut tree = Dict::default();
            tree.0.insert("Names".into(), Object::Array(pairs.into()));
            let num = self.file.fresh_number();
            changes.push((num, Object::Dict(tree.into())));
            names.0.insert("EmbeddedFiles".into(), Object::Ref(num, 0));
        }
        self.change_root(move |_, root| {
            if names.0.is_empty() {
                root.0.remove("Names");
            } else {
                root.0.insert("Names".into(), Object::Dict(names.into()));
            }
            Some(changes)
        })
    }

    /// A version with one more file. `date` is as in `D:20261230120000Z`. If there is one with that name, it gets a number.
    pub fn with_attachment(&self, name: &str, data: &[u8], date: &str) -> Document {
        let mut all = self.listed();
        let taken: HashSet<String> = self.attachments().into_iter().map(|a| a.name.to_lowercase()).collect();
        let name = plain_name(name);
        let (stem, end) = match name.rfind('.').filter(|i| *i > 0) {
            Some(dot) => name.split_at(dot),
            None => (name.as_str(), ""),
        };
        let free = std::iter::once(name.clone()).chain((2..).map(|n| format!("{stem} ({n}){end}")));
        let name = free.into_iter().find(|n| !taken.contains(&n.to_lowercase())).unwrap_or_default();
        let Object::Str(first) = string(&name) else { return self.with([]) };
        // Another file can have the key without having the name.
        let mut key = first.to_vec();
        while all.contains_key(&key) {
            key.push(b'_');
        }
        let mut params = Dict::default();
        params.0.insert("Size".into(), Object::Int(data.len() as i64));
        params.0.insert("ModDate".into(), string(date));
        let mut about = Dict::default();
        about.0.insert("Type".into(), Object::Name("EmbeddedFile".into()));
        about.0.insert("Params".into(), Object::Dict(params.into()));
        let (stream, spec_num) = (self.file.fresh_number(), self.file.fresh_number());
        let mut files = Dict::default();
        let mut spec = Dict::default();
        spec.0.insert("Type".into(), Object::Name("Filespec".into()));
        for key in ["F", "UF"] {
            files.0.insert(key.into(), Object::Ref(stream, 0));
            spec.0.insert(key.into(), string(&name));
        }
        spec.0.insert("EF".into(), Object::Dict(files.into()));
        all.insert(key, Object::Ref(spec_num, 0));
        self.with_listed(all, vec![(stream, compressed(about, data)), (spec_num, Object::Dict(spec.into()))])
    }

    pub fn rename_attachment(&self, id: &AttachmentId, name: &str) -> Result<Document, Error> {
        let old = self.spec_of(id)?;
        let mut spec = self.file.resolve(&old).dict().cloned().ok_or(Error("it is not there any more".into()))?;
        for key in ["F", "UF"] {
            spec.0.insert(key.into(), string(&plain_name(name)));
        }
        let spec = Object::Dict(spec.into());
        if let Object::Ref(num, _) = old {
            return Ok(self.with([(num, spec)]));
        }
        match id {
            AttachmentId::Listed(key) => {
                let mut all = self.listed();
                all.insert(key.clone(), spec);
                Ok(self.with_listed(all, vec![]))
            }
            AttachmentId::Pinned(page, at) => {
                let page = self.page(*page)?;
                let mut list = self.file.get(&page.dict, "Annots").array().unwrap_or_default().to_vec();
                let mut a = self.file.resolve(&list[*at]).dict().cloned().unwrap_or_default();
                a.0.insert("FS".into(), spec);
                let a = Object::Dict(a.into());
                if let Object::Ref(num, _) = list[*at] {
                    return Ok(self.with([(num, a)]));
                }
                list[*at] = a;
                let mut dict = (*page.dict).clone();
                dict.0.insert("Annots".into(), Object::Array(list.into()));
                let num = page.num.ok_or(Error("this page is stored in a way that can't be edited".into()))?;
                Ok(self.with([(num, Object::Dict(Arc::new(dict)))]))
            }
        }
    }

    pub fn remove_attachment(&self, id: &AttachmentId) -> Result<Document, Error> {
        let mut new = match id {
            AttachmentId::Listed(key) => {
                let mut all = self.listed();
                all.remove(key).ok_or(Error("it is not there any more".into()))?;
                self.with_listed(all, vec![])
            }
            AttachmentId::Pinned(page, at) => self.remove_several(*page, &[*at])?,
        };
        // It must not stay in the file, unless that would break a signature.
        new.file.anew |= self.signatures().is_empty();
        Ok(new)
    }

    /// Without those of the document as a whole.
    pub fn without_listed_attachments(&self) -> Document {
        self.with_listed(Listed::new(), vec![])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_come_and_go() {
        let empty = Document::blank(200.0, 200.0).unwrap();
        assert!(empty.attachments().is_empty());
        let one = empty.with_attachment("a/b\\Zahlen \u{e4}.csv", b"1,2,3", "D:20261230120000Z");
        let two = one.with_attachment("Zahlen \u{e4}.csv", b"4", "D:20261230120000Z").with_attachment("notes.txt", b"", "D:20261230120000Z");
        let two = Document::open(two.save()).unwrap();
        let all = two.attachments();
        let names: Vec<&str> = all.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["notes.txt", "Zahlen \u{e4} (2).csv", "Zahlen \u{e4}.csv"]);
        assert_eq!((all[2].size, two.attachment_data(&all[2].id).unwrap()), (Some(5), b"1,2,3".to_vec()));
        let renamed = two.rename_attachment(&all[2].id, "../new.csv").unwrap();
        assert!(renamed.attachments().iter().any(|a| a.name == "new.csv" && a.size == Some(5)));
        let less = Document::open(two.remove_attachment(&all[2].id).unwrap().save()).unwrap();
        assert_eq!(less.attachments().len(), 2);
        assert!(less.attachment_data(&all[2].id).is_err());
        assert!(two.without_listed_attachments().attachments().is_empty());
    }

    #[test]
    fn files_on_pages_are_found() {
        let file = "%PDF-1.7\n1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj\n2 0 obj <</Type/Pages/Count 1/Kids[3 0 R]>> endobj\n\
            3 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 99 99]/Annots[<</Subtype/FileAttachment/Rect[9 9 20 20]/FS<</F(x.txt)/EF<</F 4 0 R>>>>>>]>> endobj\n\
            4 0 obj <</Length 2>> stream\nhi\nendstream endobj\ntrailer <</Root 1 0 R>>";
        let old = Document::open(file.as_bytes().to_vec()).unwrap();
        let all = old.attachments();
        assert_eq!((all.len(), all[0].page(), old.attachment_data(&all[0].id).unwrap()), (1, Some(0), b"hi".to_vec()));
        assert_eq!(old.rename_attachment(&all[0].id, "y.txt").unwrap().attachments()[0].name, "y.txt");
        assert!(old.remove_attachment(&all[0].id).unwrap().attachments().is_empty());
    }
}
