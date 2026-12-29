//! Charts, drawn from the values that the file keeps next to them. Simple ones look much as in Office, the others at least show
//! what is in them. Word and PowerPoint share these.
use crate::drawing::geometry::{Geometry, Outline, Step, ellipse};
use crate::drawing::{Frame, Line, Paint, Shape, Source};
use crate::lines::{self, Format, Lines};
use crate::package::{Xml, parse};
use crate::text::{Align, Look, Page, Run, Writer};
use crate::theme::Rgb;
use krilla::geom::Transform;
use krilla::paint::{LineCap, LineJoin};
use roxmltree::Node;

/// More values or series than these are not shown.
const MOST_VALUES: usize = 5_000;
const MOST_SERIES: usize = 200;

/// Shapes and texts, ready to be drawn at the top left of the surface.
#[derive(Default)]
pub struct Chart {
    marks: Vec<Mark>,
}

enum Mark {
    Shape(Shape),
    /// With the left and top, and whether it goes upwards.
    Text(Lines, f32, f32, bool),
}

impl Chart {
    pub fn draw(&self, page: &mut Page) {
        for mark in &self.marks {
            match mark {
                Mark::Shape(shape) => shape.draw(page),
                Mark::Text(lines, x, y, false) => lines.draw(page, *x, *y),
                Mark::Text(lines, x, y, true) => {
                    page.surface.push_transform(&Transform::from_row(0.0, -1.0, 1.0, 0.0, *x, *y));
                    lines.draw(page, 0.0, 0.0);
                    page.surface.pop();
                }
            }
        }
    }
}

/// Which text is what: around a point, or next to it.
#[derive(Clone, Copy, PartialEq)]
enum At {
    Left,
    Middle,
    Right,
}

struct Series<'a> {
    name: String,
    node: Node<'a, 'a>,
    /// For its colour.
    index: usize,
    values: Vec<Option<f32>>,
    /// Where they are from left to right, if not simply one after the other.
    places: Vec<Option<f32>>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Column,
    Bar,
    Line,
    Area,
    Pie,
    Scatter,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Stack {
    No,
    Sum,
    Share,
}

/// Series that are drawn the same way. A chart can have several, such as columns with a line.
struct Plot<'a> {
    node: Node<'a, 'a>,
    kind: Kind,
    stack: Stack,
    series: Vec<Series<'a>>,
    /// Its values are at the right, with a scale of their own.
    second: bool,
}

/// The values along an axis.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Scale {
    low: f32,
    high: f32,
    step: f32,
}

impl Scale {
    fn new(low: f32, high: f32, fixed: [Option<f32>; 3], count: f32) -> Scale {
        let [least, most, step] = fixed;
        let (mut low, mut high) = (if low.is_finite() { low } else { 0.0 }, if high.is_finite() { high } else { 1.0 });
        // The axis starts at 0 unless the values are far from it and close to each other.
        if low > 0.0 && (high - low) > high / 6.0 {
            low = 0.0;
        }
        if high < 0.0 && (high - low) > -low / 6.0 {
            high = 0.0;
        }
        (low, high) = (least.unwrap_or(low), most.unwrap_or(high));
        if high <= low {
            high = low + low.abs().max(1.0);
        }
        let rough = (high - low) / count;
        let unit = 10f32.powf(rough.log10().floor());
        let nice = [1.0, 2.0, 5.0, 10.0].into_iter().map(|v| v * unit).find(|v| *v >= rough * 0.999).unwrap_or(rough);
        let step = step.filter(|s| *s > 0.0 && (high - low) / s < 100.0).unwrap_or(nice).max(f32::MIN_POSITIVE);
        let low = least.unwrap_or((low / step).floor() * step);
        // The highest value does not touch the top.
        let above = if high > 0.0 && most.is_none() { high + (high - low) * 0.04 } else { high };
        let high = most.unwrap_or((above / step).ceil() * step);
        if high > low && high.is_finite() && low.is_finite() { Scale { low, high, step } } else { Scale { low: 0.0, high: 1.0, step: 0.2 } }
    }

    fn ticks(&self) -> impl Iterator<Item = f32> + '_ {
        let count = ((self.high - self.low) / self.step + 0.01).floor().clamp(0.0, 100.0) as usize;
        (0..=count).map(|i| {
            let v = self.low + self.step * i as f32;
            if v.abs() < self.step * 0.001 { 0.0 } else { v }
        })
    }

    /// How far along the axis a value is, from 0 to 1.
    fn part(&self, v: f32) -> f32 {
        ((v - self.low) / (self.high - self.low)).clamp(0.0, 1.0)
    }
}

/// A number as its format wants it. Only the common parts of formats are known: decimals, thousands, percent and signs around.
fn number(v: f32, format: &str) -> String {
    let format = format.split(';').next().unwrap_or_default();
    let percent = format.contains('%');
    let v = if percent { v as f64 * 100.0 } else { v as f64 };
    if format.is_empty() || format == "General" || !format.contains(['0', '#']) {
        // Without the noise of numbers that can not be written exactly.
        let text = format!("{:.*}", (6 - v.abs().max(1.0).log10() as i32).clamp(0, 6) as usize, v);
        return if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.').to_string() } else { text };
    }
    let decimals = format.split_once('.').map_or(0, |(_, after)| after.chars().take_while(|c| matches!(c, '0' | '#')).count()).min(10);
    let text = format!("{:.*}", decimals, v.abs());
    let (whole, rest) = text.split_once('.').map_or((text.as_str(), String::new()), |(w, r)| (w, format!(".{r}")));
    let mut grouped = String::new();
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 && format.contains(",#") {
            grouped.push(',');
        }
        grouped.push(c);
    }
    let sign = if v < 0.0 && text.contains(|c| ('1'..='9').contains(&c)) { "-" } else { "" };
    let money = |part: &str| -> String { part.chars().filter(|c| "$\u{20ac}\u{a3}\u{a5}".contains(*c)).take(1).collect() };
    let at = format.find(['0', '#']).unwrap_or(0);
    let (before, after) = (money(&format[..at]), money(&format[at..]));
    format!("{sign}{before}{grouped}{rest}{after}{}", if percent { "%" } else { "" })
}

/// The values of a `val`, `cat` or `tx`, in their places.
fn points<'a>(node: Option<Node<'a, '_>>) -> Vec<Option<&'a str>> {
    let cache = node.and_then(|n| n.descendants().find(|n| ["strCache", "numCache", "strLit", "numLit", "lvl"].iter().any(|k| n.is(k))));
    let Some(cache) = cache else { return vec![] };
    let mut all = vec![];
    for (i, point) in cache.children().filter(|n| n.is("pt")).enumerate().take(MOST_VALUES) {
        let at = point.num("idx").map_or(i, |v| v.max(0.0) as usize);
        if at < MOST_VALUES {
            all.resize(all.len().max(at + 1), None);
            all[at] = point.child("v").and_then(|v| v.text());
        }
    }
    all
}

fn numbers(node: Option<Node>) -> Vec<Option<f32>> {
    points(node).into_iter().map(|v| v?.trim().parse::<f32>().ok().filter(|v| v.is_finite())).collect()
}

/// Everything needed to put things on a chart.
struct Drawer<'s, 'w> {
    source: Source<'s>,
    writer: &'w mut Writer,
    chart: Chart,
    size: [f32; 2],
    look: Look,
}

/// The light line that axes and grids have.
fn thin(color: Rgb) -> Line {
    Line { paint: Paint::Solid(color, 1.0), width: 0.75, dash: vec![], cap: LineCap::Butt, join: LineJoin::Round, start: None, end: None }
}

const LIGHT: Rgb = [217; 3];

impl Drawer<'_, '_> {
    /// The look of a text, which can differ from that of the rest of the chart.
    fn look(&self, properties: Option<Node>, larger: f32) -> Look {
        let mut look = self.look.clone();
        look.size *= larger;
        let Some(node) = properties.and_then(|p| p.descendants().find(|n| n.is("defRPr") || n.is("rPr"))) else { return look };
        look.size = node.num("sz").map_or(look.size, |v| (v / 100.0).clamp(1.0, 200.0));
        look.bold = node.attr("b").map_or(look.bold, |v| v == "1");
        look.italic = node.attr("i").map_or(look.italic, |v| v == "1");
        let font = node.child("latin").and_then(|l| l.attr("typeface")).map(|f| self.source.theme.font(f));
        if let Some(font) = font.filter(|f| !f.is_empty()) {
            look.font = font.to_string();
        }
        if let Some((color, _)) = node.child("solidFill").and_then(|f| self.source.color(f)) {
            look.color = color;
        }
        look
    }

    fn lay_out(&mut self, text: &str, look: &Look, width: Option<f32>, align: Align) -> Lines {
        let runs = [Run { text: text.to_string(), look: look.clone() }];
        let mut format = Format { align, ..Default::default() };
        format.width = width.unwrap_or_else(|| lines::widths(self.writer, &runs, &format).0 + 0.1);
        lines::lay_out(self.writer, &runs, &format)
    }

    fn width(&mut self, text: &str, look: &Look) -> f32 {
        let runs = [Run { text: text.to_string(), look: look.clone() }];
        lines::widths(self.writer, &runs, &Format::default()).0
    }

    /// Text in one line, whose middle is at a height.
    fn label(&mut self, text: &str, look: &Look, x: f32, middle: f32, at: At) {
        if text.is_empty() {
            return;
        }
        let lines = self.lay_out(text, look, None, Align::Left);
        let width = lines.lines.iter().map(|l| l.width).fold(0.0, f32::max);
        let x = match at {
            At::Left => x,
            At::Middle => x - width / 2.0,
            At::Right => x - width,
        };
        let y = middle - lines.height() / 2.0;
        self.chart.marks.push(Mark::Text(lines, x, y, false));
    }

    fn area(&mut self, [x, y, w, h]: [f32; 4], paint: Paint, line: Option<Line>) {
        let frame = Frame { x, y, w, h, ..Default::default() };
        self.chart.marks.push(Mark::Shape(Shape { frame, geometry: Geometry::rectangle(w, h), paint, line }));
    }

    /// A shape by its outline on the chart.
    fn steps(&mut self, steps: Vec<Step>, paint: Paint, line: Option<Line>) {
        let [w, h] = self.size;
        let outline = Outline { steps, tone: Some(0.0), stroked: true };
        let geometry = Geometry { outlines: vec![outline], text: [0.0, 0.0, w, h] };
        self.chart.marks.push(Mark::Shape(Shape { frame: Frame { w, h, ..Default::default() }, geometry, paint, line }));
    }

    fn line(&mut self, from: (f32, f32), to: (f32, f32), line: Line) {
        self.steps(vec![Step::Move(from), Step::Line(to)], Paint::Nothing, Some(line));
    }

    /// The colour that Office gives to the series or slice with this number.
    fn color(&self, index: usize) -> Rgb {
        let name = format!("accent{}", index % 6 + 1);
        let color = self.source.theme.colors.get(&(self.source.map)(&name)).copied().unwrap_or([68, 114, 196]);
        // Those after the sixth are darker and then lighter.
        let (to, much) = [(0.0, 0.0), (0.0, 0.4), (255.0, 0.4), (0.0, 0.2)][index / 6 % 4];
        color.map(|c| (c as f32 + (to - c as f32) * much) as u8)
    }

    /// How a value is filled and outlined: what it says itself, or its series.
    fn paint(&self, series: &Series, point: Option<usize>, color: usize) -> (Paint, Option<Line>) {
        let at = |node: &Node, i: usize| node.is("dPt") && node.child("idx").and_then(|n| n.num("val")) == Some(i as f32);
        let own = point.and_then(|i| series.node.children().find(|n| at(n, i)));
        let own = own.and_then(|p| p.child("spPr"));
        let all = [own, series.node.child("spPr")];
        let paint = all.iter().flatten().find_map(|p| self.source.paint(*p)).unwrap_or(Paint::Solid(self.color(color), 1.0));
        let line = all.iter().flatten().find_map(|p| p.child("ln")).and_then(|l| self.source.line(&[l], None));
        (paint, line)
    }

    /// The line of a series that is a line.
    fn stroke(&self, series: &Series) -> Option<Line> {
        let mut line = Line { width: 2.25, cap: LineCap::Round, ..thin(self.color(series.index)) };
        if let Some(node) = series.node.child("spPr").and_then(|p| p.child("ln")) {
            if let Some(own) = self.source.line(&[node], None) {
                return Some(own);
            }
            if node.child("noFill").is_some() {
                return None;
            }
            line.width = node.num("w").map_or(line.width, |w| crate::package::emu(w).clamp(0.2, 100.0));
        }
        Some(line)
    }
}

/// All text in the paragraphs of a title.
fn title_text(title: Node) -> String {
    let rich = title.child("tx").and_then(|t| t.child("rich"));
    match rich {
        Some(rich) => {
            let paragraph = |p: Node| -> String { p.descendants().filter(|n| n.is("t")).filter_map(|t| t.text()).collect() };
            rich.children().filter(|n| n.is("p")).map(paragraph).collect::<Vec<_>>().join("\n")
        }
        None => title.descendants().filter(|n| n.is("v")).filter_map(|v| v.text()).collect(),
    }
}

/// A light frame with a name, for what can not be drawn.
pub fn empty(writer: &mut Writer, source: &Source, name: &str, [w, h]: [f32; 2]) -> Chart {
    let look = Look { font: font(source), size: 12.0, color: [89; 3], ..Default::default() };
    let mut on = Drawer { source: *source, writer, chart: Chart::default(), size: [w, h], look: look.clone() };
    on.area([0.0, 0.0, w, h], Paint::Nothing, Some(thin(LIGHT)));
    let lines = on.lay_out(name, &look, Some(w), Align::Center);
    let top = (h - lines.height()) / 2.0;
    on.chart.marks.push(Mark::Text(lines, 0.0, top, false));
    on.chart
}

fn font(source: &Source) -> String {
    if source.theme.minor.is_empty() { "Arial".into() } else { source.theme.minor.clone() }
}

/// The kinds of charts that are drawn, some of them as a simpler one.
fn kind(node: Node) -> Option<Kind> {
    Some(match node.tag_name().name() {
        "barChart" | "bar3DChart" if node.val("barDir") == Some("bar") => Kind::Bar,
        "barChart" | "bar3DChart" => Kind::Column,
        "lineChart" | "line3DChart" | "stockChart" | "radarChart" => Kind::Line,
        "areaChart" | "area3DChart" => Kind::Area,
        "pieChart" | "pie3DChart" | "ofPieChart" | "doughnutChart" => Kind::Pie,
        "scatterChart" | "bubbleChart" => Kind::Scatter,
        _ => return None,
    })
}

/// Reads the chart in a part, and lays it out in a size.
pub fn read(writer: &mut Writer, source: &Source, part: &str, [w, h]: [f32; 2]) -> Option<Chart> {
    let text = source.package.text(part)?;
    let xml = parse(&text).ok()?;
    let root = xml.root_element();
    let node = root.child("chart")?;
    let area = node.child("plotArea")?;
    let relations = source.package.relations(part);
    let source = Source { relations: &relations, ..*source };

    let text_color = source.theme.colors.get(&(source.map)("tx1")).copied().unwrap_or_default();
    // Charts write in a lighter colour than the rest.
    let color = text_color.map(|c| (c as f32 + (127.0 - c as f32) * 0.6) as u8);
    let look = Look { font: font(&source), size: 10.0, color, ..Default::default() };
    let mut on = Drawer { source, writer, chart: Chart::default(), size: [w, h], look };
    on.look = on.look(root.child("txPr"), 1.0);
    let plots = plots(area);
    let title = node.child("title").map(title_text).filter(|t| !t.trim().is_empty());
    // With a single series, its name is the title.
    let mut names = plots.iter().flat_map(|p| &p.series).map(|s| s.name.clone());
    let single = names.next().filter(|n| names.next().is_none() && !n.is_empty()).unwrap_or("Chart Title".into());
    let title = title.or_else(|| node.child("title").map(|_| single));
    if plots.is_empty() || w < 20.0 || h < 20.0 {
        return Some(empty(on.writer, &source, &title.unwrap_or_default(), [w, h]));
    }

    let frame = root.child("spPr");
    let paint = frame.and_then(|p| source.paint(p)).unwrap_or(Paint::Nothing);
    let line = frame.and_then(|p| p.child("ln")).and_then(|l| source.line(&[l], None));
    on.area([0.0, 0.0, w, h], paint, line);
    let gap = (w.min(h) * 0.03).clamp(3.0, 12.0);
    let mut inner = [gap, gap, w - gap, h - gap];
    if let Some(title) = title {
        let node = node.child("title");
        let look = on.look(node.and_then(|t| t.child("tx").or(t.child("txPr"))), 1.4);
        let lines = on.lay_out(&title, &look, Some(w - 2.0 * gap), Align::Center);
        let height = lines.height();
        on.chart.marks.push(Mark::Text(lines, gap, gap, false));
        if !node.is_some_and(|t| t.flag("overlay") == Some(true)) {
            inner[1] += height + gap;
        }
    }
    let categories = plots.iter().flat_map(|p| &p.series).map(|s| points(s.node.child("cat"))).max_by_key(Vec::len).unwrap_or_default();
    let categories: Vec<String> = categories.into_iter().map(|c| c.unwrap_or_default().to_string()).collect();
    if let Some(legend) = node.child("legend") {
        on.legend(legend, &plots, &categories, &mut inner, gap);
    }
    if inner[2] - inner[0] < 10.0 || inner[3] - inner[1] < 10.0 {
        return Some(on.chart);
    }
    if plots[0].kind == Kind::Pie {
        on.pie(&plots[0], inner);
    } else {
        on.axes(area, &plots, categories, inner, gap);
    }
    Some(on.chart)
}

fn plots<'a>(area: Node<'a, 'a>) -> Vec<Plot<'a>> {
    // The first axis with values is the one at the left.
    let axes: Vec<&str> = area.children().filter(|n| n.is("valAx")).filter_map(|n| n.val("axId")).collect();
    let mut all: Vec<Plot> = vec![];
    let mut count = 0;
    for node in area.children().filter(|n| n.is_element()) {
        let Some(kind) = kind(node) else { continue };
        let stack = match node.val("grouping") {
            Some("stacked") => Stack::Sum,
            Some("percentStacked") => Stack::Share,
            _ => Stack::No,
        };
        let mut series = vec![];
        for (i, ser) in node.children().filter(|n| n.is("ser")).enumerate() {
            count += 1;
            if count > MOST_SERIES {
                break;
            }
            let tx = ser.child("tx");
            let name = points(tx).into_iter().flatten().next().or_else(|| tx?.child("v")?.text()).unwrap_or_default().to_string();
            let index = ser.child("idx").and_then(|n| n.num("val")).map_or(i, |v| v.clamp(0.0, 1e4) as usize);
            let values = numbers(ser.child("val").or(ser.child("yVal")));
            series.push(Series { name, node: ser, index, values, places: numbers(ser.child("xVal")) });
        }
        let ids: Vec<&str> = node.children().filter(|n| n.is("axId")).filter_map(|n| n.attr("val")).collect();
        let second = kind != Kind::Scatter && axes.len() > 1 && ids.contains(&axes[1]);
        if series.iter().any(|s| s.values.iter().any(Option::is_some)) {
            all.push(Plot { node, kind, stack, series, second });
        }
    }
    all
}

impl Drawer<'_, '_> {
    /// Puts the legend at its side, and takes its room from `inner`.
    fn legend(&mut self, node: Node, plots: &[Plot], categories: &[String], inner: &mut [f32; 4], gap: f32) {
        let look = self.look(node.child("txPr"), 1.0);
        // For each entry its name, colour, and whether it is a line.
        let mut entries: Vec<(String, Paint, bool)> = vec![];
        for plot in plots {
            if plot.kind == Kind::Pie {
                let Some(series) = plot.series.first() else { continue };
                let name = |i: usize| categories.get(i).cloned().unwrap_or_else(|| (i + 1).to_string());
                let entry = |i: usize| (name(i), self.paint(series, Some(i), i).0, false);
                entries.extend((0..series.values.len()).map(entry));
                continue;
            }
            for (i, series) in plot.series.iter().enumerate() {
                let name = if series.name.is_empty() { format!("Series{}", i + 1) } else { series.name.clone() };
                let line = matches!(plot.kind, Kind::Line | Kind::Scatter);
                let paint = if line { self.stroke(series).map(|l| l.paint) } else { None };
                entries.push((name, paint.unwrap_or_else(|| self.paint(series, None, series.index).0), line));
            }
        }
        entries.truncate(60);
        let (height, sign) = (look.size * 1.5, look.size * 0.7);
        let widths: Vec<f32> = entries.iter().map(|e| self.width(&e.0, &look) + sign * 2.8).collect();
        let place = node.val("legendPos").unwrap_or("r");
        // Places for all of them: next to each other in rows, or below each other.
        let mut places = vec![];
        if matches!(place, "t" | "b") {
            let room = inner[2] - inner[0];
            let mut rows: Vec<(f32, Vec<f32>)> = vec![(0.0, vec![])];
            for width in widths {
                if rows.last().is_some_and(|r| !r.1.is_empty() && r.0 + width > room) {
                    rows.push((0.0, vec![]));
                }
                if let Some(row) = rows.last_mut() {
                    row.1.push(row.0);
                    row.0 += width;
                }
            }
            let all = (rows.len() as f32 * height).min((inner[3] - inner[1]) / 2.0);
            let top = if place == "t" { inner[1] } else { inner[3] - all };
            for (i, (width, starts)) in rows.iter().enumerate() {
                let left = inner[0] + (room - width) / 2.0;
                places.extend(starts.iter().map(|x| (left + x, top + (i as f32 + 0.5) * height)));
            }
            if place == "t" { inner[1] += all + gap } else { inner[3] -= all + gap }
        } else {
            let width = widths.iter().copied().fold(0.0, f32::max).min((inner[2] - inner[0]) * 0.4);
            let left = if place == "l" { inner[0] } else { inner[2] - width };
            let middle = (inner[1] + inner[3]) / 2.0 - entries.len() as f32 * height / 2.0;
            let top = if place == "tr" { inner[1] } else { middle.max(inner[1]) };
            places.extend((0..entries.len()).map(|i| (left, top + (i as f32 + 0.5) * height)));
            if place == "l" { inner[0] += width + gap } else { inner[2] -= width + gap }
        }
        for ((name, paint, line), (x, y)) in entries.into_iter().zip(places) {
            if y > self.size[1] {
                break;
            }
            let thick = if line { 2.25 } else { sign };
            self.area([x + sign * 0.5, y - thick / 2.0, sign * if line { 1.4 } else { 1.0 }, thick], paint, None);
            self.label(&name, &look, x + sign * 2.1, y, At::Left);
        }
    }

    fn pie(&mut self, plot: &Plot, [left, top, right, bottom]: [f32; 4]) {
        let size = plot.node.child("holeSize").and_then(|n| n.num("val")).unwrap_or(50.0) / 100.0;
        let hole = if plot.node.is("doughnutChart") { size } else { 0.0 };
        // Several rings are possible, but only with a hole.
        let rings = if hole > 0.0 { &plot.series[..] } else { &plot.series[..1] };
        let (cx, cy) = ((left + right) / 2.0, (top + bottom) / 2.0);
        let radius = (right - left).min(bottom - top) / 2.0 * 0.95;
        let first = plot.node.child("firstSliceAng").and_then(|n| n.num("val")).unwrap_or(0.0) - 90.0;
        let thick = radius * (1.0 - hole.clamp(0.0, 0.9)) / rings.len() as f32;
        for (ring, series) in rings.iter().enumerate() {
            let outer = radius - thick * (rings.len() - 1 - ring) as f32;
            let inner = if hole > 0.0 { outer - thick } else { 0.0 };
            let sum: f32 = series.values.iter().flatten().map(|v| v.abs()).sum();
            if !sum.is_finite() || sum <= 0.0 {
                continue;
            }
            let mut angle = first;
            for (i, value) in series.values.iter().enumerate() {
                let share = value.unwrap_or(0.0).abs() / sum;
                let sweep = share * 360.0;
                if sweep <= 0.0 {
                    continue;
                }
                let (paint, line) = self.paint(series, Some(i), i);
                self.steps(slice(cx, cy, outer, inner, angle, sweep), paint, line);
                let middle = (angle + sweep / 2.0).to_radians();
                if let Some((text, look)) = self.data_label(plot, series, value.unwrap_or(0.0), Some(share)) {
                    let out = if inner > 0.0 { (inner + outer) / 2.0 } else { outer * 0.7 };
                    self.label(&text, &look, cx + out * middle.cos(), cy + out * middle.sin(), At::Middle);
                }
                angle += sweep;
            }
        }
    }

    /// What stands at a value, if anything.
    fn data_label(&self, plot: &Plot, series: &Series, value: f32, share: Option<f32>) -> Option<(String, Look)> {
        let node = series.node.child("dLbls").or(plot.node.child("dLbls"))?;
        let format = node.child("numFmt").and_then(|n| n.attr("formatCode"));
        let own = series.node.child("val").and_then(|v| v.descendants().find(|n| n.is("formatCode"))).and_then(|n| n.text());
        let text = if node.flag("showPercent") == Some(true) {
            number(share?, format.filter(|f| f.contains('%')).unwrap_or("0%"))
        } else if node.flag("showVal") == Some(true) {
            number(value, format.or(own).unwrap_or_default())
        } else {
            return None;
        };
        Some((text, self.look(node.child("txPr"), 1.0)))
    }

    /// Everything with axes: columns, bars, lines, areas and points.
    fn axes(&mut self, area: Node, plots: &[Plot], mut categories: Vec<String>, mut inner: [f32; 4], gap: f32) {
        let lying = plots[0].kind == Kind::Bar;
        let scatter = plots[0].kind == Kind::Scatter;
        let count = plots.iter().flat_map(|p| &p.series).map(|s| s.values.len()).max().unwrap_or(0).max(categories.len()).max(1);
        for i in categories.len()..count {
            categories.push((i + 1).to_string());
        }
        let values: Vec<Node> = area.children().filter(|n| n.is("valAx")).collect();
        // With points, both axes have values, of which the one at the bottom comes first.
        let bottom = if scatter { values.first().copied() } else { area.children().find(|n| n.is("catAx") || n.is("dateAx")) };
        let sides = if scatter { [values.get(1).copied(), None] } else { [values.first().copied(), values.get(1).copied()] };
        let fixed = |axis: Option<Node>| {
            let scaling = axis.and_then(|a| a.child("scaling"));
            let get = |n: Option<Node>, name| n.and_then(|s| s.child(name)).and_then(|m| m.num("val"));
            [get(scaling, "min"), get(scaling, "max"), get(axis, "majorUnit")]
        };
        let room = if lying { inner[2] - inner[0] } else { inner[3] - inner[1] };
        let ticks = (room / 32.0).clamp(2.0, 8.0);
        let mut scales = [Scale::new(0.0, 1.0, [None; 3], ticks); 2];
        for second in [false, true] {
            let (mut low, mut high, mut share) = (f32::MAX, f32::MIN, false);
            for plot in plots.iter().filter(|p| p.second == second) {
                share |= plot.stack == Stack::Share;
                for (_, _, from, to) in spans(plot) {
                    (low, high) = (low.min(to).min(if plot.stack == Stack::No { to } else { from }), high.max(to));
                }
                if matches!(plot.kind, Kind::Column | Kind::Bar | Kind::Area) {
                    (low, high) = (low.min(0.0), high.max(0.0));
                }
            }
            if low <= high {
                let mut fixed = fixed(sides[second as usize]);
                if share {
                    fixed[1] = fixed[1].or(Some(1.0));
                }
                scales[second as usize] = Scale::new(low, high, fixed, ticks);
            }
        }
        let shown = |axis: Option<Node>| axis.is_some_and(|a| a.flag("delete") != Some(true) && a.val("tickLblPos") != Some("none"));
        let share = plots.iter().any(|p| p.stack == Stack::Share);
        let format = |axis: Option<Node>| {
            let own = axis.and_then(|a| a.child("numFmt")).and_then(|n| n.attr("formatCode")).unwrap_or_default().to_string();
            if share && !own.contains('%') { "0%".to_string() } else { own }
        };
        // Names of the axes.
        for (axis, below) in [(bottom, !lying), (sides[0], lying)] {
            let Some(title) = axis.and_then(|a| a.child("title")) else { continue };
            let look = self.look(title.child("tx").or(title.child("txPr")), 1.0);
            let text = title_text(title);
            let length = if below { inner[2] - inner[0] } else { inner[3] - inner[1] };
            let lines = self.lay_out(&text, &look, Some(length), Align::Center);
            let height = lines.height();
            if below {
                self.chart.marks.push(Mark::Text(lines, inner[0], inner[3] - height, false));
                inner[3] -= height + gap / 2.0;
            } else {
                self.chart.marks.push(Mark::Text(lines, inner[0], inner[3], true));
                inner[0] += height + gap / 2.0;
            }
        }
        // The labels of the axes take room from the plot, so they are measured before anything is placed.
        let side_looks = sides.map(|a| self.look(a.and_then(|a| a.child("txPr")), 1.0));
        let bottom_look = self.look(bottom.and_then(|a| a.child("txPr")), 1.0);
        let side_labels: Vec<Vec<(f32, String)>> =
            (0..2).map(|i| scales[i].ticks().map(|v| (v, number(v, &format(sides[i])))).collect()).collect();
        let widest = |on: &mut Self, labels: &mut dyn Iterator<Item = &String>, look: &Look| {
            labels.map(|l| on.width(l, look)).fold(0.0, f32::max)
        };
        let across = if scatter {
            let all = || plots.iter().flat_map(|p| &p.series).flat_map(|s| (0..s.values.len()).map(|i| place(s, i)));
            let ticks = ((inner[2] - inner[0]) / 60.0).clamp(2.0, 10.0);
            Scale::new(all().fold(f32::MAX, f32::min), all().fold(f32::MIN, f32::max), fixed(bottom), ticks)
        } else {
            scales[0]
        };
        if lying {
            if shown(bottom) {
                let most = (inner[2] - inner[0]) * 0.4;
                inner[0] += widest(self, &mut categories.iter(), &bottom_look).min(most) + 6.0;
            }
            if shown(sides[0]) {
                inner[3] -= side_looks[0].size * 1.8;
            }
        } else {
            for i in 0..2 {
                if !shown(sides[i]) || (i == 1 && !plots.iter().any(|p| p.second)) {
                    continue;
                }
                let width = widest(self, &mut side_labels[i].iter().map(|l| &l.1), &side_looks[i]) + 6.0;
                if i == 0 { inner[0] += width } else { inner[2] -= width }
            }
            if shown(bottom) {
                inner[3] -= bottom_look.size * 1.8;
            }
        }
        let [left, top, right, low] = inner;
        let (w, h) = (right - left, low - top);
        if w < 5.0 || h < 5.0 {
            return;
        }
        // From a part of the axes, from 0 to 1, to a place on the chart.
        let at = |along: f32, up: f32| if lying { (left + up * w, low - along * h) } else { (left + along * w, low - up * h) };

        let line_of = |on: &Self, node: Option<Node>, or: Rgb| {
            let own = node.and_then(|n| n.child("spPr")).and_then(|p| p.child("ln"));
            match own {
                Some(ln) if on.source.paint(ln).is_some() => on.source.line(&[ln], None),
                _ => Some(thin(or)),
            }
        };
        if let Some(back) = area.child("spPr").and_then(|p| self.source.paint(p)) {
            self.area([left, top, w, h], back, None);
        }
        if let Some(grid) = sides[0].and_then(|a| a.child("majorGridlines")) {
            for v in scales[0].ticks() {
                if let Some(line) = line_of(self, Some(grid), LIGHT) {
                    self.line(at(0.0, scales[0].part(v)), at(1.0, scales[0].part(v)), line);
                }
            }
        }
        if let Some(grid) = bottom.filter(|_| scatter).and_then(|a| a.child("majorGridlines")) {
            for v in across.ticks() {
                if let Some(line) = line_of(self, Some(grid), LIGHT) {
                    self.line(at(across.part(v), 0.0), at(across.part(v), 1.0), line);
                }
            }
        }
        // Where a category is. Areas mostly go from edge to edge, so that the first and the last are at the ends.
        let ends = count > 1 && sides[0].and_then(|a| a.val("crossBetween")) == Some("midCat");
        let middle = |i: usize| if ends { i as f32 / (count - 1) as f32 } else { (i as f32 + 0.5) / count as f32 };
        for plot in plots {
            self.plot(plot, scales[plot.second as usize], &across, &middle, count, &at);
        }

        // The axes are above what they measure.
        for (i, axis) in sides.iter().enumerate() {
            if !shown(*axis) || (i == 1 && !plots.iter().any(|p| p.second)) {
                continue;
            }
            for (v, text) in &side_labels[i] {
                let (x, y) = at(i as f32, scales[i].part(*v));
                let look = &side_looks[i];
                match (lying, i) {
                    (true, _) => self.label(text, look, x, low + look.size, At::Middle),
                    (false, 0) => self.label(text, look, x - 5.0, y, At::Right),
                    _ => self.label(text, look, x + 5.0, y, At::Left),
                }
            }
        }
        if bottom.is_some_and(|a| a.flag("delete") != Some(true)) {
            if let Some(line) = line_of(self, bottom, [191; 3]) {
                let zero = scales[0].part(0.0);
                self.line(at(0.0, zero), at(1.0, zero), line);
            }
        }
        if !shown(bottom) {
            return;
        }
        if scatter {
            for v in across.ticks() {
                let text = number(v, &format(bottom));
                self.label(&text, &bottom_look, left + across.part(v) * w, low + bottom_look.size, At::Middle);
            }
            return;
        }
        // Labels that would run into each other are left out.
        let step = if lying { h } else { w } / count as f32;
        let needs = if lying { bottom_look.size * 1.2 } else { widest(self, &mut categories.iter(), &bottom_look) + 4.0 };
        let wrapped = !lying && needs > step && step > bottom_look.size * 4.0;
        let every = if wrapped { 1 } else { (needs / step).ceil().clamp(1.0, 10_000.0) as usize };
        for i in (0..count).step_by(every) {
            let (x, y) = at(middle(i), 0.0);
            if lying {
                self.label(&categories[i], &bottom_look, left - 5.0, y, At::Right);
            } else if wrapped {
                let lines = self.lay_out(&categories[i], &bottom_look, Some(step - 4.0), Align::Center);
                self.chart.marks.push(Mark::Text(lines, x - step / 2.0 + 2.0, low + bottom_look.size * 0.4, false));
            } else {
                self.label(&categories[i], &bottom_look, x, low + bottom_look.size, At::Middle);
            }
        }
    }

    /// The columns, lines or points of one plot.
    fn plot(
        &mut self,
        plot: &Plot,
        scale: Scale,
        across: &Scale,
        middle: &dyn Fn(usize) -> f32,
        count: usize,
        at: &dyn Fn(f32, f32) -> (f32, f32),
    ) {
        let spans = spans(plot);
        let zero = scale.part(0.0);
        let slot = 1.0 / count as f32;
        let mut labels = vec![];
        match plot.kind {
            Kind::Column | Kind::Bar => {
                let get = |name, or: f32| plot.node.child(name).and_then(|n| n.num("val")).unwrap_or(or) / 100.0;
                let side_by_side = if plot.stack == Stack::No { plot.series.len() as f32 } else { 1.0 };
                let overlap = if plot.stack == Stack::No { get("overlap", 0.0).clamp(-1.0, 1.0) } else { 0.0 };
                let gap = get("gapWidth", 150.0).clamp(0.0, 5.0);
                let wide = slot / (side_by_side - (side_by_side - 1.0) * overlap + gap);
                for (s, i, from, to) in spans {
                    let series = &plot.series[s];
                    let shift = if plot.stack == Stack::No { s as f32 * wide * (1.0 - overlap) } else { 0.0 };
                    let start = (i as f32) * slot + wide * gap / 2.0 + shift;
                    let (a, b) = (at(start, scale.part(from)), at(start + wide, scale.part(to)));
                    let vary = plot.series.len() == 1 && plot.node.flag("varyColors") == Some(true) && series.node.child("spPr").is_none();
                    let (paint, line) = self.paint(series, Some(i), if vary { i } else { series.index });
                    self.area([a.0.min(b.0), a.1.min(b.1), (a.0 - b.0).abs(), (a.1 - b.1).abs()], paint, line);
                    let value = series.values.get(i).copied().flatten().unwrap_or(0.0);
                    let end = at(start + wide / 2.0, scale.part(if plot.stack == Stack::No { to } else { (from + to) / 2.0 }));
                    labels.push((s, value, end, plot.stack == Stack::No));
                }
            }
            Kind::Line | Kind::Area | Kind::Scatter => {
                let along = |series: &Series, i: usize| if plot.kind == Kind::Scatter { across.part(place(series, i)) } else { middle(i) };
                // Areas go in front of those that they are stacked on.
                for (s, series) in plot.series.iter().enumerate() {
                    let own = || spans.iter().filter(move |p| p.0 == s);
                    let mut steps: Vec<Step> = vec![];
                    let mut before = None;
                    for (_, i, _, to) in own() {
                        let point = at(along(series, *i), scale.part(*to));
                        labels.push((s, series.values[*i].unwrap_or(0.0), point, true));
                        // A missing value leaves a gap in a line.
                        let goes_on = before.is_some_and(|b| b + 1 == *i) || (plot.kind != Kind::Line && before.is_some());
                        steps.push(if goes_on { Step::Line(point) } else { Step::Move(point) });
                        before = Some(*i);
                    }
                    if plot.kind == Kind::Area {
                        let below = |from: f32| if plot.stack == Stack::No { zero } else { scale.part(from) };
                        let back: Vec<_> = own().map(|(_, i, from, _)| at(along(series, *i), below(*from))).collect();
                        steps.extend(back.into_iter().rev().map(Step::Line));
                        steps.push(Step::Close);
                        let (paint, line) = self.paint(series, None, series.index);
                        self.steps(steps, paint, line);
                        continue;
                    }
                    let points_only = plot.kind == Kind::Scatter && matches!(plot.node.val("scatterStyle"), Some("marker") | None);
                    let line = self.stroke(series).filter(|_| !points_only && !plot.node.is("bubbleChart"));
                    let no_line = line.is_none();
                    let ends: Vec<_> = own().map(|(_, i, _, to)| at(along(series, *i), scale.part(*to))).collect();
                    if line.is_some() {
                        self.steps(steps, Paint::Nothing, line);
                    }
                    let marker = series.node.child("marker");
                    let marked = marker.and_then(|m| m.val("symbol")).map(|s| s != "none");
                    if marked.unwrap_or(no_line || plot.node.flag("marker") == Some(true) && plot.kind == Kind::Line) {
                        let size = marker.and_then(|m| m.child("size")).and_then(|n| n.num("val")).unwrap_or(5.0).clamp(2.0, 72.0) / 2.0;
                        let paint = marker.and_then(|m| m.child("spPr")).and_then(|p| self.source.paint(p));
                        let paint = paint.unwrap_or(Paint::Solid(self.color(series.index), 1.0));
                        for (x, y) in ends {
                            self.steps(ellipse(x - size, y - size, size, size), paint.clone(), None);
                        }
                    }
                }
            }
            Kind::Pie => {}
        }
        for (s, value, (x, y), outside) in labels {
            let Some((text, look)) = self.data_label(plot, &plot.series[s], value, None) else { continue };
            let away = if !outside { 0.0 } else if value < 0.0 { -look.size * 0.8 } else { look.size * 0.8 };
            if plot.kind == Kind::Bar && outside {
                self.label(&text, &look, x + if value < 0.0 { -4.0 } else { 4.0 }, y, if value < 0.0 { At::Right } else { At::Left });
            } else {
                self.label(&text, &look, x, y - away, At::Middle);
            }
        }
    }
}

fn place(series: &Series, i: usize) -> f32 {
    series.places.get(i).copied().flatten().unwrap_or(i as f32 + 1.0)
}

/// Where each value begins and ends, given as the series, the place in it, and the two. Only stacked ones begin above 0.
fn spans(plot: &Plot) -> Vec<(usize, usize, f32, f32)> {
    let count = plot.series.iter().map(|s| s.values.len()).max().unwrap_or(0);
    let sum = |i: usize| -> f32 { plot.series.iter().filter_map(|s| s.values.get(i).copied().flatten()).map(f32::abs).sum() };
    let sums: Vec<f32> = (0..if plot.stack == Stack::Share { count } else { 0 }).map(sum).collect();
    // Those below 0 are stacked downwards.
    let mut reached = vec![(0.0, 0.0); count];
    let mut all = vec![];
    for (s, series) in plot.series.iter().enumerate() {
        for (i, value) in series.values.iter().enumerate() {
            let Some(mut value) = *value else { continue };
            if plot.stack == Stack::No {
                all.push((s, i, 0.0, value));
                continue;
            }
            if plot.stack == Stack::Share {
                value = if sums[i] > 0.0 { value / sums[i] } else { 0.0 };
            }
            let from = if value < 0.0 { &mut reached[i].1 } else { &mut reached[i].0 };
            all.push((s, i, *from, *from + value));
            *from += value;
        }
    }
    all
}

/// The outline of a slice of a pie or a ring, by its angles in degrees.
fn slice(cx: f32, cy: f32, outer: f32, inner: f32, start: f32, sweep: f32) -> Vec<Step> {
    let count = (sweep / 45.0).ceil().max(1.0) as usize;
    let step = (sweep / count as f32).to_radians();
    let reach = 4.0 / 3.0 * (step / 4.0).tan();
    let arc = |radius: f32, from: f32, way: f32| {
        (0..count).map(move |i| {
            let (a, b) = (from + way * step * i as f32, from + way * step * (i + 1) as f32);
            let ((sa, ca), (sb, cb), reach) = (a.sin_cos(), b.sin_cos(), reach * way);
            let at = |x: f32, y: f32| (cx + radius * x, cy + radius * y);
            Step::Cubic(at(ca - reach * sa, sa + reach * ca), at(cb + reach * sb, sb - reach * cb), at(cb, sb))
        })
    };
    let (from, to) = (start.to_radians(), (start + sweep).to_radians());
    let point = |radius: f32, angle: f32| (cx + radius * angle.cos(), cy + radius * angle.sin());
    let mut steps = vec![Step::Move(point(outer, from))];
    steps.extend(arc(outer, from, 1.0));
    steps.push(Step::Line(point(inner, to)));
    if inner > 0.0 {
        steps.extend(arc(inner, to, -1.0));
    }
    steps.push(Step::Close);
    steps
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_follow_their_format() {
        let all = [(1234.4, "#,##0"), (0.256, "0%"), (0.256, "0.0%"), (-5.0, "\"$\"#,##0.00"), (2.5, "General"), (1e6, ""), (0.1, "")];
        assert_eq!(all.map(|(v, f)| number(v, f)), ["1,234", "26%", "25.6%", "-$5.00", "2.5", "1000000", "0.1"]);
    }

    #[test]
    fn scales_have_round_steps() {
        assert_eq!(Scale::new(1.8, 5.0, [None; 3], 6.0), Scale { low: 0.0, high: 6.0, step: 1.0 });
        assert_eq!(Scale::new(-3.0, 9.0, [None, Some(10.0), Some(5.0)], 6.0), Scale { low: -5.0, high: 10.0, step: 5.0 });
        assert_eq!(Scale::new(-3.0, 9.0, [None, None, None], 6.0).ticks().collect::<Vec<_>>(), [-4.0, -2.0, 0.0, 2.0, 4.0, 6.0, 8.0, 10.0]);
        for (low, high) in [(f32::MAX, f32::MIN), (0.0, 0.0), (f32::MIN, f32::MAX), (1e-40, 1e-40)] {
            assert!(Scale::new(low, high, [None; 3], 5.0).ticks().count() < 102);
        }
    }
}
