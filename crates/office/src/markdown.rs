//! Markdown files.
//!
//! They become a Word file, but only in memory, as that has everything that is needed to put text on pages: lists, tables, links and
//! notes, and rules for where a page ends. What is written here is only read by `docx`, so it has no more than that asks for.
use crate::drawing::picture_size;
use crate::package::Package;
use crate::text::{Heading, Writer};
use crate::{Result, docx};
use pulldown_cmark::{Alignment, BlockQuoteKind, CodeBlockKind, Event, Options, Parser, Tag, TagEnd, TextMergeStream};
use std::collections::{HashMap, HashSet};
use std::fmt::Write;

/// Gives the contents of a picture by what the file calls it, such as `images/plan.png`.
pub type Pictures<'a> = &'a dyn Fn(&str) -> Option<Vec<u8>>;

const SPACES: &str = r#"xmlns:w="w" xmlns:r="r" xmlns:wp="wp" xmlns:a="a" xmlns:pic="pic""#;

// Lengths are in twentieths of a point, as in Word files.
/// The room for text on an A4 page.
const WIDTH: i32 = 11906 - 2 * MARGIN;
const MARGIN: i32 = 1300;
/// How much further in what belongs to a list is, and a quote.
const LIST: i32 = 420;
const QUOTE: i32 = 300;
/// Between a block of code and its edge.
const PADDING: i32 = 140;
/// The highest that pictures get, in points, so that they fit on a page.
const TALLEST: f32 = 640.0;

const LINK: &str = "0B61C4";
const FAINT: &str = "57606A";
const CODE: &str = "F3F4F6";
const LINE: &str = "C9CED6";

/// In half points, for each level.
const HEADINGS: [i32; 6] = [48, 36, 28, 24, 22, 22];
const TEXT: i32 = 22;
const NOTE: i32 = 18;

pub fn write(text: &str, writer: &mut Writer, pictures: Pictures) -> Result<()> {
    let mut maker = Maker::new(text, pictures);
    maker.read(text);
    let (package, headings, title) = maker.finish();
    writer.headings = headings;
    writer.title = title;
    docx::write(&package, writer)
}

fn options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_GFM
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS
}

/// Something that other blocks are in.
enum Around {
    Quote,
    /// With its number among the lists.
    List(usize),
    /// With the list, until something has its number or bullet.
    Item(Option<usize>),
}

#[derive(Default)]
struct Paragraph {
    props: String,
    content: String,
}

/// How often each is asked for, as they can be inside of each other.
#[derive(Clone, Copy, Default)]
struct Style {
    bold: usize,
    italic: usize,
    strike: usize,
    underline: usize,
    code: usize,
    raised: usize,
    lowered: usize,
}

struct Maker<'a> {
    pictures: Pictures<'a>,
    body: String,
    notes: String,
    lists: String,
    relations: String,
    parts: HashMap<String, Vec<u8>>,
    count: usize,
    around: Vec<Around>,
    paragraph: Option<Paragraph>,
    style: Style,
    /// The same for tags of HTML, which nobody has to close.
    tags: Style,
    /// Where the text leads to, as the start of an element.
    links: Vec<Option<String>>,
    tag_link: Option<String>,
    centered: bool,
    size: i32,
    color: Option<&'static str>,
    /// What it says, while there is a heading.
    heading: Option<String>,
    headings: Vec<Heading>,
    names: HashSet<String>,
    title: Option<String>,
    /// The address and the words for it, while there is a picture.
    picture: Option<(String, String)>,
    known: HashMap<String, Option<(String, f32, f32)>>,
    code: Option<String>,
    html: Option<String>,
    about: Option<String>,
    /// The columns of the table, and which one is next.
    columns: Vec<Alignment>,
    column: usize,
    in_head: bool,
    /// The notes there are, and the numbers of those that were referred to.
    noted: HashMap<String, (usize, Option<usize>)>,
    references: usize,
    /// What was going on before a note.
    outside: Option<(String, Vec<Around>)>,
    /// Whether a note has nothing but its number so far.
    note_begins: bool,
}

/// Text as XML has it, without what that can not have.
fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out += "&amp;",
            '<' => out += "&lt;",
            '>' => out += "&gt;",
            '"' => out += "&quot;",
            '\t' | '\n' => out.push(c),
            // The last one stands for a picture.
            '\0'..='\u{1f}' | '\u{fffe}' | '\u{ffff}' | '\u{fffc}' => {}
            c => out.push(c),
        }
    }
    out
}

/// `%20` and the like as what they stand for.
fn decoded(address: &str) -> String {
    let bytes = address.as_bytes();
    let mut out = vec![];
    let mut i = 0;
    while i < bytes.len() {
        let code = bytes.get(i + 1..i + 3).filter(|_| bytes[i] == b'%').and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        out.push(code.unwrap_or(bytes[i]));
        i += if code.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn unpacked_base64(text: &str) -> Vec<u8> {
    let (mut out, mut bits, mut count) = (vec![], 0u32, 0);
    for c in text.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => continue,
        };
        bits = bits << 6 | v as u32;
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
        }
    }
    out
}

/// The name that links use for a heading, as on GitHub.
fn name_of(heading: &str) -> String {
    let kept = heading.trim().chars().filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'));
    kept.flat_map(char::to_lowercase).map(|c| if c == ' ' { '-' } else { c }).collect()
}

/// Where the first address in a text is that stands there as it is.
fn bare_address(text: &str) -> Option<std::ops::Range<usize>> {
    let starts = ["https://", "http://", "www."].iter().flat_map(|s| text.match_indices(s).map(|m| (m.0, s.len())));
    let free = |at: usize| !text[..at].chars().next_back().is_some_and(char::is_alphanumeric);
    let (from, start) = starts.filter(|(at, _)| free(*at)).min()?;
    let rest = &text[from..];
    let mut end = rest.find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '`')).unwrap_or(rest.len());
    // What ends a sentence is no part of it, nor is a bracket that started before.
    while let Some(last) = rest[..end].chars().next_back() {
        let open = last == ')' && rest[..end].matches(')').count() > rest[..end].matches('(').count();
        if !open && !matches!(last, '.' | ',' | ':' | ';' | '!' | '?' | '\'' | '*' | '_' | '~') {
            break;
        }
        end -= last.len_utf8();
    }
    (end > start).then_some(from..from + end)
}

/// A tag of HTML: its name in small letters, whether it ends something, and what it says.
struct Html<'t> {
    name: String,
    ends: bool,
    rest: &'t str,
}

impl Html<'_> {
    /// The value of an attribute.
    fn get(&self, name: &str) -> Option<String> {
        let mut rest = self.rest;
        loop {
            rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '/');
            let end = rest.find(|c: char| c.is_whitespace() || c == '=').unwrap_or(rest.len());
            if end == 0 && !rest.starts_with('=') {
                return None;
            }
            let key = &rest[..end];
            rest = rest[end..].trim_start();
            let mut value = "";
            if let Some(after) = rest.strip_prefix('=') {
                let after = after.trim_start();
                let quote = after.chars().next().filter(|c| matches!(c, '"' | '\''));
                let inner = &after[quote.map_or(0, |_| 1)..];
                let end = inner.find(|c: char| quote.map_or(c.is_whitespace(), |q| c == q)).unwrap_or(inner.len());
                value = &inner[..end];
                rest = &inner[(end + quote.map_or(0, |_| 1)).min(inner.len())..];
            }
            if key.eq_ignore_ascii_case(name) {
                return Some(plain(value));
            }
        }
    }
}

/// Text of HTML with the most common signs as what they stand for.
fn plain(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out += &rest[..at];
        rest = &rest[at..];
        let end = rest.bytes().take(12).position(|b| b == b';');
        let sign = end.and_then(|end| {
            let name = &rest[1..end];
            Some(match name {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                "nbsp" => '\u{a0}',
                "copy" => '\u{a9}',
                "mdash" => '\u{2014}',
                "ndash" => '\u{2013}',
                "hellip" => '\u{2026}',
                "middot" => '\u{b7}',
                "bull" => '\u{2022}',
                _ => {
                    let number = name.strip_prefix('#')?;
                    let hex = number.strip_prefix(['x', 'X']);
                    char::from_u32(hex.map_or_else(|| number.parse().ok(), |h| u32::from_str_radix(h, 16).ok())?)?
                }
            })
        });
        match (sign, end) {
            (Some(sign), Some(end)) => {
                out.push(sign);
                rest = &rest[end + 1..];
            }
            _ => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out + rest
}

impl<'a> Maker<'a> {
    fn new(text: &str, pictures: Pictures<'a>) -> Maker<'a> {
        let mut noted = HashMap::new();
        for event in Parser::new_ext(text, options()) {
            if let Event::Start(Tag::FootnoteDefinition(name)) = event {
                let number = noted.len() + 1;
                noted.entry(name.to_string()).or_insert((number, None));
            }
        }
        Maker {
            pictures,
            body: String::new(),
            notes: String::new(),
            lists: String::new(),
            relations: String::new(),
            parts: HashMap::new(),
            count: 0,
            around: vec![],
            paragraph: None,
            style: Style::default(),
            tags: Style::default(),
            links: vec![],
            tag_link: None,
            centered: false,
            size: TEXT,
            color: None,
            heading: None,
            headings: vec![],
            names: HashSet::new(),
            title: None,
            picture: None,
            known: HashMap::new(),
            code: None,
            html: None,
            about: None,
            columns: vec![],
            column: 0,
            in_head: false,
            noted,
            references: 0,
            outside: None,
            note_begins: false,
        }
    }

    fn read(&mut self, text: &str) {
        for event in TextMergeStream::new(Parser::new_ext(text, options())) {
            self.event(event);
        }
        self.end_paragraph();
    }

    fn event(&mut self, event: Event) {
        if let Some(about) = &mut self.about {
            match event {
                Event::Text(text) => about.push_str(&text),
                Event::End(TagEnd::MetadataBlock(_)) => self.end_about(),
                _ => {}
            }
            return;
        }
        if let Some((_, words)) = &mut self.picture {
            // Whatever is in there is only what to say instead of it.
            match event {
                Event::Text(text) | Event::Code(text) => words.push_str(&text),
                Event::SoftBreak | Event::HardBreak => words.push(' '),
                Event::End(TagEnd::Image) => {
                    if let Some((address, words)) = self.picture.take() {
                        self.show_picture(&address, &words, None);
                    }
                }
                _ => {}
            }
            return;
        }
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(text) => {
                if let Some(code) = &mut self.code {
                    code.push_str(&text);
                } else if let Some(html) = &mut self.html {
                    html.push_str(&text);
                } else {
                    self.say(&text);
                }
            }
            Event::Code(text) => {
                self.style.code += 1;
                self.say(&text);
                self.style.code -= 1;
            }
            Event::Html(text) => match &mut self.html {
                Some(html) => html.push_str(&text),
                None => self.html(&text),
            },
            Event::InlineHtml(text) => self.html(&text),
            Event::SoftBreak => self.say(" "),
            Event::HardBreak => self.add("<w:r><w:br/></w:r>"),
            Event::Rule => {
                self.end_paragraph();
                let line = format!(r#"<w:pBdr><w:bottom w:val="single" w:sz="8" w:space="1" w:color="{LINE}"/></w:pBdr>"#);
                self.block(&(line + r#"<w:spacing w:before="60" w:after="260" w:line="120" w:lineRule="exact"/>"#));
                self.end_paragraph();
            }
            Event::TaskListMarker(done) => {
                // The box is there instead of a bullet.
                self.take_number();
                self.open("");
                if let Some(p) = &mut self.paragraph
                    && let (Some(from), Some(to)) = (p.props.find("<w:numPr>"), p.props.find("</w:numPr>"))
                {
                    p.props.replace_range(from..to + "</w:numPr>".len(), "");
                }
                if let Some(p) = &mut self.paragraph {
                    let _ = write!(p.props, r#"<w:tabs><w:tab w:val="left" w:pos="0"/></w:tabs>"#);
                }
                self.hang();
                self.add(&format!(r#"<w:r><w:t>{}</w:t><w:tab/></w:r>"#, if done { '\u{2611}' } else { '\u{2610}' }));
            }
            Event::FootnoteReference(name) => self.refer(&name),
            Event::InlineMath(text) | Event::DisplayMath(text) => self.say(&text),
        }
    }

    fn start(&mut self, tag: Tag) {
        match tag {
            // The text of a note goes on after its number.
            Tag::Paragraph if std::mem::take(&mut self.note_begins) => {}
            Tag::Paragraph => self.open(""),
            Tag::Heading { level, .. } => {
                self.end_paragraph();
                let level = level as usize;
                let (before, after) = [(360, 160), (360, 120), (300, 100), (260, 80), (240, 60), (240, 60)][level - 1];
                let before = if self.body.is_empty() { 0 } else { before };
                self.size = HEADINGS[level - 1];
                self.style.bold += 1;
                self.color = (level == 6).then_some(FAINT);
                self.block(&format!(r#"<w:keepNext/><w:keepLines/><w:spacing w:before="{before}" w:after="{after}"/>"#));
                self.heading = Some(String::new());
            }
            Tag::BlockQuote(kind) => {
                self.end_paragraph();
                self.around.push(Around::Quote);
                let kind = kind.map(|k| match k {
                    BlockQuoteKind::Note => ("Note", "0B61C4"),
                    BlockQuoteKind::Tip => ("Tip", "1A7F37"),
                    BlockQuoteKind::Important => ("Important", "8250DF"),
                    BlockQuoteKind::Warning => ("Warning", "9A6700"),
                    BlockQuoteKind::Caution => ("Caution", "CF222E"),
                });
                if let Some((name, color)) = kind {
                    self.open(r#"<w:keepNext/><w:spacing w:before="0" w:after="40"/>"#);
                    let was = self.color.replace(color);
                    self.style.bold += 1;
                    self.say(name);
                    self.style.bold -= 1;
                    self.color = was;
                    self.end_paragraph();
                }
            }
            Tag::CodeBlock(kind) => {
                self.end_paragraph();
                // What the language is called is not for the reader.
                let (CodeBlockKind::Indented | CodeBlockKind::Fenced(_)) = kind;
                self.code = Some(String::new());
            }
            Tag::HtmlBlock => self.html = Some(String::new()),
            Tag::List(first) => {
                self.end_paragraph();
                let list = self.add_list(first);
                self.around.push(Around::List(list));
            }
            Tag::Item => {
                self.end_paragraph();
                let list = self.around.iter().rev().find_map(|a| if let Around::List(list) = a { Some(*list) } else { None });
                self.around.push(Around::Item(list));
            }
            Tag::FootnoteDefinition(name) => {
                self.end_paragraph();
                let number = self.noted.get(&*name).map_or(0, |n| n.0);
                self.outside = Some((std::mem::take(&mut self.body), std::mem::take(&mut self.around)));
                self.size = NOTE;
                let _ = write!(self.body, r#"<w:footnote w:id="{number}">"#);
                self.open(r#"<w:spacing w:before="0" w:after="60"/>"#);
                self.add(r#"<w:r><w:rPr><w:sz w:val="18"/><w:vertAlign w:val="superscript"/></w:rPr><w:footnoteRef/></w:r>"#);
                self.say(" ");
                self.note_begins = true;
            }
            Tag::Table(columns) => {
                self.end_paragraph();
                self.number_alone();
                self.columns = columns;
                let left = self.left();
                let edges = ["top", "left", "bottom", "right", "insideH", "insideV"];
                let edges: String = edges.iter().map(|e| format!(r#"<w:{e} w:val="single" w:sz="4" w:space="0" w:color="{LINE}"/>"#)).collect();
                let room = r#"<w:top w:w="50" w:type="dxa"/><w:left w:w="110" w:type="dxa"/><w:bottom w:w="50" w:type="dxa"/><w:right w:w="110" w:type="dxa"/>"#;
                let _ = write!(
                    self.body,
                    r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/><w:tblInd w:w="{}" w:type="dxa"/><w:tblBorders>{edges}</w:tblBorders><w:tblCellMar>{room}</w:tblCellMar></w:tblPr>"#,
                    left + 110
                );
            }
            Tag::TableHead => {
                self.in_head = true;
                self.column = 0;
                self.body += "<w:tr><w:trPr><w:cantSplit/><w:tblHeader/></w:trPr>";
            }
            Tag::TableRow => {
                self.column = 0;
                self.body += "<w:tr><w:trPr><w:cantSplit/></w:trPr>";
            }
            Tag::TableCell => {
                self.body += "<w:tc><w:tcPr>";
                if self.in_head {
                    let _ = write!(self.body, r#"<w:shd w:val="clear" w:fill="{CODE}"/>"#);
                    self.style.bold += 1;
                }
                self.body += "</w:tcPr>";
                let align = match self.columns.get(self.column) {
                    Some(Alignment::Center) => "center",
                    Some(Alignment::Right) => "right",
                    _ => "left",
                };
                self.column += 1;
                // Where the table is, is known already.
                let props = format!(r#"<w:spacing w:before="0" w:after="0"/><w:jc w:val="{align}"/>"#);
                self.paragraph = Some(Paragraph { props, content: String::new() });
            }
            Tag::Emphasis => self.style.italic += 1,
            Tag::Strong => self.style.bold += 1,
            Tag::Strikethrough => self.style.strike += 1,
            Tag::Superscript => self.style.raised += 1,
            Tag::Subscript => self.style.lowered += 1,
            Tag::Link { dest_url, .. } => {
                let link = self.link(&dest_url);
                self.links.push(link);
            }
            Tag::Image { dest_url, .. } => self.picture = Some((dest_url.to_string(), String::new())),
            Tag::MetadataBlock(_) => self.about = Some(String::new()),
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph => self.end_paragraph(),
            TagEnd::Heading(level) => {
                let text = self.heading.take().unwrap_or_default();
                let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
                let base = name_of(&text);
                let mut name = base.clone();
                for i in 1.. {
                    if self.names.insert(name.clone()) {
                        break;
                    }
                    name = format!("{base}-{i}");
                }
                if let Some(p) = &mut self.paragraph {
                    p.content.insert_str(0, &format!(r#"<w:bookmarkStart w:name="{}"/>"#, escaped(&name)));
                }
                self.end_paragraph();
                self.size = if self.outside.is_some() { NOTE } else { TEXT };
                self.style.bold -= 1;
                self.color = None;
                if level as usize == 1 && self.title.is_none() && !text.is_empty() {
                    self.title = Some(text.clone());
                }
                if !text.is_empty() {
                    self.headings.push(Heading { level: level as usize, name, text });
                }
            }
            TagEnd::BlockQuote(_) => {
                self.end_paragraph();
                self.around.pop();
            }
            TagEnd::CodeBlock => self.end_code(),
            TagEnd::HtmlBlock => {
                let html = self.html.take().unwrap_or_default();
                self.html(&html);
                // Text without a tag around it is a paragraph too.
                self.end_paragraph();
            }
            TagEnd::List(_) => {
                self.end_paragraph();
                self.around.pop();
                if !self.around.iter().any(|a| matches!(a, Around::Item(_))) {
                    self.gap(90);
                }
            }
            TagEnd::Item => {
                self.end_paragraph();
                // One that says nothing still counts.
                self.number_alone();
                self.around.pop();
            }
            TagEnd::FootnoteDefinition => {
                self.note_begins = false;
                self.end_paragraph();
                self.body += "</w:footnote>";
                if let Some((body, around)) = self.outside.take() {
                    self.notes += &std::mem::replace(&mut self.body, body);
                    self.around = around;
                }
                self.size = TEXT;
            }
            TagEnd::Table => {
                self.body += "</w:tbl>";
                // Keeps what comes next away from it, also another table.
                self.gap(180);
            }
            TagEnd::TableHead => {
                self.in_head = false;
                self.body += "</w:tr>";
            }
            TagEnd::TableRow => self.body += "</w:tr>",
            TagEnd::TableCell => {
                if self.in_head {
                    self.style.bold -= 1;
                }
                self.end_paragraph();
                self.body += "</w:tc>";
            }
            TagEnd::Emphasis => self.style.italic -= 1,
            TagEnd::Strong => self.style.bold -= 1,
            TagEnd::Strikethrough => self.style.strike -= 1,
            TagEnd::Superscript => self.style.raised -= 1,
            TagEnd::Subscript => self.style.lowered -= 1,
            TagEnd::Link => {
                self.links.pop();
            }
            _ => {}
        }
    }

    // Blocks

    /// How far in the text is.
    fn left(&self) -> i32 {
        let left: i32 = self.around.iter().map(|a| match a {
            Around::Quote => QUOTE,
            Around::Item(_) => LIST,
            Around::List(_) => 0,
        }).sum();
        // Deeper than this, nothing would have room.
        left.min(WIDTH / 2)
    }

    /// The list that the innermost item is of, if nothing has its number yet.
    fn take_number(&mut self) -> Option<usize> {
        let item = self.around.iter_mut().rev().find_map(|a| if let Around::Item(list) = a { Some(list) } else { None });
        item.and_then(Option::take)
    }

    /// Starts a paragraph, unless one that just started has nothing in it.
    fn open(&mut self, props: &str) {
        if self.paragraph.as_ref().is_some_and(|p| p.content.is_empty() && props.is_empty()) {
            return;
        }
        self.end_paragraph();
        let after = if self.around.iter().any(|a| matches!(a, Around::Item(_))) { 70 } else { 160 };
        self.block(&if props.contains("w:spacing") { props.to_string() } else { format!(r#"<w:spacing w:before="0" w:after="{after}" w:line="269"/>{props}"#) });
    }

    /// The same with everything about it given.
    fn block(&mut self, props: &str) {
        let left = self.left();
        let mut props = props.to_string();
        let number = self.take_number();
        if let Some(list) = number {
            let _ = write!(props, r#"<w:numPr><w:ilvl w:val="0"/><w:numId w:val="{list}"/></w:numPr><w:ind w:left="{left}" w:hanging="{LIST}"/>"#);
        } else {
            let _ = write!(props, r#"<w:ind w:left="{left}"/>"#);
        }
        if !props.contains("w:pBdr") {
            props += &self.bar(number.is_some());
        }
        if self.centered {
            props += r#"<w:jc w:val="center"/>"#;
        }
        self.paragraph = Some(Paragraph { props, content: String::new() });
    }

    /// The line beside a quote, for a paragraph that may start further left with a number.
    fn bar(&self, hangs: bool) -> String {
        let Some(quote) = self.around.iter().rposition(|a| matches!(a, Around::Quote)) else { return String::new() };
        let lists = self.around[quote..].iter().filter(|a| matches!(a, Around::Item(_))).count() as i32;
        let away = 10 + (lists - i32::from(hangs)) * LIST / 20;
        format!(r#"<w:pBdr><w:left w:val="single" w:sz="18" w:space="{away}" w:color="{LINE}"/></w:pBdr>"#)
    }

    /// Moves the first line of the paragraph to where the numbers are.
    fn hang(&mut self) {
        let left = self.left();
        let (before, after) = (self.bar(false), self.bar(true));
        if let Some(p) = &mut self.paragraph {
            p.props = p.props.replace(&before, &after).replace(&format!(r#"<w:ind w:left="{left}"/>"#), &format!(r#"<w:ind w:left="{left}" w:hanging="{LIST}"/>"#));
        }
    }

    fn end_paragraph(&mut self) {
        self.tags = Style::default();
        self.tag_link = None;
        if let Some(Paragraph { props, content }) = self.paragraph.take() {
            let _ = write!(self.body, "<w:p><w:pPr>{props}</w:pPr>{content}</w:p>");
        }
    }

    /// Gives what can not have a number itself one on a line of its own above it.
    fn number_alone(&mut self) {
        if matches!(self.around.last(), Some(Around::Item(Some(_)))) {
            self.open("");
            self.end_paragraph();
        }
    }

    /// Some empty space.
    fn gap(&mut self, height: i32) {
        self.block(&format!(r#"<w:spacing w:before="0" w:after="0" w:line="{height}" w:lineRule="exact"/>"#));
        self.end_paragraph();
    }

    fn add_list(&mut self, first: Option<u64>) -> usize {
        self.count += 1;
        let (id, start) = (self.count, first.unwrap_or(1).min(1_000_000));
        let depth = self.around.iter().filter(|a| matches!(a, Around::List(_))).count();
        let (kind, sign) = match first {
            Some(_) => ("decimal", "%1."),
            None => ("bullet", ["\u{2022}", "\u{25e6}", "\u{25aa}"][depth.min(2)]),
        };
        let _ = write!(
            self.lists,
            r#"<w:abstractNum w:abstractNumId="{id}"><w:lvl w:ilvl="0"><w:start w:val="{start}"/><w:numFmt w:val="{kind}"/><w:lvlText w:val="{sign}"/><w:lvlJc w:val="left"/></w:lvl></w:abstractNum>"#
        );
        id
    }

    fn end_code(&mut self) {
        let code = self.code.take().unwrap_or_default();
        self.number_alone();
        let left = self.left() + PADDING;
        let edges: String = ["top", "left", "bottom", "right"].iter().map(|e| format!(r#"<w:{e} w:val="single" w:sz="4" w:space="6" w:color="{CODE}"/>"#)).collect();
        let props = format!(
            r#"<w:spacing w:before="60" w:after="240" w:line="252"/><w:ind w:left="{left}" w:right="{PADDING}"/><w:pBdr>{edges}</w:pBdr><w:shd w:val="clear" w:fill="{CODE}"/>"#
        );
        let mut content = String::new();
        let size = self.size - 3;
        for (i, line) in code.strip_suffix('\n').unwrap_or(&code).split('\n').enumerate() {
            let line = line.trim_end_matches('\r').replace('\t', "    ");
            let again = if i > 0 { "<w:br/>" } else { "" };
            let _ = write!(
                content,
                r#"<w:r><w:rPr><w:rFonts w:ascii="Consolas" w:hAnsi="Consolas"/><w:sz w:val="{size}"/></w:rPr>{again}<w:t xml:space="preserve">{}</w:t></w:r>"#,
                escaped(&line)
            );
        }
        self.paragraph = Some(Paragraph { props, content });
        self.end_paragraph();
    }

    fn end_about(&mut self) {
        let about = self.about.take().unwrap_or_default();
        let title = about.lines().find_map(|l| l.strip_prefix("title:")).map(|t| t.trim().trim_matches(['"', '\'']).trim());
        self.title = title.filter(|t| !t.is_empty()).map(str::to_string);
    }

    // What is in them

    fn add(&mut self, content: &str) {
        if self.paragraph.is_none() {
            self.open("");
        }
        if let Some(p) = &mut self.paragraph {
            p.content += content;
        }
    }

    fn say(&mut self, text: &str) {
        if let Some(heading) = &mut self.heading {
            heading.push_str(text);
        }
        let mut rest = text;
        // Addresses lead somewhere without being marked as links.
        while self.style.code + self.tags.code == 0 && self.links.is_empty() && self.tag_link.is_none() {
            let Some(found) = bare_address(rest) else { break };
            self.run(&rest[..found.start], None);
            let address = &rest[found.clone()];
            let whole = if address.starts_with("www.") { format!("https://{address}") } else { address.to_string() };
            let link = self.link(&whole);
            self.run(address, link.as_deref());
            rest = &rest[found.end..];
        }
        let link = self.links.last().cloned().flatten().or_else(|| self.tag_link.clone());
        self.run(rest, link.as_deref());
    }

    fn run(&mut self, text: &str, link: Option<&str>) {
        if text.is_empty() {
            return;
        }
        let (own, tags) = (&self.style, &self.tags);
        let mut props = String::new();
        let quoted = self.around.iter().any(|a| matches!(a, Around::Quote));
        let color = if link.is_some() { Some(LINK) } else { self.color.or(quoted.then_some(FAINT)) };
        let code = own.code + tags.code > 0;
        let size = if code { self.size - 2 } else { self.size };
        let _ = write!(props, r#"<w:sz w:val="{size}"/>"#);
        for (name, on) in [("b", own.bold + tags.bold), ("i", own.italic + tags.italic), ("strike", own.strike + tags.strike)] {
            if on > 0 {
                let _ = write!(props, "<w:{name}/>");
            }
        }
        if own.underline + tags.underline > 0 || link.is_some() {
            props += r#"<w:u w:val="single"/>"#;
        }
        if code {
            let _ = write!(props, r#"<w:rFonts w:ascii="Consolas" w:hAnsi="Consolas"/><w:shd w:val="clear" w:fill="{CODE}"/>"#);
        }
        if let Some(color) = color {
            let _ = write!(props, r#"<w:color w:val="{color}"/>"#);
        }
        if own.raised + tags.raised > 0 {
            props += r#"<w:vertAlign w:val="superscript"/>"#;
        } else if own.lowered + tags.lowered > 0 {
            props += r#"<w:vertAlign w:val="subscript"/>"#;
        }
        let run = format!(r#"<w:r><w:rPr>{props}</w:rPr><w:t xml:space="preserve">{}</w:t></w:r>"#, escaped(text));
        self.add_linked(&run, link);
    }

    fn add_linked(&mut self, run: &str, link: Option<&str>) {
        match link {
            Some(link) => self.add(&format!("{link}{run}</w:hyperlink>")),
            None => self.add(run),
        }
    }

    fn relate(&mut self, kind: &str, target: &str, more: &str) -> String {
        self.count += 1;
        let id = format!("r{}", self.count);
        let _ = write!(self.relations, r#"<Relationship Id="{id}" Type="x/{kind}" Target="{}"{more}/>"#, escaped(target));
        id
    }

    /// The start of what leads to an address, if that is of use outside of the folder of the file.
    fn link(&mut self, address: &str) -> Option<String> {
        let address = address.trim();
        if let Some(name) = address.strip_prefix('#') {
            let name = decoded(name).to_lowercase();
            return (!name.is_empty()).then(|| format!(r#"<w:hyperlink w:anchor="{}">"#, escaped(&name)));
        }
        let small = address.to_ascii_lowercase();
        if !["http://", "https://", "mailto:", "tel:"].iter().any(|s| small.starts_with(s)) {
            return None;
        }
        let id = self.relate("hyperlink", address, r#" TargetMode="External""#);
        Some(format!(r#"<w:hyperlink r:id="{id}">"#))
    }

    /// Puts a picture in the text, or what to say instead of it. `width` is in pixels.
    fn show_picture(&mut self, address: &str, words: &str, width: Option<f32>) {
        let known = match self.known.get(address) {
            Some(known) => known.clone(),
            None => {
                let data = match address.strip_prefix("data:").and_then(|d| d.split_once(";base64,")) {
                    Some((_, data)) => Some(unpacked_base64(data)),
                    None => (self.pictures)(&decoded(address)),
                };
                let found = data.and_then(|data| {
                    let (w, h) = picture_size(&data)?;
                    let part = format!("media/{}", self.parts.len());
                    let id = self.relate("image", &part, "");
                    self.parts.insert(format!("word/{part}"), data);
                    Some((id, w, h))
                });
                self.known.insert(address.into(), found.clone());
                found
            }
        };
        let link = self.links.last().cloned().flatten().or_else(|| self.tag_link.clone());
        let Some((id, w, h)) = known else {
            let words = if words.trim().is_empty() { "Picture" } else { words.trim() };
            // It is not fetched, but whoever reads this can do that.
            let link = link.or_else(|| self.link(address));
            self.run(words, link.as_deref());
            return;
        };
        // A pixel is three quarters of a point.
        let room = (WIDTH - self.left()) as f32 / 20.0 / self.columns_here();
        let wanted = width.filter(|v| (1.0..10_000.0).contains(v)).unwrap_or(w) * 0.75;
        let wide = wanted.min(room).min(TALLEST * w / h);
        let [cx, cy] = [wide, wide * h / w].map(|v| (v.max(1.0) * 12700.0) as i64);
        let run = format!(
            r#"<w:r><w:drawing><wp:inline><wp:extent cx="{cx}" cy="{cy}"/><a:graphic><a:graphicData uri="pic"><pic:pic><pic:blipFill><a:blip r:embed="{id}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="rect"/></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#
        );
        self.add_linked(&run, link.as_deref());
    }

    /// How many things share the width: the columns of the table, if this is in one.
    fn columns_here(&self) -> f32 {
        let in_table = self.body.rfind("<w:tbl>") > self.body.rfind("</w:tbl>");
        if in_table { self.columns.len().max(1) as f32 * 1.1 } else { 1.0 }
    }

    fn refer(&mut self, name: &str) {
        let noted = self.outside.is_none().then(|| self.noted.get_mut(name)).flatten();
        let raised = format!(r#"<w:rPr><w:sz w:val="{}"/><w:vertAlign w:val="superscript"/></w:rPr>"#, self.size);
        match noted {
            Some((_, Some(number))) => {
                let again = format!("<w:r>{raised}<w:t>{number}</w:t></w:r>");
                self.add(&again);
            }
            Some((id, number)) => {
                self.references += 1;
                *number = Some(self.references);
                let first = format!(r#"<w:r>{raised}<w:footnoteReference w:id="{id}"/></w:r>"#);
                self.add(&first);
            }
            None => self.say(&format!("[^{name}]")),
        }
    }

    // HTML, of which only what is common in such files is understood

    fn html(&mut self, text: &str) {
        let mut rest = text;
        while !rest.is_empty() {
            let Some(at) = rest.find('<') else { break };
            self.html_text(&rest[..at]);
            rest = &rest[at..];
            if let Some(after) = rest.strip_prefix("<!--") {
                rest = after.find("-->").map_or("", |end| &after[end + 3..]);
                continue;
            }
            let after = &rest[1..];
            let is_tag = after.starts_with(|c: char| c.is_ascii_alphabetic() || matches!(c, '/' | '!' | '?'));
            // What is between quotes can have such a sign too.
            let mut quote = None;
            let end = after.char_indices().find(|(_, c)| match quote {
                Some(q) => {
                    if *c == q {
                        quote = None;
                    }
                    false
                }
                None if matches!(c, '"' | '\'') => {
                    quote = Some(*c);
                    false
                }
                None => *c == '>',
            });
            let Some((end, _)) = end.filter(|_| is_tag) else {
                self.html_text("<");
                rest = after;
                continue;
            };
            let inner = &after[..end];
            rest = &after[end + 1..];
            let (ends, inner) = inner.strip_prefix('/').map_or((false, inner), |i| (true, i));
            let long = inner.find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(inner.len());
            let tag = Html { name: inner[..long].to_ascii_lowercase(), ends, rest: &inner[long..] };
            if !ends && matches!(tag.name.as_str(), "script" | "style") {
                let close = format!("</{}", tag.name);
                rest = rest.to_ascii_lowercase().find(&close).map_or("", |at| &rest[at..]);
                continue;
            }
            self.tag(&tag);
        }
        self.html_text(rest);
    }

    /// Text between tags, where breaks between lines are only spaces.
    fn html_text(&mut self, text: &str) {
        let spaced = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let empty = self.paragraph.as_ref().is_none_or(|p| p.content.is_empty());
        if spaced.is_empty() && (empty || text.is_empty()) {
            return;
        }
        let space = |there: bool| if there { " " } else { "" };
        let before = space(!empty && !spaced.is_empty() && text.starts_with(char::is_whitespace));
        let after = space(text.ends_with(char::is_whitespace));
        self.say(&plain(&format!("{before}{spaced}{after}")));
    }

    fn tag(&mut self, tag: &Html) {
        if !tag.ends && let Some(name) = tag.get("id").or_else(|| tag.get("name").filter(|_| tag.name == "a")) {
            let name = name.to_lowercase();
            if self.names.insert(name.clone()) {
                // Not in a paragraph of its own, as that would be an empty line.
                let mark = format!(r#"<w:bookmarkStart w:name="{}"/>"#, escaped(&name));
                if self.paragraph.is_some() { self.add(&mark) } else { let _ = write!(self.body, "{mark}"); }
            }
        }
        let count = |v: &mut usize| *v = if tag.ends { v.saturating_sub(1) } else { *v + 1 };
        match tag.name.as_str() {
            "br" => self.add("<w:r><w:br/></w:r>"),
            "b" | "strong" | "th" => count(&mut self.tags.bold),
            "summary" => {
                self.end_paragraph();
                self.tags.bold = usize::from(!tag.ends);
            }
            "i" | "em" => count(&mut self.tags.italic),
            "s" | "del" | "strike" => count(&mut self.tags.strike),
            "u" | "ins" => count(&mut self.tags.underline),
            "code" | "kbd" | "samp" | "tt" => count(&mut self.tags.code),
            "sup" => count(&mut self.tags.raised),
            "sub" => count(&mut self.tags.lowered),
            "a" => self.tag_link = tag.get("href").filter(|_| !tag.ends).and_then(|address| self.link(&address)),
            "img" if !tag.ends => {
                let width = tag.get("width").and_then(|w| w.trim().trim_end_matches("px").parse().ok());
                if let Some(address) = tag.get("src") {
                    self.show_picture(&address, &tag.get("alt").unwrap_or_default(), width);
                }
            }
            "hr" if !tag.ends => self.event(Event::Rule),
            "td" if tag.ends => self.add(r#"<w:r><w:t xml:space="preserve">  </w:t></w:r>"#),
            "li" if !tag.ends => {
                self.end_paragraph();
                self.say("\u{2022} ");
            }
            "p" | "div" | "center" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "tr" | "table" | "ul" | "ol" | "li" | "details" | "section" | "picture" => {
                self.end_paragraph();
                let is_center = tag.name == "center" || tag.get("align").is_some_and(|a| a.eq_ignore_ascii_case("center"));
                if tag.ends {
                    self.centered &= !matches!(tag.name.as_str(), "p" | "div" | "center" | "h1" | "h2" | "h3");
                } else if is_center {
                    self.centered = true;
                }
                let is_break = |s: String| s.contains("page-break-") || s.contains("break-after") || s.contains("break-before");
                if !tag.ends && tag.get("style").is_some_and(is_break) {
                    self.body += r#"<w:p><w:r><w:br w:type="page"/></w:r></w:p>"#;
                }
                let level = tag.name.strip_prefix('h').and_then(|l| l.parse::<usize>().ok()).filter(|l| (1..=6).contains(l));
                if let Some(level) = level {
                    // Big and bold, as they stand on their own.
                    self.size = if tag.ends { TEXT } else { HEADINGS[level - 1] };
                    self.tags.bold = usize::from(!tag.ends);
                }
            }
            _ => {}
        }
    }

    // The file

    fn finish(self) -> (Package, Vec<Heading>, Option<String>) {
        let part = |name: &str, content: &str| format!("<w:{name} {SPACES}>{content}</w:{name}>").into_bytes();
        let relations = |all: &str| format!("<Relationships>{all}</Relationships>").into_bytes();
        let related = |kind: &str| format!(r#"<Relationship Id="{kind}" Type="x/{kind}" Target="{kind}.xml"/>"#);
        let page = format!(r#"<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="{MARGIN}" w:bottom="{MARGIN}" w:left="{MARGIN}" w:right="{MARGIN}" w:header="600" w:footer="600"/></w:sectPr>"#);
        let styles = format!(r#"<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"/><w:sz w:val="{TEXT}"/></w:rPr></w:rPrDefault></w:docDefaults>"#);
        // Those of lists have the same number as what they are based on.
        let mut lists = self.lists;
        let ids: Vec<usize> = lists.match_indices("abstractNumId=\"").filter_map(|(at, m)| lists[at + m.len()..].split('"').next()?.parse().ok()).collect();
        for id in ids {
            let _ = write!(lists, r#"<w:num w:numId="{id}"><w:abstractNumId w:val="{id}"/></w:num>"#);
        }
        let mut parts = self.parts;
        parts.insert("_rels/.rels".into(), relations(r#"<Relationship Id="main" Type="x/officeDocument" Target="word/document.xml"/>"#));
        parts.insert("word/document.xml".into(), part("document", &format!("<w:body>{}{page}</w:body>", self.body)));
        parts.insert("word/styles.xml".into(), part("styles", &styles));
        parts.insert("word/numbering.xml".into(), part("numbering", &lists));
        parts.insert("word/footnotes.xml".into(), part("footnotes", &self.notes));
        let all = ["styles", "numbering", "footnotes"].map(related).concat() + &self.relations;
        parts.insert("word/_rels/document.xml.rels".into(), relations(&all));
        parts.insert("word/_rels/footnotes.xml.rels".into(), relations(&self.relations));
        (Package::of(parts), self.headings, self.title)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pdfrond_pdf::Document;

    fn convert_with(text: &str, pictures: Pictures) -> Document {
        Document::open(crate::markdown_to_pdf(text.as_bytes(), &[], pictures).unwrap()).unwrap()
    }

    fn convert(text: &str) -> Document {
        convert_with(text, &|_| None)
    }

    fn text(document: &Document) -> String {
        let all: Vec<String> = (0..document.page_count()).map(|p| document.page_text(p).slice(0..usize::MAX).to_string()).collect();
        all.join(" ").split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// Where a word starts on the first page.
    fn find(document: &Document, word: &str) -> (f32, f32) {
        let characters = document.text(0).unwrap();
        let all: String = characters.iter().map(|c| c.text.as_str()).collect();
        let at = all.find(word).unwrap_or_else(|| panic!("no {word} in {all}"));
        let mut passed = 0;
        let found = characters.iter().find(|c| {
            passed += c.text.len();
            passed > at
        });
        found.map(|c| (c.x, c.y)).unwrap()
    }

    #[test]
    fn blocks_become_text() {
        let document = convert(
            "# Title\n\nSome *slanted* and **bold** `code`.\nSame line.\n\n> Quoted\n\n1. one\n2. two\n   - inner\n5. three\n\n- [x] done\n- [ ] open\n\n\
             | A | B |\n|---|--:|\n| 1 | 2 |\n\n```rust\nfn main() {\n    a < b && c;\n}\n```\n\n---\n\nEnd & more",
        );
        let all = text(&document);
        assert_eq!(all.matches("Title").count(), 1);
        for part in ["Some slanted and bold code. Same line.", "Quoted", "1. one", "2. two", "\u{25e6} inner", "3. three", "\u{2611} done", "\u{2610} open", "A B 1 2", "fn main() {", "a < b && c;", "End & more"] {
            assert!(all.contains(part), "no {part} in {all}");
        }
        assert_eq!(document.details().title, "Title");
        assert_eq!(text(&convert("- [ ] one\n\n- [x] two")), "\u{2610} one \u{2611} two");
        // What belongs to an item is below its text, and what is inside further in.
        assert_eq!(find(&document, "one").0.round(), find(&document, "done").0.round());
        assert!(find(&document, "inner").0 > find(&document, "two").0 + 15.0);
        assert!(find(&document, "a < b").0 > find(&document, "fn main").0 + 15.0);
    }

    #[test]
    fn headings_can_be_gone_to() {
        let filler = "Text\n\n".repeat(60);
        let document = convert(&format!("# First\n\n[down](#the-other--one) and [away](https://example.org/a?b=1&c=2), [file](other.md)\n\n{filler}## The `other` & one\n\n{filler}# Last"));
        let all = document.bookmarks();
        assert_eq!(all.iter().map(|b| (b.depth, b.title.as_str())).collect::<Vec<_>>(), [(0, "First"), (1, "The other & one"), (0, "Last")]);
        let links = document.links(0);
        assert_eq!(links.len(), 2);
        assert!(links.iter().any(|l| matches!(&l.target, pdfrond_pdf::Target::Page(page, ..) if *page > 0)));
        assert!(links.iter().any(|l| matches!(&l.target, pdfrond_pdf::Target::Address(a) if a == "https://example.org/a?b=1&c=2")));
    }

    #[test]
    fn addresses_are_found() {
        let found = |t: &'static str| bare_address(t).map(|r| &t[r]);
        assert_eq!(found("see https://a.org/x_(y), and"), Some("https://a.org/x_(y)"));
        assert_eq!(found("(www.example.org)."), Some("www.example.org"));
        assert_eq!((found("nothing http:// here"), found("awww.no")), (None, None));
        assert_eq!(convert("Go to https://example.org/a_b_c now, not `https://no.org`").links(0).len(), 1);
    }

    #[test]
    fn notes_go_below() {
        let document = convert("One[^a] two[^b] one again[^a] none[^c]\n\n[^a]: First note\n[^b]: Second **note**\n");
        let all = text(&document);
        assert!(all.contains("none[^c]") && all.contains("1 First note") && all.contains("2 Second note"), "{all}");
        assert!(find(&document, "First note").1 > 600.0);
    }

    #[test]
    fn html_shows_what_it_says() {
        let html = "<!-- not this -->\n<p align=\"center\">\n  <b>Big</b> &amp; small<br>\n  <a href=\"https://example.org\">there</a>\n</p>\n\nH<sub>2</sub>O <unknown>stays</unknown>\n\n<script>\nnor(this)\n</script>\n\n<details><summary>More</summary>\n\nInside\n\n</details>\n";
        let document = convert(html);
        let all = text(&document);
        assert_eq!(all, "Big & small there H2O stays More Inside");
        assert!(find(&document, "Big").0 > 200.0 && find(&document, "Inside").0 < 100.0);
        assert_eq!(document.links(0).len(), 1);
        assert_eq!(convert("a\n\n<div style=\"page-break-after: always\"></div>\n\nb").page_count(), 2);
    }

    #[test]
    fn pictures_come_from_beside_the_file() {
        // One red pixel.
        let red = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC";
        let asked = std::cell::RefCell::new(vec![]);
        let pictures = |name: &str| {
            asked.borrow_mut().push(name.to_string());
            (name == "my red.png").then(|| unpacked_base64(red))
        };
        let document = convert_with(&format!("![x](my%20red.png)\n\n![Build state](https://example.org/a.svg)\n\n<img src=\"data:image/png;base64,{red}\" width=\"40\">"), &pictures);
        assert_eq!(*asked.borrow(), ["my red.png", "https://example.org/a.svg"]);
        assert_eq!(text(&document), "Build state");
        let r = document.render(0, 1.0).unwrap();
        let reds = r.rgba.chunks_exact(4).filter(|p| p[0] > 200 && p[1] < 60).count();
        assert!((850..1000).contains(&reds), "{reds}");
    }

    #[test]
    fn nothing_is_too_odd() {
        for odd in [
            "", "\u{feff}", "\0\u{1}\u{fffc}", "---\ntitle: \"Said\"\n---\n", "- \n- \n", "1. ```\n   code\n   ```\n2. | a |\n   |---|\n   | b |", "[^a]: note only", "> > > - > deep", "<", "<a", "</p></p>", "<img>",
            "[a]: x\n[a]", "[x](javascript:alert(1))", "# \n# \n#", "&#0; &bogus; &#x1F600;", "<p>&\u{e4}\u{e4}\u{e4}\u{e4}\u{e4}\u{e4}\u{e4}</p>", "[^a][^a]\n\n[^a]: x[^a]\n\n    ```\n    y\n    ```",
            "|a|b|\n|-|-|\n|![x](y)|", "\u{5d0}\u{5d1} \u{6f22}\u{5b57}", "<h1 align=center>x", "<=''>",
        ] {
            assert!(convert(odd).page_count() > 0, "{odd}");
        }
        assert!(convert(&"> ".repeat(500)).page_count() > 0 && convert(&("- ".repeat(300) + "x")).page_count() > 0);
        assert!(convert("[x](javascript:alert(1))").links(0).is_empty());
        assert_eq!(convert("---\ntitle: \"Said\"\n---\n# Not this\n").details().title, "Said");
        // Written by Windows, in its older ways.
        let utf16: Vec<u8> = [0xFF, 0xFE].into_iter().chain("# Gr\u{fc}n".encode_utf16().flat_map(u16::to_le_bytes)).collect();
        let document = Document::open(crate::markdown_to_pdf(&utf16, &[], &|_| None).unwrap()).unwrap();
        assert_eq!(text(&document), "Gr\u{fc}n");
    }
}
