use super::*;

const ADA: Byline = Byline { author: "Ada", date: "D:20261201120000Z" };
const BEN: Byline = Byline { author: "Ben", date: "D:20261202120000+01'00'" };

fn document(pages: &[&str], more: &str) -> Document {
    let kids: String = (0..pages.len()).map(|i| format!("{} 0 R ", 3 + i)).collect();
    let pages: String = pages
        .iter()
        .enumerate()
        .map(|(i, annots)| format!("{} 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 300 200]/Annots[{annots}]>> endobj\n", 3 + i))
        .collect();
    let count = pages.lines().count();
    let file = format!(
        "%PDF-1.7\n1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj 2 0 obj <</Type/Pages/Count {count}/Kids[{kids}]>> endobj\n\
         {pages}{more}\ntrailer <</Root 1 0 R/Size 60>>"
    );
    Document::open(file.into_bytes()).unwrap()
}

/// A comment with two answers, of which one is to the other, and a state for each, as other programs write them.
fn reviewed() -> Document {
    document(
        &["10 0 R 11 0 R 12 0 R 13 0 R 14 0 R 15 0 R 16 0 R", ""],
        "10 0 obj <</Type/Annot/Subtype/Text/Rect[10 100 30 120]/Contents(Why?)/T(Ada)/M(D:20260101)/Popup 16 0 R>> endobj\n\
         11 0 obj <</Type/Annot/Subtype/Text/F 28/Rect[10 100 30 120]/IRT 12 0 R/Contents(Second)/T(Ada)/CreationDate(D:20260103)>> endobj\n\
         12 0 obj <</Type/Annot/Subtype/Text/F 30/Rect[10 100 30 120]/IRT 10 0 R/RT/R/RC(<body><p>Fir<b>st</b> &amp;</p>\n<p>more</p></body>)/T(Ben)/CreationDate(D:20260102)>> endobj\n\
         13 0 obj <</Type/Annot/Subtype/Text/F 30/IRT 10 0 R/StateModel(Review)/State(Accepted)/T(Ben)/M(D:20260104)>> endobj\n\
         14 0 obj <</Type/Annot/Subtype/Text/F 30/IRT 13 0 R/StateModel(Review)/State(Completed)/T(Ben)/M(D:20260105)>> endobj\n\
         15 0 obj <</Type/Annot/Subtype/Text/F 30/IRT 12 0 R/StateModel(Review)/State(Rejected)/T(Ada)/M(D:20260106)>> endobj\n\
         16 0 obj <</Type/Annot/Subtype/Popup/Rect[10 10 30 30]/Parent 10 0 R>> endobj",
    )
}

fn texts(document: &Document, page: usize) -> Vec<Vec<String>> {
    let all = |c: &Comment| std::iter::once(&c.text).chain(c.answers.iter().map(|a| &a.text)).cloned().collect();
    document.comments(page).iter().map(all).collect()
}

fn saved(document: &Document) -> Document {
    Document::open(document.save()).unwrap()
}

#[test]
fn reads_dates() {
    assert_eq!(read_date("D:19700101000000Z"), Some(0));
    assert_eq!(read_date("D:20261229120000Z"), Some(1_798_545_600));
    assert_eq!(read_date("D:20261229130000+01'00'"), Some(1_798_545_600));
    assert_eq!(read_date("D:20261229063000-0530"), Some(1_798_545_600));
    assert_eq!(read_date("20240229"), Some(1_709_164_800));
    assert_eq!(read_date("D:2024"), Some(1_704_067_200));
    for wrong in ["", "D:", "yesterday", "D:20241301", "D:202", "\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}"] {
        assert_eq!(read_date(wrong), None, "{wrong}");
    }
}

#[test]
fn formatted_text_becomes_plain() {
    let rich = "<?xml version=\"1.0\"?><body xmlns=\"x\"><p dir=\"ltr\"><span style=\"color:#000\">One  \n two</span></p><p>a &lt; b&#160;&#xe9;<br/>c & d</p></body>";
    assert_eq!(plain(rich), "One two\na < b\u{a0}\u{e9}\nc & d");
    assert_eq!(plain("open <b"), "open");
}

#[test]
fn answers_come_with_their_comment() {
    let page = reviewed();
    assert_eq!(page.annotations(0).len(), 1);
    let all = page.comments(0);
    assert_eq!(texts(&page, 0), [["Why?", "First &\nmore", "Second"]]);
    assert_eq!((&*all[0].answers[0].author, &*all[0].author), ("Ben", "Ada"));
    // Not the one of an answer.
    let state = all[0].state.as_ref().unwrap();
    assert_eq!((state.status, &*state.author), (Status::Completed, "Ben"));
    assert!(all[0].is_done());
}

#[test]
fn answering_changing_and_removing() {
    let blank = document(&[""], "");
    let (page, id) = blank.annotate(0, New::Comment { at: (50.0, 60.0), text: "Why?", color: [255, 214, 10] }).unwrap();
    let page = page.sign_annotation(0, id, ADA, true).unwrap();
    let (page, first) = page.answer(0, id, "Because", BEN).unwrap();
    let (page, second) = page.answer(0, id, "\u{41f}\u{43e}\u{43d}\u{44f}\u{43b}", ADA).unwrap();
    let before = page.render(0, 1.0).unwrap().rgba;
    let page = saved(&page);
    // In order of time rather than as they were added.
    assert_eq!(texts(&page, 0), [["Why?", "\u{41f}\u{43e}\u{43d}\u{44f}\u{43b}", "Because"]]);
    assert_eq!(page.comments(0)[0].answers[1].date, Some(1_796_209_200));
    assert_eq!((page.annotations(0).len(), &*page.annotations(0)[0].author), (1, "Ada"));
    assert_eq!(page.render(0, 1.0).unwrap().rgba, before);
    let changed = page.change_answer(0, first, "So", BEN).unwrap();
    assert_eq!(texts(&changed, 0)[0][2], "So");
    let removed = changed.remove_answer(0, second, id).unwrap().0;
    assert_eq!(texts(&removed, 0), [["Why?", "So"]]);
    // All of them go with their comment.
    let none = changed.remove_annotation(0, id).unwrap();
    assert!(none.file.get(&none.page(0).unwrap().dict, "Annots").is_null());
}

#[test]
fn formatting_goes_when_an_answer_changes() {
    let page = reviewed();
    let id = page.comments(0)[0].answers[0].id;
    let changed = saved(&page.change_answer(0, id, "New", BEN).unwrap());
    assert_eq!(texts(&changed, 0), [["Why?", "New", "Second"]]);
}

#[test]
fn what_was_answered_to_an_answer_stays() {
    let page = reviewed();
    let id = page.comments(0)[0].answers[0].id;
    let removed = saved(&page.remove_answer(0, id, 0).unwrap().0);
    assert_eq!(texts(&removed, 0), [["Why?", "Second"]]);
    // The state of the answer went with it.
    assert_eq!(removed.comments(0)[0].state.as_ref().unwrap().status, Status::Completed);
    assert_eq!(removed.file.get(&removed.page(0).unwrap().dict, "Annots").array().unwrap().len(), 5);
}

#[test]
fn done_and_not_done() {
    let page = reviewed();
    let open = saved(&page.set_done(0, 0, false, ADA).unwrap());
    let state = open.comments(0)[0].state.clone().unwrap();
    assert_eq!((state.status, &*state.author, open.comments(0)[0].is_done()), (Status::Open, "Ada", false));
    // Ada's own one changes instead of getting another.
    let count = |d: &Document| d.file.get(&d.page(0).unwrap().dict, "Annots").array().unwrap().len();
    let done = open.set_done(0, 0, true, ADA).unwrap();
    assert!(done.comments(0)[0].is_done());
    assert_eq!((count(&page), count(&open), count(&done)), (7, 8, 8));
    // A tick stays a tick.
    let ticked = document(
        &["10 0 R 11 0 R"],
        "10 0 obj <</Type/Annot/Subtype/Text/Rect[10 100 30 120]/Contents(Why?)>> endobj\n\
         11 0 obj <</Type/Annot/Subtype/Text/F 30/IRT 10 0 R/StateModel(Marked)/State(Marked)/T(Ben)/M(D:20260105)>> endobj",
    );
    assert!(ticked.comments(0)[0].is_done());
    let state = ticked.set_done(0, 0, false, ADA).unwrap().comments(0)[0].state.clone().unwrap();
    assert_eq!(state.status, Status::Unmarked);
}

#[test]
fn a_group_is_one_comment() {
    let page = document(
        &["10 0 R 11 0 R 12 0 R", ""],
        "10 0 obj <</Type/Annot/Subtype/Caret/Rect[100 100 110 110]/Contents(new word)>> endobj\n\
         11 0 obj <</Type/Annot/Subtype/StrikeOut/Rect[50 100 100 110]/QuadPoints[50 110 100 110 50 100 100 100]/IRT 10 0 R/RT/Group>> endobj\n\
         12 0 obj <</Type/Annot/Subtype/Text/Rect[50 100 100 110]/IRT 11 0 R/Contents(No)>> endobj",
    );
    let all = page.comments(0);
    assert_eq!(texts(&page, 0), [["new word", "No"]]);
    assert_eq!(all[0].parts, [[50.0, 90.0, 100.0, 100.0]]);
    // Its parts move together, also to another page.
    let moved = page.change_annotation(0, 0, Change::Move(10.0, 5.0)).unwrap();
    assert_eq!(moved.comments(0)[0].parts, [[60.0, 95.0, 110.0, 105.0]]);
    let (there, id) = page.transfer(0, 0, 1, (205.0, 95.0)).unwrap();
    assert!(there.comments(0).is_empty());
    let new = &saved(&there).comments(1)[0];
    assert_eq!((new.id, &new.parts[..], new.answers.len()), (id, &[[150.0, 90.0, 200.0, 100.0]][..], 1));
    assert!(page.remove_annotation(0, 0).unwrap().comments(0).is_empty());
}

#[test]
fn answers_go_to_other_pages_and_documents() {
    let page = reviewed();
    let expected = [["Why?", "First &\nmore", "Second"]];
    let (there, _) = page.transfer(0, 0, 1, (100.0, 100.0)).unwrap();
    let there = saved(&there);
    assert!(there.comments(0).is_empty());
    assert_eq!(texts(&there, 1), expected);
    assert!(there.comments(1)[0].is_done());
    let other = document(&[""], "");
    let joined = saved(&other.insert_pages(&page, 1).unwrap());
    assert_eq!(texts(&joined, 1), expected);
    assert!(joined.comments(1)[0].is_done());
    let alone = page.only_pages(&[0]).unwrap();
    assert_eq!(texts(&alone, 0), expected);
}

#[test]
fn all_go_without_annotations_but_those_of_locked_ones() {
    let holds = |d: &Document, text: &str| d.save().windows(text.len()).any(|w| w == text.as_bytes());
    let (page, id) = reviewed().annotate(0, New::Comment { at: (50.0, 60.0), text: "Locked", color: [0; 3] }).unwrap();
    let mut edit = Edit::new(&page, 0).unwrap();
    let mut a = edit.existing(id).unwrap();
    a.0.insert("F".into(), Object::Int(4 | 128));
    edit.put(Some(id), a);
    let page = edit.done().answer(0, id, "Stays", BEN).unwrap().0;
    let clean = page.without_annotations().unwrap();
    assert!(holds(&clean, "Locked") && holds(&clean, "Stays"));
    assert!(holds(&page, "Second") && !holds(&clean, "Second") && !holds(&clean, "Why?"));
    assert_eq!(texts(&page.remove_annotations().unwrap().0, 0), [["Locked", "Stays"]]);
}

#[test]
fn anything_can_have_words() {
    let blank = document(&[""], "");
    let shape = Shape::new([50.0, 50.0, 90.0, 80.0]);
    let new = New::Figure { figure: Figure::Box, shape, width: 2.0, color: [200, 0, 0], fill: None, fill_opacity: 1.0, round: 0.0, dash: Default::default(), ends: Default::default() };
    let (page, id) = blank.annotate(0, new).unwrap();
    assert!(page.comments(0).is_empty());
    let page = page.change_annotation(0, id, Change::Text("Look here")).unwrap().sign_annotation(0, id, ADA, true).unwrap();
    // They stay when it changes.
    let page = saved(&page.change_annotation(0, id, Change::Color([0, 0, 200])).unwrap());
    assert_eq!(texts(&page, 0), [["Look here"]]);
    assert_eq!(page.comments(0)[0].author, "Ada");
}

#[test]
fn odd_files() {
    // Answers in a circle, to themselves, to nothing, and to something on another page.
    let page = document(
        &["10 0 R 11 0 R 12 0 R 13 0 R 14 0 R <</Type/Annot/Subtype/Text/Rect[90 100 99 120]/Contents(Direct)>>", "15 0 R"],
        "10 0 obj <</Type/Annot/Subtype/Text/Rect[10 100 30 120]/IRT 11 0 R/Contents(a)>> endobj\n\
         11 0 obj <</Type/Annot/Subtype/Text/Rect[10 100 30 120]/IRT 10 0 R/Contents(b)>> endobj\n\
         12 0 obj <</Type/Annot/Subtype/Text/Rect[10 100 30 120]/IRT 12 0 R/Contents(c)>> endobj\n\
         13 0 obj <</Type/Annot/Subtype/Text/Rect[10 100 30 120]/IRT 50 0 R/Contents(alone)>> endobj\n\
         14 0 obj <</Type/Annot/Subtype/Text/Rect[10 100 30 120]/IRT 15 0 R/Contents(d)>> endobj\n\
         15 0 obj <</Type/Annot/Subtype/Text/Rect[10 100 30 120]/Contents(e)>> endobj",
    );
    assert_eq!(texts(&page, 0), [["alone"], ["Direct"]]);
    // One that is written into the page gets a number, for its answer to refer to.
    let (answered, _) = page.answer(0, 5, "Yes", ADA).unwrap();
    assert_eq!(texts(&saved(&answered), 0)[1], ["Direct", "Yes"]);
    assert!(page.answer(0, 77, "Yes", ADA).is_err());
}
