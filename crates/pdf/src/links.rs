//! Links on pages, and bookmarks (called the outline in the PDF specification).
use crate::document::{File, Page};
use crate::object::{Dict, Object};
use crate::{Document, page_transform};
use std::collections::{HashMap, HashSet};
use tiny_skia::{Point, Rect};

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// A page, and the height on it in points from the top, if one is given.
    Page(usize, Option<f32>),
    /// A web or email address. Other kinds, such as programs and local files, are left out.
    Address(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    /// Its place in the list of annotations of the page.
    pub id: usize,
    /// x0, y0, x1, y1 in points from the top-left of the displayed page.
    pub rect: [f32; 4],
    pub target: Target,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Bookmark {
    /// The number of its object, which stays when it moves or changes.
    pub id: u32,
    pub title: String,
    /// 0 for the outermost ones. Those inside a bookmark follow it directly.
    pub depth: usize,
    /// Whether the file asks for those inside to be shown at first.
    pub open: bool,
    pub target: Option<Target>,
}

pub(crate) const MAX_BOOKMARKS: usize = 50_000;
pub(crate) const MAX_DEPTH: usize = 32;

/// What targets can refer to, collected once.
#[derive(Default)]
pub(crate) struct Targets {
    pages: HashMap<u32, usize>,
    names: HashMap<Vec<u8>, Object>,
}

impl Targets {
    pub fn new(file: &File) -> Targets {
        let mut targets = Targets::default();
        for (i, page) in file.pages.iter().enumerate() {
            if let Some(num) = page.num {
                targets.pages.entry(num).or_insert(i);
            }
        }
        let root = file.get(&file.trailer, "Root");
        let Some(root) = root.dict() else { return targets };
        if let Some(old) = file.get(root, "Dests").dict() {
            targets.names.extend(old.0.iter().map(|(k, v)| (name_bytes(k), v.clone())));
        }
        if let Some(names) = file.get(root, "Names").dict() {
            targets.read_names(file, names.raw("Dests"), &mut HashSet::new(), 0);
        }
        targets
    }

    fn read_names(&mut self, file: &File, node: &Object, seen: &mut HashSet<u32>, depth: usize) {
        if depth > MAX_DEPTH || matches!(node, Object::Ref(n, _) if !seen.insert(*n)) {
            return;
        }
        let node = file.resolve(node);
        let Some(node) = node.dict() else { return };
        for pair in file.get(node, "Names").array().unwrap_or_default().chunks_exact(2) {
            if let Some(key) = file.resolve(&pair[0]).str() {
                self.names.entry(key.to_vec()).or_insert_with(|| pair[1].clone());
            }
        }
        for kid in file.get(node, "Kids").array().unwrap_or_default() {
            self.read_names(file, kid, seen, depth + 1);
        }
    }

    fn destination(&self, file: &File, object: &Object, depth: usize) -> Option<Target> {
        if depth > 4 {
            return None;
        }
        let object = file.resolve(object);
        let named = |key: &[u8]| self.destination(file, self.names.get(key)?, depth + 1);
        match &object {
            Object::Str(key) => return named(key),
            Object::Name(key) => return named(&name_bytes(key)),
            Object::Dict(d) => return self.destination(file, d.raw("D"), depth + 1),
            _ => {}
        }
        let parts = object.array()?;
        let index = match parts.first()? {
            Object::Ref(num, _) => *self.pages.get(num)?,
            other => usize::try_from(other.int()?).ok()?,
        };
        let page = file.pages.get(index)?;
        let number = |i: usize| parts.get(i).and_then(|o| file.resolve(o).num());
        let (x, y) = match file.resolve(parts.get(1).unwrap_or(&Object::Null)).name() {
            Some("XYZ") => (number(2), number(3)),
            Some("FitH" | "FitBH") => (None, number(2)),
            Some("FitV" | "FitBV") => (number(2), None),
            Some("FitR") => (number(2), number(5)),
            _ => (None, None),
        };
        // On a page turned sideways, the horizontal position is what decides the height.
        let given = if page.rotate % 180 == 0 { y } else { x };
        let height = given.map(|_| {
            let mut p = Point::from_xy(x.unwrap_or(page.crop[0]) as f32, y.unwrap_or(page.crop[3]) as f32);
            page_transform(page, 1.0).map_point(&mut p);
            p.y.max(0.0)
        });
        Some(Target::Page(index, height.filter(|h| h.is_finite())))
    }

    /// The target of a link or bookmark. `current` is the page it is on.
    fn of(&self, file: &File, dict: &Dict, current: Option<usize>) -> Option<Target> {
        if dict.has("Dest") {
            return self.destination(file, dict.raw("Dest"), 0);
        }
        let action = file.get(dict, "A");
        let action = action.dict()?;
        match file.get(action, "S").name()? {
            "GoTo" => self.destination(file, action.raw("D"), 0),
            "URI" => address(file.get(action, "URI").str()?).map(Target::Address),
            "Named" => {
                let last = file.pages.len().checked_sub(1)?;
                let page = match file.get(action, "N").name()? {
                    "FirstPage" => 0,
                    "LastPage" => last,
                    "NextPage" => (current? + 1).min(last),
                    "PrevPage" => current?.saturating_sub(1),
                    _ => return None,
                };
                Some(Target::Page(page, None))
            }
            _ => None,
        }
    }
}

/// Names hold each byte as the char with the same value.
fn name_bytes(name: &str) -> Vec<u8> {
    name.chars().map(|c| c as u8).collect()
}

/// Accepts only addresses that are safe to hand to a browser or mail program.
fn address(bytes: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim();
    if text.is_empty() || text.chars().any(|c| c.is_control()) {
        return None;
    }
    let lower = text.to_ascii_lowercase();
    if ["http://", "https://", "mailto:"].iter().any(|s| lower.starts_with(s)) {
        Some(text.into())
    } else if lower.starts_with("www.") {
        Some(format!("https://{text}"))
    } else {
        None
    }
}

/// What someone typed as the address of a link, in full, or `None` if it is none that links here can have.
pub fn typed_address(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() || text.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let lower = text.to_ascii_lowercase();
    let is_mail = |t: &str| t.split_once('@').is_some_and(|(who, at)| !who.is_empty() && !who.contains('/') && at.len() > 2 && !at.contains(['/', '@']));
    let full = if let Some(mail) = lower.strip_prefix("mailto:") {
        is_mail(mail.split('?').next()?).then(|| text.to_string())?
    } else {
        let given = ["http://", "https://"].iter().find_map(|s| lower.starts_with(s).then_some(s.len()));
        let rest = &text[given.unwrap_or(0)..];
        let host = rest.split(['/', '?', '#']).next()?;
        // What follows a colon has to be a port. Before it could be the name of another kind of address.
        let (host, port) = host.rsplit_once(':').unwrap_or((host, "0"));
        let is_port = !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit());
        if given.is_none() && is_mail(text) && !text.contains(':') {
            format!("mailto:{text}")
        } else if host.is_empty() || !is_port || given.is_none() && !host.contains('.') && host != "localhost" {
            return None;
        } else if given.is_some() {
            text.to_string()
        } else {
            format!("https://{text}")
        }
    };
    // The file can only have plain characters there. Browsers read these the same.
    Some(full.chars().map(|c| if c.is_ascii() { c.to_string() } else { c.to_string().bytes().map(|b| format!("%{b:02X}")).collect() }).collect())
}

/// Decodes a string meant for people: UTF-16 or UTF-8 if marked so, else PDFDocEncoding.
pub(crate) fn decode_text(bytes: &[u8]) -> String {
    let utf16 = |bytes: &[u8], read: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = bytes.chunks_exact(2).map(|b| read([b[0], b[1]])).collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xFE, 0xFF, rest @ ..] => utf16(rest, u16::from_be_bytes),
        [0xFF, 0xFE, rest @ ..] => utf16(rest, u16::from_le_bytes),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => bytes.iter().map(|b| doc_char(*b)).collect(),
    }
}

/// The same on one line.
fn text(bytes: &[u8]) -> String {
    let decoded = decode_text(bytes);
    // Some titles contain line breaks and other control characters.
    let words: Vec<&str> = decoded.split(|c: char| c.is_whitespace() || c.is_control()).filter(|w| !w.is_empty()).collect();
    words.join(" ")
}

fn doc_char(b: u8) -> char {
    const LOW: [u16; 8] = [0x2D8, 0x2C7, 0x2C6, 0x2D9, 0x2DD, 0x2DB, 0x2DA, 0x2DC];
    const HIGH: [u16; 33] = [
        0x2022, 0x2020, 0x2021, 0x2026, 0x2014, 0x2013, 0x192, 0x2044, 0x2039, 0x203A, 0x2212, 0x2030, 0x201E, 0x201C, 0x201D,
        0x2018, 0x2019, 0x201A, 0x2122, 0xFB01, 0xFB02, 0x141, 0x152, 0x160, 0x178, 0x17D, 0x131, 0x142, 0x153, 0x161, 0x17E,
        0xFFFD, 0x20AC,
    ];
    let code = match b {
        0x18..=0x1F => LOW[b as usize - 0x18],
        0x80..=0xA0 => HIGH[b as usize - 0x80],
        _ => b as u16,
    };
    char::from_u32(code as u32).unwrap_or('\u{FFFD}')
}

pub(crate) fn displayed(page: &Page, r: &[f64]) -> Option<[f32; 4]> {
    let [a, b, c, d] = *r else { return None };
    let (a, b, c, d) = (a as f32, b as f32, c as f32, d as f32);
    let rect = Rect::from_ltrb(a.min(c), b.min(d), a.max(c), b.max(d))?.transform(page_transform(page, 1.0))?;
    Some([rect.left(), rect.top(), rect.right(), rect.bottom()])
}

impl Document {
    fn targets(&self) -> &Targets {
        self.targets.get_or_init(|| Targets::new(&self.file))
    }

    /// Where a named place is, without the name.
    pub(crate) fn explicit_destination(&self, object: &Object) -> Option<Object> {
        let mut now = self.file.resolve(object);
        for _ in 0..MAX_DEPTH {
            let key = match &now {
                Object::Str(key) => key.to_vec(),
                Object::Name(key) => name_bytes(key),
                Object::Dict(d) => {
                    now = self.file.resolve(d.raw("D"));
                    continue;
                }
                Object::Array(_) => return Some(now),
                _ => return None,
            };
            now = self.file.resolve(self.targets().names.get(&key)?);
        }
        None
    }

    /// The links on a page, with the topmost last.
    pub fn links(&self, index: usize) -> Vec<Link> {
        let Some(page) = self.file.pages.get(index) else { return vec![] };
        let annotations = self.file.get(&page.dict, "Annots");
        let link = |(id, annotation): (usize, &Object)| {
            let annotation = self.file.resolve(annotation);
            let dict = annotation.dict()?;
            let hidden = self.file.get(dict, "F").int().unwrap_or(0) & 0b10_0010 != 0;
            if hidden || self.file.get(dict, "Subtype").name() != Some("Link") {
                return None;
            }
            let rect = displayed(page, &self.file.numbers(dict.raw("Rect")))?;
            Some(Link { id, rect, target: self.targets().of(&self.file, dict, Some(index))? })
        };
        annotations.array().unwrap_or_default().iter().enumerate().filter_map(link).collect()
    }

    pub fn bookmarks(&self) -> Vec<Bookmark> {
        let root = self.file.get(&self.file.trailer, "Root");
        let outlines = root.dict().map(|r| self.file.get(r, "Outlines")).unwrap_or_default();
        let (mut found, mut seen) = (vec![], HashSet::new());
        if let Some(outlines) = outlines.dict() {
            self.read_bookmarks(outlines.raw("First").clone(), 0, &mut found, &mut seen);
        }
        found
    }

    fn read_bookmarks(&self, mut next: Object, depth: usize, found: &mut Vec<Bookmark>, seen: &mut HashSet<u32>) {
        while let Object::Ref(num, _) = next {
            if found.len() >= MAX_BOOKMARKS || !seen.insert(num) {
                return;
            }
            let item = self.file.object(num);
            let Some(dict) = item.dict() else { return };
            found.push(Bookmark {
                id: num,
                title: self.file.get(dict, "Title").str().map(text).unwrap_or_default(),
                depth,
                open: self.file.get(dict, "Count").int().unwrap_or(0) > 0,
                target: self.targets().of(&self.file, dict, None),
            });
            if depth < MAX_DEPTH {
                self.read_bookmarks(dict.raw("First").clone(), depth + 1, found, seen);
            }
            next = dict.raw("Next").clone();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "%PDF-1.4
1 0 obj <</Type/Catalog /Pages 2 0 R /Outlines 5 0 R /Names <</Dests <</Kids [<</Names [(two) [4 0 R /XYZ null 700 0]]>>]>>>>>> endobj
2 0 obj <</Type/Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 600 800]>> endobj
3 0 obj <</Type/Page /Parent 2 0 R /Annots [
<</Subtype/Link /Rect [10 700 110 720] /A <</S/URI /URI (https://example.com/a)>>>>
<</Subtype/Link /Rect [10 600 110 620] /A <</S/GoTo /D (two)>>>>
<</Subtype/Link /Rect [10 500 110 520] /A <</S/URI /URI (file:///etc/passwd)>>>>
<</Subtype/Link /Rect [10 400 110 420] /A <</S/Named /N/NextPage>>>>
<</Subtype/Link /F 2 /Rect [10 300 110 320] /Dest [4 0 R /Fit]>>]>> endobj
4 0 obj <</Type/Page /Parent 2 0 R /Rotate 90>> endobj
5 0 obj <</First 6 0 R>> endobj
6 0 obj <</Title (One\\223) /First 7 0 R /Count 1 /Next 8 0 R /Dest [3 0 R /FitH 750]>> endobj
7 0 obj <</Title <FEFF00E90020D83DDE00> /Dest [4 0 R /XYZ 50 null 0]>> endobj
8 0 obj <</Title (Loop) /Next 6 0 R>> endobj
trailer <</Root 1 0 R>>";

    #[test]
    fn links_and_bookmarks() {
        let document = Document::open(FILE.into()).unwrap();
        let links = document.links(0);
        assert_eq!(links.len(), 3, "{links:?}");
        assert_eq!(links[0], Link { id: 0, rect: [10.0, 80.0, 110.0, 100.0], target: Target::Address("https://example.com/a".into()) });
        // Only a height is given, which means nothing on a page turned sideways.
        assert_eq!(links[1].target, Target::Page(1, None));
        assert_eq!(links[2].target, Target::Page(1, None));
        let mark = |id, title: &str, depth, open, target| Bookmark { id, title: title.into(), depth, open, target };
        assert_eq!(
            document.bookmarks(),
            [
                mark(6, "One\u{FB01}", 0, true, Some(Target::Page(0, Some(50.0)))),
                mark(7, "\u{e9} \u{1F600}", 1, false, Some(Target::Page(1, Some(50.0)))),
                mark(8, "Loop", 0, false, None),
            ]
        );
    }

    #[test]
    fn typed_addresses() {
        for (typed, full) in [
            (" example.com/a?b#c ", "https://example.com/a?b#c"),
            ("http://example.com", "http://example.com"),
            ("HTTPS://intranet/x:y", "HTTPS://intranet/x:y"),
            ("example.com:8080/x", "https://example.com:8080/x"),
            ("localhost:80", "https://localhost:80"),
            ("anna@example.com", "mailto:anna@example.com"),
            ("mailto:anna@example.com?subject=a", "mailto:anna@example.com?subject=a"),
            ("example.com/@anna", "https://example.com/@anna"),
            ("example.com/\u{e9}", "https://example.com/%C3%A9"),
        ] {
            assert_eq!(typed_address(typed).as_deref(), Some(full));
            assert_eq!(address(full.as_bytes()).as_deref(), Some(full));
        }
        for bad in ["", "word", "two words.com", "javascript:alert(1)", "file:///etc/passwd", "ftp://example.com", "https://", "mailto:", "mailto:x", "a:b.c"] {
            assert_eq!(typed_address(bad), None, "{bad}");
        }
    }

    #[test]
    fn only_safe_addresses() {
        assert_eq!(address(b" www.example.com"), Some("https://www.example.com".into()));
        assert_eq!(address(b"HTTPS://example.com"), Some("HTTPS://example.com".into()));
        for bad in [&b"javascript:alert(1)"[..], b"file:///etc/passwd", b"smb://host/x", b"https://a\nb", b""] {
            assert_eq!(address(bad), None);
        }
    }
}
