//! The zip file that an office file is, its parts, and how they refer to each other.
use crate::{Error, Result};
use roxmltree::{Document, Node};
use std::collections::HashMap;
use std::io::{Cursor, Read, Write};

/// More than this unpacked is not a document but an attack.
const MOST: u64 = 1 << 29;

pub struct Package {
    parts: HashMap<String, Vec<u8>>,
}

/// What one part says about another, or about an address.
#[derive(Clone, Debug, PartialEq)]
pub struct Relation {
    /// The last word of its type, such as `image`, `hyperlink` or `slideLayout`.
    pub kind: String,
    /// The name of the part, or an address if it is external.
    pub target: String,
    pub external: bool,
}

impl Package {
    pub fn open(data: &[u8]) -> Result<Package> {
        let broken = |_| Error("the file is damaged".into());
        let mut zip = zip::ZipArchive::new(Cursor::new(data)).map_err(broken)?;
        let mut parts = HashMap::new();
        let mut left = MOST;
        for i in 0..zip.len() {
            // Password protected files are not zip files at all, so this one is damaged. The rest may be fine.
            let Ok(file) = zip.by_index(i) else { continue };
            let Ok(name) = file.name().map(|n| n.trim_start_matches('/').to_string()) else { continue };
            let mut content = vec![];
            // A damaged part gives what comes before the damage.
            let _ = file.take(left + 1).read_to_end(&mut content);
            left = left.checked_sub(content.len() as u64).ok_or(Error("the file is too large".into()))?;
            parts.insert(name, content);
        }
        Ok(Package { parts })
    }

    /// One that was made here.
    pub fn of(parts: HashMap<String, Vec<u8>>) -> Package {
        Package { parts }
    }

    pub fn part(&self, name: &str) -> Option<&[u8]> {
        self.parts.get(name).map(Vec::as_slice)
    }

    /// The text of an XML part, to be parsed with `parse`.
    pub fn text(&self, name: &str) -> Option<String> {
        Some(decode(self.part(name)?))
    }

    /// The part that the file is about.
    pub fn main(&self) -> Option<String> {
        self.relations("").into_values().find(|r| r.kind == "officeDocument").map(|r| r.target)
    }

    /// What a part refers to, by id.
    pub fn relations(&self, part: &str) -> HashMap<String, Relation> {
        let (folder, file) = part.rsplit_once('/').unwrap_or(("", part));
        let name = if folder.is_empty() { format!("_rels/{file}.rels") } else { format!("{folder}/_rels/{file}.rels") };
        let Some(text) = self.text(&name) else { return HashMap::new() };
        let Ok(xml) = parse(&text) else { return HashMap::new() };
        let relation = |n: Node| {
            let target = n.attribute("Target")?;
            let external = n.attribute("TargetMode") == Some("External");
            let kind = n.attribute("Type")?.rsplit('/').next()?.to_string();
            let target = if external { target.to_string() } else { resolve(folder, target) };
            Some((n.attribute("Id")?.to_string(), Relation { kind, target, external }))
        };
        xml.root_element().children().filter_map(relation).collect()
    }
}

/// Text in UTF-8, or in UTF-16 if it says so.
pub fn decode(data: &[u8]) -> String {
    let utf16 = |swap: bool| {
        let unit = |b: &[u8]| if swap { u16::from_be_bytes([b[0], b[1]]) } else { u16::from_le_bytes([b[0], b[1]]) };
        String::from_utf16_lossy(&data[2..].chunks_exact(2).map(unit).collect::<Vec<_>>())
    };
    match data {
        [0xFF, 0xFE, ..] => utf16(false),
        [0xFE, 0xFF, ..] => utf16(true),
        _ => String::from_utf8_lossy(data).trim_start_matches('\u{feff}').to_string(),
    }
}

/// The name of a part that is named from within a folder.
fn resolve(folder: &str, target: &str) -> String {
    let mut path: Vec<&str> = if target.starts_with('/') { vec![] } else { folder.split('/').filter(|p| !p.is_empty()).collect() };
    for step in target.split('/') {
        match step {
            "" | "." => {}
            ".." => {
                path.pop();
            }
            step => path.push(step),
        }
    }
    path.join("/")
}

pub fn parse(text: &str) -> Result<Document<'_>> {
    Document::parse(text).map_err(|_| Error("the file is damaged".into()))
}

/// Shortcuts that go by the name without its namespace, as those differ between the two versions of the formats.
pub trait Xml<'a, 'input> {
    fn child(&self, name: &str) -> Option<Node<'a, 'input>>;
    fn all(&self, name: &str) -> impl Iterator<Item = Node<'a, 'input>>
    where
        'input: 'a;
    fn is(&self, name: &str) -> bool;
    /// An attribute, whatever its namespace.
    fn attr(&self, name: &str) -> Option<&'a str>;
    fn num(&self, name: &str) -> Option<f32>;
    /// The `val` attribute of a child.
    fn val(&self, name: &str) -> Option<&'a str>;
    /// Whether a child that stands for yes or no is there and says yes.
    fn flag(&self, name: &str) -> Option<bool>;
}

impl<'a, 'input> Xml<'a, 'input> for Node<'a, 'input> {
    fn child(&self, name: &str) -> Option<Node<'a, 'input>> {
        self.children().find(|n| n.is(name))
    }
    fn all(&self, name: &str) -> impl Iterator<Item = Node<'a, 'input>>
    where
        'input: 'a,
    {
        self.children().filter(move |n| n.is(name))
    }
    fn is(&self, name: &str) -> bool {
        self.is_element() && self.tag_name().name() == name
    }
    fn attr(&self, name: &str) -> Option<&'a str> {
        self.attributes().find(|a| a.name() == name).map(|a| a.value())
    }
    fn num(&self, name: &str) -> Option<f32> {
        self.attr(name)?.trim().parse().ok().filter(|v: &f32| v.is_finite())
    }
    fn val(&self, name: &str) -> Option<&'a str> {
        self.child(name)?.attr("val")
    }
    fn flag(&self, name: &str) -> Option<bool> {
        Some(!matches!(self.child(name)?.attr("val"), Some("0" | "false" | "off" | "none")))
    }
}

/// Points from the units of drawings, of which an inch has 914,400.
pub fn emu(v: f32) -> f32 {
    v / 12700.0
}

/// A new zip file for files that are compressed already, such as images.
pub struct Zip(zip::ZipWriter<Cursor<Vec<u8>>>, zip::DateTime);

impl Zip {
    /// The files in it get this time, written as in a PDF: `D:20261229170000`, with anything after it.
    pub fn new(time: &str) -> Zip {
        let part = |from: usize, to: usize| time.get(from..to)?.parse::<u16>().ok();
        let read = || {
            let [month, day, hour, minute, second] = [6, 8, 10, 12, 14].map(|at| part(at, at + 2).map(|v| v as u8));
            zip::DateTime::from_date_and_time(part(2, 6)?, month?, day?, hour?, minute?, second?).ok()
        };
        Zip(zip::ZipWriter::new(Cursor::new(vec![])), read().unwrap_or_default())
    }

    pub fn add(&mut self, name: &str, data: &[u8]) -> Result<()> {
        let failed = |e: String| Error(format!("the zip file could not be made: {e}"));
        let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        let options = options.last_modified_time(self.1);
        self.0.start_file(name, options).map_err(|e| failed(e.to_string()))?;
        self.0.write_all(data).map_err(|e| failed(e.to_string()))
    }

    pub fn finish(self) -> Result<Vec<u8>> {
        Ok(self.0.finish().map_err(|e| Error(format!("the zip file could not be made: {e}")))?.into_inner())
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A file made of parts, for tests.
    pub fn zipped(parts: &[(&str, &str)]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(vec![]));
        for (name, text) in parts {
            zip.start_file(*name, zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated)).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    /// The relations of a part, from an id, the last word of the type and the target.
    pub fn relations(all: &[(&str, &str, &str)]) -> String {
        let one = |(id, kind, target): &(&str, &str, &str)| {
            format!(r#"<Relationship Id="{id}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/{kind}" Target="{target}"/>"#)
        };
        let all: String = all.iter().map(one).collect();
        format!(r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{all}</Relationships>"#)
    }

    #[test]
    fn new_zip_files() {
        let mut zip = Zip::new("D:20261229170102+01'00'");
        zip.add("Caf\u{E9} - page 1.png", b"one").unwrap();
        zip.add("Caf\u{E9} - page 2.png", b"two").unwrap();
        let mut zip = zip::ZipArchive::new(Cursor::new(zip.finish().unwrap())).unwrap();
        let mut text = String::new();
        zip.by_name("Caf\u{E9} - page 2.png").unwrap().read_to_string(&mut text).unwrap();
        assert_eq!((zip.len(), text.as_str()), (2, "two"));
        assert_eq!(zip.by_index(0).unwrap().last_modified().unwrap().to_string(), "2026-12-29 17:01:02");
        assert!(Zip::new("").finish().is_ok());
    }

    #[test]
    fn follows_relations() {
        let main = relations(&[("rId1", "officeDocument", "word/document.xml")]);
        let of_main = relations(&[("rId4", "image", "../media/a.png"), ("rId5", "theme", "/word/theme/theme1.xml")]);
        let file = zipped(&[("_rels/.rels", &main), ("word/_rels/document.xml.rels", &of_main), ("word/document.xml", "<a/>")]);
        let package = Package::open(&file).unwrap();
        assert_eq!(package.main().as_deref(), Some("word/document.xml"));
        let all = package.relations("word/document.xml");
        assert_eq!((all["rId4"].target.as_str(), all["rId5"].target.as_str()), ("media/a.png", "word/theme/theme1.xml"));
        assert_eq!(crate::kind(&file), Some(crate::Kind::Word));
        assert_eq!(crate::kind(b"PK\x03\x04 nothing"), None);
    }
}
