use crate::package::tests::{relations, zipped};
use pdfrond_pdf::Document;

const SPACES: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
    xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
    xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"
    xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"
    xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"
    xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" xmlns:v="urn:schemas-microsoft-com:vml""#;

/// A document with other parts, each with its kind, its name and what is in its root element.
fn convert_with(body: &str, parts: &[(&str, &str, &str)]) -> Document {
    let mut all = vec![("_rels/.rels".to_string(), relations(&[("rId1", "officeDocument", "word/document.xml")]))];
    let root = |name: &str, content: &str| format!("<w:{name} {SPACES}>{content}</w:{name}>");
    all.push(("word/document.xml".into(), root("document", &format!("<w:body>{body}</w:body>"))));
    let mut related = vec![];
    for (kind, name, content) in parts {
        let root_name = match *kind {
            "header" => "hdr",
            "footer" => "ftr",
            kind => kind,
        };
        all.push((format!("word/{name}"), root(root_name, content)));
        related.push((*name, *kind, *name));
    }
    let mut related = relations(&related);
    // Relations to other files say so.
    let link = r#"<Relationship Id="link" Type="x/hyperlink" Target="https://example.org/a" TargetMode="External"/></Relationships>"#;
    related = related.replace("</Relationships>", link);
    all.push(("word/_rels/document.xml.rels".into(), related));
    let all: Vec<(&str, &str)> = all.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    Document::open(crate::to_pdf(&zipped(&all), &[]).unwrap()).unwrap()
}

fn convert(body: &str) -> Document {
    convert_with(body, &[])
}

/// The text of a page with single spaces.
fn text(document: &Document, page: usize) -> String {
    document.page_text(page).slice(0..usize::MAX).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Where a word starts on a page: from the left, and from the top.
fn find(document: &Document, page: usize, word: &str) -> (f32, f32) {
    let characters = document.text(page).unwrap();
    let all: String = characters.iter().map(|c| c.text.as_str()).collect();
    let at = all.find(word).unwrap_or_else(|| panic!("no {word} in {all}"));
    let mut passed = 0;
    let found = characters.iter().find(|c| {
        passed += c.text.len();
        passed > at
    });
    found.map(|c| (c.x, c.y)).unwrap()
}

fn p(text: &str) -> String {
    paragraph("", text)
}

fn paragraph(props: &str, text: &str) -> String {
    format!("<w:p><w:pPr>{props}</w:pPr>{}</w:p>", run("", text))
}

fn run(props: &str, text: &str) -> String {
    format!(r#"<w:r><w:rPr>{props}</w:rPr><w:t xml:space="preserve">{text}</w:t></w:r>"#)
}

fn cell(props: &str, text: &str) -> String {
    format!("<w:tc><w:tcPr>{props}</w:tcPr>{}</w:tc>", p(text))
}

/// Pages of 400 by 300 points, with a margin of 50 all around.
const PAGE: &str = r#"<w:pgSz w:w="8000" w:h="6000"/><w:pgMar w:top="1000" w:bottom="1000" w:left="1000" w:right="1000" w:header="300" w:footer="300"/>"#;

fn section(more: &str) -> String {
    format!("<w:sectPr>{more}{PAGE}</w:sectPr>")
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1.5
}

#[test]
fn sections_have_pages_of_their_own() {
    let landscape = r#"<w:sectPr><w:pgSz w:w="16838" w:h="11906" w:orient="landscape"/></w:sectPr>"#;
    let body = [paragraph(&section(""), "one"), p("two"), r#"<w:p><w:r><w:br w:type="page"/></w:r></w:p>"#.into(), p("three")];
    let document = convert(&format!("{}{}{landscape}", body.concat(), paragraph("<w:pageBreakBefore/>", "four")));
    assert_eq!(document.page_count(), 4);
    assert_eq!(document.page_size(0), (400.0, 300.0));
    assert_eq!(document.page_size(1), (841.9, 595.3));
    assert_eq!((0..4).map(|i| text(&document, i)).collect::<Vec<_>>(), ["one", "two", "three", "four"]);
    let (x, y) = find(&document, 0, "one");
    assert!(near(x, 50.0) && (50.0..60.0).contains(&y), "{x} {y}");

    // Another section on the same page, with two columns that end at the same height.
    let long = "word ".repeat(120);
    let columns = section(r#"<w:type w:val="continuous"/><w:cols w:num="2" w:space="400"/>"#);
    let document = convert(&format!("{}{}{}", paragraph(&section(""), "top"), paragraph(&columns, &long), p("below") + &section(r#"<w:type w:val="continuous"/>"#)));
    assert_eq!(document.page_count(), 1);
    let right = document.text(0).unwrap().iter().filter(|c| c.x > 209.0).count();
    assert!((200..300).contains(&right), "{right}");
    assert!(find(&document, 0, "below").1 > find(&document, 0, "word").1 + 40.0);
}

#[test]
fn styles_and_themes() {
    let theme = r#"<a:themeElements xmlns:a="a"><a:clrScheme><a:accent1><a:srgbClr val="4472C4"/></a:accent1></a:clrScheme></a:themeElements>"#;
    let styles = r#"<w:docDefaults><w:rPrDefault><w:rPr><w:sz w:val="20"/></w:rPr></w:rPrDefault></w:docDefaults>
        <w:style w:type="paragraph" w:styleId="A"><w:pPr><w:ind w:left="400"/></w:pPr><w:rPr><w:b/><w:sz w:val="40"/></w:rPr></w:style>
        <w:style w:type="paragraph" w:styleId="B"><w:basedOn w:val="A"/><w:pPr><w:jc w:val="right"/></w:pPr></w:style>
        <w:style w:type="paragraph" w:styleId="C"><w:basedOn w:val="D"/></w:style>
        <w:style w:type="paragraph" w:styleId="D"><w:basedOn w:val="C"/></w:style>"#;
    let body = paragraph(r#"<w:pStyle w:val="A"/>"#, "left") + &paragraph(r#"<w:pStyle w:val="B"/>"#, "right") + &paragraph(r#"<w:pStyle w:val="C"/>"#, "circle");
    let document = convert_with(&(body + &section("")), &[("styles", "styles.xml", styles), ("theme", "theme.xml", theme)]);
    let size = |word: &str| {
        let (x, y) = find(&document, 0, word);
        document.text(0).unwrap().iter().find(|c| c.x == x && c.y == y).unwrap().height
    };
    assert!(size("left") > size("circle") * 1.8);
    assert!(near(find(&document, 0, "left").0, 70.0) && find(&document, 0, "right").0 > 290.0);

    use super::styles::{Colors, ParaProps, RunProps};
    use crate::package::{Xml, parse};
    let theme = crate::theme::Theme { colors: [("accent1".to_string(), [0x44, 0x72, 0xC4])].into(), ..Default::default() };
    let colors = Colors { theme: &theme, map: Default::default() };
    let read = |text: &str| RunProps::read(Some(parse(text).unwrap().root_element()), &colors);
    // As Word shows them.
    let [r, g, b] = read(r#"<r><color val="000000" themeColor="accent1" themeShade="BF"/></r>"#).color.unwrap().unwrap();
    assert!(r.abs_diff(0x2F) < 3 && g.abs_diff(0x54) < 3 && b.abs_diff(0x96) < 3, "{r} {g} {b}");
    let [r, g, b] = read(r#"<r><color val="000000" themeColor="accent1" themeTint="99"/></r>"#).color.unwrap().unwrap();
    assert!(r.abs_diff(0x8E) < 3 && g.abs_diff(0xAA) < 3 && b.abs_diff(0xDB) < 3, "{r} {g} {b}");
    // Automatic text can be read on dark ground, and highlighting counts more than shading.
    assert_eq!(read("<r/>").look(Some([20; 3]), None).color, [255; 3]);
    let marked = read(r#"<r><highlight val="yellow"/><shd val="clear" fill="000000"/><vertAlign val="superscript"/></r>"#).look(None, None);
    assert_eq!((marked.background, marked.color, marked.rise > 0.0), (Some([255, 255, 0]), [0; 3], true));
    let xml = parse(r#"<p><spacing before="100" line="360"/><tabs><tab val="clear" pos="100"/></tabs><ind start="1cm" hanging="200"/></p>"#).unwrap();
    let props = ParaProps::read(Some(xml.root_element()), &colors);
    assert_eq!((props.before, props.first, props.line), (Some(5.0), Some(-10.0), Some(crate::text::Spacing::Lines(1.5))));
    assert!(near(props.left.unwrap(), 28.35) && props.stops().is_empty());
    assert!(xml.root_element().child("tabs").is_some());
}

#[test]
fn paragraphs_have_space_and_indents() {
    let exact = |more: &str| format!(r#"<w:spacing w:line="400" w:lineRule="exact" {more}/>"#);
    let body = [
        paragraph(&exact(r#"w:after="200""#), "first"),
        paragraph(&(exact(r#"w:before="100""#) + r#"<w:ind w:firstLine="600"/>"#), "second"),
        paragraph(&(exact("") + r#"<w:jc w:val="center"/>"#), "third"),
        paragraph(&(r#"<w:contextualSpacing/>"#.to_string() + &exact(r#"w:before="400" w:after="400""#)), "fourth"),
        paragraph(&(r#"<w:contextualSpacing/>"#.to_string() + &exact(r#"w:before="400" w:after="400""#)), "fifth"),
    ];
    let document = convert(&(body.concat() + &section("")));
    let at = |word| find(&document, 0, word);
    assert!(near(at("second").1 - at("first").1, 35.0) && near(at("second").0, 80.0));
    assert!(near(at("third").1 - at("second").1, 20.0) && (180.0..200.0).contains(&at("third").0));
    assert!(near(at("fifth").1 - at("fourth").1, 20.0));
}

#[test]
fn paragraphs_stay_together() {
    // Ten lines fit on a page.
    let line = r#"<w:spacing w:line="400" w:lineRule="exact"/>"#;
    let several = |n: usize| vec!["line"; n].join("</w:t><w:br/><w:t>");
    let fill = |n| (0..n).map(|_| paragraph(line, "fill")).collect::<String>();
    let document = convert(&(fill(9) + &paragraph(&format!("{line}<w:keepNext/>"), "head") + &paragraph(line, "body") + &section("")));
    assert_eq!((document.page_count(), text(&document, 1).as_str()), (2, "head body"));
    // One line of a paragraph alone is a widow or an orphan.
    let document = convert(&(fill(9) + &paragraph(line, &several(4)) + &section("")));
    assert_eq!(text(&document, 1), "line line line line");
    let document = convert(&(fill(7) + &paragraph(line, &several(4)) + &section("")));
    assert_eq!(text(&document, 1), "line line");
    let document = convert(&(fill(7) + &paragraph(&format!(r#"{line}<w:widowControl w:val="0"/>"#), &several(4)) + &section("")));
    assert_eq!(text(&document, 1), "line");
    let document = convert(&(fill(7) + &paragraph(&format!("{line}<w:keepLines/>"), &several(4)) + &section("")));
    assert_eq!(text(&document, 1), "line line line line");
    // What needs more than a page goes on where the page ends.
    let kept: String = (0..35).map(|_| paragraph(&format!("{line}<w:keepNext/>"), "kept")).collect();
    assert_eq!(convert(&(kept + &section(""))).page_count(), 4);
}

#[test]
fn runs_have_their_signs() {
    let body = [
        run("<w:caps/>", "caps "),
        run("<w:vanish/>", "hidden "),
        r#"<w:r><w:t>non</w:t><w:noBreakHyphen/><w:t>breaking</w:t><w:t>  trimmed  </w:t></w:r>"#.into(),
        r#"<w:ins><w:r><w:t xml:space="preserve"> new</w:t></w:r></w:ins><w:del><w:r><w:delText>old</w:delText></w:r></w:del>"#.into(),
        r#"<w:moveFrom><w:r><w:t>moved</w:t></w:r></w:moveFrom><w:r><w:sym w:font="Wingdings" w:char="F0FC"/></w:r>"#.into(),
    ];
    let document = convert(&format!("<w:p>{}</w:p>", body.concat()));
    assert_eq!(text(&document, 0), "CAPS non-breakingtrimmed new\u{2714}");
    let tabs = r#"<w:tabs><w:tab w:val="right" w:leader="dot" w:pos="5000"/></w:tabs>"#;
    let document = convert(&format!("<w:p><w:pPr>{tabs}</w:pPr>{}<w:r><w:tab/><w:t>12</w:t></w:r></w:p>{}", run("", "Chapter"), section("")));
    let last = document.text(0).unwrap().iter().filter(|c| c.text == "2").map(|c| c.x + c.width).next().unwrap();
    assert!(near(last, 300.0), "{last}");
}

#[test]
fn lists_count() {
    let level = |i: usize, kind: &str, text: &str| {
        format!(r#"<w:lvl w:ilvl="{i}"><w:start w:val="1"/><w:numFmt w:val="{kind}"/><w:lvlText w:val="{text}"/><w:pPr><w:ind w:left="{}" w:hanging="400"/></w:pPr></w:lvl>"#, 400 * (i + 1))
    };
    let symbol = level(0, "bullet", "\u{f0b7}").replace("<w:pPr>", r#"<w:rPr><w:rFonts w:ascii="Symbol"/></w:rPr><w:pPr>"#);
    let numbering = format!(
        r#"<w:abstractNum w:abstractNumId="0">{}{}{}</w:abstractNum><w:abstractNum w:abstractNumId="1">{symbol}</w:abstractNum>
        <w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num><w:num w:numId="2"><w:abstractNumId w:val="1"/></w:num>
        <w:num w:numId="3"><w:abstractNumId w:val="0"/><w:lvlOverride w:ilvl="0"><w:startOverride w:val="7"/></w:lvlOverride></w:num>"#,
        level(0, "decimal", "%1."),
        level(1, "lowerLetter", "%1.%2"),
        level(2, "upperRoman", "(%3)"),
    );
    let item = |num: usize, level: usize| paragraph(&format!(r#"<w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="{num}"/></w:numPr>"#), "x");
    let body: String = [(1, 0), (1, 1), (1, 1), (1, 2), (1, 0), (1, 1), (2, 0), (3, 0), (3, 0), (0, 0)].iter().map(|(n, l)| item(*n, *l)).collect();
    let document = convert_with(&(body + &section("")), &[("numbering", "numbering.xml", &numbering)]);
    assert_eq!(text(&document, 0), "1. x 1.a x 1.b x (I) x 2. x 2.a x \u{2022} x 7. x 8. x x");
    let x = |word| find(&document, 0, word).0;
    assert!(near(x("1."), 50.0) && near(x("x"), 70.0) && near(x("1.a"), 70.0));
}

#[test]
fn tables_have_columns() {
    let grid = r#"<w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="1000"/><w:gridCol w:w="2000"/></w:tblGrid>"#;
    let rows = [
        format!("<w:tr>{}{}</w:tr>", cell(r#"<w:vMerge w:val="restart"/>"#, "down"), cell(r#"<w:gridSpan w:val="2"/>"#, "across")),
        format!("<w:tr>{}{}{}</w:tr>", cell("<w:vMerge/>", "never"), cell("", "b"), cell("", "last")),
        format!(r#"<w:tr><w:trPr><w:trHeight w:val="1000"/></w:trPr>{}{}</w:tr>"#, cell(r#"<w:vAlign w:val="bottom"/>"#, "low"), cell("", "high")),
    ];
    let nested = format!("<w:tr><w:tc><w:tbl>{grid}<w:tr>{}</w:tr></w:tbl><w:p/></w:tc></w:tr>", cell("", "inner"));
    let document = convert(&format!("<w:tbl><w:tblPr/>{grid}{}{nested}</w:tbl>{}", rows.concat(), section("")));
    assert_eq!(text(&document, 0).split(' ').filter(|t| *t == "never").count(), 0);
    let at = |word| find(&document, 0, word);
    assert!(near(at("across").0 - at("down").0, 100.0) && near(at("last").0 - at("down").0, 150.0));
    assert!(at("low").1 > at("high").1 + 15.0);
    assert!(at("inner").1 > at("low").1);
}

#[test]
fn tables_go_on_on_the_next_page() {
    let grid = r#"<w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid>"#;
    let head = format!("<w:tr><w:trPr><w:tblHeader/></w:trPr>{}{}</w:tr>", cell("", "Head"), cell("", "Two"));
    let rows: String = (0..40).map(|i| format!("<w:tr>{}{}</w:tr>", cell("", &format!("r{i}")), cell("", "x"))).collect();
    let document = convert(&format!("<w:tbl><w:tblPr/>{grid}{head}{rows}</w:tbl>{}", section("")));
    assert!(document.page_count() > 2);
    assert!((0..document.page_count()).all(|i| text(&document, i).starts_with("Head Two r")));
    let all: String = (0..document.page_count()).map(|i| text(&document, i) + " ").collect();
    assert!((0..40).all(|i| all.matches(&format!("r{i} ")).count() == 1));
    // A row that is longer than a page.
    let long = vec!["long"; 60].join("</w:t><w:br/><w:t>");
    for whole in ["", "<w:trPr><w:cantSplit/></w:trPr>"] {
        let document = convert(&format!("{}<w:tbl><w:tblPr/>{grid}<w:tr>{whole}{}{}</w:tr></w:tbl>{}", p("before"), cell("", &long), cell("", "short"), section("")));
        let count = |i| text(&document, i).matches("long").count();
        assert_eq!((0..document.page_count()).map(count).sum::<usize>(), 60);
        assert!(document.page_count() >= 4);
    }
}

#[test]
fn headers_know_their_page() {
    let field = |code: &str| format!(r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> {code} </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>old</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#);
    let foot = field("PAGE") + r#"<w:p><w:fldSimple w:instr="NUMPAGES"><w:r><w:t>old</w:t></w:r></w:fldSimple></w:p>"#;
    let references = r#"<w:headerReference w:type="default" r:id="h1.xml"/><w:headerReference w:type="first" r:id="h2.xml"/>
        <w:headerReference w:type="even" r:id="h3.xml"/><w:footerReference w:type="default" r:id="f1.xml"/><w:titlePg/><w:pgNumType w:fmt="lowerRoman"/>"#;
    let breaks = paragraph("<w:pageBreakBefore/>", "text");
    let parts = [
        ("header", "h1.xml", p("usual")),
        ("header", "h2.xml", p("first")),
        ("header", "h3.xml", p("even")),
        ("footer", "f1.xml", foot),
        ("settings", "settings.xml", "<w:evenAndOddHeaders/>".into()),
    ];
    let parts: Vec<_> = parts.iter().map(|(a, b, c)| (*a, *b, c.as_str())).collect();
    let document = convert_with(&(breaks.repeat(3) + &field("DATE") + &section(references)), &parts);
    assert_eq!((0..3).map(|i| text(&document, i)).collect::<Vec<_>>(), ["first text", "even text", "usual text old iii 3"]);
    assert!(find(&document, 2, "usual").1 < find(&document, 2, "text").1);
    // A long header moves the text down.
    let document = convert_with(&(p("text") + &section(r#"<w:headerReference w:type="default" r:id="h1.xml"/>"#)), &[("header", "h1.xml", &p("head").repeat(8))]);
    assert!(find(&document, 0, "text").1 > 90.0);
}

#[test]
fn links_lead_somewhere() {
    let link = |to: &str, text: &str| format!("<w:hyperlink {to}>{}</w:hyperlink>", run("", text));
    let body = format!("<w:p>{}{}</w:p>", link(r#"r:id="link""#, "outside "), link(r#"w:anchor="there""#, "inside"));
    let there = format!(r#"<w:p><w:pPr><w:pageBreakBefore/></w:pPr><w:bookmarkStart w:id="0" w:name="there"/>{}</w:p>"#, run("", "goal"));
    let document = convert(&(body + &there));
    let targets: Vec<String> = document.links(0).iter().map(|l| format!("{:?}", l.target)).collect();
    assert!(targets[0].contains("https://example.org/a"), "{targets:?}");
    assert!(targets.len() == 2 && targets[1].contains('1'), "{targets:?}");
}

#[test]
fn notes_are_at_the_bottom() {
    let notes = r#"<w:footnote w:id="-1" w:type="separator"><w:p/></w:footnote><w:footnote w:id="5"><w:p><w:r><w:footnoteRef/><w:t xml:space="preserve"> below</w:t></w:r></w:p></w:footnote>"#;
    let ends = r#"<w:endnote w:id="2"><w:p><w:r><w:endnoteRef/><w:t xml:space="preserve"> at the end</w:t></w:r></w:p></w:endnote>"#;
    let body = format!(r#"<w:p>{}<w:r><w:footnoteReference w:id="5"/><w:endnoteReference w:id="2"/></w:r></w:p>{}"#, run("", "said"), p("more"));
    let document = convert_with(&(body + &section("")), &[("footnotes", "f.xml", notes), ("endnotes", "e.xml", ends)]);
    assert_eq!(text(&document, 0), "said1i more i at the end 1 below");
    assert!(find(&document, 0, "below").1 > 230.0);
    // Notes that are longer than a page still come to an end.
    let long = notes.replace("below", &"long ".repeat(2000));
    let document = convert_with(&(r#"<w:p><w:r><w:t>said</w:t><w:footnoteReference w:id="5"/></w:r></w:p>"#.to_string() + &section("")), &[("footnotes", "f.xml", &long)]);
    let count = (0..document.page_count()).map(|i| text(&document, i).matches("long").count()).sum::<usize>();
    assert_eq!(count, 2000);
}

#[test]
fn text_boxes_show_once() {
    let content = |text: &str| format!("<w:txbxContent>{}</w:txbxContent>", p(text));
    let shape = format!(r#"<w:drawing><wp:anchor><wp:positionH relativeFrom="page"><wp:posOffset>1270000</wp:posOffset></wp:positionH>
        <wp:positionV relativeFrom="page"><wp:posOffset>2540000</wp:posOffset></wp:positionV><wp:extent cx="1270000" cy="635000"/><wp:wrapNone/>
        <a:graphic><a:graphicData><wps:wsp><wps:spPr/><wps:txbx>{}</wps:txbx><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:anchor></w:drawing>"#, content("new box"));
    let old = format!(r#"<w:pict><v:shape style="width:100pt;height:50pt"><v:textbox>{}</v:textbox></v:shape></w:pict>"#, content("old box"));
    let both = |needs: &str| format!(r#"<w:p><w:r><mc:AlternateContent><mc:Choice Requires="{needs}">{shape}</mc:Choice><mc:Fallback>{old}</mc:Fallback></mc:AlternateContent></w:r></w:p>{}"#, section(""));
    let document = convert(&both("wps"));
    assert_eq!(text(&document, 0), "new box");
    let (x, y) = find(&document, 0, "new");
    assert!(near(x, 107.2) && (200.0..215.0).contains(&y), "{x} {y}");
    assert_eq!(text(&convert(&both("unknown")), 0), "old box");
}

#[test]
fn pictures_take_room() {
    // The picture does not exist, but its place does.
    let inline = |cy: usize| format!(r#"<w:p><w:r><w:drawing><wp:inline><wp:extent cx="1270000" cy="{cy}"/><a:graphic><a:graphicData><pic:pic><pic:blipFill><a:blip r:embed="none"/></pic:blipFill><pic:spPr/></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#);
    let document = convert(&(inline(1270000) + &p("after") + &section("")));
    assert!((150.0..165.0).contains(&find(&document, 0, "after").1));
    // Text goes next to one that has room beside it.
    let anchor = r#"<w:r><w:drawing><wp:anchor distR="127000"><wp:positionH relativeFrom="column"><wp:posOffset>0</wp:posOffset></wp:positionH>
        <wp:positionV relativeFrom="paragraph"><wp:posOffset>0</wp:posOffset></wp:positionV><wp:extent cx="1270000" cy="127000"/><wp:wrapSquare/>
        <a:graphic><a:graphicData/></a:graphic></wp:anchor></w:drawing></w:r>"#;
    let document = convert(&format!("<w:p>{anchor}{}</w:p>{}", run("", &"side ".repeat(60)), section("")));
    let lefts: Vec<f32> = document.text(0).unwrap().iter().map(|c| c.x).collect();
    assert!(near(lefts[0], 160.0) && lefts.iter().any(|x| near(*x, 50.0)));
}

#[test]
fn damaged_files_come_to_an_end() {
    let deep = |tag: &str, n: usize| format!("{}{}", format!("<w:{tag}>").repeat(n), format!("</w:{tag}>").repeat(n));
    for body in [
        deep("sdt", 5000),
        deep("tbl", 5000),
        format!("<w:p>{}</w:p>", deep("ins", 5000)),
        format!("{}{}{}", "<w:tbl><w:tr><w:tc>".repeat(500), p("x"), "</w:tc></w:tr></w:tbl>".repeat(500)),
        r#"<w:p><w:r><w:fldChar w:fldCharType="end"/><w:fldChar w:fldCharType="separate"/></w:r></w:p>"#.into(),
        paragraph(r#"<w:ind w:left="99999999" w:right="99999999"/><w:spacing w:line="-5" w:before="1e30"/>"#, "x y z"),
        format!(r#"<w:tbl><w:tr>{}</w:tr></w:tbl>"#, cell(r#"<w:gridSpan w:val="4000000000"/><w:tcW w:w="-9"/>"#, "x")),
        r#"<w:sectPr><w:pgSz w:w="0" w:h="-4"/><w:pgMar w:left="9999999"/><w:cols w:num="99999"/></w:sectPr>"#.into(),
    ] {
        assert!(convert(&body).page_count() > 0);
    }
    let document = convert(&(paragraph("<w:pageBreakBefore/>", "x").repeat(6000) + &section("")));
    assert_eq!(document.page_count(), 5000);
}
