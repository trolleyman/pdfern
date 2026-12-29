use crate::package::tests::relations;
use pdfrond_pdf::{Document, Rendered};
use std::io::Write;

const NAMES: &str = r#"xmlns:a="urn:a" xmlns:p="urn:p" xmlns:r="urn:r""#;

/// A presentation with one master, one layout and some slides.
struct Deck {
    parts: Vec<(String, Vec<u8>)>,
    ids: String,
    of_main: Vec<(String, String, String)>,
    /// What comes after the slides in `presentation.xml`.
    more: String,
}

/// A shape with a place, in points.
fn shape(x: i32, y: i32, w: i32, h: i32, geometry: &str, more: &str, text: &str) -> String {
    let xfrm = xfrm(x, y, w, h, "");
    format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="2" name=""/><p:nvPr/></p:nvSpPr><p:spPr>{xfrm}<a:prstGeom prst="{geometry}"/>{more}</p:spPr>
        <p:txBody><a:bodyPr lIns="0" tIns="0" rIns="0" bIns="0"/>{text}</p:txBody></p:sp>"#
    )
}

fn xfrm(x: i32, y: i32, w: i32, h: i32, more: &str) -> String {
    let [x, y, w, h] = [x, y, w, h].map(|v| v as i64 * 12_700);
    format!(r#"<a:xfrm {more}><a:off x="{x}" y="{y}"/><a:ext cx="{w}" cy="{h}"/></a:xfrm>"#)
}

fn solid(color: &str) -> String {
    format!(r#"<a:solidFill><a:srgbClr val="{color}"/></a:solidFill>"#)
}

fn paragraph(text: &str) -> String {
    format!("<a:p><a:r><a:t>{text}</a:t></a:r></a:p>")
}

/// A placeholder without a place of its own.
fn filled(placeholder: &str, text: &str) -> String {
    format!(r#"<p:sp><p:nvSpPr><p:nvPr><p:ph {placeholder}/></p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/>{text}</p:txBody></p:sp>"#)
}

fn tree(shapes: &str) -> String {
    format!("<p:spTree><p:nvGrpSpPr/><p:grpSpPr/>{shapes}</p:spTree>")
}

impl Deck {
    fn new(slides: &[&str]) -> Deck {
        let theme = format!(
            r#"<a:theme {NAMES}><a:themeElements><a:clrScheme><a:dk1><a:srgbClr val="000000"/></a:dk1><a:lt1><a:srgbClr val="FFFFFF"/></a:lt1>
            <a:accent1><a:srgbClr val="0000FF"/></a:accent1><a:accent2><a:srgbClr val="00FF00"/></a:accent2></a:clrScheme>
            <a:fontScheme><a:majorFont><a:latin typeface="Arial"/></a:majorFont><a:minorFont><a:latin typeface="Arial"/></a:minorFont></a:fontScheme>
            <a:fmtScheme><a:fillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:fillStyleLst><a:bgFillStyleLst>
            <a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:bgFillStyleLst></a:fmtScheme></a:themeElements></a:theme>"#
        );
        let place = |ph: &str, x, y, w, h, more: &str| {
            let xfrm = xfrm(x, y, w, h, "");
            format!(
                r#"<p:sp><p:nvSpPr><p:nvPr><p:ph {ph}/></p:nvPr></p:nvSpPr><p:spPr>{xfrm}</p:spPr><p:txBody>
                <a:bodyPr lIns="0" tIns="0" rIns="0" bIns="0"/>{more}<a:p><a:r><a:t>PROMPT</a:t></a:r></a:p></p:txBody></p:sp>"#
            )
        };
        let title = place(r#"type="title""#, 20, 10, 300, 40, "");
        let body = place(r#"type="body" idx="1""#, 20, 60, 300, 100, "");
        let master = tree(&(title + &body + &shape(390, 0, 10, 10, "rect", &solid("FF0000"), "")));
        let level = |n: i32, size: i32, more: &str| {
            format!(r#"<a:lvl{n}pPr marL="{}" indent="-228600"><a:buChar char="-"/><a:defRPr sz="{size}">{more}</a:defRPr></a:lvl{n}pPr>"#, n * 228_600)
        };
        let levels = level(1, 2000, "") + &level(2, 1000, &solid("00FF00"));
        let master = format!(
            r#"<p:sldMaster {NAMES}><p:cSld><p:bg><p:bgRef idx="1001"><a:schemeClr val="bg1"/></p:bgRef></p:bg>{master}</p:cSld>
            <p:clrMap bg1="lt1" tx1="dk1" bg2="lt1" tx2="dk1" accent1="accent1" accent2="accent2"/>
            <p:txStyles><p:titleStyle><a:lvl1pPr><a:defRPr sz="3000"/></a:lvl1pPr></p:titleStyle><p:bodyStyle>{levels}</p:bodyStyle></p:txStyles></p:sldMaster>"#
        );
        let right = r#"<a:lstStyle><a:lvl1pPr algn="r"><a:buNone/></a:lvl1pPr></a:lstStyle>"#;
        let layout = place(r#"type="title""#, 20, 10, 300, 40, "") + &place(r#"idx="7""#, 200, 100, 150, 50, right);
        let layout = tree(&(layout + &shape(380, 0, 10, 10, "rect", &solid("00FF00"), "")));
        let layout = format!("<p:sldLayout {NAMES}><p:cSld>{layout}</p:cSld></p:sldLayout>");
        let mut deck = Deck { parts: vec![], ids: String::new(), of_main: vec![], more: String::new() };
        deck.add("_rels/.rels", relations(&[("rId1", "officeDocument", "ppt/presentation.xml")]));
        deck.add("ppt/theme/theme1.xml", theme);
        deck.add("ppt/slideMasters/m.xml", master);
        deck.add("ppt/slideMasters/_rels/m.xml.rels", relations(&[("rId1", "theme", "../theme/theme1.xml")]));
        deck.add("ppt/slideLayouts/l.xml", layout);
        deck.add("ppt/slideLayouts/_rels/l.xml.rels", relations(&[("rId1", "slideMaster", "../slideMasters/m.xml")]));
        for slide in slides {
            deck.slide(slide, "", "", &[]);
        }
        deck
    }

    fn add(&mut self, name: &str, content: impl Into<Vec<u8>>) {
        self.parts.push((name.into(), content.into()));
    }

    fn slide(&mut self, shapes: &str, attributes: &str, background: &str, more: &[(&str, &str, &str)]) {
        let n = self.of_main.len() + 1;
        self.ids += &format!(r#"<p:sldId id="{}" r:id="rId{n}"/>"#, 255 + n);
        self.of_main.push((format!("rId{n}"), "slide".into(), format!("slides/s{n}.xml")));
        let tree = tree(shapes);
        self.add(&format!("ppt/slides/s{n}.xml"), format!("<p:sld {NAMES} {attributes}><p:cSld>{background}{tree}</p:cSld></p:sld>"));
        let all = [&[("rId1", "slideLayout", "../slideLayouts/l.xml")], more].concat();
        let links = relations(&all).replace(r#"Target="http"#, r#"TargetMode="External" Target="http"#);
        self.add(&format!("ppt/slides/_rels/s{n}.xml.rels"), links);
    }

    fn write(mut self) -> Vec<u8> {
        let (ids, more) = (&self.ids, &self.more);
        let main = format!(r#"<p:presentation {NAMES}><p:sldIdLst>{ids}</p:sldIdLst><p:sldSz cx="5080000" cy="2540000"/>{more}</p:presentation>"#);
        self.add("ppt/presentation.xml", main);
        let all: Vec<_> = self.of_main.iter().map(|(a, b, c)| (a.as_str(), b.as_str(), c.as_str())).collect();
        let all = relations(&all);
        self.add("ppt/_rels/presentation.xml.rels", all);
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
        for (name, content) in &self.parts {
            zip.start_file(name.as_str(), zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(content).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    fn open(self) -> Document {
        Document::open(crate::to_pdf(&self.write(), &[]).unwrap()).unwrap()
    }
}

fn text(document: &Document, page: usize) -> String {
    document.page_text(page).slice(0..usize::MAX).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The colour at a point of a page that was rendered at its own size.
fn pixel(page: &Rendered, x: u32, y: u32) -> [u8; 3] {
    let at = ((y * page.width + x) * 4) as usize;
    page.rgba[at..at + 3].try_into().unwrap()
}

/// The left, top, right and bottom of everything in an area that is not white.
fn ink(page: &Rendered, [x0, y0, x1, y1]: [u32; 4]) -> [u32; 4] {
    let mut found = [u32::MAX, u32::MAX, 0, 0];
    for (x, y) in (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y))) {
        if pixel(page, x, y).iter().any(|c| *c < 128) {
            found = [found[0].min(x), found[1].min(y), found[2].max(x), found[3].max(y)];
        }
    }
    found
}

/// A picture of one red pixel next to a blue one.
fn png() -> Vec<u8> {
    let chunk = |name: &[u8], data: &[u8]| {
        let body = [name, data].concat();
        let mut crc = flate2::Crc::new();
        crc.update(&body);
        [&(data.len() as u32).to_be_bytes()[..], &body, &crc.sum().to_be_bytes()].concat()
    };
    let mut packed = flate2::write::ZlibEncoder::new(vec![], flate2::Compression::fast());
    packed.write_all(&[0, 255, 0, 0, 0, 0, 255]).unwrap();
    let head = [0, 0, 0, 2, 0, 0, 0, 1, 8, 2, 0, 0, 0];
    [&b"\x89PNG\r\n\x1a\n"[..], &chunk(b"IHDR", &head), &chunk(b"IDAT", &packed.finish().unwrap()), &chunk(b"IEND", b"")].concat()
}

#[test]
fn slides_become_pages() {
    let mut deck = Deck::new(&[&shape(0, 0, 200, 50, "rect", "", &paragraph("One"))]);
    deck.slide(&shape(0, 0, 200, 50, "rect", "", &paragraph("Hidden")), r#"show="0""#, "", &[]);
    let number = r#"<a:p><a:fld type="slidenum"><a:t>?</a:t></a:fld></a:p>"#;
    deck.slide(&shape(0, 0, 200, 50, "rect", "", number), "", "", &[]);
    // One whose part is missing is still a page.
    deck.ids += r#"<p:sldId id="999" r:id="rId99"/>"#;
    let document = deck.open();
    assert_eq!((document.page_count(), document.page_size(0)), (3, (400.0, 200.0)));
    assert_eq!([0, 1, 2].map(|n| text(&document, n)), ["One", "3", ""]);
}

#[test]
fn placeholders_take_their_place_and_look() {
    let title = filled(r#"type="title""#, &paragraph("Title"));
    let second = r#"<a:p><a:pPr lvl="1"/><a:r><a:t>HHH</a:t></a:r></a:p>"#;
    let slides = [
        title.clone() + &filled(r#"type="body" idx="1""#, &(paragraph("HHH") + second)),
        filled(r#"idx="7""#, &paragraph("HHH")),
    ];
    let document = Deck::new(&[&slides[0], &slides[1]]).open();
    assert_eq!(text(&document, 0), "Title - HHH - HHH");
    let page = document.render(0, 1.0).unwrap();
    // The title is at the place that the layout gives, and as large as the master says: capitals of Arial have 0.72 of the size.
    let [left, top, _, bottom] = ink(&page, [0, 0, 60, 55]);
    assert!((20..=23).contains(&left) && (10..=20).contains(&top) && bottom - top >= 20, "{left} {top} {bottom}");
    // The levels have their own sizes, indents and colours. The first line is right of its bullet.
    let first = ink(&page, [37, 58, 100, 82]);
    assert!((37..=41).contains(&first[0]) && (13..=16).contains(&(first[3] - first[1])), "{first:?}");
    assert!((56..100).any(|x| (82..100).any(|y| pixel(&page, x, y) == [0, 255, 0])));
    // The other one is matched by its number, and the layout changes what the master says about it.
    let page = document.render(1, 1.0).unwrap();
    let [_, top, right, _] = ink(&page, [0, 20, 380, 200]);
    assert_eq!(text(&document, 1), "HHH");
    assert!((345..=350).contains(&right) && (100..110).contains(&top), "{right} {top}");
}

#[test]
fn sheets_are_behind_slides() {
    let mut deck = Deck::new(&["", &shape(380, 0, 20, 20, "rect", &solid("0000FF"), "")]);
    deck.slide("", r#"showMasterSp="0""#, "", &[]);
    let document = deck.open();
    let corners = |n| {
        let page = document.render(n, 1.0).unwrap();
        [pixel(&page, 385, 5), pixel(&page, 395, 5)]
    };
    assert_eq!(corners(0), [[0, 255, 0], [255, 0, 0]]);
    assert_eq!(corners(1), [[0, 0, 255]; 2]);
    assert_eq!(corners(2), [[255; 3]; 2]);
    // What the placeholders of the layout say is for those who edit it.
    assert_eq!(text(&document, 0), "");
}

#[test]
fn backgrounds_are_filled() {
    let mut deck = Deck::new(&[]);
    let own = |fill: &str| format!("<p:bg><p:bgPr>{fill}</p:bgPr></p:bg>");
    let gradient = r#"<a:gradFill><a:gsLst><a:gs pos="0"><a:srgbClr val="FF0000"/></a:gs><a:gs pos="100000"><a:srgbClr val="0000FF"/></a:gs></a:gsLst><a:lin ang="0"/></a:gradFill>"#;
    let picture = r#"<a:blipFill><a:blip r:embed="rId2"/><a:stretch/></a:blipFill>"#;
    deck.slide("", "", &own(&solid("123456")), &[]);
    deck.slide("", "", &own(gradient), &[]);
    deck.slide("", "", &own(picture), &[("rId2", "image", "../media/a.png")]);
    deck.slide("", "", r#"<p:bg><p:bgRef idx="1001"><a:schemeClr val="accent1"/></p:bgRef></p:bg>"#, &[]);
    deck.add("ppt/media/a.png", png());
    let document = deck.open();
    let sides = |n| {
        let page = document.render(n, 1.0).unwrap();
        [pixel(&page, 5, 100), pixel(&page, 394, 100)]
    };
    assert_eq!(sides(0), [[0x12, 0x34, 0x56]; 2]);
    let [left, right] = sides(1);
    assert!(left[0] > 240 && left[2] < 15 && right[0] < 15 && right[2] > 240, "{left:?} {right:?}");
    let [left, right] = sides(2);
    assert!(left[0] > 200 && right[2] > 200, "{left:?} {right:?}");
    assert_eq!(sides(3), [[0, 0, 255]; 2]);
}

#[test]
fn shapes_groups_and_pictures_are_drawn() {
    let group = format!(
        r#"<p:grpSp><p:nvGrpSpPr/><p:grpSpPr><a:xfrm><a:off x="0" y="1270000"/><a:ext cx="1270000" cy="635000"/><a:chOff x="0" y="0"/>
        <a:chExt cx="127000" cy="63500"/></a:xfrm>{}</p:grpSpPr>{}</p:grpSp>"#,
        solid("00FFFF"),
        shape(5, 0, 5, 5, "rect", "<a:grpFill/>", "")
    );
    let style = r#"<p:style><a:fillRef idx="1"><a:schemeClr val="accent1"/></a:fillRef></p:style><p:txBody>"#;
    let styled = shape(200, 0, 50, 50, "rect", "", "").replace("<p:txBody>", style);
    let picture = |x: i32, id: &str, crop: &str| {
        let xfrm = xfrm(x, 100, 50, 50, "");
        format!(r#"<p:pic><p:nvPicPr/><p:blipFill><a:blip r:embed="{id}"/>{crop}</p:blipFill><p:spPr>{xfrm}</p:spPr></p:pic>"#)
    };
    let other = format!(
        r#"<mc:AlternateContent xmlns:mc="m"><mc:Choice>{}</mc:Choice><mc:Fallback>{}</mc:Fallback></mc:AlternateContent>"#,
        shape(300, 0, 50, 50, "rect", &solid("FF0000"), ""),
        shape(300, 0, 50, 50, "rect", &solid("00FF00"), "")
    );
    let line = format!(r#"<a:ln w="50800">{}</a:ln>"#, solid("FF0000"));
    let shapes = [
        shape(0, 0, 50, 50, "ellipse", &solid("FF0000"), ""),
        shape(100, 0, 50, 50, "rect", &format!("{}{line}", solid("0000FF")), ""),
        styled,
        other,
        group,
        picture(200, "rId2", ""),
        picture(300, "rId2", r#"<a:srcRect l="50000"/>"#),
        picture(200, "rId3", ""),
        // Turned by a quarter, so that it stands.
        shape(100, 170, 60, 10, "rect", &solid("00FF00"), "").replace("<a:xfrm ", r#"<a:xfrm rot="5400000" "#),
    ];
    let mut deck = Deck::new(&[]);
    deck.slide(&shapes.concat(), "", "", &[("rId2", "image", "../media/a.png"), ("rId3", "image", "../media/b.emf")]);
    deck.add("ppt/media/a.png", png());
    deck.add("ppt/media/b.emf", *b"\x01\x00\x00\x00 not a picture");
    let page = deck.open().render(0, 1.0).unwrap();
    let all = [(25, 25), (2, 2), (125, 25), (101, 25), (225, 25), (325, 25), (75, 125), (25, 125), (310, 125), (130, 150), (105, 175)];
    let (white, red, green, blue) = ([255; 3], [255, 0, 0], [0, 255, 0], [0, 0, 255]);
    let expected = [red, white, blue, red, blue, green, [0, 255, 255], white, blue, green, white];
    assert_eq!(all.map(|(x, y)| pixel(&page, x, y)), expected);
    assert!(pixel(&page, 205, 125)[0] > 200 && pixel(&page, 245, 125)[2] > 200);
}

#[test]
fn older_objects_show_their_preview() {
    let frame = xfrm(0, 0, 50, 50, "").replace("a:xfrm", "p:xfrm");
    let object = format!(
        r#"<p:graphicFrame><p:nvGraphicFramePr/>{frame}<a:graphic><a:graphicData><p:oleObj spid="_x0000_s2"/></a:graphicData></a:graphic></p:graphicFrame>"#
    );
    let mut deck = Deck::new(&[]);
    deck.slide(&object, "", "", &[("rId2", "vmlDrawing", "../drawings/v.vml")]);
    let shapes = r#"<v:shape id="_x0000_s1"/><v:shape id="_x0000_s2"><v:imagedata o:relid="rId1"/></v:shape>"#;
    deck.add("ppt/drawings/v.vml", format!(r#"<xml xmlns:v="urn:v" xmlns:o="urn:o">{shapes}</xml>"#));
    deck.add("ppt/drawings/_rels/v.vml.rels", relations(&[("rId1", "image", "../media/a.png")]));
    deck.add("ppt/media/a.png", png());
    let page = deck.open().render(0, 1.0).unwrap();
    assert!(pixel(&page, 5, 25)[0] > 200 && pixel(&page, 45, 25)[2] > 200);
    assert_eq!(pixel(&page, 60, 25), [255; 3]);
}

#[test]
fn metafiles_are_drawn_and_cropped() {
    // A picture of 100 by 100 pixels, where the left half is red.
    let longs = |all: &[i32]| all.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
    let mut emf = longs(&[1, 88, 0, 0, 99, 99, 0, 0, 10_000, 10_000]);
    emf.extend(b" EMF");
    emf.resize(72, 0);
    emf.extend(longs(&[1000, 1000, 1000, 1000, 39, 24, 1, 0, 0xff, 0, 37, 12, 1, 43, 24, 0, 0, 50, 100, 14, 20, 0, 0, 20]));
    let picture = |x: i32, crop: &str| {
        let frame = xfrm(x, 0, 50, 50, "");
        format!(
            r#"<p:pic><p:nvPicPr/><p:blipFill><a:blip r:embed="rId2"/>{crop}<a:stretch/></p:blipFill><p:spPr>{frame}<a:prstGeom prst="rect"/></p:spPr></p:pic>"#
        )
    };
    let mut deck = Deck::new(&[]);
    let shapes = picture(0, "") + &picture(100, r#"<a:srcRect l="25000" r="25000"/>"#) + &picture(200, r#"<a:srcRect r="50000"/>"#);
    deck.slide(&shapes, "", "", &[("rId2", "image", "../media/a.emf")]);
    deck.add("ppt/media/a.emf", emf);
    let page = deck.open().render(0, 1.0).unwrap();
    let (white, red) = ([255; 3], [255, 0, 0]);
    let all = [(20, 25), (30, 25), (60, 25), (95, 25), (120, 25), (130, 25), (155, 25), (210, 25), (245, 25), (255, 25)];
    assert_eq!(all.map(|(x, y)| pixel(&page, x, y)), [red, white, white, white, red, white, white, red, red, white]);
}

#[test]
fn text_has_its_look_and_place() {
    let body = |properties: &str, text: &str| format!("<a:bodyPr {properties}/>{text}");
    let at = |x: i32, y: i32, properties: &str, text: &str| {
        shape(x, y, 100, 60, "rect", "", "").replace(r#"<a:bodyPr lIns="0" tIns="0" rIns="0" bIns="0"/>"#, &body(properties, text))
    };
    let run = |properties: &str, text: &str| format!("<a:r><a:rPr {properties}/><a:t>{text}</a:t></a:r>");
    let list = |text: &str| {
        format!(r#"<a:p><a:pPr marL="342900" indent="-342900"><a:buAutoNum type="arabicPeriod"/></a:pPr>{}</a:p>"#, run(r#"sz="1000""#, text))
    };
    let lists = [list("a"), list("b"), paragraph("x"), list("c")].concat();
    let anchored = format!("<a:p>{}</a:p>", run(r#"sz="1000""#, "HH"));
    let link = r#"<a:p><a:r><a:rPr cap="all" sz="1000"><a:hlinkClick r:id="rId5"/></a:rPr><a:t>site</a:t></a:r><a:br/><a:r><a:t>end</a:t></a:r></a:p>"#;
    let slides = [
        at(0, 0, "", &lists),
        at(200, 50, r#"anchor="b" bIns="0""#, &anchored) + &at(0, 50, r#"vert="vert" tIns="0" rIns="0""#, &anchored),
    ];
    let mut deck = Deck::new(&[&slides[0], &slides[1]]);
    deck.slide(&at(0, 0, "", link), "", "", &[("rId5", "hyperlink", "https://example.org/")]);
    let document = deck.open();
    assert_eq!(text(&document, 0), "1. a 2. b x 1. c");
    let page = document.render(1, 1.0).unwrap();
    let [_, top, _, bottom] = ink(&page, [200, 20, 300, 150]);
    assert!((104..=110).contains(&bottom) && top > 90, "{top} {bottom}");
    // Text that goes down starts at the top right, and is higher than it is wide.
    let [left, top, right, bottom] = ink(&page, [0, 20, 100, 150]);
    assert!(right >= 95 && right - left < 10 && top <= 53 && bottom - top > 11, "{left} {top} {right} {bottom}");
    assert_eq!(text(&document, 2), "SITE end");
    let links = document.links(2);
    assert_eq!(links.len(), 1);
    assert!(links[0].rect[0] >= 7.0 && links[0].rect[2] < 50.0 && links[0].rect[3] < 25.0, "{:?}", links[0].rect);
}

fn frame(inside: &str) -> String {
    let xfrm = xfrm(0, 50, 200, 40, "").replace("a:xfrm", "p:xfrm");
    format!(
        r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr name="Thing"/></p:nvGraphicFramePr>{xfrm}<a:graphic><a:graphicData>{inside}</a:graphicData></a:graphic></p:graphicFrame>"#
    )
}

#[test]
fn tables_have_cells_and_styles() {
    let cell = |attributes: &str, text: &str, properties: &str| {
        let text = text.split('|').map(|t| format!(r#"<a:p><a:r><a:rPr sz="1000"/><a:t>{t}</a:t></a:r></a:p>"#)).collect::<String>();
        format!("<a:tc {attributes}><a:txBody><a:bodyPr/>{text}</a:txBody><a:tcPr>{properties}</a:tcPr></a:tc>")
    };
    let row = |cells: &[String]| format!(r#"<a:tr h="254000">{}</a:tr>"#, cells.concat());
    let red = format!(r#"<a:lnB w="50800">{}</a:lnB>"#, solid("FF0000"));
    let rows = [
        row(&[cell(r#"gridSpan="2""#, "Head", ""), cell(r#"hMerge="1""#, "gone", "")]),
        row(&[cell("", "a|b|c", ""), cell("", "d", &solid("00FFFF"))]),
        row(&[cell("", "e", &red), cell("", "f", "")]),
    ];
    let table = format!(
        r#"<a:tbl><a:tblPr firstRow="1" bandRow="1"><a:tableStyleId>{{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}}</a:tableStyleId></a:tblPr>
        <a:tblGrid><a:gridCol w="1270000"/><a:gridCol w="1270000"/></a:tblGrid>{}</a:tbl>"#,
        rows.concat()
    );
    let document = Deck::new(&[&frame(&table)]).open();
    assert_eq!(text(&document, 0), "Head a b c d e f");
    let page = document.render(0, 1.0).unwrap();
    // The head is as the accent, over both columns. The next row had to grow for its three lines, so the third starts later.
    assert_eq!([pixel(&page, 90, 60), pixel(&page, 100, 60), pixel(&page, 190, 60)], [[0, 0, 255]; 3]);
    assert_eq!([pixel(&page, 90, 80), pixel(&page, 190, 105)], [[153, 153, 255], [0, 255, 255]]);
    let bottom = (110..160).find(|y| pixel(&page, 50, *y) == [255, 0, 0]).expect("no border");
    assert!((130..142).contains(&bottom), "{bottom}");
    assert_eq!(pixel(&page, 190, bottom - 8), [204, 204, 255]);
}

#[test]
fn charts_and_diagrams_are_drawn() {
    let cache = |values: &[&str]| -> String {
        let point = |(i, v): (usize, &&str)| format!(r#"<c:pt idx="{i}"><c:v>{v}</c:v></c:pt>"#);
        values.iter().enumerate().map(point).collect()
    };
    let chart = format!(
        r#"<c:chartSpace xmlns:c="c" {NAMES}><c:chart><c:title><c:tx><c:rich>{}</c:rich></c:tx></c:title><c:plotArea><c:barChart><c:barDir val="col"/>
        <c:ser><c:idx val="0"/><c:cat><c:strRef><c:strCache>{}</c:strCache></c:strRef></c:cat><c:val><c:numRef><c:numCache>{}</c:numCache></c:numRef></c:val></c:ser>
        <c:axId val="1"/><c:axId val="2"/></c:barChart><c:catAx><c:axId val="1"/></c:catAx><c:valAx><c:axId val="2"/></c:valAx></c:plotArea></c:chart></c:chartSpace>"#,
        paragraph("Sales"),
        cache(&["East", "West"]),
        cache(&["1", "4"])
    );
    let drawing = tree(&shape(100, 10, 50, 20, "rect", &solid("00FFFF"), &paragraph("Step"))).replace("p:", "dsp:");
    let drawing = format!(r#"<dsp:drawing xmlns:dsp="d" {NAMES}>{drawing}</dsp:drawing>"#);
    let mut deck = Deck::new(&[]);
    let whole = frame(r#"<c:chart xmlns:c="c" r:id="rId2"/>"#).replace(r#"cy="508000""#, r#"cy="1905000""#);
    deck.slide(&whole, "", "", &[("rId2", "chart", "../charts/c.xml")]);
    deck.slide(&frame(r#"<d:relIds xmlns:d="d" r:dm="rId8"/>"#), "", "", &[("rId3", "diagramDrawing", "../diagrams/d.xml")]);
    deck.slide(&frame(r#"<c:chart xmlns:c="c" r:id="rId9"/>"#), "", "", &[]);
    deck.add("ppt/charts/c.xml", chart);
    deck.add("ppt/diagrams/d.xml", drawing);
    let document = deck.open();
    let words = text(&document, 0);
    assert!(["Sales", "East", "West", "4"].iter().all(|w| words.contains(w)), "{words}");
    // The second column is about four times as high as the first.
    let page = document.render(0, 1.0).unwrap();
    let high = |x| (0..200).filter(|y| pixel(&page, x, *y) == [0, 0, 255]).count() as f32;
    let (first, second) = (high(60), high(150));
    assert!(first > 5.0 && (second / first - 4.0).abs() < 0.5, "{first} {second}");
    assert_eq!(text(&document, 1), "Step");
    assert_eq!(pixel(&document.render(1, 1.0).unwrap(), 145, 75), [0, 255, 255]);
    assert_eq!(text(&document, 2), "Thing");
}

#[test]
fn damaged_files_do_no_harm() {
    let deep = "<p:grpSp>".repeat(3000) + &shape(0, 0, 50, 50, "rect", "", &paragraph("deep")) + &"</p:grpSp>".repeat(3000);
    let odd = r#"<p:sp><p:spPr><a:xfrm rot="99999999999999999999"><a:off x="1e38" y="-1e38"/><a:ext cx="1e38" cy="-5"/></a:xfrm>
        <a:prstGeom prst="star32"><a:avLst><a:gd name="adj" fmla="val 1e38"/></a:avLst></a:prstGeom>
        <a:gradFill><a:gsLst><a:gs pos="NaN"><a:srgbClr val="xyz"/></a:gs><a:gs/></a:gsLst></a:gradFill><a:ln w="1e30"><a:solidFill/></a:ln></p:spPr>
        <p:txBody><a:bodyPr lIns="1e38" numCol="99999" rot="1e38"><a:normAutofit fontScale="-5" lnSpcReduction="1e30"/></a:bodyPr>
        <a:p><a:pPr lvl="99" marL="1e38" indent="-1e38"><a:lnSpc><a:spcPct val="-1"/></a:lnSpc><a:buAutoNum type="?" startAt="-9"/></a:pPr>
        <a:r><a:rPr sz="-1" spc="1e38" baseline="1e38"/><a:t>odd text</a:t></a:r></a:p></p:txBody></p:sp><p:pic/><p:cxnSp/><p:graphicFrame/>"#;
    let table = frame(
        r#"<a:tbl><a:tblGrid><a:gridCol w="-1"/><a:gridCol/></a:tblGrid><a:tr h="1e38"><a:tc gridSpan="99" rowSpan="99"/><a:tc rowSpan="-1"/><a:tc/></a:tr><a:tr/></a:tbl>"#,
    );
    let sizes = [("0", "0"), ("1e38", "1e38"), ("1", "50000000")].map(|(w, h)| {
        let xfrm = format!(r#"<a:xfrm rot="123456" flipV="1"><a:off x="0" y="0"/><a:ext cx="{w}" cy="{h}"/></a:xfrm>"#);
        ["ellipse", "blockArc", "circularArrow", "wedgeEllipseCallout", "can"].map(|g| {
            let old = shape(0, 0, 0, 0, g, &(solid("FF0000") + r#"<a:ln><a:solidFill><a:srgbClr val="0000FF"/></a:solidFill><a:tailEnd type="oval"/></a:ln>"#), &paragraph("x"));
            old.replace(&super::tests::xfrm(0, 0, 0, 0, ""), &xfrm)
        })
    });
    let mut deck = Deck::new(&[&deep, odd, &table, &sizes.concat().concat()]);
    // A slide that is no XML, one without anything, and a master that is gone.
    deck.slide("<oops", "", "", &[]);
    deck.add("ppt/slides/s6.xml", "<p/>");
    deck.of_main.push(("rId6".into(), "slide".into(), "slides/s6.xml".into()));
    deck.ids += r#"<p:sldId id="6" r:id="rId6"/>"#;
    deck.parts.retain(|p| p.0 != "ppt/slideMasters/m.xml");
    let data = deck.write();
    let document = Document::open(crate::to_pdf(&data, &[]).unwrap()).unwrap();
    assert_eq!(document.page_count(), 6);
    for n in 0..6 {
        document.render(n, 0.5).unwrap();
    }
    // Files that end early are refused or read as far as they go.
    for end in (0..data.len()).step_by(data.len() / 40) {
        let _ = crate::to_pdf(&data[..end], &[]);
    }
    assert!(crate::to_pdf(&Deck::new(&[]).write(), &[]).is_err());
}
