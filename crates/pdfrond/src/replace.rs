//! Replaces what is found on a page, in its own text and in text boxes.
use crate::annotate::{Change, Kind};
use crate::edit_text::Passage;
use crate::{Document, Error};
use std::ops::Range;
use std::sync::Arc;

pub struct Replaced {
    /// None if nothing changed.
    pub document: Option<Document>,
    pub done: usize,
    /// How many could not be replaced, as in form fields and in pictures of text.
    pub failed: usize,
}

type Spot = (f32, f32);

/// Where `query` is in a text, as `PageText::find` finds it.
fn occurrences(text: &str, query: &str) -> Vec<Range<usize>> {
    let fold = |c: char| c.to_lowercase().map(|c| if c.is_whitespace() { ' ' } else { c }).collect::<Vec<_>>();
    let query: Vec<char> = query.chars().flat_map(fold).collect();
    if query.iter().all(|c| *c == ' ') {
        return vec![];
    }
    let all: Vec<(char, usize, usize)> =
        text.char_indices().flat_map(|(at, c)| fold(c).into_iter().map(move |f| (f, at, at + c.len_utf8()))).collect();
    let (mut found, mut at) = (vec![], 0);
    while at + query.len() <= all.len() {
        let window = &all[at..at + query.len()];
        if window.iter().map(|w| w.0).eq(query.iter().copied()) {
            found.push(window[0].1..window[window.len() - 1].2);
            at += query.len();
        } else {
            at += 1;
        }
    }
    found
}

/// How often `query` is in a text.
pub fn count_of(text: &str, query: &str) -> usize {
    occurrences(text, query).len()
}

/// The part of a passage that begins nearest to a point of the page.
fn nearest(passage: &Passage, all: &[Range<usize>], at: Spot) -> Option<Range<usize>> {
    let rows = passage.rows();
    let far = |part: &&Range<usize>| {
        let place = rows.iter().find_map(|r| r.places.iter().find(|p| p.0 == part.start).map(|p| (p.1, r.top + r.height / 2.0)));
        let p = place.map_or((f32::MAX, f32::MAX), |p| passage.to_page(p));
        (p.0 - at.0).hypot(p.1 - at.1)
    };
    all.iter().min_by(|a, b| far(a).total_cmp(&far(b))).cloned()
}

impl Document {
    /// Replaces everything on a page that `PageText::find` finds there, or only the one with the number `only`.
    pub fn replace_on(&self, page: usize, query: &str, with: &str, only: Option<usize>) -> Result<Replaced, Error> {
        let text = self.page_text(page);
        let start = |hit: &Range<usize>| text.rects(hit.clone()).first().map(|r| (r[0], (r[1] + r[3]) / 2.0));
        let hits: Vec<Spot> = text.find(query).iter().enumerate().filter(|(i, _)| only.is_none_or(|o| o == *i)).filter_map(|(_, h)| start(h)).collect();
        let (mut new, mut done, mut left): (Option<Document>, usize, Vec<Spot>) = (None, 0, vec![]);

        // Text boxes lie on top.
        let boxes: Vec<_> = self.annotations(page).into_iter().filter(|a| a.kind == Kind::Text && !a.locked && !occurrences(&a.text, query).is_empty()).collect();
        let mut finished: Vec<usize> = vec![];
        for hit in &hits {
            let Some(one) = boxes.iter().rev().find(|a| a.contains((hit.0 + 1.0, hit.1))) else {
                left.push(*hit);
                continue;
            };
            if finished.contains(&one.id) {
                continue;
            }
            finished.push(one.id);
            let mut parts = occurrences(&one.text, query);
            if let Some(only) = only {
                // Those before it on the page that are in the same box.
                let before = text.find(query)[..only].iter().filter_map(start).filter(|h| one.contains((h.0 + 1.0, h.1))).count();
                parts = parts.get(before).cloned().into_iter().collect();
            }
            let (mut typed, mut faces) = (one.text.clone(), one.faces.clone());
            for part in parts.iter().rev() {
                typed.replace_range(part.clone(), with);
                for face in &mut faces {
                    if face.0 >= part.end {
                        face.0 = face.0 - part.len() + with.len();
                    } else if face.0 > part.start {
                        face.0 = part.start + with.len();
                    }
                }
            }
            // The last of several at one place counts.
            faces.reverse();
            faces.dedup_by_key(|f| f.0);
            faces.reverse();
            new = Some(new.as_ref().unwrap_or(self).change_annotation(page, one.id, Change::Styled(&typed, &faces))?);
            done += parts.len();
        }

        // Each paragraph once. The others stay where they are when one changes, but have other operators.
        let mut paragraphs: Vec<(Spot, String, [f32; 4])> = vec![];
        if !left.is_empty() {
            let items = Arc::new(self.items(page)?);
            for hit in &left {
                let at = (hit.0 + 1.0, hit.1);
                let Ok(Some(passage)) = self.passage(page, &items, at) else { continue };
                if !paragraphs.iter().any(|p| p.1 == passage.text() && p.2 == passage.rect()) {
                    paragraphs.push((at, passage.text().to_string(), passage.rect()));
                }
            }
        }
        for (at, was, _) in paragraphs {
            let now = new.as_ref().unwrap_or(self);
            let items = Arc::new(now.items(page)?);
            let Ok(Some(mut passage)) = now.passage(page, &items, at) else { continue };
            if passage.text() != was {
                continue;
            }
            let mut parts = occurrences(&was, query);
            if only.is_some() {
                parts = nearest(&passage, &parts, at).into_iter().collect();
            }
            for part in parts.iter().rev() {
                let mut typed = passage.text().to_string();
                typed.replace_range(part.clone(), with);
                passage.retype(now, &typed, part.start + with.len());
            }
            // Question marks would take the place of letters that no font has.
            if parts.is_empty() || !passage.lacking().is_empty() {
                continue;
            }
            if passage.is_changed() {
                let Ok(changed) = passage.written(now) else { continue };
                new = Some(changed);
            }
            done += parts.len();
        }
        Ok(Replaced { document: new, done, failed: hits.len().saturating_sub(done) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{New, Shape};

    fn page() -> Document {
        let content = "BT /F 10 Tf 20 150 Td (The cat sat with another Cat.) Tj 0 -40 Td (A dog and a cat) Tj ET";
        let file = format!(
            "%PDF-1.7\n1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj\n2 0 obj <</Type/Pages/Count 1/Kids[3 0 R]>> endobj\n\
             3 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 300 200]/Contents 4 0 R/Resources<</Font<</F<</Type/Font/Subtype/Type1\
             /BaseFont/Helvetica/Encoding/WinAnsiEncoding>>>>>>>> endobj\n4 0 obj <</Length {}>> stream\n{content}\nendstream endobj\ntrailer <</Root 1 0 R>>",
            content.len()
        );
        Document::open(file.into_bytes()).unwrap()
    }

    fn text(d: &Document) -> String {
        let text = d.page_text(0);
        text.slice(0..text.len()).to_string()
    }

    #[test]
    fn all_and_one() {
        let shape = Shape::new([150.0, 10.0, 280.0, 30.0]);
        let new = New::Text { shape, text: "cat box, cat", faces: &[], size: 10.0, color: [0; 3], grows: false };
        let (document, _) = page().annotate(0, new).unwrap();
        let all = document.replace_on(0, "cat", "catfish", None).unwrap();
        assert_eq!((all.done, all.failed), (5, 0));
        let new = Document::open(all.document.unwrap().save()).unwrap();
        let now = text(&new);
        assert!(now.contains("The catfish sat with another catfish.") && now.contains("A dog and a catfish"), "{now}");
        assert_eq!(new.annotations(0)[0].text, "catfish box, catfish");

        let hits = document.page_text(0).find("cat").len();
        assert_eq!(hits, 5);
        for i in 0..hits {
            let one = document.replace_on(0, "cat", "cow", Some(i)).unwrap();
            assert_eq!((one.done, one.failed), (1, 0));
            let left = one.document.unwrap().page_text(0);
            assert_eq!((left.find("cat").len(), left.find("cow").len()), (4, 1));
            // The same one, and not another.
            let place = |d: &crate::PageText, word: &str, i: usize| d.rects(d.find(word)[i].clone())[0];
            let (was, now) = (place(&document.page_text(0), "cat", i), place(&left, "cow", 0));
            assert!((was[0] - now[0]).abs() < 0.5 && (was[1] - now[1]).abs() < 1.0, "{i}: {was:?} {now:?}");
        }
        let gone = page().replace_on(0, " and a cat", "", None).unwrap();
        assert!(text(&gone.document.unwrap()).contains("A dog"));
        assert_eq!(page().replace_on(0, "bird", "x", None).unwrap().done, 0);
    }
}
