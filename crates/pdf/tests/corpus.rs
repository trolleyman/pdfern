//! Checks against the downloaded corpus. Skipped where it has not been fetched.
use pdfern_pdf::Document;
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
    let row = |r: &pdfern_pdf::Rendered, x: u32, y: u32| {
        let at = ((y * r.width + x) * 4) as usize;
        r.rgba[at..at + w as usize * 4].to_vec()
    };
    let differing: usize = (0..h)
        .flat_map(|i| row(&whole, x, y + i).into_iter().zip(row(&part, 0, i)))
        .filter(|(a, b)| a.abs_diff(*b) > 24)
        .count();
    assert!(differing < 200, "{differing} differing samples");
}
