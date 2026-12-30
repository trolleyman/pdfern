//! Cropping pages. Only the box of a page that is shown changes. What is outside of it stays in the file.
use crate::annotate::{apply, bounds, corners};
use crate::document::Page;
use crate::object::Object;
use crate::{Document, Error, page_transform};
use std::sync::Arc;

/// The shortest side that a page can have, in points.
const LEAST: f32 = 3.0;
/// How much room is left around the content, in points.
const ROOM: f32 = 6.0;

/// How much is cut off at the left, top, right and bottom of the page as it is displayed, in points.
pub type Margins = [f32; 4];

/// A page as if nothing was cut off.
fn whole(page: &Page) -> Page {
    Page { crop: page.media, ..page.clone() }
}

/// The part of a picture that is not paper. Specks do not count.
fn inked(rgba: &[u8], wide: usize) -> Option<[usize; 4]> {
    const SIDE: usize = 4;
    let high = rgba.len() / 4 / wide.max(1);
    let is_ink = |x: usize, y: usize| rgba[(y * wide + x) * 4..][..3].iter().any(|v| *v < 215);
    let mut found: Option<[usize; 4]> = None;
    for top in (0..high).step_by(SIDE) {
        for left in (0..wide).step_by(SIDE) {
            let spots = (top..(top + SIDE).min(high)).flat_map(|y| (left..(left + SIDE).min(wide)).map(move |x| (x, y)));
            let ink: Vec<(usize, usize)> = spots.filter(|(x, y)| is_ink(*x, *y)).collect();
            if ink.len() < SIDE {
                continue;
            }
            for (x, y) in ink {
                let [l, t, r, b] = found.unwrap_or([x, y, x, y]);
                found = Some([l.min(x), t.min(y), r.max(x + 1), b.max(y + 1)]);
            }
        }
    }
    found
}

impl Document {
    /// The displayed size of a page as if nothing was cut off.
    pub fn whole_size(&self, index: usize) -> (f32, f32) {
        let Some(page) = self.file.pages.get(index) else { return (0.0, 0.0) };
        let [x0, y0, x1, y1] = page.media;
        let (w, h) = ((x1 - x0) as f32, (y1 - y0) as f32);
        if page.rotate % 180 == 0 { (w, h) } else { (h, w) }
    }

    /// What is cut off a page now.
    pub fn margins(&self, index: usize) -> Margins {
        let Some(page) = self.file.pages.get(index) else { return [0.0; 4] };
        let shown = bounds(corners(page.crop.map(|v| v as f32)).map(|p| apply(page_transform(&whole(page), 1.0), p)));
        let (w, h) = self.whole_size(index);
        [shown[0], shown[1], w - shown[2], h - shown[3]].map(|v| v.max(0.0))
    }

    /// A version of which only a part of some pages shows. No margins show all of a page again.
    pub fn crop_pages(&self, pages: &[usize], margins: Margins) -> Result<Document, Error> {
        for index in pages {
            self.page(*index)?;
            let (w, h) = self.whole_size(*index);
            let [l, t, r, b] = margins;
            if !margins.iter().all(|v| (0.0..=14400.0).contains(v)) || w - l - r < LEAST || h - t - b < LEAST {
                return Err(Error(format!("nothing would be left of page {}", index + 1)));
            }
        }
        if pages.iter().any(|p| self.file.pages[*p].num.is_none()) {
            return self.with_sound_tree()?.0.crop_pages(pages, margins);
        }
        let mut changes = vec![];
        for index in pages {
            let page = &self.file.pages[*index];
            let now = self.margins(*index);
            let (Some(num), false) = (page.num, now.iter().zip(margins).all(|(a, b)| (a - b).abs() < 0.01)) else { continue };
            let mut dict = (*page.dict).clone();
            let mut shown = page.media;
            if margins != [0.0; 4] {
                let (w, h) = self.whole_size(*index);
                let back = page_transform(&whole(page), 1.0).invert().ok_or_else(|| Error("the page has no size".into()))?;
                let rect = [margins[0], margins[1], w - margins[2], h - margins[3]];
                shown = bounds(corners(rect).map(|p| apply(back, p))).map(|v| (v as f64 * 10000.0).round() / 10000.0);
            }
            dict.0.insert("CropBox".into(), Object::Array(Arc::new(shown.map(Object::Real).to_vec())));
            // A small picture of how it was.
            dict.0.remove("Thumb");
            changes.push((num, Object::Dict(dict.into())));
        }
        Ok(self.with(changes))
    }

    /// The margins around what is on a page, with a little room, or none if it is empty.
    pub fn white_margins(&self, index: usize) -> Option<Margins> {
        let all = self.crop_pages(&[index], [0.0; 4]).ok()?;
        let (w, h) = self.whole_size(index);
        // Enough for thin lines, without taking long for posters.
        let scale = (1500.0 / w.max(h)).min(1.0);
        let picture = all.render(index, scale).ok()?;
        let [l, t, r, b] = inked(&picture.rgba, picture.width as usize)?.map(|v| v as f32 / scale);
        Some([l, t, w - r, h - b].map(|v| (v - ROOM).max(0.0)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Kind, Link, Target};

    /// A page of 400 by 300 of which 300 by 200 show, with a black box, text, a link, a field and a comment.
    fn page(rotate: u16) -> Document {
        let content = "60 70 90 40 re f BT /F 12 Tf 200 150 Td (Some words) Tj ET";
        let file = format!(
            "%PDF-1.7\n1 0 obj <</Type/Catalog/Pages 2 0 R/AcroForm<</Fields[8 0 R]>>>> endobj\n\
             2 0 obj <</Type/Pages/Count 2/Kids[3 0 R 6 0 R]/CropBox[20 30 320 230]>> endobj\n\
             3 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 400 300]/Rotate {rotate}/Contents 4 0 R/Resources<</Font<</F 5 0 R>>>>\
             /Annots[7 0 R 8 0 R 9 0 R]>> endobj\n4 0 obj <</Length {}>> stream\n{content}\nendstream endobj\n\
             5 0 obj <</Type/Font/Subtype/Type1/BaseFont/Helvetica>> endobj 6 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 400 300]>> endobj\n\
             7 0 obj <</Type/Annot/Subtype/Link/Rect[200 145 260 165]/Dest[3 0 R/XYZ 60 110 null]>> endobj\n\
             8 0 obj <</Type/Annot/Subtype/Widget/FT/Tx/T(a)/V(x)/Rect[100 180 160 200]>> endobj\n\
             9 0 obj <</Type/Annot/Subtype/Square/Rect[60 120 100 140]/C[1 0 0]>> endobj\ntrailer <</Root 1 0 R/Size 10>>",
            content.len()
        );
        Document::open(file.into_bytes()).unwrap()
    }

    fn near(a: &[f32], b: &[f32]) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.05)
    }

    #[test]
    fn everything_moves_with_the_corner() {
        for rotate in [0, 90, 180, 270] {
            let old = page(rotate);
            let was = old.margins(0);
            let whole = old.whole_size(0);
            let more = [10.0, 5.0, 7.0, 3.0];
            let margins = [0, 1, 2, 3].map(|i| was[i] + more[i]);
            let new = Document::open(old.crop_pages(&[0], margins).unwrap().save()).unwrap();
            assert!(near(&new.margins(0), &margins), "{rotate} {:?} {margins:?}", new.margins(0));
            let size = new.page_size(0);
            assert!(near(&[size.0, size.1], &[whole.0 - margins[0] - margins[2], whole.1 - margins[1] - margins[3]]));
            assert_eq!(new.whole_size(0), whole);
            assert!(new.margins(1) == old.margins(1));
            // The same picture, only less of it.
            let (a, b) = (old.render(0, 1.0).unwrap(), new.render(0, 1.0).unwrap());
            for y in 0..b.height as usize {
                let row = |r: &crate::Rendered, x: usize, y: usize| r.rgba[(y * r.width as usize + x) * 4..][..b.width as usize * 4].to_vec();
                assert!(row(&a, 10, y + 5) == row(&b, 0, y), "{rotate} {y}");
            }
            let moved = |a: (f32, f32), b: (f32, f32)| near(&[a.0 - 10.0, a.1 - 5.0], &[b.0, b.1]);
            let text = |d: &Document| d.text(0).unwrap().iter().map(|c| (c.x, c.y)).collect::<Vec<_>>();
            assert!(!text(&old).is_empty() && text(&old).into_iter().zip(text(&new)).all(|(a, b)| moved(a, b)));
            let link = |d: &Document| -> Link { d.links(0).remove(0) };
            let (a, b) = (link(&old), link(&new));
            assert!(moved((a.rect[0], a.rect[1]), (b.rect[0], b.rect[1])), "{:?} {:?}", a.rect, b.rect);
            assert!(matches!((&a.target, &b.target), (Target::Page(0, ..), Target::Page(0, ..))));
            let field = |d: &Document| d.form_fields(0)[0].rect;
            assert!(moved((field(&old)[0], field(&old)[1]), (field(&new)[0], field(&new)[1])));
            let square = |d: &Document| d.annotations(0).into_iter().find(|a| matches!(a.kind, Kind::Figure(_))).unwrap().shape.center;
            assert!(moved(square(&old), square(&new)));
            // All of it is still there.
            let back = new.crop_pages(&[0], was).unwrap();
            assert!(back.render(0, 1.0).unwrap().rgba == old.render(0, 1.0).unwrap().rgba);
            let all = new.crop_pages(&[0, 1], [0.0; 4]).unwrap();
            assert_eq!((all.page_size(0), all.margins(1)), (whole, [0.0; 4]));
        }
    }

    #[test]
    fn finds_the_content() {
        for rotate in [0, 90] {
            let found = page(rotate).white_margins(0).unwrap();
            // The black box is the leftmost and lowest, the words reach furthest right, and the field is empty.
            let upright = if rotate == 0 { found } else { [found[1], found[2], found[3], found[0]] };
            assert!((upright[0] - 54.0).abs() < 1.5 && (upright[3] - 64.0).abs() < 1.5, "{upright:?}");
            assert!((120.0..140.0).contains(&upright[2]), "{upright:?}");
        }
        assert_eq!(page(0).white_margins(1), None);
        let mut paper = vec![250u8; 40 * 40 * 4];
        paper[(5 * 40 + 5) * 4] = 0;
        assert_eq!(inked(&paper, 40), None);
        (12..20).for_each(|x| paper[(12 * 40 + x) * 4] = 0);
        assert_eq!(inked(&paper, 40), Some([12, 12, 20, 13]));
    }

    #[test]
    fn something_has_to_be_left() {
        let old = page(0);
        for margins in [[200.0, 0.0, 200.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [f32::NAN, 0.0, 0.0, 0.0]] {
            assert!(old.crop_pages(&[0], margins).is_err());
        }
        assert!(old.crop_pages(&[0], old.margins(0)).unwrap().same_page(&old, 0));
        assert!(old.crop_pages(&[7], [0.0; 4]).is_err());
    }
}
