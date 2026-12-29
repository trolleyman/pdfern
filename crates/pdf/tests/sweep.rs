//! Goes through the whole downloaded corpus, which takes minutes. To be run when what it tests changes:
//! `cargo test --profile fast -p pdfrond-pdf --test sweep -- --ignored --nocapture`. With `KEEP` as a folder, files are left there.
use pdfrond_pdf::{Document, Facts, HeaderFooter, Level, Shrinker, Stamp, Watermark};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Runs a check on every file that opens without a password, two at a time. It returns what is wrong, if anything.
fn sweep(check: impl Fn(&str, &Document) -> Result<(), String> + Sync) {
    let corpus = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../corpus");
    let mut files: Vec<PathBuf> = ["pdfjs", "major"]
        .iter()
        .filter_map(|folder| std::fs::read_dir(corpus.join(folder)).ok())
        .flatten()
        .filter_map(|e| Some(e.ok()?.path()).filter(|p| p.extension().is_some_and(|e| e == "pdf")))
        .filter(|p| p.file_name().unwrap_or_default().to_string_lossy().contains(&std::env::var("ONLY").unwrap_or_default()))
        .collect();
    files.sort();
    let (next, tried, wrong) = (AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0));
    std::thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| {
                while let Some(path) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let name = path.file_stem().unwrap().to_string_lossy();
                    // Links to large files that were not fetched are no PDFs.
                    let Some(document) = std::fs::read(path).ok().and_then(|data| Document::open(data).ok()) else { continue };
                    tried.fetch_add(1, Ordering::Relaxed);
                    if let Err(e) = check(&name, &document) {
                        wrong.fetch_add(1, Ordering::Relaxed);
                        println!("{name}: {e}");
                    }
                }
            });
        }
    });
    println!("{} files tried", tried.load(Ordering::Relaxed));
    assert_eq!(wrong.load(Ordering::Relaxed), 0);
}

fn keep(name: &str, data: &[u8]) {
    if let Some(folder) = std::env::var_os("KEEP") {
        std::fs::write(PathBuf::from(folder).join(format!("{name}.pdf")), data).unwrap();
    }
}

/// The first, middle and last page.
fn some_pages(document: &Document) -> Vec<usize> {
    let count = document.page_count();
    let mut pages = vec![0, count / 2, count - 1];
    pages.dedup();
    pages
}

fn picture(document: &Document, page: usize, scale: f32) -> Vec<u8> {
    document.render(page, scale).map(|r| r.rgba).unwrap_or_default()
}

#[test]
#[ignore]
fn passwords_everywhere() {
    let password = std::env::var("PASSWORD").unwrap_or("Pa55 w\u{F6}rd".into());
    sweep(|name, document| {
        let locked = document.with_password(&password).unwrap().save();
        keep(name, &locked);
        if !Document::open(locked.clone()).is_err_and(|e| e.needs_password()) {
            return Err("not locked".into());
        }
        let again = Document::open_with_password(locked, &password).map_err(|e| e.0)?;
        let open = Document::open(again.without_password().save()).map_err(|e| e.0)?;
        for (what, new) in [("locked", &again), ("open again", &open)] {
            if new.page_count() != document.page_count() || new.title() != document.title() {
                return Err(format!("{what}: other pages or title"));
            }
            if let Some(page) = some_pages(document).into_iter().find(|p| picture(document, *p, 0.5) != picture(new, *p, 0.5)) {
                return Err(format!("{what}: page {} looks different", page + 1));
            }
        }
        Ok(())
    });
}

/// The mean brightness of each square of 16 by 16 pixels.
fn squares(rgba: &[u8], wide: usize) -> Vec<f64> {
    let across = wide.div_ceil(16);
    let mut sums = vec![(0u64, 0u64); across * (rgba.len() / 4 / wide).div_ceil(16)];
    for (i, p) in rgba.chunks_exact(4).enumerate() {
        let sum = &mut sums[i / wide / 16 * across + i % wide / 16];
        *sum = (sum.0 + p[..3].iter().map(|v| *v as u64).sum::<u64>(), sum.1 + 3);
    }
    sums.into_iter().map(|(sum, count)| sum as f64 / count.max(1) as f64).collect()
}

fn words(document: &Document, page: usize) -> String {
    document.text(page).unwrap_or_default().into_iter().map(|c| c.text).collect()
}

#[test]
#[ignore]
fn smaller_everywhere() {
    // Also locked ones, if there is a password.
    let password = std::env::var("PASSWORD").unwrap_or_default();
    sweep(|name, document| {
        let locked = (!password.is_empty()).then(|| document.with_password(&password).unwrap());
        let document = locked.as_ref().unwrap_or(document);
        let before = document.save().len();
        let start = std::time::Instant::now();
        let mut work = Shrinker::new(document);
        while work.step() {}
        let took = start.elapsed().as_secs_f32();
        let old: Vec<_> = some_pages(document).into_iter().map(|p| (p, picture(document, p, 1.0), words(document, p))).collect();
        let (mut sizes, mut most) = (vec![], vec![]);
        for level in Level::ALL {
            let data = work.finish(level);
            sizes.push(data.len());
            keep(&format!("{name} {level:?}"), &data);
            let new = Document::open_with_password(data, &password).map_err(|e| format!("{level:?}: {}", e.0))?;
            if new.page_count() != document.page_count() || new.title() != document.title() {
                return Err(format!("{level:?}: other pages or title"));
            }
            // How far a square of a page is from what it was at the worst place. Not for single pixels, as thin lines in pictures
            // fall on others.
            let mut worst = 0.0f64;
            for (page, was, text) in &old {
                if words(&new, *page) != *text {
                    return Err(format!("{level:?}: page {} has other text", page + 1));
                }
                let now = picture(&new, *page, 1.0);
                if now.len() != was.len() {
                    return Err(format!("{level:?}: page {} has another size", page + 1));
                }
                let wide = document.page_size(*page).0.round().max(1.0) as usize;
                worst = squares(was, wide).iter().zip(squares(&now, wide)).map(|(a, b)| (a - b).abs()).fold(worst, f64::max);
            }
            most.push(worst);
        }
        println!("{name}\t{before}\t{sizes:?}\t{most:.1?}\t{took:.1} s");
        // Scans of thin lines come close to this, as they are drawn from other pixels. Wrong colours are far beyond it.
        if most.iter().any(|m| *m > 32.0) { Err(format!("looks different: {most:.1?}")) } else { Ok(()) }
    });
}

/// Page numbers and a watermark on every file, and off again. Cropping, and back.
#[test]
#[ignore]
fn running_everywhere() {
    let facts = Facts { date: "29 December 2026", file: "a.pdf", time: "D:20261229120000Z" };
    let texts = ["Quarterly", "", "", "", "{page} of {pages}", ""].map(str::to_string);
    let lines = HeaderFooter { texts, size: 9.0, margin: 10.0, color: [255, 0, 0], pages: None, skip_first: false, start: 1 };
    let stamp = Stamp::Text("DRAFT".into());
    let mark = Watermark { stamp, size: 0.7, angle: 45.0, opacity: 0.4, color: [0, 0, 255], under: false, pages: None };
    sweep(|name, document| {
        // No free numbers, no sound list of pages, pages of 3 by 3 points, and three whose content can not be read to its end.
        const LEFT_OUT: [&str; 6] =
            ["bug1980958", "issue9105_other", "issue11878_reduced", "issue22487", "issue8798r", "poppler-90-0-fuzzed"];
        if LEFT_OUT.contains(&name) {
            return Ok(());
        }
        let pages = some_pages(document);
        let look = |d: &Document| -> Vec<Vec<u8>> { pages.iter().map(|p| picture(d, *p, 0.5)).collect() };
        let e = |e: pdfrond_pdf::Error| e.0;
        // Those that came with the file go, so this is what it is like without.
        let clean = document.with_header_footer(None, facts, None).map_err(e)?.with_watermark(None, facts, None).map_err(e)?;
        let before = look(&clean);
        let made = clean.with_header_footer(Some(&lines), facts, None).map_err(e)?.with_watermark(Some(&mark), facts, None).map_err(e)?;
        let saved = made.save();
        keep(name, &saved);
        let again = document.reopen(saved).map_err(e)?;
        if again.header_footer().as_ref() != Some(&lines) || again.watermark().is_none() {
            return Err("settings are lost".into());
        }
        for page in &pages {
            // The numbers are at the bottom of the page as it is displayed, before what annotations say.
            let chars = again.text(*page).unwrap_or_default();
            let wanted: Vec<String> = format!("{} of {}", page + 1, again.page_count()).chars().map(String::from).collect();
            let (w, h) = again.page_size(*page);
            let is_there = |c: &pdfrond_pdf::TextChar| c.turn == 0 && c.y > h - 25.0 && c.y < h && c.x > w / 2.0 - 60.0 && c.x < w / 2.0 + 60.0;
            if !chars.windows(wanted.len()).any(|part| part.iter().zip(&wanted).all(|(c, w)| c.text == *w && is_there(c))) {
                return Err(format!("no number on page {}", page + 1));
            }
        }
        let gone = again.with_header_footer(None, facts, None).map_err(e)?.with_watermark(None, facts, None).map_err(e)?;
        if let Some(i) = look(&gone).iter().zip(&before).position(|(a, b)| a != b) {
            return Err(format!("page {} looks different afterwards", pages[i] + 1));
        }
        let page = pages[pages.len() / 2];
        let (w, h) = document.whole_size(page);
        let cropped = document.crop_pages(&[page], [w * 0.1, h * 0.1, w * 0.2, h * 0.1]).map_err(e)?;
        let size = cropped.page_size(page);
        if (size.0 - w * 0.7).abs() > 0.1 || (size.1 - h * 0.8).abs() > 0.1 {
            return Err(format!("cropped to {size:?} from {w} x {h}"));
        }
        let back = document.reopen(cropped.save()).map_err(e)?.crop_pages(&[page], document.margins(page)).map_err(e)?;
        // Boxes are rounded a little, which can change the edges of letters.
        let (a, b) = (picture(&back, page, 0.5), picture(document, page, 0.5));
        if a.len() != b.len() || a.iter().zip(&b).any(|(a, b)| a.abs_diff(*b) > 32) {
            return Err("looks different after cropping and back".into());
        }
        Ok(())
    });
}
