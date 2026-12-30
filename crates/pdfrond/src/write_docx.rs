//! Writes text that was found in a PDF as a Word file, with the elements in the order that ECMA-376 asks for.
use crate::Error;
use crate::layout::*;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::Write as _;
use std::sync::Arc;

type Result<T> = std::result::Result<T, Error>;

const SPACES: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture" xmlns:v="urn:schemas-microsoft-com:vml" xmlns:o="urn:schemas-microsoft-com:office:office""#;
const HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
const RELATIONS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const WORD: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml";

/// Text as it can stand in XML, without the characters that can not.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\u{0}'..='\u{8}' | '\u{B}' | '\u{C}' | '\u{E}'..='\u{1F}' | '\u{FFFE}' | '\u{FFFF}' => {}
            c => out.push(c),
        }
    }
    out
}

/// In twentieths of a point, as Word measures. No page is larger than 22 inches.
fn twips(points: f32) -> i32 {
    if points.is_finite() { (points * 20.0).round().clamp(-31680.0, 31680.0) as i32 } else { 0 }
}

/// In the unit of pictures, of which a point has 12,700.
fn emu(points: f32) -> i64 {
    if points.is_finite() { (points.clamp(-2000.0, 5000.0) as f64 * 12700.0).round() as i64 } else { 0 }
}

fn hex(c: [u8; 3]) -> String {
    format!("{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

/// Word has only a few colours for highlights. Pale ones are the bright ones with some white in them.
fn highlight(c: [u8; 3]) -> &'static str {
    let [r, g, b] = c.map(|v| v as f32 / 255.0);
    let (high, low) = (r.max(g).max(b), r.min(g).min(b));
    if high - low < 0.12 {
        return if high > 0.6 { "lightGray" } else { "darkGray" };
    }
    let part = high - low;
    let hue = if high == r { ((g - b) / part).rem_euclid(6.0) } else if high == g { (b - r) / part + 2.0 } else { (r - g) / part + 4.0 } * 60.0;
    match hue as i32 {
        0..=18 | 346.. => "red",
        19..=75 => "yellow",
        76..=160 => "green",
        161..=205 => "cyan",
        206..=265 => "blue",
        _ => "magenta",
    }
}

/// A part of the file that refers to others, such as pictures.
#[derive(Default)]
struct Part {
    xml: String,
    /// The kind of each, where it is, and whether that is outside of the file.
    relations: Vec<(&'static str, String, bool)>,
}

impl Part {
    fn relation(&mut self, kind: &'static str, target: String, outside: bool) -> String {
        let wanted = (kind, target, outside);
        let at = self.relations.iter().position(|r| *r == wanted).unwrap_or_else(|| {
            self.relations.push(wanted);
            self.relations.len() - 1
        });
        format!("rId{}", at + 1)
    }

    fn relations(&self) -> String {
        let mut out = format!("{HEAD}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">");
        for (i, (kind, target, outside)) in self.relations.iter().enumerate() {
            let mode = if *outside { " TargetMode=\"External\"" } else { "" };
            let _ = write!(out, "<Relationship Id=\"rId{}\" Type=\"{RELATIONS}/{kind}\" Target=\"{}\"{mode}/>", i + 1, escape(target));
        }
        out + "</Relationships>"
    }
}

struct Writer<'a> {
    layout: &'a Layout,
    body: Style,
    /// The pictures, by where their data is in memory.
    media: Vec<Arc<Vec<u8>>>,
    names: HashMap<*const u8, String>,
    drawings: usize,
    /// How many more pieces of text each comment is about.
    commented: Vec<usize>,
    begun: Vec<bool>,
    bookmarks: usize,
}

/// Whether a colour is just that of text.
fn is_black(c: [u8; 3]) -> bool {
    c.iter().all(|v| *v < 24)
}

impl<'a> Writer<'a> {
    fn new(layout: &'a Layout) -> Writer<'a> {
        let body = layout.body.unwrap_or(Style {
            font: 0, size: 22, bold: false, italic: false, underline: false, strike: false, color: [0; 3], raised: 0, highlight: None, link: None, comment: None,
        });
        let mut commented = vec![0; layout.comments.len()];
        fn count(blocks: &[Block], commented: &mut [usize]) {
            for block in blocks {
                match block {
                    Block::Paragraph(p) => {
                        for inline in &p.content {
                            if let Inline::Text(_, Style { comment: Some(c), .. }) = inline
                                && let Some(n) = commented.get_mut(*c as usize)
                            {
                                *n += 1;
                            }
                        }
                    }
                    Block::Table(t) => t.rows.iter().flat_map(|r| &r.cells).for_each(|c| count(&c.blocks, commented)),
                }
            }
        }
        layout.sections.iter().for_each(|s| count(&s.blocks, &mut commented));
        let begun = vec![false; commented.len()];
        Writer { layout, body, media: vec![], names: HashMap::new(), drawings: 0, commented, begun, bookmarks: 0 }
    }

    fn font(&self, style: &Style) -> &str {
        self.layout.fonts.get(style.font as usize).or(self.layout.fonts.first()).map_or("Times New Roman", |f| f.name.as_str())
    }

    /// What is different about some text from the style of its paragraph.
    fn run_look(&self, style: &Style, base: &Style, text: &str) -> String {
        let mut out = String::new();
        let backward = text.chars().any(|c| matches!(c as u32, 0x590..=0x8FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFC));
        let wide = text.chars().any(|c| matches!(c as u32, 0x2E80..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF | 0xFF00..=0xFFEF | 0x20000..=0x3FFFF));
        if self.font(style) != self.font(base) || wide {
            let name = escape(self.font(style));
            let _ = write!(out, "<w:rFonts w:ascii=\"{name}\" w:hAnsi=\"{name}\"");
            if wide {
                let _ = write!(out, " w:eastAsia=\"{name}\"");
            }
            let _ = write!(out, " w:cs=\"{name}\"/>");
        }
        let mut switch = |names: [&str; 2], on: bool, base: bool| {
            if on != base {
                let value = if on { "" } else { " w:val=\"0\"" };
                names.iter().filter(|n| !n.is_empty()).for_each(|n| {
                    let _ = write!(out, "<w:{n}{value}/>");
                });
            }
        };
        switch(["b", "bCs"], style.bold, base.bold);
        switch(["i", "iCs"], style.italic, base.italic);
        switch(["strike", ""], style.strike, false);
        if style.color != base.color && !(is_black(style.color) && is_black(base.color)) {
            let _ = write!(out, "<w:color w:val=\"{}\"/>", hex(style.color));
        }
        if style.size != base.size && style.size > 0 {
            let _ = write!(out, "<w:sz w:val=\"{0}\"/><w:szCs w:val=\"{0}\"/>", style.size);
        }
        // Text could hardly be read on Word's red, blue and the like, so these stay as they are, as a shading.
        let bright = style.highlight.map(|c| (c, highlight(c)));
        if let Some((_, name @ ("yellow" | "green" | "cyan" | "lightGray"))) = bright {
            let _ = write!(out, "<w:highlight w:val=\"{name}\"/>");
        }
        if style.underline {
            out.push_str("<w:u w:val=\"single\"/>");
        }
        if let Some((color, "red" | "blue" | "magenta" | "darkGray")) = bright {
            let _ = write!(out, "<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"{}\"/>", hex(color));
        }
        if style.raised != 0 {
            let _ = write!(out, "<w:vertAlign w:val=\"{}\"/>", if style.raised > 0 { "superscript" } else { "subscript" });
        }
        if backward {
            out.push_str("<w:rtl/>");
        }
        if out.is_empty() { out } else { format!("<w:rPr>{out}</w:rPr>") }
    }

    /// The style of a paragraph of some kind, as it is in the list of styles.
    fn base(&self, kind: Kind) -> Style {
        self.layout.headings.iter().find(|h| h.0 == kind).map_or(self.body, |h| h.1)
    }

    fn drawing(&mut self, picture: &Picture, size: (f32, f32), float: Option<Float>, part: &mut Part) {
        let key = picture.data.as_ptr();
        let name = self.names.get(&key).cloned().unwrap_or_else(|| {
            self.media.push(picture.data.clone());
            let name = format!("media/image{}.{}", self.media.len(), if picture.jpeg { "jpeg" } else { "png" });
            self.names.insert(key, name.clone());
            name
        });
        let id = part.relation("image", name, false);
        self.drawings += 1;
        let number = self.drawings;
        let (w, h) = (emu(size.0).max(1), emu(size.1).max(1));
        let about = if picture.about.is_empty() { String::new() } else { format!(" descr=\"{}\"", escape(&picture.about.replace(['\n', '\t'], " "))) };
        let xml = &mut part.xml;
        xml.push_str("<w:r><w:drawing>");
        match float {
            None => {
                let _ = write!(xml, "<wp:inline distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\"><wp:extent cx=\"{w}\" cy=\"{h}\"/>");
            }
            Some(f) => {
                let (gap, from) = if f.behind { (0, "page") } else { (emu(6.0), "paragraph") };
                let _ = write!(
                    xml,
                    "<wp:anchor distT=\"0\" distB=\"0\" distL=\"{gap}\" distR=\"{gap}\" simplePos=\"0\" relativeHeight=\"{number}\" behindDoc=\"{}\" \
                     locked=\"0\" layoutInCell=\"1\" allowOverlap=\"1\"><wp:simplePos x=\"0\" y=\"0\"/>\
                     <wp:positionH relativeFrom=\"page\"><wp:posOffset>{}</wp:posOffset></wp:positionH>\
                     <wp:positionV relativeFrom=\"{from}\"><wp:posOffset>{}</wp:posOffset></wp:positionV><wp:extent cx=\"{w}\" cy=\"{h}\"/>",
                    f.behind as u8,
                    emu(f.x),
                    emu(f.y)
                );
                xml.push_str(if f.behind { "<wp:wrapNone/>" } else { "<wp:wrapSquare wrapText=\"bothSides\"/>" });
            }
        }
        let crop = if picture.crop == [0.0, 0.0, 1.0, 1.0] {
            String::new()
        } else {
            let [l, t, r, b] = picture.crop;
            let part = |v: f32| (v * 100_000.0).round() as i64;
            format!("<a:srcRect l=\"{}\" t=\"{}\" r=\"{}\" b=\"{}\"/>", part(l), part(t), part(1.0 - r), part(1.0 - b))
        };
        let _ = write!(
            xml,
            "<wp:docPr id=\"{number}\" name=\"Picture {number}\"{about}/><wp:cNvGraphicFramePr><a:graphicFrameLocks noChangeAspect=\"1\"/></wp:cNvGraphicFramePr>\
             <a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:pic>\
             <pic:nvPicPr><pic:cNvPr id=\"{number}\" name=\"Picture {number}\"/><pic:cNvPicPr/></pic:nvPicPr>\
             <pic:blipFill><a:blip r:embed=\"{id}\"/>{crop}<a:stretch><a:fillRect/></a:stretch></pic:blipFill>\
             <pic:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"{w}\" cy=\"{h}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></pic:spPr>\
             </pic:pic></a:graphicData></a:graphic>"
        );
        xml.push_str(if float.is_some() { "</wp:anchor></w:drawing></w:r>" } else { "</wp:inline></w:drawing></w:r>" });
    }

    fn paragraph(&mut self, p: &Paragraph, part: &mut Part, section: Option<&str>) {
        let base = self.base(p.kind);
        part.xml.push_str("<w:p>");
        let look = self.paragraph_look(p, section);
        part.xml.push_str(&look);
        let mut names = vec![];
        for anchor in &p.anchors {
            self.bookmarks += 1;
            let _ = write!(part.xml, "<w:bookmarkStart w:id=\"{}\" w:name=\"_Place{}\"/>", self.bookmarks, anchor + 1);
            names.push(self.bookmarks);
        }
        if p.column_break {
            part.xml.push_str("<w:r><w:br w:type=\"column\"/></w:r>");
        }
        let mut link: Option<u32> = None;
        for inline in &p.content {
            let style = match inline {
                Inline::Text(_, s) | Inline::PageNumber(s) => Some(*s),
                _ => None,
            };
            let wanted = style.and_then(|s| s.link);
            if wanted != link {
                if link.take().is_some() {
                    part.xml.push_str("</w:hyperlink>");
                }
                match wanted.and_then(|l| self.layout.links.get(l as usize)) {
                    Some(Destination::Address(address)) => {
                        let id = part.relation("hyperlink", address.clone(), true);
                        let _ = write!(part.xml, "<w:hyperlink r:id=\"{id}\" w:history=\"1\">");
                        link = wanted;
                    }
                    Some(Destination::Anchor(n)) => {
                        let _ = write!(part.xml, "<w:hyperlink w:anchor=\"_Place{}\" w:history=\"1\">", n + 1);
                        link = wanted;
                    }
                    _ => {}
                }
            }
            match inline {
                Inline::Text(text, style) => {
                    let note = style.comment.map(|c| c as usize).filter(|c| *c < self.commented.len());
                    if let Some(c) = note.filter(|c| !self.begun[*c]) {
                        self.begun[c] = true;
                        let _ = write!(part.xml, "<w:commentRangeStart w:id=\"{c}\"/>");
                    }
                    // What was only put between two pictures has no style of its own.
                    let look = if style.size == 0 { String::new() } else { self.run_look(style, &base, text) };
                    let _ = write!(part.xml, "<w:r>{look}<w:t xml:space=\"preserve\">{}</w:t></w:r>", escape(text));
                    if let Some(c) = note {
                        self.commented[c] -= 1;
                        if self.commented[c] == 0 {
                            let _ = write!(part.xml, "<w:commentRangeEnd w:id=\"{c}\"/><w:r><w:commentReference w:id=\"{c}\"/></w:r>");
                        }
                    }
                }
                Inline::Note(n, _) => {
                    let look = "<w:rPr><w:vertAlign w:val=\"superscript\"/></w:rPr>";
                    let _ = match self.layout.notes.get(*n).and_then(|n| n.mark.as_ref()) {
                        Some(mark) => write!(part.xml, "<w:r>{look}<w:footnoteReference w:customMarkFollows=\"1\" w:id=\"{}\"/><w:t>{}</w:t></w:r>", n + 1, escape(mark)),
                        None => write!(part.xml, "<w:r>{look}<w:footnoteReference w:id=\"{}\"/></w:r>", n + 1),
                    };
                }
                Inline::Tab => part.xml.push_str("<w:r><w:tab/></w:r>"),
                Inline::Break => part.xml.push_str("<w:r><w:br/></w:r>"),
                Inline::PageNumber(style) => {
                    let look = self.run_look(style, &base, "");
                    let _ = write!(part.xml, "<w:fldSimple w:instr=\" PAGE \"><w:r>{look}<w:t>1</w:t></w:r></w:fldSimple>");
                }
                Inline::Picture { picture, size, float } => self.drawing(picture, *size, *float, part),
            }
        }
        if link.is_some() {
            part.xml.push_str("</w:hyperlink>");
        }
        for name in names {
            let _ = write!(part.xml, "<w:bookmarkEnd w:id=\"{name}\"/>");
        }
        part.xml.push_str("</w:p>");
    }

    fn paragraph_look(&self, p: &Paragraph, section: Option<&str>) -> String {
        let mut out = String::new();
        match p.kind {
            Kind::Text if p.list.is_some() => out.push_str("<w:pStyle w:val=\"ListParagraph\"/>"),
            Kind::Text => {}
            Kind::Title => out.push_str("<w:pStyle w:val=\"Title\"/>"),
            Kind::Heading(n) => {
                let _ = write!(out, "<w:pStyle w:val=\"Heading{n}\"/>");
            }
        }
        if p.page_break {
            out.push_str("<w:pageBreakBefore/>");
        }
        if let Some((list, level)) = p.list {
            let _ = write!(out, "<w:numPr><w:ilvl w:val=\"{level}\"/><w:numId w:val=\"{}\"/></w:numPr>", list + 1);
        }
        if p.rules.iter().any(Option::is_some) {
            out.push_str("<w:pBdr>");
            for (name, rule) in ["top", "bottom"].iter().zip(p.rules) {
                out.push_str(&rule.map(|r| border(name, &r)).unwrap_or_default());
            }
            out.push_str("</w:pBdr>");
        }
        if let Some(color) = p.shade {
            let _ = write!(out, "<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"{}\"/>", hex(color));
        }
        let mut tabs: Vec<Tab> = p.tabs.iter().copied().filter(|t| t.at > 0.0).collect();
        tabs.sort_by(|a, b| a.at.total_cmp(&b.at));
        tabs.dedup_by_key(|t| twips(t.at));
        if !tabs.is_empty() {
            out.push_str("<w:tabs>");
            for t in tabs {
                let leader = match t.leader {
                    Leader::None => "",
                    Leader::Dots => " w:leader=\"dot\"",
                    Leader::Line => " w:leader=\"underscore\"",
                };
                let _ = write!(out, "<w:tab w:val=\"{}\"{leader} w:pos=\"{}\"/>", if t.right { "right" } else { "left" }, twips(t.at));
            }
            out.push_str("</w:tabs>");
        }
        if p.backward {
            out.push_str("<w:bidi/>");
        }
        let before = twips(p.before);
        // Lines are at least as far apart as they were, and further for larger letters or pictures.
        let leading = if p.content.is_empty() && p.leading == 1.0 {
            " w:line=\"20\" w:lineRule=\"exact\"".to_string()
        } else if p.leading > 0.0 && (p.leading - self.layout.body_leading).abs() > 0.2 { format!(" w:line=\"{}\" w:lineRule=\"atLeast\"", twips(p.leading)) } else { String::new() };
        let after = if p.after > 1.0 { format!(" w:after=\"{}\"", twips(p.after)) } else { String::new() };
        if before > 0 || !after.is_empty() || !leading.is_empty() || matches!(p.kind, Kind::Title | Kind::Heading(_)) {
            let _ = write!(out, "<w:spacing w:before=\"{before}\"{after}{leading}/>");
        }
        let level = p.list.and_then(|(list, level)| self.layout.lists.get(list)?.get(level));
        let (left, first, right) = (twips(p.left), twips(p.first), twips(p.right));
        let given = level.map_or((0, 0), |l| (twips(l.left), -twips(l.hang)));
        if (left - given.0).abs() > 20 || (first - given.1).abs() > 20 || right != 0 {
            let (start, end) = if p.backward { (right, left) } else { (left, right) };
            let _ = write!(out, "<w:ind w:left=\"{start}\" w:right=\"{end}\"");
            match first {
                0 if level.is_none() => {}
                f if f < 0 => {
                    let _ = write!(out, " w:hanging=\"{}\"", -f);
                }
                f => {
                    let _ = write!(out, " w:firstLine=\"{f}\"");
                }
            }
            out.push_str("/>");
        }
        match p.align {
            Align::Left => {}
            Align::Center => out.push_str("<w:jc w:val=\"center\"/>"),
            // For text from right to left, Word turns these around.
            Align::Right => out.push_str(if p.backward { "<w:jc w:val=\"left\"/>" } else { "<w:jc w:val=\"right\"/>" }),
            Align::Justify => out.push_str("<w:jc w:val=\"both\"/>"),
        }
        out.push_str(section.unwrap_or(""));
        if out.is_empty() { out } else { format!("<w:pPr>{out}</w:pPr>") }
    }

    fn table(&mut self, table: &Table, part: &mut Part) {
        // Rounded from the start each time, so that the edges stay where they are.
        let mut edges = vec![0];
        let mut sum = 0.0;
        for width in &table.columns {
            sum += width;
            edges.push(twips(sum).max(edges[edges.len() - 1] + 1));
        }
        let padding = twips(table.padding);
        let _ = write!(
            part.xml,
            "<w:tbl><w:tblPr><w:tblW w:w=\"{}\" w:type=\"dxa\"/><w:tblInd w:w=\"{}\" w:type=\"dxa\"/><w:tblLayout w:type=\"fixed\"/>\
             <w:tblCellMar><w:left w:w=\"{padding}\" w:type=\"dxa\"/><w:right w:w=\"{padding}\" w:type=\"dxa\"/></w:tblCellMar></w:tblPr><w:tblGrid>",
            edges[edges.len() - 1],
            twips(table.left)
        );
        for pair in edges.windows(2) {
            let _ = write!(part.xml, "<w:gridCol w:w=\"{}\"/>", pair[1] - pair[0]);
        }
        part.xml.push_str("</w:tblGrid>");
        for row in table.rows.iter().filter(|r| !r.cells.is_empty()) {
            part.xml.push_str("<w:tr>");
            let mut look = String::new();
            if row.height > 2.0 {
                let _ = write!(look, "<w:trHeight w:val=\"{}\" w:hRule=\"atLeast\"/>", twips(row.height));
            }
            if row.header {
                look.push_str("<w:tblHeader/>");
            }
            if !look.is_empty() {
                let _ = write!(part.xml, "<w:trPr>{look}</w:trPr>");
            }
            for cell in &row.cells {
                let end = (cell.column + cell.span).min(edges.len() - 1);
                let _ = write!(part.xml, "<w:tc><w:tcPr><w:tcW w:w=\"{}\" w:type=\"dxa\"/>", edges[end] - edges[cell.column.min(end)]);
                if cell.span > 1 {
                    let _ = write!(part.xml, "<w:gridSpan w:val=\"{}\"/>", cell.span);
                }
                match cell.merge {
                    Merge::None => {}
                    Merge::Start => part.xml.push_str("<w:vMerge w:val=\"restart\"/>"),
                    Merge::Below => part.xml.push_str("<w:vMerge/>"),
                }
                if cell.borders.iter().any(Option::is_some) {
                    part.xml.push_str("<w:tcBorders>");
                    for (name, line) in [("top", 1), ("left", 0), ("bottom", 3), ("right", 2)].map(|(n, i)| (n, cell.borders[i])) {
                        part.xml.push_str(&line.map(|b| border(name, &b)).unwrap_or_default());
                    }
                    part.xml.push_str("</w:tcBorders>");
                }
                if let Some(color) = cell.fill {
                    let _ = write!(part.xml, "<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"{}\"/>", hex(color));
                }
                match cell.turn {
                    1 => part.xml.push_str("<w:textDirection w:val=\"tbRl\"/>"),
                    3 => part.xml.push_str("<w:textDirection w:val=\"btLr\"/>"),
                    _ => {}
                }
                if cell.middle {
                    part.xml.push_str("<w:vAlign w:val=\"center\"/>");
                }
                part.xml.push_str("</w:tcPr>");
                self.blocks(&cell.blocks, part);
                if !matches!(cell.blocks.last(), Some(Block::Paragraph(_))) {
                    part.xml.push_str("<w:p/>");
                }
                part.xml.push_str("</w:tc>");
            }
            part.xml.push_str("</w:tr>");
        }
        part.xml.push_str("</w:tbl>");
    }

    fn blocks(&mut self, blocks: &[Block], part: &mut Part) {
        let mut after_table = false;
        for block in blocks {
            match block {
                Block::Paragraph(p) => {
                    // A table has no space around it, so what follows it brings that along.
                    self.paragraph(p, part, None);
                    after_table = false;
                }
                Block::Table(table) => {
                    // Two in a row would be one.
                    if after_table || table.before > 9.0 {
                        let high = twips(table.before.clamp(1.0, 60.0)).max(20);
                        let _ = write!(part.xml, "<w:p><w:pPr><w:spacing w:line=\"{high}\" w:lineRule=\"exact\"/></w:pPr></w:p>");
                    }
                    self.table(table, part);
                    after_table = true;
                }
            }
        }
    }

    /// The end of a section: the size of its pages, their margins and columns.
    fn section(&self, number: usize, section: &Section, references: &str) -> String {
        let mut out = String::from("<w:sectPr>");
        if number == 0 {
            out.push_str(references);
        }
        if number > 0 {
            let _ = write!(out, "<w:type w:val=\"{}\"/>", if section.new_page { "nextPage" } else { "continuous" });
        }
        let (w, h) = (twips(section.size.0).max(144), twips(section.size.1).max(144));
        let turned = if w > h { " w:orient=\"landscape\"" } else { "" };
        let [left, top, right, bottom] = section.margins.map(twips);
        // Something of the page has to be left for the text.
        let (left, right) = if left + right > w - 200 { (w / 10, w / 10) } else { (left, right) };
        let (top, bottom) = if top + bottom > h - 200 { (h / 10, h / 10) } else { (top, bottom) };
        let _ = write!(
            out,
            "<w:pgSz w:w=\"{w}\" w:h=\"{h}\"{turned}/><w:pgMar w:top=\"{top}\" w:right=\"{right}\" w:bottom=\"{bottom}\" w:left=\"{left}\" \
             w:header=\"{}\" w:footer=\"{}\" w:gutter=\"0\"/>",
            twips(self.layout.header.distance).min(top),
            twips(self.layout.footer.distance).min(bottom.max(200))
        );
        if let Some(first) = section.first_number {
            let _ = write!(out, "<w:pgNumType w:start=\"{first}\"/>");
        }
        if section.columns.len() > 1 {
            let _ = write!(out, "<w:cols w:num=\"{}\" w:space=\"{}\" w:equalWidth=\"0\">", section.columns.len(), twips(section.columns[0].1));
            for (width, gap) in &section.columns {
                let _ = write!(out, "<w:col w:w=\"{}\" w:space=\"{}\"/>", twips(*width).max(20), twips(*gap));
            }
            out.push_str("</w:cols>");
        } else {
            out.push_str("<w:cols w:space=\"720\"/>");
        }
        if number == 0 && self.layout.plain_first {
            out.push_str("<w:titlePg/>");
        }
        out + "</w:sectPr>"
    }

    fn styles(&self) -> String {
        let name = |s: &Style| escape(self.font(s));
        let body = &self.body;
        let mut out = format!(
            "{HEAD}<w:styles {SPACES}><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii=\"{0}\" w:hAnsi=\"{0}\" w:eastAsia=\"{0}\" w:cs=\"{0}\"/>{1}\
             <w:sz w:val=\"{2}\"/><w:szCs w:val=\"{2}\"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:before=\"0\" w:after=\"0\" \
             w:line=\"{3}\" w:lineRule=\"atLeast\"/></w:pPr></w:pPrDefault></w:docDefaults>\
             <w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/><w:qFormat/></w:style>\
             <w:style w:type=\"character\" w:default=\"1\" w:styleId=\"DefaultParagraphFont\"><w:name w:val=\"Default Paragraph Font\"/><w:uiPriority w:val=\"1\"/><w:semiHidden/></w:style>\
             <w:style w:type=\"table\" w:default=\"1\" w:styleId=\"TableNormal\"><w:name w:val=\"Normal Table\"/><w:uiPriority w:val=\"99\"/><w:semiHidden/>\
             <w:tblPr><w:tblInd w:w=\"0\" w:type=\"dxa\"/><w:tblCellMar><w:top w:w=\"0\" w:type=\"dxa\"/><w:left w:w=\"108\" w:type=\"dxa\"/>\
             <w:bottom w:w=\"0\" w:type=\"dxa\"/><w:right w:w=\"108\" w:type=\"dxa\"/></w:tblCellMar></w:tblPr></w:style>\
             <w:style w:type=\"numbering\" w:default=\"1\" w:styleId=\"NoList\"><w:name w:val=\"No List\"/><w:uiPriority w:val=\"99\"/><w:semiHidden/></w:style>\
             <w:style w:type=\"paragraph\" w:styleId=\"ListParagraph\"><w:name w:val=\"List Paragraph\"/><w:basedOn w:val=\"Normal\"/><w:qFormat/></w:style>",
            name(body),
            switches(body) + &if is_black(body.color) { String::new() } else { format!("<w:color w:val=\"{}\"/>", hex(body.color)) },
            body.size,
            twips(self.layout.body_leading.max(1.0)),
        );
        for (kind, style) in &self.layout.headings {
            let (id, title, level) = match kind {
                Kind::Title => ("Title".to_string(), "Title".to_string(), None),
                Kind::Heading(n) => (format!("Heading{n}"), format!("heading {n}"), Some(n - 1)),
                Kind::Text => continue,
            };
            let outline = level.map(|l| format!("<w:outlineLvl w:val=\"{l}\"/>")).unwrap_or_default();
            // Based on the normal style, so what that has has to be turned off.
            let look = self.run_look(style, body, "");
            let _ = write!(
                out,
                "<w:style w:type=\"paragraph\" w:styleId=\"{id}\"><w:name w:val=\"{title}\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/>\
                 <w:qFormat/><w:pPr><w:keepNext/><w:keepLines/><w:spacing w:before=\"{}\" w:after=\"0\"/>{outline}</w:pPr>{look}</w:style>",
                style.size as i32 * 10
            );
        }
        out + "</w:styles>"
    }

    fn numbering(&self) -> String {
        let mut out = format!("{HEAD}<w:numbering {SPACES}>");
        for (i, levels) in self.layout.lists.iter().enumerate() {
            let _ = write!(out, "<w:abstractNum w:abstractNumId=\"{i}\"><w:multiLevelType w:val=\"{}\"/>", if levels.len() > 1 { "multilevel" } else { "singleLevel" });
            for (n, level) in levels.iter().enumerate().take(9) {
                let (start, format, text) = match &level.marker {
                    MarkerKind::Bullet(c) => (1, "bullet", c.to_string()),
                    MarkerKind::Number { numbers, value, before, after } => {
                        let format = match numbers {
                            Numbers::Decimal => "decimal",
                            Numbers::LowerLetter => "lowerLetter",
                            Numbers::UpperLetter => "upperLetter",
                            Numbers::LowerRoman => "lowerRoman",
                            Numbers::UpperRoman => "upperRoman",
                        };
                        (*value, format, format!("{before}%{}{after}", n + 1))
                    }
                };
                let hang = twips(level.hang);
                let suffix = if hang < 20 { "<w:suff w:val=\"space\"/>" } else { "" };
                let indent = if hang < 0 { format!("w:firstLine=\"{}\"", -hang) } else { format!("w:hanging=\"{hang}\"") };
                let style = Style { underline: false, strike: false, highlight: None, link: None, comment: None, raised: 0, ..level.style };
                let _ = write!(
                    out,
                    "<w:lvl w:ilvl=\"{n}\"><w:start w:val=\"{start}\"/><w:numFmt w:val=\"{format}\"/>{suffix}<w:lvlText w:val=\"{}\"/><w:lvlJc w:val=\"left\"/>\
                     <w:pPr><w:ind w:left=\"{}\" {indent}/></w:pPr>{}</w:lvl>",
                    escape(&text),
                    twips(level.left),
                    self.run_look(&style, &self.body, "")
                );
            }
            out.push_str("</w:abstractNum>");
        }
        for i in 0..self.layout.lists.len() {
            let _ = write!(out, "<w:num w:numId=\"{}\"><w:abstractNumId w:val=\"{i}\"/></w:num>", i + 1);
        }
        out + "</w:numbering>"
    }

    fn notes(&mut self) -> Part {
        let mut part = Part::default();
        let _ = write!(
            part.xml,
            "{HEAD}<w:footnotes {SPACES}><w:footnote w:type=\"separator\" w:id=\"-1\"><w:p><w:r><w:separator/></w:r></w:p></w:footnote>\
             <w:footnote w:type=\"continuationSeparator\" w:id=\"0\"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:footnote>"
        );
        let layout = self.layout;
        for (i, note) in layout.notes.iter().enumerate() {
            let _ = write!(part.xml, "<w:footnote w:id=\"{}\">", i + 1);
            for (n, p) in note.paragraphs.iter().enumerate() {
                let from = part.xml.len();
                self.paragraph(p, &mut part, None);
                if n == 0 {
                    // Its own number comes first, after what says how the paragraph looks.
                    let own = &part.xml[from..];
                    let at = from + own.find("</w:pPr>").map_or("<w:p>".len(), |e| e + "</w:pPr>".len());
                    let mark = note.mark.as_ref().map_or("<w:footnoteRef/>".to_string(), |m| format!("<w:t>{}</w:t>", escape(m)));
                    part.xml.insert_str(at, &format!("<w:r><w:rPr><w:vertAlign w:val=\"superscript\"/></w:rPr>{mark}</w:r>"));
                }
            }
            part.xml.push_str("</w:footnote>");
        }
        part.xml.push_str("</w:footnotes>");
        part
    }

    fn comments(&self) -> String {
        let mut out = format!("{HEAD}<w:comments {SPACES}>");
        for (i, comment) in self.layout.comments.iter().enumerate() {
            let initials: String = comment.author.split_whitespace().filter_map(|w| w.chars().next()).take(3).collect();
            let _ = write!(out, "<w:comment w:id=\"{i}\" w:author=\"{}\" w:initials=\"{}\">", escape(&comment.author), escape(&initials));
            for line in comment.text.lines() {
                let _ = write!(out, "<w:p><w:r><w:t xml:space=\"preserve\">{}</w:t></w:r></w:p>", escape(line));
            }
            out.push_str("</w:comment>");
        }
        out + "</w:comments>"
    }

    fn font_table(&self) -> String {
        let mut out = format!("{HEAD}<w:fonts {SPACES}>");
        let mut seen: Vec<&str> = vec![];
        for font in &self.layout.fonts {
            if seen.contains(&font.name.as_str()) || font.name.is_empty() {
                continue;
            }
            seen.push(&font.name);
            // What Word takes if there is no such font.
            let (other, family, pitch) = match font.generic {
                Generic::Serif => ("Times New Roman", "roman", "variable"),
                Generic::Sans => ("Arial", "swiss", "variable"),
                Generic::Mono => ("Courier New", "modern", "fixed"),
            };
            let other = if font.name == other { String::new() } else { format!("<w:altName w:val=\"{other}\"/>") };
            let _ = write!(out, "<w:font w:name=\"{}\">{other}<w:family w:val=\"{family}\"/><w:pitch w:val=\"{pitch}\"/></w:font>", escape(&font.name));
        }
        out + "</w:fonts>"
    }
}

/// Text across the page, as Word makes it itself, so that its own command can remove it.
fn watermark(mark: &Across, number: usize) -> String {
    let ((x, y), (w, h)) = (mark.middle, mark.size);
    let (left, top, turn) = (x - w / 2.0, y - h / 2.0, (-mark.angle).rem_euclid(360.0));
    // The name and the numbers are those that Word looks for.
    format!(
        "<w:r><w:pict><v:shapetype id=\"_x0000_t136\" coordsize=\"21600,21600\" o:spt=\"136\" path=\"m,l21600,m,21600l21600,21600e\">\
         <v:path textpathok=\"t\" o:connecttype=\"rect\"/><v:textpath on=\"t\" fitshape=\"t\"/></v:shapetype>\
         <v:shape id=\"PowerPlusWaterMarkObject{number}\" o:spid=\"_x0000_s{}\" type=\"#_x0000_t136\" \
         style=\"position:absolute;margin-left:{left:.1}pt;margin-top:{top:.1}pt;width:{w:.1}pt;height:{h:.1}pt;rotation:{turn:.1};z-index:-251658752;\
         mso-position-horizontal-relative:page;mso-position-vertical-relative:page\" o:allowincell=\"f\" fillcolor=\"#{}\" stroked=\"f\">\
         <v:fill opacity=\"{:.2}\"/><v:textpath style=\"font-family:&quot;Arial&quot;;font-size:1pt\" string=\"{}\"/></v:shape></w:pict></w:r>",
        2048 + number,
        hex(mark.color),
        mark.opacity,
        escape(&mark.text.replace(['\n', '\t'], " "))
    )
}

fn border(name: &str, b: &Border) -> String {
    // In eighths of a point.
    let size = (b.width * 8.0).round().clamp(2.0, 96.0) as i32;
    let color = if is_black(b.color) { "auto".into() } else { hex(b.color) };
    format!("<w:{name} w:val=\"single\" w:sz=\"{size}\" w:space=\"0\" w:color=\"{color}\"/>")
}

/// Bold and italic, as in a style.
fn switches(style: &Style) -> String {
    format!("{}{}", if style.bold { "<w:b/><w:bCs/>" } else { "" }, if style.italic { "<w:i/><w:iCs/>" } else { "" })
}

/// Makes a Word file of the text and pictures of a PDF.
pub fn write_docx(layout: &Layout) -> Result<Vec<u8>> {
    let mut writer = Writer::new(layout);
    let mut document = Part::default();
    document.relation("styles", "styles.xml".into(), false);
    document.relation("settings", "settings.xml".into(), false);
    document.relation("fontTable", "fontTable.xml".into(), false);
    if !layout.lists.is_empty() {
        document.relation("numbering", "numbering.xml".into(), false);
    }
    if !layout.comments.is_empty() {
        document.relation("comments", "comments.xml".into(), false);
    }

    if !layout.notes.is_empty() {
        document.relation("footnotes", "footnotes.xml".into(), false);
    }

    // Headers and footers, with the same for both sides if only one of them needs two.
    let mut running: Vec<(String, &'static str, Part)> = vec![];
    let mut references = [String::new(), String::new()];
    let two = layout.header.even.is_some() || layout.footer.even.is_some();
    for (at, (name, side)) in [("header", &layout.header), ("footer", &layout.footer)].into_iter().enumerate() {
        let mut add = |kind: &str, paragraphs: &[Paragraph]| {
            let mut part = Part::default();
            let root = if name == "header" { "hdr" } else { "ftr" };
            let _ = write!(part.xml, "{HEAD}<w:{root} {SPACES}>");
            paragraphs.iter().for_each(|p| writer.paragraph(p, &mut part, None));
            if paragraphs.is_empty() {
                part.xml.push_str("<w:p/>");
            }
            if let (false, "header", Some(end)) = (layout.watermarks.is_empty(), name, part.xml.rfind("</w:p>").or(part.xml.rfind("<w:p/>"))) {
                let first = running.len() * layout.watermarks.len() + 1;
                let run: String = (first..).zip(&layout.watermarks).map(|(number, mark)| watermark(mark, number)).collect();
                if part.xml[end..].starts_with("<w:p/>") {
                    part.xml.replace_range(end..end + 6, &format!("<w:p>{run}</w:p>"));
                } else {
                    part.xml.insert_str(end, &run);
                }
            }
            let _ = write!(part.xml, "</w:{root}>");
            let file = format!("{name}{}.xml", running.len() + 1);
            let id = document.relation(name, file.clone(), false);
            let _ = write!(references[at], "<w:{name}Reference w:type=\"{kind}\" r:id=\"{id}\"/>");
            running.push((file, name, part));
        };
        let marked = name == "header" && !layout.watermarks.is_empty();
        if side.all.is_empty() && side.even.as_ref().is_none_or(Vec::is_empty) && !marked {
            continue;
        }
        if marked && layout.plain_first {
            add("first", &[]);
        }
        add("default", &side.all);
        if two {
            add("even", side.even.as_ref().unwrap_or(&side.all));
        }
    }
    let references = references.concat();

    let _ = write!(document.xml, "{HEAD}<w:document {SPACES}><w:body>");
    // Comments about nothing that is left go to the start.
    let lost: Vec<usize> = (0..writer.commented.len()).filter(|c| writer.commented[*c] == 0).collect();
    if !lost.is_empty() {
        document.xml.push_str("<w:p>");
        for c in lost {
            let _ = write!(document.xml, "<w:r><w:commentReference w:id=\"{c}\"/></w:r>");
        }
        document.xml.push_str("</w:p>");
    }
    let count = layout.sections.len();
    for (number, section) in layout.sections.iter().enumerate() {
        let end = writer.section(number, section, &references);
        let last = number + 1 == count;
        let mut blocks = section.blocks.as_slice();
        let mut rest = None;
        if let (false, [before @ .., Block::Paragraph(p)]) = (last, blocks) {
            (blocks, rest) = (before, Some(p));
        }
        writer.blocks(blocks, &mut document);
        match rest {
            Some(p) => writer.paragraph(p, &mut document, Some(&end)),
            None if last => {
                if matches!(blocks.last(), None | Some(Block::Table(_))) {
                    document.xml.push_str("<w:p/>");
                }
                document.xml.push_str(&end);
            }
            // A section ends with a paragraph, which is as small as can be.
            None => {
                let _ = write!(document.xml, "<w:p><w:pPr><w:spacing w:line=\"20\" w:lineRule=\"exact\"/>{end}</w:pPr></w:p>");
            }
        }
    }
    if count == 0 {
        document.xml.push_str("<w:p/>");
    }
    document.xml.push_str("</w:body></w:document>");

    let mut files: Vec<(String, Vec<u8>)> = vec![];
    let mut kinds: Vec<(String, String)> = vec![("word/document.xml".into(), format!("{WORD}.document.main+xml"))];
    let mut plain = |name: &str, kind: &str, xml: String| {
        kinds.push((format!("word/{name}.xml"), format!("{WORD}.{kind}+xml")));
        files.push((format!("word/{name}.xml"), xml.into_bytes()));
    };
    plain("styles", "styles", writer.styles());
    let settings = format!(
        "{HEAD}<w:settings {SPACES}>{}<w:defaultTabStop w:val=\"720\"/>{}<w:characterSpacingControl w:val=\"doNotCompress\"/>{}\
         <w:compat><w:compatSetting w:name=\"compatibilityMode\" w:uri=\"http://schemas.microsoft.com/office/word\" w:val=\"15\"/></w:compat></w:settings>",
        if layout.mirrored { "<w:mirrorMargins/>" } else { "" },
        if two { "<w:evenAndOddHeaders/>" } else { "" },
        if layout.notes.is_empty() { "" } else { "<w:footnotePr><w:footnote w:id=\"-1\"/><w:footnote w:id=\"0\"/></w:footnotePr>" }
    );
    plain("settings", "settings", settings);
    plain("fontTable", "fontTable", writer.font_table());
    if !layout.lists.is_empty() {
        plain("numbering", "numbering", writer.numbering());
    }
    if !layout.comments.is_empty() {
        plain("comments", "comments", writer.comments());
    }
    files.push(("word/_rels/document.xml.rels".into(), document.relations().into_bytes()));
    files.push(("word/document.xml".into(), document.xml.into_bytes()));
    if !layout.notes.is_empty() {
        running.push(("footnotes.xml".into(), "footnotes", writer.notes()));
    }
    for (name, kind, part) in running {
        kinds.push((format!("word/{name}"), format!("{WORD}.{kind}+xml")));
        if !part.relations.is_empty() {
            files.push((format!("word/_rels/{name}.rels"), part.relations().into_bytes()));
        }
        files.push((format!("word/{name}"), part.xml.into_bytes()));
    }
    let title = layout.title.as_deref().unwrap_or_default();
    let about = format!(
        "{HEAD}<cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" \
         xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:title>{}</dc:title></cp:coreProperties>",
        escape(title)
    );
    let mut types = format!(
        "{HEAD}<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
         <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/>\
         <Default Extension=\"png\" ContentType=\"image/png\"/><Default Extension=\"jpeg\" ContentType=\"image/jpeg\"/>\
         <Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/>"
    );
    for (name, kind) in kinds {
        let _ = write!(types, "<Override PartName=\"/{name}\" ContentType=\"{kind}\"/>");
    }
    types.push_str("</Types>");
    let main = format!(
        "{HEAD}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
         <Relationship Id=\"rId1\" Type=\"{RELATIONS}/officeDocument\" Target=\"word/document.xml\"/>\
         <Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties\" Target=\"docProps/core.xml\"/></Relationships>"
    );
    // The first one says what the others are.
    files.insert(0, ("[Content_Types].xml".into(), types.into_bytes()));
    files.insert(1, ("_rels/.rels".into(), main.into_bytes()));
    files.push(("docProps/core.xml".into(), about.into_bytes()));

    let failed = |e: String| Error(format!("the Word file could not be made: {e}"));
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let small = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let mut put = |name: &str, data: &[u8], options| -> std::result::Result<(), String> {
        zip.start_file(name, options).map_err(|e| e.to_string())?;
        zip.write_all(data).map_err(|e| e.to_string())
    };
    for (name, data) in &files {
        put(name, data, small).map_err(failed)?;
    }
    for data in &writer.media {
        // Pictures are compressed already.
        put(&format!("word/{}", writer.names[&data.as_ptr()]), data, stored).map_err(failed)?;
    }
    Ok(zip.finish().map_err(|e| failed(e.to_string()))?.into_inner())
}

#[cfg(test)]
mod tests {
    use crate::Document;
    use crate::layout::{Block, Kind, Layout, Paragraph};
    use pdfrond_office::to_pdf;
    use std::io::{Read, Write};

    const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

    fn text(p: &Paragraph) -> String {
        p.content.iter().filter_map(|i| if let crate::layout::Inline::Text(t, _) = i { Some(t.as_str()) } else { None }).collect()
    }

    fn part(file: &[u8], name: &str) -> String {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(file)).unwrap();
        let mut out = String::new();
        zip.by_name(name).unwrap().read_to_string(&mut out).unwrap();
        out
    }

    /// A file made of parts.
    fn zipped(parts: &[(&str, &str)]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
        for (name, text) in parts {
            zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    /// The only relation of a part, from the last word of its type and the target.
    fn relation(kind: &str, target: &str) -> String {
        let kind = format!("http://schemas.openxmlformats.org/officeDocument/2006/relationships/{kind}");
        format!(
            "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
             <Relationship Id=\"rId1\" Type=\"{kind}\" Target=\"{target}\"/></Relationships>"
        )
    }

    /// From a Word file to a PDF and back twice.
    fn there_and_back(body: &str, styles: &str) -> (Layout, Vec<u8>, Layout) {
        let related = relation("styles", "styles.xml");
        let file = zipped(&[
            ("_rels/.rels", &relation("officeDocument", "word/document.xml")),
            ("word/document.xml", &format!("<w:document xmlns:w=\"{W}\"><w:body>{body}</w:body></w:document>")),
            ("word/styles.xml", &format!("<w:styles xmlns:w=\"{W}\">{styles}</w:styles>")),
            ("word/_rels/document.xml.rels", &related),
        ]);
        let layout = |file: &[u8]| Document::open(to_pdf(file, &[]).unwrap()).unwrap().layout();
        let first = layout(&file);
        let made = super::write_docx(&first).unwrap();
        let second = layout(&made);
        (first, made, second)
    }

    #[test]
    fn watermarks_stay_across_the_pages() {
        use crate::{Facts, Stamp, Watermark};
        let body = "<w:p><w:r><w:t>First page</w:t></w:r></w:p><w:p><w:r><w:br w:type=\"page\"/><w:t>Second page</w:t></w:r></w:p>";
        let (_, made, _) = there_and_back(body, "");
        let plain = Document::open(to_pdf(&made, &[]).unwrap()).unwrap();
        for angle in [45.0, 0.0, -60.0] {
            let mark = Watermark { stamp: Stamp::Text("SOMETHING".into()), size: 0.8, angle, opacity: 0.5, color: [200, 0, 0], under: false, pages: None };
            let marked = plain.with_watermark(Some(&mark), Facts { date: "", file: "", time: "D:20261229000000Z" }, None).unwrap();
            let layout = marked.layout();
            let own = layout.watermarks[0].clone();
            assert_eq!((own.text.as_str(), own.angle), ("SOMETHING", angle));
            let words = |l: &Layout| l.sections.iter().flat_map(|s| &s.blocks).map(|b| if let Block::Paragraph(p) = b { text(p) } else { String::new() }).collect::<String>();
            assert_eq!(words(&layout), "First pageSecond page");
            // The words are slanted text for the next one, as from any other program.
            let word = super::write_docx(&layout).unwrap();
            assert!(part(&word, "word/header1.xml").contains("PowerPlusWaterMarkObject"));
            let again = Document::open(to_pdf(&word, &[]).unwrap()).unwrap();
            assert_eq!(again.page_count(), 2);
            if angle != 0.0 {
                let again = again.layout();
                let other = again.watermarks[0].clone();
                assert_eq!((words(&again).as_str(), other.text.as_str()), ("First pageSecond page", "SOMETHING"));
                assert!((other.angle - angle).abs() < 1.0 && (other.middle.0 - own.middle.0).abs() < 5.0 && (other.middle.1 - own.middle.1).abs() < 9.0, "{own:?} {other:?}");
                assert!((other.size.0 - own.size.0).abs() < 0.05 * own.size.0, "{own:?} {other:?}");
            }
        }
    }

    #[test]
    fn a_word_file_comes_back() {
        let p = |look: &str, text: &str| format!("<w:p><w:pPr>{look}</w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>");
        let cell = |text: &str| format!("<w:tc><w:tcPr><w:tcW w:w=\"2000\" w:type=\"dxa\"/></w:tcPr>{}</w:tc>", p("", text));
        let borders: String = ["top", "left", "bottom", "right", "insideH", "insideV"].iter().map(|n| format!("<w:{n} w:val=\"single\" w:sz=\"8\"/>")).collect();
        let table = format!(
            "<w:tbl><w:tblPr><w:tblBorders>{borders}</w:tblBorders></w:tblPr><w:tblGrid><w:gridCol w:w=\"2000\"/><w:gridCol w:w=\"2000\"/></w:tblGrid>\
             <w:tr>{}{}</w:tr><w:tr>{}{}</w:tr></w:tbl>",
            cell("Plant"), cell("Colour"), cell("Rose"), cell("Red &amp; white")
        );
        let long = "The garden behind the old house had been left to itself for many years, and the roses had climbed over the wall. ".repeat(4);
        let body = [p("<w:pStyle w:val=\"H\"/>", "Gardens"), p("", &long), table, p("", "The end.")].concat();
        let styles = "<w:style w:type=\"paragraph\" w:styleId=\"H\"><w:name w:val=\"heading 1\"/><w:rPr><w:b/><w:sz w:val=\"40\"/></w:rPr></w:style>";
        let (first, made, second) = there_and_back(&body, styles);
        for layout in [&first, &second] {
            let blocks: Vec<&Block> = layout.sections.iter().flat_map(|s| &s.blocks).filter(|b| !matches!(b, Block::Paragraph(p) if p.content.is_empty())).collect();
            let [Block::Paragraph(title), Block::Paragraph(prose), Block::Table(table), Block::Paragraph(end)] = blocks[..] else { panic!("{blocks:?}") };
            assert!(title.kind != Kind::Text && prose.kind == Kind::Text);
            assert_eq!([text(title), text(prose), text(end)], ["Gardens", long.trim(), "The end."]);
            let cells: Vec<String> = table.rows.iter().flat_map(|r| &r.cells).flat_map(|c| &c.blocks).map(|b| if let Block::Paragraph(p) = b { text(p) } else { String::new() }).collect();
            assert_eq!(cells, ["Plant", "Colour", "Rose", "Red & white"]);
        }
        // Everything has a type, and all parts can be read.
        let types = part(&made, "[Content_Types].xml");
        for name in ["document", "styles", "settings", "fontTable"] {
            let xml = part(&made, &format!("word/{name}.xml"));
            assert!(types.contains(&format!("/word/{name}.xml")) && roxmltree::Document::parse(&xml).is_ok(), "{name}");
        }
    }

    #[test]
    fn odd_characters_do_no_harm() {
        assert_eq!(super::escape("a\u{0}<b>\u{FFFE}&\"\u{1F600}"), "a&lt;b&gt;&amp;&quot;\u{1F600}");
        assert_eq!([super::twips(f32::NAN), super::twips(1e9)], [0, 31680]);
        assert_eq!([[255, 255, 0], [255, 240, 150], [150, 255, 160], [255, 160, 160]].map(super::highlight), ["yellow", "yellow", "green", "red"]);
        let made = super::write_docx(&Layout::default()).unwrap();
        assert!(roxmltree::Document::parse(&part(&made, "word/document.xml")).is_ok());
    }
}
