//! Invisible text over a page, so that the words of a scan can be selected and searched.
use crate::annotate::{apply, compressed, dict, name};
use crate::document::next_operator;
use crate::interpret::inline_end;
use crate::parser::Parser;
use crate::font::{Font, win_ansi_byte};
use crate::object::{Dict, Object};
use crate::{Document, Error, page_transform};
use std::fmt::Write;
use std::sync::Arc;

/// A word on the displayed page.
#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub text: String,
    pub rect: [f32; 4],
}

impl Document {
    /// A version with invisible words on a page.
    pub fn add_words(&self, index: usize, words: &[Word]) -> Result<Document, Error> {
        let page = self.page(index)?;
        let num = page.num.ok_or_else(|| Error("this page is not an object of its own".into()))?;
        let back = page_transform(page, 1.0).invert().ok_or_else(|| Error("the page has no size".into()))?;
        let font = dict([
            ("Type", name("Font")),
            ("Subtype", name("Type1")),
            ("BaseFont", name("Helvetica")),
            ("Encoding", name("WinAnsiEncoding")),
        ]);
        let measure = Font::new(&self.file, &font);

        let mut content = String::from("q BT 3 Tr\n");
        for word in words {
            let [l, t, r, b] = word.rect;
            let bytes: Vec<u8> = word.text.chars().filter(|c| !c.is_control()).map(|c| win_ansi_byte(c).unwrap_or(b'?')).collect();
            let size = b - t;
            let sound = word.rect.iter().all(|v| v.is_finite() && v.abs() < 1e6) && size > 0.1 && r - l > 0.1;
            let own: f32 = measure.glyphs(&bytes).iter().map(|g| g.advance * size / 1000.0).sum();
            if !sound || own <= 0.0 {
                continue;
            }
            // Letters like g reach below the line.
            let base = b - size * 0.2;
            let [from, right, up] = [(l, base), (l + 1.0, base), (l, base - 1.0)].map(|p| apply(back, p));
            let stretch = (r - l) / own * 100.0;
            let _ = write!(
                content,
                "/PdfernWords {size:.3} Tf {stretch:.2} Tz {:.4} {:.4} {:.4} {:.4} {:.3} {:.3} Tm <",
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
        // Whatever the page does to the coordinates must not move the words.
        let mut contents = vec![add(compressed(Dict::default(), b"q\n"))];
        match self.file.resolve(new.raw("Contents")) {
            Object::Array(all) => contents.extend(all.iter().cloned()),
            Object::Null => {}
            _ => contents.push(new.raw("Contents").clone()),
        }
        // Some pages leave more open than that.
        let mut open = 1;
        let old: Vec<u8> = contents[1..].iter().flat_map(|c| self.file.resolve(c).stream().map(|s| self.file.decode(s)).unwrap_or_default().into_iter().chain([b'\n'])).collect();
        let (mut parser, mut operands) = (Parser::new(&old, 0), vec![]);
        while let Some(operator) = next_operator(&mut parser, &mut operands) {
            match operator {
                b"BI" => {
                    parser.inline_dict();
                    parser.pos = (inline_end(&old, parser.pos.min(old.len())) + 2).min(old.len());
                }
                b"q" => open += 1,
                b"Q" if open > 1 => open -= 1,
                _ => {}
            }
        }
        contents.push(add(compressed(Dict::default(), "\nQ".repeat(open).as_bytes())));
        contents.push(add(compressed(Dict::default(), content.as_bytes())));
        new.0.insert("Contents".into(), Object::Array(contents.into()));

        let mut resources = page.resources.dict().cloned().unwrap_or_default();
        let mut fonts = self.file.get(&resources, "Font").dict().cloned().unwrap_or_default();
        fonts.0.insert("PdfernWords".into(), add(Object::Dict(font.into())));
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
}
