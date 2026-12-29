//! Checks against the downloaded corpus. Skipped where it has not been fetched.
use pdfrond_pdf::Document;
use std::path::PathBuf;

fn read(name: &str) -> Option<Vec<u8>> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../corpus").join(name);
    std::fs::read(path).inspect_err(|_| eprintln!("skipped: no {name}")).ok()
}

#[test]
fn passwords() {
    // From the manifest of the pdf.js tests.
    for (name, password) in
        [("pdfjs/pr6531_1.pdf", "asdfasdf"), ("pdfjs/pr6531_2.pdf", "asdfasdf"), ("pdfjs/issue15893_reduced.pdf", "test")]
    {
        let Some(data) = read(name) else { continue };
        let refused = Document::open_with_password(data.clone(), "wrong").err().expect(name);
        assert!(refused.needs_password(), "{name}: {refused:?}");
        let document = Document::open_with_password(data, password).expect(name);
        assert!(document.page_count() > 0);
    }
}

#[test]
fn areas_match_the_whole_page() {
    let Some(data) = read("pdfjs/tracemonkey.pdf") else { return };
    let document = Document::open(data).unwrap();
    let whole = document.render(0, 2.0).unwrap();
    let (x, y, w, h) = (300, 401, 500, 200);
    let part = document.render_area(0, 2.0, [x, y, w, h]).unwrap();
    let row = |r: &pdfrond_pdf::Rendered, x: u32, y: u32| {
        let at = ((y * r.width + x) * 4) as usize;
        r.rgba[at..at + w as usize * 4].to_vec()
    };
    let differing: usize = (0..h)
        .flat_map(|i| row(&whole, x, y + i).into_iter().zip(row(&part, 0, i)))
        .filter(|(a, b)| a.abs_diff(*b) > 24)
        .count();
    assert!(differing < 200, "{differing} differing samples");
}

/// Rotates the last page, saves, and compares what is read back. Covers files with a table and a stream of cross references,
/// with every kind of encryption, and damaged ones.
#[test]
fn saved_changes_read_back() {
    for (name, password) in [
        ("pdfjs/tracemonkey.pdf", ""),
        ("pdfjs/issue14847.pdf", ""),
        ("pdfjs/freeculture.pdf", ""),
        ("pdfjs/outline_goto_action.pdf", ""),
        ("pdfjs/pr6531_1.pdf", "asdfasdf"),
        ("pdfjs/pr6531_2.pdf", "asdfasdf"),
        ("pdfjs/issue15893_reduced.pdf", "test"),
    ] {
        let Some(data) = read(name) else { continue };
        let original = Document::open_with_password(data.clone(), password).expect(name);
        assert!(original.save() == data, "{name}: unchanged documents are written as they were");
        let last = original.page_count() - 1;
        let turned = original.rotate_page(last, 1).expect(name);
        let (w, h) = original.page_size(last);
        assert_eq!(turned.page_size(last), (h, w), "{name}");
        assert_eq!(original.page_size(last), (w, h), "{name}: the old version stays");

        let saved = turned.save();
        // Some have a password only for the owner, and open without one.
        let locked = |data: &[u8]| Document::open(data.to_vec()).err().is_some_and(|e| e.needs_password());
        assert_eq!(locked(&saved), locked(&data), "{name}: still locked");
        for (bytes, password) in [(saved, password), (turned.save_unlocked(), "")] {
            let again = Document::open_with_password(bytes, password).expect(name);
            assert_eq!(again.page_count(), original.page_count(), "{name}");
            assert!(again.render(last, 0.5).unwrap().rgba == turned.render(last, 0.5).unwrap().rgba, "{name}: looks the same");
            // Their objects can have other numbers.
            let bookmarks = |d: &Document| d.bookmarks().into_iter().map(|b| (b.title, b.depth, b.open, b.target)).collect::<Vec<_>>();
            assert_eq!(bookmarks(&again), bookmarks(&turned), "{name}");
        }
    }
}
