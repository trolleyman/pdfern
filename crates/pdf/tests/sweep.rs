//! Goes through the whole downloaded corpus, which takes minutes. To be run when what it tests changes:
//! `cargo test --profile fast -p pdfrond-pdf --test sweep -- --ignored --nocapture`. With `KEEP` as a folder, files are left there.
use pdfrond_pdf::Document;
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

fn picture(document: &Document, page: usize) -> Vec<u8> {
    document.render(page, 0.5).map(|r| r.rgba).unwrap_or_default()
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
            if let Some(page) = some_pages(document).into_iter().find(|p| picture(document, *p) != picture(new, *p)) {
                return Err(format!("{what}: page {} looks different", page + 1));
            }
        }
        Ok(())
    });
}
