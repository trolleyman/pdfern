//! Invisible text over a page, so that the words of a scan can be selected and searched.
use crate::annotate::{apply, compressed, dict, name, numbers};
use crate::font::{Font, win_ansi_byte};
use crate::object::{Dict, Object};
use crate::{Document, Error, page_transform};
use std::fmt::Write;
use std::sync::Arc;

/// The name of the font of these words, by which they can be told apart.
pub(crate) const FONT: &str = "PdfrondWords";

/// A word on the displayed page.
#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub text: String,
    pub rect: [f32; 4],
}

/// A font for words with characters that the usual encoding does not have, which are numbered from 33 as they come.
#[derive(Default)]
struct Others(Vec<(char, f32)>);

impl Others {
    fn has_room(&self, text: &[char]) -> bool {
        self.0.is_empty() || self.0.len() + text.iter().filter(|c| !self.0.iter().any(|o| o.0 == **c)).count() <= 223
    }

    /// The codes of a word, and how wide it is.
    fn write(&mut self, text: &[char], measure: &Font) -> (Vec<u8>, f32) {
        let mut width = 0.0;
        let mut bytes = vec![];
        for c in text {
            let at = self.0.iter().position(|o| o.0 == *c).unwrap_or_else(|| {
                let known = win_ansi_byte(*c).and_then(|b| measure.glyphs(&[b]).first().map(|g| g.advance));
                self.0.push((*c, known.unwrap_or(500.0)));
                self.0.len() - 1
            });
            // Only a word with hundreds of different characters could go beyond this.
            let Ok(code) = u8::try_from(33 + at) else { break };
            bytes.push(code);
            width += self.0[at].1;
        }
        (bytes, width)
    }

    fn font(&self, map: Object) -> Dict {
        let shown = self.0.iter().take(223);
        let names = shown.clone().map(|(c, _)| match *c as u32 {
            c if c > 0xffff => name(&format!("u{c:X}")),
            c => name(&format!("uni{c:04X}")),
        });
        let names = [Object::Int(32), name("space")].into_iter().chain(names).collect::<Vec<_>>();
        let widths = std::iter::once(278.0).chain(shown.clone().map(|o| o.1));
        dict([
            ("Type", name("Font")),
            ("Subtype", name("Type1")),
            ("BaseFont", name("Helvetica")),
            ("Encoding", Object::Dict(dict([("Type", name("Encoding")), ("Differences", Object::Array(names.into()))]).into())),
            ("FirstChar", Object::Int(32)),
            ("LastChar", Object::Int(32 + shown.len() as i64)),
            ("Widths", numbers(widths)),
            ("ToUnicode", map),
        ])
    }

    /// Which character each code is.
    fn map(&self) -> String {
        let mut map = String::from(
            "/CIDInit /ProcSet findresource begin 12 dict begin begincmap /CMapName /Words def /CMapType 2 def\n\
             1 begincodespacerange <00> <FF> endcodespacerange\n",
        );
        let all: Vec<_> = std::iter::once(' ').chain(self.0.iter().take(223).map(|o| o.0)).enumerate().collect();
        // No more than 100 at a time are allowed.
        for some in all.chunks(100) {
            let _ = writeln!(map, "{} beginbfchar", some.len());
            for (i, c) in some {
                let _ = write!(map, "<{:02X}> <", 32 + i);
                c.encode_utf16(&mut [0; 2]).iter().for_each(|unit| {
                    let _ = write!(map, "{unit:04X}");
                });
                map.push_str(">\n");
            }
            map.push_str("endbfchar\n");
        }
        map + "endcmap CMapName currentdict /CMap defineresource pop end end\n"
    }
}

impl Document {
    /// A version with invisible words on a page.
    pub fn add_words(&self, index: usize, words: &[Word]) -> Result<Document, Error> {
        let page = self.page(index)?;
        let num = page.num.ok_or_else(|| Error("this page is stored in a way that can't be edited".into()))?;
        let back = page_transform(page, 1.0).invert().ok_or_else(|| Error("the page has no size".into()))?;
        let font = dict([
            ("Type", name("Font")),
            ("Subtype", name("Type1")),
            ("BaseFont", name("Helvetica")),
            ("Encoding", name("WinAnsiEncoding")),
        ]);
        let measure = Font::new(&self.file, &font);

        let mut others: Vec<Others> = vec![];
        // Which of these fonts each word needs, if any. Their characters are sorted, as in the order of the words they could be read
        // even after the words were redacted.
        let mut needed = vec![None; words.len()];
        for (word, needed) in words.iter().zip(&mut needed) {
            let text: Vec<char> = word.text.chars().filter(|c| !c.is_control()).collect();
            if text.iter().all(|c| win_ansi_byte(*c).is_some()) {
                continue;
            }
            let at = others.iter().position(|o| o.has_room(&text)).unwrap_or_else(|| {
                others.push(Others::default());
                others.len() - 1
            });
            others[at].write(&text, &measure);
            *needed = Some(at);
        }
        others.iter_mut().for_each(|o| o.0.sort_by_key(|c| c.0));
        let mut content = String::from("q BT 3 Tr\n");
        for (word, needed) in words.iter().zip(needed) {
            let [l, t, r, b] = word.rect;
            let text: Vec<char> = word.text.chars().filter(|c| !c.is_control()).collect();
            let known: Option<Vec<u8>> = text.iter().map(|c| win_ansi_byte(*c)).collect();
            let size = b - t;
            let sound = word.rect.iter().all(|v| v.is_finite() && v.abs() < 1e6) && size > 0.1 && r - l > 0.1;
            if !sound || text.is_empty() {
                continue;
            }
            let (font, bytes, own) = match known {
                Some(bytes) => (FONT.to_string(), bytes.clone(), measure.glyphs(&bytes).iter().map(|g| g.advance).sum::<f32>()),
                None => {
                    let at = needed.unwrap_or(0);
                    let (bytes, own) = others[at].write(&text, &measure);
                    (format!("{FONT}{}", at + 1), bytes, own)
                }
            };
            let own = own * size / 1000.0;
            if own <= 0.0 {
                continue;
            }
            // Letters like g reach below the line.
            let base = b - size * 0.2;
            let [from, right, up] = [(l, base), (l + 1.0, base), (l, base - 1.0)].map(|p| apply(back, p));
            let stretch = (r - l) / own * 100.0;
            let _ = write!(
                content,
                "/{font} {size:.3} Tf {stretch:.2} Tz {:.4} {:.4} {:.4} {:.4} {:.3} {:.3} Tm <",
                right.0 - from.0, right.1 - from.1, up.0 - from.0, up.1 - from.1, from.0, from.1
            );
            bytes.iter().for_each(|b| {
                let _ = write!(content, "{b:02X}");
            });
            // Words can be so close together that the space between them would not be noticed.
            content.push_str("20> Tj\n");
        }
        content.push_str("ET Q\n");

        let mut changes = vec![];
        let mut add = |object: Object| {
            let num = self.file.fresh_number();
            changes.push((num, object));
            Object::Ref(num, 0)
        };
        let mut new = (*page.dict).clone();
        // Before the rest, where nothing on the page can have changed the coordinates yet. They are not seen anyway.
        let mut contents = vec![add(compressed(Dict::default(), content.as_bytes()))];
        match self.file.resolve(new.raw("Contents")) {
            Object::Array(all) => contents.extend(all.iter().cloned()),
            Object::Null => {}
            _ => contents.push(new.raw("Contents").clone()),
        }
        new.0.insert("Contents".into(), Object::Array(contents.into()));

        let mut resources = page.resources.dict().cloned().unwrap_or_default();
        let mut fonts = self.file.get(&resources, "Font").dict().cloned().unwrap_or_default();
        fonts.0.insert(FONT.into(), add(Object::Dict(font.into())));
        for (i, other) in others.iter().enumerate() {
            let map = add(compressed(Dict::default(), other.map().as_bytes()));
            fonts.0.insert(format!("{FONT}{}", i + 1).as_str().into(), add(Object::Dict(other.font(map).into())));
        }
        resources.0.insert("Font".into(), Object::Dict(Arc::new(fonts)));
        new.0.insert("Resources".into(), Object::Dict(resources.into()));
        changes.push((num, Object::Dict(new.into())));
        Ok(self.with(changes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_can_be_found_but_not_seen() {
        for rotate in [0, 90, 180, 270] {
            let content = "0 0 1 rg 0 0 50 50 re f 5 0 0 5 9 9 cm q";
            let file = format!(
                "%PDF-1.7\n1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj 2 0 obj <</Type/Pages/Count 1/Kids[3 0 R]>> endobj\n\
                 3 0 obj <</Type/Page/Parent 2 0 R/MediaBox[10 20 310 220]/Rotate {rotate}/Contents 4 0 R>> endobj\n\
                 4 0 obj <</Length {}>> stream\n{content}\nendstream endobj\ntrailer <</Root 1 0 R/Size 5>>",
                content.len()
            );
            let page = Document::open(file.into_bytes()).unwrap();
            let words = [
                Word { text: "Hello".into(), rect: [20.0, 30.0, 80.0, 42.0] },
                Word { text: "world".into(), rect: [86.0, 30.0, 140.0, 42.0] },
            ];
            let new = Document::open(page.add_words(0, &words).unwrap().save()).unwrap();
            assert!(new.render(0, 1.0).unwrap().rgba == page.render(0, 1.0).unwrap().rgba);
            let text = new.page_text(0);
            assert_eq!(text.find("hello world").len(), 1, "{rotate}");
            let first = &new.text(0).unwrap()[0];
            assert!((first.x - 20.0).abs() < 0.5 && first.y > 25.0 && first.y + first.height < 48.0, "{rotate} {first:?}");
        }
    }

    #[test]
    fn words_of_other_languages_keep_their_letters() {
        let page = "%PDF-1.7\n1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj 2 0 obj <</Type/Pages/Count 1/Kids[3 0 R]>> endobj\n\
                    3 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 300 200]>> endobj\ntrailer <</Root 1 0 R/Size 4>>";
        let page = Document::open(page.as_bytes().to_vec()).unwrap();
        let mut texts: Vec<String> = ["Größe", "żółte", "Příští", "liście", "İstanbul"].map(String::from).to_vec();
        // More characters than a font has room for.
        texts.extend((0..40).map(|i| (0..8).map(|k| char::from_u32(0x100 + i * 8 + k).unwrap()).collect()));
        let place = |i: usize| [20.0 + (i % 4) as f32 * 60.0, 10.0 + (i / 4) as f32 * 14.0];
        let words = texts.iter().enumerate().map(|(i, text)| {
            let [x, y] = place(i);
            Word { text: text.clone(), rect: [x, y, x + 50.0, y + 10.0] }
        });
        let words: Vec<_> = words.collect();
        let new = Document::open(page.add_words(0, &words).unwrap().save()).unwrap();
        // The fonts do not list the characters as they came, of which the first one was in "Größe" and the next in "żółte".
        let maps: String = (1..new.file.next_number()).map(|n| String::from_utf8_lossy(&new.dump(n).1).into_owned()).collect();
        assert!(maps.contains("beginbfchar") && !maps.contains("<21> <017C>"));
        assert!(new.render(0, 1.0).unwrap().rgba == page.render(0, 1.0).unwrap().rgba);
        let chars = new.text(0).unwrap();
        let read: String = chars.iter().map(|c| c.text.as_str()).collect();
        for (i, text) in texts.iter().enumerate() {
            assert!(read.contains(text.as_str()), "{text} in {read}");
            let [x, y] = place(i);
            let first = chars.iter().find(|c| c.y > y - 4.0 && c.y < y + 6.0 && c.x > x - 1.0 && c.x < x + 49.0).unwrap();
            assert!((first.x - x).abs() < 0.5, "{text}");
        }
    }
}
