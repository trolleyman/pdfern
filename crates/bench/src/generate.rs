//! `gen`: a synthetic PDF, written by hand. Content streams are not compressed.

use crate::Result;
use std::fmt::Write as _;
use std::fs::File;
use std::io::{BufWriter, Write};

const SIZES: [(u32, u32); 7] =
    [(612, 792), (595, 842), (792, 612), (420, 595), (842, 1191), (612, 1008), (500, 500)];
const WORDS: [&str; 24] = [
    "the", "page", "render", "of", "vector", "and", "document", "in", "glyph", "to", "matrix",
    "stream", "object", "with", "colour", "is", "outline", "for", "reference", "a", "table",
    "decoder", "position", "layout",
];
/// Pages per node of the two-level page tree.
const FANOUT: usize = 64;
// Fixed object numbers. Page tree nodes follow, then a page and a content object for each page.
const CATALOG: usize = 1;
const PAGES: usize = 2;
const REGULAR: usize = 3;
const BOLD: usize = 4;
const FIRST_NODE: usize = 5;

pub fn run(pages: usize, out: &str) -> Result<()> {
    if pages == 0 {
        return Err("need at least one page".into());
    }
    let fail = |e: std::io::Error| format!("{out}: {e}");
    let mut file = BufWriter::new(File::create(out).map_err(fail)?);
    write_pdf(pages, &mut file).and_then(|()| file.flush()).map_err(fail)
}

fn write_pdf(pages: usize, out: &mut impl Write) -> std::io::Result<()> {
    let nodes = pages.div_ceil(FANOUT);
    let first_page = FIRST_NODE + nodes;
    let page_id = |page: usize| first_page + page * 2;
    let refs = |ids: &mut dyn Iterator<Item = usize>| {
        ids.map(|id| format!("{id} 0 R")).collect::<Vec<_>>().join(" ")
    };

    let mut pdf = Writer { out, pos: 0, offsets: vec![] };
    // The second line marks the file as binary.
    pdf.write(b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n")?;
    pdf.object(CATALOG, &format!("<< /Type /Catalog /Pages {PAGES} 0 R >>"))?;
    let kids = refs(&mut (FIRST_NODE..first_page));
    pdf.object(PAGES, &format!("<< /Type /Pages /Count {pages} /Kids [{kids}] >>"))?;
    for (id, name) in [(REGULAR, "Helvetica"), (BOLD, "Times-Bold")] {
        let font = format!(
            "<< /Type /Font /Subtype /Type1 /BaseFont /{name} /Encoding /WinAnsiEncoding >>"
        );
        pdf.object(id, &font)?;
    }
    for node in 0..nodes {
        let range = node * FANOUT..pages.min((node + 1) * FANOUT);
        let count = range.len();
        let kids = refs(&mut range.map(page_id));
        let body = format!("<< /Type /Pages /Parent {PAGES} 0 R /Count {count} /Kids [{kids}] >>");
        pdf.object(FIRST_NODE + node, &body)?;
    }
    for page in 0..pages {
        let (width, height) = SIZES[page % SIZES.len()];
        let (id, parent) = (page_id(page), FIRST_NODE + page / FANOUT);
        pdf.object(
            id,
            &format!(
                "<< /Type /Page /Parent {parent} 0 R /MediaBox [0 0 {width} {height}] \
                 /Resources << /Font << /F1 {REGULAR} 0 R /F2 {BOLD} 0 R >> >> \
                 /Contents {} 0 R >>",
                id + 1
            ),
        )?;
        let content = content(page, width, height);
        let length = content.len();
        pdf.object(id + 1, &format!("<< /Length {length} >>\nstream\n{content}\nendstream"))?;
    }
    pdf.finish()
}

fn content(page: usize, width: u32, height: u32) -> String {
    let mut random = Random(page as u64 + 1);
    let mut s = String::new();
    let (width, height) = (width as i32, height as i32);
    let _ = writeln!(s, "BT /F2 20 Tf 0.1 0.2 0.5 rg 40 {} Td (Page {}) Tj ET", height - 50, page + 1);
    // Text fills the page down to the drawing.
    let _ = writeln!(s, "BT /F1 10 Tf 0 g 13 TL 40 {} Td", height - 75);
    for _ in 0..(height - 75 - 190) / 13 {
        let mut line = String::new();
        while line.len() < (width as usize - 80) / 6 {
            line.push_str(WORDS[random.below(WORDS.len() as u32) as usize]);
            line.push(' ');
        }
        let _ = writeln!(s, "({}) Tj T*", line.trim_end());
    }
    s.push_str("ET\n");
    // A bar chart, then stroked curves over it.
    let bars = (width - 80) / 20;
    for bar in 0..bars {
        let (r, g, b) = (random.below(100), random.below(100), random.below(100));
        let tall = 10 + random.below(120);
        let _ = writeln!(s, "0.{r:02} 0.{g:02} 0.{b:02} rg {} 40 14 {tall} re f", 40 + bar * 20);
    }
    let _ = writeln!(s, "0 G 1 w 40 40 {} 130 re S", width - 80);
    for curve in 0..12 {
        let mut y = || 40 + random.below(130);
        let (start, one, two, end) = (y(), y(), y(), y());
        let _ = writeln!(
            s,
            "0.8 0.{:02} 0.2 RG {} w 40 {start} m {} {one} {} {two} {} {end} c S",
            curve * 8,
            1 + curve % 3,
            width / 3,
            width * 2 / 3,
            width - 40
        );
    }
    s
}

struct Writer<'a, W: Write> {
    out: &'a mut W,
    pos: usize,
    /// Byte offset of each object, starting with object 1.
    offsets: Vec<usize>,
}

impl<W: Write> Writer<'_, W> {
    fn write(&mut self, data: &[u8]) -> std::io::Result<()> {
        self.pos += data.len();
        self.out.write_all(data)
    }

    /// Objects must be written in order of their number.
    fn object(&mut self, id: usize, body: &str) -> std::io::Result<()> {
        self.offsets.push(self.pos);
        assert_eq!(id, self.offsets.len());
        self.write(format!("{id} 0 obj\n{body}\nendobj\n").as_bytes())
    }

    fn finish(mut self) -> std::io::Result<()> {
        let start = self.pos;
        let size = self.offsets.len() + 1;
        // Every entry is exactly 20 bytes.
        let mut table = format!("xref\n0 {size}\n0000000000 65535 f \n");
        for offset in &self.offsets {
            let _ = writeln!(table, "{offset:010} 00000 n ");
        }
        let _ = write!(
            table,
            "trailer\n<< /Size {size} /Root {CATALOG} 0 R >>\nstartxref\n{start}\n%%EOF\n"
        );
        self.write(table.as_bytes())
    }
}

/// A small generator (splitmix64), so that the same arguments always give the same file.
struct Random(u64);

impl Random {
    fn below(&mut self, limit: u32) -> u32 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) % u64::from(limit)) as u32
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn xref_offsets_point_at_their_objects() {
        let mut pdf = vec![];
        super::write_pdf(130, &mut pdf).unwrap();
        // The binary marker is not UTF-8 and lossy decoding would move the offsets.
        let text: String = pdf.iter().map(|&b| if b.is_ascii() { b as char } else { '?' }).collect();
        let start: usize = text.lines().rev().nth(1).unwrap().parse().unwrap();
        let mut lines = text[start..].lines().skip(3);
        for id in 1..=(4 + 3 + 260) {
            let offset: usize = lines.next().unwrap()[..10].parse().unwrap();
            assert!(text[offset..].starts_with(&format!("{id} 0 obj\n")), "object {id}");
        }
        assert_eq!(lines.next(), Some("trailer"));
    }
}
