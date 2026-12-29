//! Tables on slides, whose look comes from a style for all of the table and what each cell says itself.
use super::body::{self, Block, Styles};
use crate::drawing::{Paint, Source};
use crate::package::{Xml, emu, parse};
use crate::table::{self, Anchor, Cell, Content, Edge, Height, Laid, Pattern, Row};
use crate::text::{Page, Writer};
use crate::theme::Rgb;
use krilla::geom::Transform;
use roxmltree::Node;

/// More rows or columns than this are not shown. PowerPoint stops at 75 of each.
const MOST: usize = 1000;

/// The style that PowerPoint gives to new tables, "Medium Style 2", and its variants by the colour that they use. Files made by
/// other programs name these without saying what they look like.
const MEDIUM_2: [(&str, &str); 7] = [
    ("{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}", "accent1"),
    ("{21E4AEA4-8DFA-4A89-87EB-49C32662AFE0}", "accent2"),
    ("{F5AB1C69-6EDB-4FF4-983F-18BD219EF322}", "accent3"),
    ("{00A15C55-8517-42AA-B614-E9B94910E393}", "accent4"),
    ("{7DF18680-E054-41AD-8BC1-D1AEF772440D}", "accent5"),
    ("{93296810-A885-4BE3-A3E7-6D5BEEA58F35}", "accent6"),
    ("{073A0DAA-6AF3-43AB-8588-CEC1D06C72B9}", "dk1"),
];

/// "No Style, Table Grid", which only has lines.
const GRID: &str = "{5940675A-B579-460E-94D1-54222C63F5DA}";

/// The definition of a style that is not in the file, if it is a known one.
fn built_in(id: &str) -> Option<String> {
    let fill = |color: &str| format!(r#"<solidFill><schemeClr val="{color}"/></solidFill>"#);
    let line = |side: &str, width: u32, color: &str| format!(r#"<{side}><ln w="{width}">{}</ln></{side}>"#, fill(color));
    let sides = |color: &str| ["left", "right", "top", "bottom", "insideH", "insideV"].map(|s| line(s, 12_700, color)).concat();
    if id.eq_ignore_ascii_case(GRID) {
        let borders = sides("tx1");
        return Some(format!("<tblStyle><wholeTbl><tcStyle><tcBdr>{borders}</tcBdr></tcStyle></wholeTbl></tblStyle>"));
    }
    let (_, color) = MEDIUM_2.iter().find(|(known, _)| id.eq_ignore_ascii_case(known))?;
    let light = |tint: u32| format!(r#"<fill><solidFill><schemeClr val="{color}"><tint val="{tint}"/></schemeClr></solidFill></fill>"#);
    let part = |name: &str, text: &str, borders: &str, fill: &str| {
        format!("<{name}>{text}<tcStyle><tcBdr>{borders}</tcBdr>{fill}</tcStyle></{name}>")
    };
    let strong = r#"<tcTxStyle b="on"><schemeClr val="lt1"/></tcTxStyle>"#;
    let full = format!("<fill>{}</fill>", fill(color));
    let parts = [
        part("wholeTbl", r#"<tcTxStyle><schemeClr val="dk1"/></tcTxStyle>"#, &sides("lt1"), &light(20_000)),
        part("band1H", "", "", &light(40_000)),
        part("band1V", "", "", &light(40_000)),
        part("lastCol", strong, "", &full),
        part("firstCol", strong, "", &full),
        part("lastRow", strong, &line("top", 38_100, "lt1"), &full),
        part("firstRow", strong, &line("bottom", 38_100, "lt1"), &full),
    ];
    Some(format!("<tblStyle>{}</tblStyle>", parts.concat()))
}

/// What is in a cell.
#[derive(Clone)]
struct Inside {
    block: Block,
    /// By how many quarters the text is turned clockwise, and how it is anchored then.
    quarters: u8,
    anchor: Anchor,
}

impl Content for Inside {
    fn height(&self) -> f32 {
        // Turned text was broken to fit into the height that the row had anyway.
        if self.quarters == 0 { self.block.height() } else { 0.0 }
    }
}

pub struct Table {
    x: f32,
    y: f32,
    rows: Vec<Laid<Inside>>,
}

impl Table {
    pub fn draw(&self, page: &mut Page) {
        let mut rows = vec![];
        let mut top = self.y;
        for row in &self.rows {
            rows.push((top, row));
            top += row.height;
        }
        table::draw(page, &rows, self.x, &mut |page, inside, [x, y, w, h]| {
            if inside.quarters == 0 {
                return inside.block.draw(page, x, y);
            }
            let free = w - inside.block.height();
            let across = match inside.anchor {
                Anchor::Top => 0.0,
                Anchor::Middle => free / 2.0,
                Anchor::Bottom => free,
            };
            page.surface.push_transform(&match inside.quarters {
                1 => Transform::from_row(0.0, 1.0, -1.0, 0.0, x + w, y),
                _ => Transform::from_row(0.0, -1.0, 1.0, 0.0, x, y + h),
            });
            inside.block.draw(page, 0.0, across);
            page.surface.pop();
        });
    }
}

/// A part of a table that a style has something for, such as the first row: its first row and column, and those after its last.
type Region = [usize; 4];

/// Which parts a cell is in, those that count more later.
fn regions(properties: Option<Node>, row: usize, column: usize, rows: usize, columns: usize) -> Vec<(&'static str, Region)> {
    let on = |name| properties.and_then(|p| p.attr(name)).is_some_and(|v| matches!(v, "1" | "true"));
    let (first_row, first_column) = (on("firstRow"), on("firstCol"));
    let (top, bottom) = (first_row && row == 0, on("lastRow") && rows > 1 && row + 1 == rows);
    let (left, right) = (first_column && column == 0, on("lastCol") && columns > 1 && column + 1 == columns);
    let (across, down) = ([row, 0, row + 1, columns], [0, column, rows, column + 1]);
    let corner = [row, column, row + 1, column + 1];
    let odd = |at: usize, first: bool| (at - first as usize) % 2 == 1;
    let banded_down = on("bandCol") && !left && !right;
    let banded_across = on("bandRow") && !top && !bottom;
    let all = [
        ("wholeTbl", true, [0, 0, rows, columns]),
        ("band1V", banded_down && !odd(column, first_column), down),
        ("band2V", banded_down && odd(column, first_column), down),
        ("band1H", banded_across && !odd(row, first_row), across),
        ("band2H", banded_across && odd(row, first_row), across),
        ("lastCol", right, down),
        ("firstCol", left, down),
        ("lastRow", bottom, across),
        ("firstRow", top, across),
        ("seCell", bottom && right, corner),
        ("swCell", bottom && left, corner),
        ("neCell", top && right, corner),
        ("nwCell", top && left, corner),
    ];
    all.into_iter().filter(|p| p.1).map(|(name, _, region)| (name, region)).collect()
}

/// One colour for a fill, as cells have no others.
fn plain(paint: Paint) -> Option<(Rgb, f32)> {
    match paint {
        Paint::Solid(color, alpha) => Some((color, alpha)),
        Paint::Gradient(g) => g.stops.get(g.stops.len() / 2).map(|s| (s.1, s.2)),
        _ => None,
    }
}

/// A border from its line, which is `Some(None)` if it says that there is none.
fn edge(source: &Source, own: &[Node], reference: Option<Node>) -> Option<Option<Edge>> {
    if reference.is_none() && !own.iter().any(|n| source.paint(*n).is_some()) {
        return None;
    }
    let Some(line) = source.line(own, reference) else { return Some(None) };
    let pattern = match line.dash.first() {
        None => Pattern::Solid,
        Some(dash) if *dash < line.width * 2.0 => Pattern::Dotted,
        Some(_) => Pattern::Dashed,
    };
    Some(plain(line.paint).map(|(color, alpha)| Edge { width: line.width, color, alpha, pattern }))
}

/// Lays out a table whose top left is at `x` and `y`. `styles` are those of all text on the slide, and `known` the table styles.
pub fn read(writer: &mut Writer, source: &Source, node: Node, known: Option<Node>, styles: &Styles, x: f32, y: f32) -> Table {
    let properties = node.child("tblPr");
    let id = properties.and_then(|p| p.child("tableStyleId")).and_then(|n| n.text()).unwrap_or_default().trim();
    let in_file = known.and_then(|k| k.all("tblStyle").find(|s| s.attr("styleId").is_some_and(|i| i.eq_ignore_ascii_case(id))));
    let text = if in_file.is_none() { built_in(id) } else { None };
    let built_in = text.as_ref().and_then(|t| parse(t).ok());
    let style = in_file.or_else(|| built_in.as_ref().map(|d| d.root_element()));

    let columns = node.child("tblGrid").into_iter().flat_map(|g| g.children().filter(|n| n.is("gridCol"))).take(MOST);
    let columns: Vec<f32> = columns.map(|c| emu(c.num("w").unwrap_or(0.0)).clamp(0.0, 10_000.0)).collect();
    let all: Vec<Vec<Node>> = node.all("tr").take(MOST).map(|r| r.all("tc").take(columns.len()).collect()).collect();
    let heights = node.all("tr").take(MOST).map(|r| emu(r.num("h").unwrap_or(0.0)).clamp(0.0, 10_000.0));

    // What cells say themselves about their borders. It also counts for the cell on the other side.
    let own_edge = |row: usize, column: usize, side: usize| {
        let line = all.get(row)?.get(column)?.child("tcPr")?.child(["lnL", "lnT", "lnR", "lnB"][side])?;
        edge(source, &[line], None)
    };
    let mut rows = vec![];
    for (r, (row, height)) in all.iter().zip(heights).enumerate() {
        let mut cells = vec![];
        for (c, cell) in row.iter().enumerate() {
            let merged = |name| matches!(cell.attr(name), Some("1" | "true"));
            if merged("hMerge") || merged("vMerge") {
                continue;
            }
            let count = |name, most: usize| (cell.num(name).unwrap_or(1.0).max(1.0) as usize).min(most.max(1));
            let (span, down) = (count("gridSpan", columns.len() - c), count("rowSpan", all.len() - r));
            let own = cell.child("tcPr");
            // The parts of the style that this cell is in, those that count most first.
            let regions = regions(properties, r, c, all.len(), columns.len()).into_iter().rev();
            let parts: Vec<(Node, Region)> = regions.filter_map(|(name, at)| Some((style?.child(name)?, at))).collect();

            let filled = |node: Node| node.child("fill").and_then(|f| source.paint(f)).or_else(|| source.styled(node.child("fillRef")?));
            let paint = own.and_then(|p| source.paint(p));
            let paint = paint.or_else(|| parts.iter().find_map(|(part, _)| filled(part.child("tcStyle")?)));
            let paint = paint.or_else(|| filled(style?.child("tblBg")?));

            let (below, after) = (r + down, c + span);
            let styled_edge = |side: usize| {
                parts.iter().find_map(|(part, [top, left, bottom, right])| {
                    let outside = [c == *left, r == *top, after >= *right, below >= *bottom][side];
                    let name = if outside { ["left", "top", "right", "bottom"][side] } else { ["insideV", "insideH"][side % 2] };
                    let node = part.child("tcStyle")?.child("tcBdr")?.child(name)?;
                    match node.child("ln") {
                        Some(line) => edge(source, &[line], None),
                        None => edge(source, &[], Some(node.child("lnRef")?)),
                    }
                })
            };
            let borders = std::array::from_fn(|side| {
                // The last of merged cells has the borders that are there. After that comes what the next cell says.
                let (far, next) = match side {
                    table::LEFT => (None, c.checked_sub(1).and_then(|c| own_edge(r, c, table::RIGHT))),
                    table::TOP => (None, r.checked_sub(1).and_then(|r| own_edge(r, c, table::BOTTOM))),
                    table::RIGHT => (own_edge(r, after - 1, side), own_edge(r, after, table::LEFT)),
                    _ => (own_edge(below - 1, c, side), own_edge(below, c, table::TOP)),
                };
                own_edge(r, c, side).or(far).or(next).or_else(|| styled_edge(side)).flatten()
            });

            let margin = |name, or: f32| emu(own.and_then(|p| p.num(name)).unwrap_or(or)).clamp(0.0, 1000.0);
            let margins = [margin("marL", 91_440.0), margin("marT", 45_720.0), margin("marR", 91_440.0), margin("marB", 45_720.0)];
            let quarters = body::quarters(own.and_then(|p| p.attr("vert")));
            let width = match quarters {
                0 => table::room(&columns, c, span, &margins),
                _ => (height - margins[table::TOP] - margins[table::BOTTOM]).max(1.0),
            };
            let anchor = body::anchor(own.and_then(|p| p.attr("anchor")));
            let content = cell.child("txBody").map(|text| {
                let mut styles = styles.clone();
                styles.lists.insert(0, text.child("lstStyle").unwrap_or(text));
                for style in parts.iter().filter_map(|(part, _)| part.child("tcTxStyle")) {
                    let yes = |name| style.attr(name).filter(|v| *v != "def").map(|v| v == "on");
                    let base = &mut styles.base;
                    base.bold = base.bold.or(yes("b"));
                    base.italic = base.italic.or(yes("i"));
                    base.color = base.color.or_else(|| source.color(style)).or_else(|| source.color(style.child("fontRef")?));
                }
                Inside { block: body::lay_out(writer, source, text, &styles, width, true), quarters, anchor }
            });
            let anchor = if quarters == 0 { anchor } else { Anchor::Top };
            cells.push(Cell { column: c, span, rows: down, margins, fill: paint.and_then(plain), borders, anchor, content });
        }
        rows.push(Row { height: Height::AtLeast(height), cells, whole: true });
    }
    Table { x, y, rows: table::rows(&columns, rows) }
}
