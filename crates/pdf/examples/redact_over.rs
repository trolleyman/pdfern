//! Redacts a word and a corner of an image on pages of many files, and compares what is left: `redact_over <folder or file>...`
use pdfrond_pdf::{Document, ItemKind};
use std::path::{Path, PathBuf};

fn files(path: &Path, out: &mut Vec<PathBuf>) {
    if path.is_dir() {
        let mut all: Vec<_> = std::fs::read_dir(path).unwrap().flatten().map(|e| e.path()).collect();
        all.sort();
        all.iter().for_each(|p| files(p, out));
    } else if path.extension().is_some_and(|e| e == "pdf") {
        out.push(path.into());
    }
}

/// How many pixels differ clearly outside of an area, and the first of them.
fn differences(a: &Document, b: &Document, page: usize, area: [f32; 4]) -> (usize, Option<(u32, u32)>) {
    let (Ok(a), Ok(b)) = (a.render(page, 1.0), b.render(page, 1.0)) else { return (usize::MAX, None) };
    let mut count = (0, None);
    for y in 0..a.height {
        for x in 0..a.width {
            let i = ((y * a.width + x) * 4) as usize;
            let near = x as f32 > area[0] - 3.0 && (x as f32) < area[2] + 3.0 && y as f32 > area[1] - 3.0 && (y as f32) < area[3] + 3.0;
            // What follows on the line can be moved by a quarter of a point.
            let like = |i: usize, j: usize| (0..3).all(|c| a.rgba[i + c].abs_diff(b.rgba[j + c]) <= 100);
            let beside = |i: usize| [i, i.saturating_sub(4), (i + 4).min(b.rgba.len() - 4)];
            if !near && !beside(i).into_iter().any(|j| like(i, j)) && !beside(i).into_iter().any(|j| like(j, i)) {
                count = (count.0 + 1, count.1.or(Some((x, y))));
            }
        }
    }
    count
}

fn main() {
    let mut all = vec![];
    std::env::args().skip(1).for_each(|a| files(Path::new(&a), &mut all));
    let (mut words, mut images, mut refused, mut differ, mut stay, mut whole_fonts) = (0, 0, 0, 0, 0, 0);
    for path in all {
        let Ok(old) = std::fs::read(&path).map_err(|_| ()).and_then(|d| Document::open(d).map_err(|_| ())) else { continue };
        for page in 0..old.page_count().min(3) {
            let text = old.page_text(page);
            let whole = text.slice(0..text.len());
            // A long word somewhere in the middle.
            let mut at = 0;
            let mut found = vec![];
            for word in whole.split(|c: char| !c.is_alphanumeric()) {
                if word.chars().count() > 4 {
                    let from = whole[at..].find(word).unwrap_or(0) + at;
                    at = from + word.len();
                    found.push((from..at, word.to_string()));
                }
            }
            let mut areas = vec![];
            if let Some((range, word)) = found.get(found.len() / 2) {
                let nth = whole[..range.start].matches(&**word).count();
                let rects = text.find(word).into_iter().nth(nth).map(|r| text.rects(r)).unwrap_or_default();
                if let [r] = rects[..] {
                    let (wide, high) = if text.turn() % 2 == 1 { (r[2] - r[0], 0.0) } else { (0.0, r[3] - r[1]) };
                    areas.push(([r[0] + 0.1 * wide, r[1] + 0.1 * high, r[2] - 0.1 * wide, r[3] - 0.1 * high], Some(word.clone())));
                }
            }
            if let Ok(items) = old.items(page)
                && let Some(item) = items.list.iter().find(|i| i.kind == ItemKind::Picture)
            {
                let [l, t, r, b] = item.rect;
                areas.push(([l - 2.0, t - 2.0, (l + r) / 2.0, (t + b) / 2.0], None));
            }
            for (area, word) in areas {
                *(if word.is_some() { &mut words } else { &mut images }) += 1;
                let place = format!("{} page {} {word:?}", path.display(), page + 1);
                let new = match old.redact(&[(page, area)]) {
                    Ok(new) => new,
                    Err(e) => {
                        refused += 1;
                        println!("refused: {place}: {}", e.0);
                        continue;
                    }
                };
                if !new.fonts.is_empty() {
                    whole_fonts += 1;
                    println!("keeps fonts: {place}: {}", new.fonts.join(", "));
                }
                let Ok(again) = old.reopen(new.document.save()) else {
                    println!("does not open: {place}");
                    continue;
                };
                let (count, first) = differences(&old, &again, page, area);
                // The other pages use the same fonts.
                for other in (0..old.page_count().min(6)).filter(|p| *p != page) {
                    let (count, first) = differences(&old, &again, other, [0.0; 4]);
                    let said = |d: &Document| d.page_text(other).slice(0..d.page_text(other).len()).split_whitespace().collect::<String>();
                    let same = said(&old) == said(&again);
                    if count > 12 || !same {
                        differ += 1;
                        println!("differs: {place} on page {}: {count} from {first:?}, text {}", other + 1, if same { "same" } else { "differs" });
                    }
                }
                // Comments and fields go entirely.
                if count > 12 && !old.dump_page(page).contains("Annots") {
                    differ += 1;
                    println!("differs: {place} {area:?}: {count} from {first:?}");
                }
                if let Some(word) = word {
                    let count = |d: &Document| {
                        let text = d.page_text(page);
                        text.find(&word).len()
                    };
                    // Fields have their text elsewhere, and go entirely.
                    let is_page = !old.dump_page(page).contains("Annots");
                    if count(&again) >= count(&old) || is_page && !new.texts.concat().replace(' ', "").to_lowercase().contains(&word.to_lowercase()) {
                        stay += 1;
                        println!("stays: {place}: {:?}", new.texts);
                    }
                }
            }
        }
    }
    println!("{words} words and {images} images: {refused} refused, {differ} differ elsewhere, {stay} stay, {whole_fonts} keep whole fonts");
}
