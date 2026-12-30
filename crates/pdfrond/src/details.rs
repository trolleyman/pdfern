//! What a file says about itself: its title, who wrote it and so on.
use crate::annotate::string;
use crate::links::decode_text;
use crate::object::{Data, Dict, Object, Stream};
use crate::{Document, Error, document::File, running};

/// What people write about a document. Empty where there is nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Details {
    pub title: String,
    pub author: String,
    pub subject: String,
    pub keywords: String,
}

/// What programs write about it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Origin {
    /// Dates as they are in the file, such as `D:20261229120000Z`.
    pub created: Option<String>,
    pub modified: Option<String>,
    /// The program it was written with, and the one that made a PDF of it.
    pub application: Option<String>,
    pub producer: Option<String>,
}

/// Annotations that people make, which can have their name. The same key is the name of a field in others.
const BY_PEOPLE: [&str; 15] = [
    "Text", "FreeText", "Line", "Square", "Circle", "Polygon", "PolyLine", "Highlight", "Underline", "Squiggly", "StrikeOut", "Stamp", "Caret", "Ink",
    "FileAttachment",
];

/// Metadata in XML with another title, if it has one.
fn retitled(text: &str, title: &str) -> Option<String> {
    let start = text.find("<dc:title")?;
    let end = start + text[start..].find("</dc:title>")?;
    let item = start + text[start..end].find("<rdf:li")?;
    let from = item + text[item..end].find('>')? + 1;
    let to = from + text[from..end].find("</rdf:li>")?;
    let title = title.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    Some([&text[..from], &title, &text[to..]].concat())
}

/// The same without something it says, either as an element or as an attribute.
fn without(text: &str, name: &str) -> String {
    let mut out = text.to_string();
    let mut from = 0;
    while let Some(at) = out[from..].find(name).map(|i| from + i) {
        let after = &out[at + name.len()..];
        let end = if out[..at].ends_with('<') && after.starts_with(|c: char| c.is_whitespace() || matches!(c, '>' | '/')) {
            let open = after.find('>').map(|i| at + name.len() + i + 1);
            let close = format!("</{name}>");
            open.and_then(|open| match out[..open].ends_with("/>") {
                true => Some((at - 1, open)),
                false => out[open..].find(&close).map(|i| (at - 1, open + i + close.len())),
            })
        } else if out[..at].ends_with(char::is_whitespace) && after.trim_start().starts_with('=') {
            let value = after.trim_start()[1..].trim_start();
            let start = out.len() - value.len();
            let quote = value.chars().next().filter(|c| matches!(c, '"' | '\''));
            quote.and_then(|q| value[1..].find(q)).map(|i| (at, start + i + 2))
        } else {
            None
        };
        match end {
            Some((start, end)) => {
                out.replace_range(start..end, "");
                from = start;
            }
            None => from = at + name.len(),
        }
    }
    out
}

/// A photo without what cameras and programs write in it, such as the place. None if there is nothing like that.
fn plain_photo(data: &[u8]) -> Option<Vec<u8>> {
    let mut out = data.strip_prefix(&[0xFF, 0xD8]).map(|_| data[..2].to_vec())?;
    let mut at = 2;
    loop {
        let [0xFF, kind, high, low] = *data.get(at..at + 4)? else { return None };
        // The picture itself comes last.
        if kind == 0xDA {
            break;
        }
        let end = at + 2 + u16::from_be_bytes([high, low]) as usize;
        let part = data.get(at..end).filter(|p| p.len() >= 4)?;
        // Exif and XMP, what Photoshop adds, and comments.
        if !matches!(kind, 0xE1 | 0xED | 0xFE) {
            out.extend(part);
        }
        at = end;
    }
    out.extend(&data[at..]);
    (out.len() < data.len()).then_some(out)
}

/// An object without what tells about people, if it has such a thing. What it only refers to is left alone.
fn impersonal(file: &File, object: &Object, depth: usize) -> Option<Object> {
    if depth > 20 {
        return None;
    }
    let in_dict = |old: &Dict| {
        let mut dict = old.clone();
        let mut changed = dict.0.remove("Metadata").is_some();
        // Headers and watermarks could not be changed any more.
        if !running::is_running(file, old) && dict.0.remove("PieceInfo").is_some() {
            dict.0.remove("LastModified");
            changed = true;
        }
        if file.get(old, "Subtype").name().is_some_and(|s| BY_PEOPLE.contains(&s)) && old.has("Rect") {
            for key in ["T", "M", "CreationDate"] {
                changed |= dict.0.remove(key).is_some();
            }
        }
        for value in dict.0.values_mut() {
            if let Some(new) = impersonal(file, value, depth + 1) {
                *value = new;
                changed = true;
            }
        }
        changed.then_some(dict)
    };
    match object {
        Object::Dict(old) => in_dict(old).map(|d| Object::Dict(d.into())),
        Object::Array(all) => {
            let new: Vec<_> = all.iter().map(|o| impersonal(file, o, depth + 1)).collect();
            let changed = new.iter().any(Option::is_some);
            changed.then(|| Object::Array(new.into_iter().zip(all.iter()).map(|(n, o)| n.unwrap_or(o.clone())).collect::<Vec<_>>().into()))
        }
        Object::Stream(old) => {
            let dict = in_dict(&old.dict);
            let is_photo = matches!(&file.filters(old)[..], [(name, _)] if matches!(name.as_str(), "DCTDecode" | "DCT"));
            let photo = is_photo.then(|| plain_photo(file.bytes(old))).flatten();
            if dict.is_none() && photo.is_none() {
                return None;
            }
            let data = photo.map_or(old.data.clone(), |p| Data::Owned(p.into()));
            Some(Object::Stream(Stream { dict: dict.unwrap_or(old.dict.clone()), data }.into()))
        }
        _ => None,
    }
}

impl Document {
    fn info(&self) -> Dict {
        self.file.get(&self.file.trailer, "Info").dict().cloned().unwrap_or_default()
    }

    pub fn title(&self) -> Option<String> {
        Some(self.details().title).filter(|t| !t.is_empty())
    }

    /// A version with another title, or none if it is empty.
    pub fn with_title(&self, title: &str) -> Result<Document, Error> {
        self.with_details(&Details { title: title.into(), ..self.details() })
    }

    pub fn details(&self) -> Details {
        let info = self.info();
        let text = |key| self.file.get(&info, key).str().map(|s| decode_text(s).trim().to_string()).unwrap_or_default();
        Details { title: text("Title"), author: text("Author"), subject: text("Subject"), keywords: text("Keywords") }
    }

    pub fn origin(&self) -> Origin {
        let info = self.info();
        let text = |key| self.file.get(&info, key).str().map(|s| decode_text(s).trim().to_string()).filter(|t| !t.is_empty());
        Origin { created: text("CreationDate"), modified: text("ModDate"), application: text("Creator"), producer: text("Producer") }
    }

    pub fn with_details(&self, new: &Details) -> Result<Document, Error> {
        let old = self.details();
        let mut info = self.info();
        // With what the metadata in XML calls them. Newer programs look there first.
        let all: [(&str, &str, &str, &[&str]); 4] = [
            ("Title", &old.title, &new.title, &[]),
            ("Author", &old.author, &new.author, &["dc:creator"]),
            ("Subject", &old.subject, &new.subject, &["dc:description"]),
            ("Keywords", &old.keywords, &new.keywords, &["pdf:Keywords", "dc:subject"]),
        ];
        let root = self.file.get(&self.file.trailer, "Root");
        let metadata = if let Some(Object::Ref(num, _)) = root.dict().map(|r| r.raw("Metadata")) { Some(*num) } else { None };
        let stream = metadata.and_then(|num| Some((num, self.file.object(num).stream()?.clone())));
        let mut xml = stream.as_ref().and_then(|(_, s)| String::from_utf8(self.file.decode(s)).ok());
        let before = xml.clone();
        for (key, old, new, names) in all {
            if old == new {
                continue;
            }
            if new.is_empty() {
                info.0.remove(key);
            } else {
                info.0.insert(key.into(), string(new));
            }
            let Some(text) = &mut xml else { continue };
            if key == "Title" {
                *text = retitled(text, new).unwrap_or(std::mem::take(text));
            }
            // Without them there, programs show the ones above.
            for name in names {
                *text = without(text, name);
            }
        }
        let num = if let Object::Ref(num, _) = self.file.trailer.raw("Info") { *num } else { self.file.fresh_number() };
        let mut changes = vec![(num, Object::Dict(info.into()))];
        if let (Some((num, stream)), Some(xml)) = (&stream, xml.filter(|x| Some(x) != before.as_ref())) {
            let mut dict = stream.dict.clone();
            dict.0.remove("Filter");
            dict.0.remove("DecodeParms");
            changes.push((*num, Object::Stream(Stream { dict, data: Data::Owned(xml.into_bytes().into()) }.into())));
        }
        let mut new = self.with(changes);
        new.file.trailer.0.insert("Info".into(), Object::Ref(num, self.file.generation(num)));
        Ok(new)
    }

    /// A version without who made it, when and with what, without names on comments, and without what cameras write in photos. The
    /// title, subject and keywords stay. None if there is nothing of the kind.
    pub fn without_personal(&self) -> Result<Option<Document>, Error> {
        if !self.signatures().is_empty() {
            return Err(Error("the document is signed, and the signature would no longer be valid".into()));
        }
        let info = self.info();
        let mut kept = info.clone();
        kept.0.retain(|k, _| matches!(&**k, "Title" | "Subject" | "Keywords" | "Trapped"));
        let mut changes: Vec<_> = self.file.objects().iter().filter_map(|(num, o)| Some((*num, impersonal(&self.file, o, 0)?))).collect();
        if changes.is_empty() && kept.0.len() == info.0.len() {
            return Ok(None);
        }
        let num = if let Object::Ref(num, _) = self.file.trailer.raw("Info") { *num } else { self.file.fresh_number() };
        changes.push((num, Object::Dict(kept.into())));
        let mut new = self.with(changes);
        new.file.trailer.0.insert("Info".into(), Object::Ref(num, self.file.generation(num)));
        // Adding to the file would keep all of it.
        new.file.anew = true;
        Ok(Some(new.change_root(|_, root| root.0.remove("Perms").map(|_| vec![]))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = "<x:xmpmeta><rdf:Description pdf:Producer=\"Maker\" pdf:Keywords='old, words'><dc:title><rdf:Alt><rdf:li xml:lang=\"x-default\">Old\
        </rdf:li></rdf:Alt></dc:title><dc:creator><rdf:Seq><rdf:li>Robin Moss</rdf:li></rdf:Seq></dc:creator><dc:subject/><dc:description>About\
        </dc:description></rdf:Description></x:xmpmeta>";

    fn photo() -> Vec<u8> {
        [&[0xFF, 0xD8, 0xFF, 0xE0, 0, 4, 1, 2][..], &[0xFF, 0xE1, 0, 8], b"Secret", &[0xFF, 0xDA, 0, 2, 9, 9, 0xFF, 0xD9]].concat()
    }

    fn sample() -> Document {
        let mut data = b"%PDF-1.7\n1 0 obj <</Type/Catalog/Pages 2 0 R/Metadata 5 0 R>> endobj\n2 0 obj <</Type/Pages/Count 1/Kids[3 0 R]>> endobj\n".to_vec();
        data.extend(b"3 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 200 100]/LastModified(D:2026)/PieceInfo<</A(Secret)>>/Resources<</XObject<</I 7 0 R>>>>\
            /Annots[<</Type/Annot/Subtype/Highlight/Rect[1 1 9 9]/T(Secret)/Contents(Note)>> <</Subtype/Widget/FT/Tx/Rect[1 1 9 9]/T(field)>>]>> endobj\n");
        data.extend(format!("5 0 obj <</Type/Metadata/Subtype/XML/Length {}>> stream\n{XML}\nendstream endobj\n", XML.len()).bytes());
        data.extend(b"6 0 obj <</Title(Old)/Author(Robin Moss)/Company(Secret)/Creator(Writer)/CreationDate(D:20261229)>> endobj\n");
        data.extend(format!("7 0 obj <</Subtype/Image/Width 1/Height 1/Filter/DCTDecode/Length {}>> stream\n", photo().len()).bytes());
        data.extend(photo());
        data.extend(b"\nendstream endobj\ntrailer <</Root 1 0 R/Info 6 0 R>>");
        Document::open(data).unwrap()
    }

    fn has(data: &[u8], text: &str) -> bool {
        data.windows(text.len()).any(|w| w == text.as_bytes())
    }

    #[test]
    fn details_change() {
        let old = sample();
        let new = Details { title: "New & good".into(), author: "Zo\u{EB} \u{6797}".into(), subject: String::new(), keywords: "fern, moss".into() };
        let made = Document::open(old.with_details(&new).unwrap().save_anew()).unwrap();
        assert_eq!(made.details(), new);
        assert_eq!(made.origin(), Origin { created: Some("D:20261229".into()), application: Some("Writer".into()), ..Default::default() });
        let data = made.save_anew();
        assert!(has(&data, "New &amp; good") && has(&data, "pdf:Producer=\"Maker\"") && !has(&data, "Robin") && !has(&data, "old, words") && !has(&data, "dc:subject"));
        // What did not change stays in both places.
        let only = old.with_title("Else").unwrap();
        assert!(only.details().author == "Robin Moss" && has(&only.save_anew(), "dc:creator"));
    }

    #[test]
    fn personal_information_goes_for_good() {
        let new = sample().without_personal().unwrap().unwrap();
        // Also in what is saved first, which has nothing of the old version.
        let data = new.save();
        for gone in ["Secret", "Robin", "Writer", "20261229", "Metadata"] {
            assert!(!has(&data, gone), "{gone}");
        }
        let new = Document::open(data).unwrap();
        assert!(new.title().as_deref() == Some("Old") && has(&new.save(), "(field)") && has(&new.save(), "(Note)"));
        assert!(new.without_personal().unwrap().is_none());
    }

    #[test]
    fn odd_photos_and_xml() {
        assert_eq!(plain_photo(&photo()).unwrap().len(), photo().len() - 10);
        for end in 0..photo().len() {
            plain_photo(&photo()[..end]);
        }
        for end in (0..XML.len()).filter(|e| XML.is_char_boundary(*e)) {
            for name in ["dc:creator", "pdf:Keywords", "dc:subject", "dc:title"] {
                assert!(without(&XML[..end], name).len() <= end);
            }
        }
    }
}
