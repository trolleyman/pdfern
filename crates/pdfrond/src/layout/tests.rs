use super::*;
use crate::{Mark, New, Word};

/// Pages of 600 by 800 points with a content each. `F` is Helvetica, `B` bold, and `C` Courier.
fn document(pages: &[String]) -> Document {
    let kids: String = (0..pages.len()).map(|i| format!("{} 0 R ", 10 + 2 * i)).collect();
    let mut file = format!(
        "%PDF-1.7\n1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj\n2 0 obj <</Type/Pages/Count {}/Kids[{kids}]/MediaBox[0 0 600 800]\
         /Resources<</Font<</F 3 0 R/B 4 0 R/C 5 0 R>>>>>> endobj\n",
        pages.len()
    );
    for (n, name) in [(3, "Helvetica"), (4, "Helvetica-Bold"), (5, "Courier")] {
        file += &format!("{n} 0 obj <</Type/Font/Subtype/Type1/BaseFont/{name}/Encoding/WinAnsiEncoding>> endobj\n");
    }
    for (i, page) in pages.iter().enumerate() {
        let n = 10 + 2 * i;
        file += &format!("{n} 0 obj <</Type/Page/Parent 2 0 R/Contents {} 0 R>> endobj\n", n + 1);
        file += &format!("{} 0 obj <</Length {}>> stream\n{page}\nendstream endobj\n", n + 1, page.len());
    }
    file += "trailer <</Root 1 0 R/Size 100>>";
    Document::open(file.into_bytes()).unwrap()
}

/// A line of text, with its distance from the top.
fn line(font: &str, size: f32, x: f32, y: f32, text: &str) -> String {
    format!("BT /{font} {size} Tf 1 0 0 1 {x} {} Tm ({text}) Tj ET\n", 800.0 - y)
}

/// Lines below each other, 14 points apart.
fn lines(x: f32, y: f32, all: &[&str]) -> String {
    all.iter().enumerate().map(|(i, t)| line("F", 11.0, x, y + 14.0 * i as f32, t)).collect()
}

fn paragraphs(layout: &Layout) -> Vec<&Paragraph> {
    let all = layout.sections.iter().flat_map(|s| &s.blocks);
    all.filter_map(|b| if let Block::Paragraph(p) = b { Some(p) } else { None }).collect()
}

fn texts(layout: &Layout) -> Vec<String> {
    paragraphs(layout).iter().map(|p| finish::text(p)).collect()
}

const PROSE: [&str; 6] = [
    "The garden behind the old house had been left to itself for many years, and the",
    "roses had climbed over the wall into the lane. Nobody remembered who had planted",
    "them, but everybody who came past in June stopped for a moment to look at the",
    "flowers and to wonder about it. In the winter there was only the brown and thorny",
    "tangle, which the children of the village were told to keep away from, and which",
    "they visited every day.",
];

#[test]
fn lines_become_paragraphs() {
    let second = ["Then somebody bought it, and cut everything down to the ground in a single wild after-", "noon in March. It was a sad afternoon for all of us.", "Nobody", "said a word."];
    let page = lines(60.0, 100.0, &PROSE) + &lines(60.0, 200.0, &second);
    let layout = document(&[page]).layout();
    let found = texts(&layout);
    assert_eq!(found[0], PROSE.join(" "));
    // The divided word is known from elsewhere, and lines that end early stay as they are.
    assert_eq!(found[1], "Then somebody bought it, and cut everything down to the ground in a single wild afternoon in March. It was a sad afternoon for all of us.");
    assert_eq!(found[2..], ["Nobody", "said a word."]);
    assert!(paragraphs(&layout)[1].before > 5.0);
}

#[test]
fn columns_are_read_one_after_the_other() {
    let left = ["The first column has some lines of text", "that are as wide as the column is, and", "so on for a while, until it reaches the", "end of the column and goes on in the", "next one, which is where this sentence"];
    let right = ["ends. Then there is another sentence in", "the second column, which is not longer", "than the first one but says as little as", "that did, because it is only here to fill", "the space."];
    let title = line("B", 20.0, 130.0, 60.0, "A title over both of the columns");
    // Drawn row by row, as some programs do.
    let rows: String = (0..5).map(|i| lines(60.0, 120.0 + 14.0 * i as f32, &left[i..=i]) + &lines(310.0, 120.0 + 14.0 * i as f32, &right[i..=i])).collect();
    let layout = document(&[title + &rows]).layout();
    let found = texts(&layout);
    assert_eq!(found[0], "A title over both of the columns");
    assert_eq!(found[1..].join(" "), left.iter().chain(&right).copied().collect::<Vec<_>>().join(" "));
    assert_eq!(layout.sections.iter().map(|s| s.columns.len()).collect::<Vec<_>>(), [0, 2]);
}

#[test]
fn headings_and_lists() {
    let mut page = line("B", 16.0, 60.0, 60.0, "1. Beginnings") + &lines(60.0, 90.0, &PROSE);
    for (i, (marker, x, text)) in [("\\225", 78.0, "Roses"), ("\\225", 78.0, "Lilies"), ("1.", 100.0, "White ones"), ("2.", 100.0, "Yellow ones"), ("\\225", 78.0, "Tulips")].iter().enumerate() {
        let y = 190.0 + 14.0 * i as f32;
        page += &(line("F", 11.0, *x, y, marker) + &line("F", 11.0, x + 18.0, y, text));
    }
    page += &(line("B", 16.0, 60.0, 290.0, "2. Endings") + &lines(60.0, 320.0, &PROSE));
    let layout = document(&[page]).layout();
    let found = paragraphs(&layout);
    let headings: Vec<String> = found.iter().filter(|p| p.kind == Kind::Heading(1)).map(|p| finish::text(p)).collect();
    assert_eq!(headings, ["1. Beginnings", "2. Endings"]);
    let items: Vec<(usize, String)> = found.iter().filter_map(|p| Some((p.list?.1, finish::text(p)))).collect();
    let items: Vec<(usize, &str)> = items.iter().map(|(l, t)| (*l, t.as_str())).collect();
    assert_eq!(items, [(0, "Roses"), (0, "Lilies"), (1, "White ones"), (1, "Yellow ones"), (0, "Tulips")]);
    assert_eq!(layout.lists.len(), 1);
    assert_eq!(layout.lists[0][0].marker, MarkerKind::Bullet('\u{2022}'));
}

#[test]
fn tables_with_lines() {
    let mut page = String::new();
    // Three rows and columns, where the first row has a cell over two columns.
    for y in [100, 130, 160, 190] {
        page += &format!("60 {} m 360 {0} l S\n", 800 - y);
    }
    for (x, top) in [(60, 100), (160, 100), (260, 130), (360, 100)] {
        page += &format!("{x} {} m {x} 610 l S\n", 800 - top);
    }
    for (x, y, text) in [(65.0, 120.0, "Plant"), (165.0, 120.0, "Height and colour"), (65.0, 150.0, "Rose"), (165.0, 150.0, "2 m"), (265.0, 150.0, "red"), (65.0, 180.0, "Lily"), (265.0, 180.0, "white")] {
        page += &line("F", 11.0, x, y, text);
    }
    let layout = document(&[page]).layout();
    let Block::Table(table) = &layout.sections[0].blocks[0] else { panic!("{:?}", layout.sections[0].blocks) };
    let words = |c: &Cell| c.blocks.iter().map(|b| if let Block::Paragraph(p) = b { finish::text(p) } else { String::new() }).collect::<String>();
    let rows: Vec<Vec<(usize, String)>> = table.rows.iter().map(|r| r.cells.iter().map(|c| (c.span, words(c))).collect()).collect();
    let row = |cells: &[(usize, &str)]| cells.iter().map(|(n, t)| (*n, t.to_string())).collect::<Vec<_>>();
    assert_eq!(rows, [row(&[(1, "Plant"), (2, "Height and colour")]), row(&[(1, "Rose"), (1, "2 m"), (1, "red")]), row(&[(1, "Lily"), (1, ""), (1, "white")])]);
    assert!(table.rows[0].cells[0].borders.iter().all(Option::is_some));
}

#[test]
fn headers_and_page_numbers_leave_the_text() {
    let pages: Vec<String> = (0..5)
        .map(|i| {
            let chapter = format!("Something about number {} that is only on this page.", ["one", "two", "three", "four", "five"][i]);
            line("F", 9.0, 60.0, 40.0, "A book about gardens") + &line("F", 9.0, 295.0, 770.0, &format!("{}", i + 7)) + &lines(60.0, 100.0, &PROSE) + &lines(60.0, 250.0, &[&chapter])
        })
        .collect();
    let layout = document(&pages).layout();
    assert_eq!(layout.header.all.iter().map(finish::text).collect::<Vec<_>>(), ["A book about gardens"]);
    assert!(layout.header.even.is_none() && layout.footer.all[0].content.iter().any(|i| matches!(i, Inline::PageNumber(_))));
    assert_eq!(layout.sections[0].first_number, Some(7));
    let found = texts(&layout);
    assert!(found.len() == 10 && !found.iter().any(|t| t.contains("A book") || t == "8"), "{found:?}");
}

#[test]
fn scans_give_their_words() {
    let picture = "q 600 0 0 800 0 0 cm BI /W 1 /H 1 /BPC 8 /CS /G ID a EI Q";
    let scan = document(&[picture.into()]);
    let layout = scan.layout();
    assert_eq!((layout.pages, layout.only_pictures), (1, 1));
    assert!(matches!(paragraphs(&layout)[0].content[0], Inline::Picture { .. }));
    let words = [Word { text: "Hello".into(), rect: [60.0, 60.0, 100.0, 74.0] }, Word { text: "there".into(), rect: [104.0, 60.0, 140.0, 74.0] }];
    let layout = scan.add_words(0, &words).unwrap().layout();
    assert_eq!(layout.only_pictures, 0);
    assert_eq!(texts(&layout), ["Hello there"]);
}

#[test]
fn highlights_and_their_comments() {
    let plain = document(&[lines(60.0, 100.0, &PROSE)]);
    let text = plain.page_text(0);
    let found = text.find("old house").remove(0);
    let new = New::Mark { mark: Mark::Highlight, parts: &text.rects(found), turn: 0, color: [255, 220, 0] };
    let (marked, id) = plain.annotate(0, new).unwrap();
    let marked = marked.change_annotation(0, id, crate::Change::Text("Which one?".into())).unwrap();
    let layout = marked.layout();
    assert_eq!(layout.comments.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(), ["Which one?"]);
    let content = &paragraphs(&layout)[0].content;
    let bright: Vec<&str> = content.iter().filter_map(|i| if let Inline::Text(t, s) = i { s.highlight.and(s.comment).map(|_| t.as_str()) } else { None }).collect();
    assert_eq!(bright, ["old house"]);
}

#[test]
fn covered_text_is_left_out() {
    let page = lines(60.0, 100.0, &["This can be read.", "This is a secret.", "This too can be read."]) + "0 g 50 680 200 14 re f\n";
    let found = texts(&document(&[page]).layout()).join(" ");
    assert!(found.contains("can be read") && !found.contains("secret"), "{found}");
}
