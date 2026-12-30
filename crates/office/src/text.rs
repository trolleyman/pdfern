//! Laying out text, and putting it and pictures on pages. All sizes are points, from the top left.
use crate::theme::Rgb;
use crate::{Error, Result};
use krilla::color::rgb;
use krilla::geom::{PathBuilder, Point, Rect, Size, Transform};
use krilla::image::Image;
use krilla::num::NormalizedF32;
use krilla::page::PageSettings;
use krilla::paint::{Fill, Stroke};
use krilla::surface::Surface;
use krilla::text::{Font, GlyphId, KrillaGlyph};
use parley::fontique::{Blob, Collection, CollectionOptions, SourceCache};
use parley::style::{FontFamily, FontFamilyName, FontStyle, FontWeight, GenericFamily, LineHeight, StyleProperty};
use parley::{Alignment, FontContext, Layout, LayoutContext};
use std::borrow::Cow;
use std::collections::HashMap;

/// How text looks.
#[derive(Clone, PartialEq, Debug)]
pub struct Look {
    pub font: String,
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub color: Rgb,
    /// How opaque the text is, from 0 to 1.
    pub alpha: f32,
    /// Behind the text.
    pub background: Option<Rgb>,
    /// More space after each character.
    pub spacing: f32,
    /// How far above the line, for small raised text, or below if negative.
    pub rise: f32,
    /// An address.
    pub link: Option<String>,
}

impl Default for Look {
    fn default() -> Look {
        Look {
            font: "Calibri".into(),
            size: 11.0,
            bold: false,
            italic: false,
            underline: false,
            strike: false,
            color: [0; 3],
            alpha: 1.0,
            background: None,
            spacing: 0.0,
            rise: 0.0,
            link: None,
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Run {
    pub text: String,
    pub look: Look,
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Spacing {
    /// In multiples of what the font wants.
    Lines(f32),
    Exactly(f32),
    AtLeast(f32),
}

/// Text that was broken into lines, ready to be put on a page. Each line can go to another place.
pub struct Laid {
    pub(crate) text: String,
    looks: Vec<Look>,
    pub(crate) layout: Layout<usize>,
    pub lines: Vec<Line>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Line {
    pub height: f32,
    /// How far the baseline is below the top.
    pub baseline: f32,
    /// How far the text starts from the left, and how wide it is.
    pub left: f32,
    pub width: f32,
}

/// Fonts that have signs such as boxes to tick, arrows and stars. Parley does not look for one that has them by itself.
const SIGNS: &[&str] = &[
    "Segoe UI Symbol",
    "Zapf Dingbats",
    "Apple Symbols",
    "Arial Unicode MS",
    "Noto Sans Symbols 2",
    "Noto Sans Symbols",
    "DejaVu Sans",
];

/// Fonts with the same widths as those of Microsoft, or at least much like them, for computers that lack those.
fn alike(font: &str) -> &'static [&'static str] {
    match font.to_ascii_lowercase().as_str() {
        "calibri" | "calibri light" | "aptos" | "aptos display" => &["Carlito", "Helvetica Neue", "Noto Sans"],
        "cambria" => &["Caladea", "Times New Roman", "Liberation Serif"],
        "arial" | "helvetica" => &["Liberation Sans", "Arimo", "Helvetica", "Arial"],
        "times new roman" | "times" => &["Liberation Serif", "Tinos", "Times", "Times New Roman"],
        "courier new" | "consolas" => &["Liberation Mono", "Cousine", "Menlo", "DejaVu Sans Mono"],
        "segoe ui" | "tahoma" | "verdana" => &["Noto Sans", "DejaVu Sans", "Helvetica Neue"],
        // Their signs were turned into characters that these have.
        "wingdings" | "wingdings 2" | "wingdings 3" | "webdings" | "symbol" => SIGNS,
        _ => &[],
    }
}

/// The fonts there are, and what is needed to lay out text with them.
struct Fonts {
    context: FontContext,
    layouts: LayoutContext<usize>,
    /// By the id of its data, and its number in there.
    known: HashMap<(u64, u32), Option<Font>>,
    /// The families of the fonts that came along, for when there are no others.
    extra: Vec<String>,
}

impl Fonts {
    fn lay_out(&mut self, runs: &[Run], width: Option<f32>, align: Align, spacing: Spacing) -> Laid {
        let text: String = runs.iter().map(|r| r.text.as_str()).collect();
        let looks: Vec<Look> = runs.iter().map(|r| r.look.clone()).collect();
        let mut builder = self.layouts.ranged_builder(&mut self.context, &text, 1.0, false);
        let height = match spacing {
            Spacing::Lines(v) => LineHeight::MetricsRelative(v),
            Spacing::Exactly(v) => LineHeight::Absolute(v),
            Spacing::AtLeast(_) => LineHeight::MetricsRelative(1.0),
        };
        builder.push_default(StyleProperty::LineHeight(height));
        let mut from = 0;
        for (i, Run { text, look }) in runs.iter().enumerate() {
            let range = from..from + text.len();
            from = range.end;
            if range.is_empty() {
                continue;
            }
            let families = std::iter::once(look.font.as_str())
                .chain(alike(&look.font).iter().copied())
                .chain(self.extra.iter().map(String::as_str))
                .map(|f| FontFamilyName::Named(Cow::Owned(f.to_string())))
                .chain([FontFamilyName::Generic(GenericFamily::SansSerif)])
                .chain(SIGNS.iter().map(|f| FontFamilyName::Named(Cow::Borrowed(*f))));
            builder.push(StyleProperty::FontFamily(FontFamily::List(Cow::Owned(families.collect()))), range.clone());
            builder.push(StyleProperty::FontSize(look.size.clamp(0.5, 2000.0)), range.clone());
            builder.push(StyleProperty::FontWeight(if look.bold { FontWeight::BOLD } else { FontWeight::NORMAL }), range.clone());
            builder.push(StyleProperty::FontStyle(if look.italic { FontStyle::Italic } else { FontStyle::Normal }), range.clone());
            builder.push(StyleProperty::LetterSpacing(look.spacing), range.clone());
            builder.push(StyleProperty::Brush(i), range);
        }
        let mut layout = builder.build(&text);
        let align = match align {
            Align::Left => Alignment::Left,
            Align::Center => Alignment::Center,
            Align::Right => Alignment::Right,
            Align::Justify => Alignment::Justify,
        };
        layout.set_alignment(align, Default::default());
        layout.break_all_lines(width);
        let least = if let Spacing::AtLeast(v) = spacing { v } else { 0.0 };
        let mut top = 0.0;
        let lines = layout
            .lines()
            .map(|line| {
                let m = line.metrics();
                let more = (least - m.line_height).max(0.0);
                let baseline = m.baseline - top + more;
                top += m.line_height;
                Line { height: m.line_height + more, baseline, left: m.offset, width: m.advance - m.hanging_advance }
            })
            .collect();
        Laid { text, looks, layout, lines }
    }
}

/// Something for the bookmarks: how deep it is, counted from 1, its name among the places, and what it says.
pub struct Heading {
    pub level: usize,
    pub name: String,
    pub text: String,
}

/// The PDF that is being made, and the fonts for it.
pub struct Writer {
    document: krilla::Document,
    fonts: Fonts,
    pages: usize,
    /// Where links to names such as `#chapter` lead: the number of the page, counted from 0, and how far down on it.
    pub places: HashMap<String, (usize, f32)>,
    /// What the bookmarks are to lead to, in order.
    pub headings: Vec<Heading>,
    /// What the document is called.
    pub title: Option<String>,
}

impl Writer {
    pub fn new(fonts: &[Vec<u8>]) -> Writer {
        let mut collection = Collection::new(CollectionOptions { shared: false, system_fonts: true });
        let mut extra = vec![];
        for font in fonts {
            let added = collection.register_fonts(Blob::from(font.clone()), None);
            extra.extend(added.iter().filter_map(|(id, _)| collection.family_name(*id).map(str::to_string)));
        }
        let context = FontContext { collection, source_cache: SourceCache::default() };
        let fonts = Fonts { context, layouts: LayoutContext::new(), known: HashMap::new(), extra };
        Writer { document: krilla::Document::new(), fonts, pages: 0, places: HashMap::new(), headings: vec![], title: None }
    }

    /// Whether there is a font of this name, or one with the same widths.
    pub fn has_font(&mut self, name: &str) -> bool {
        let same = match name.to_ascii_lowercase().as_str() {
            "calibri" => "Carlito",
            "cambria" => "Caladea",
            _ => name,
        };
        let fonts = &mut self.fonts.context.collection;
        fonts.family_id(name).is_some() || fonts.family_id(same).is_some()
    }

    /// Breaks a paragraph into lines. Without a `width`, only where the text has line breaks.
    pub fn lay_out(&mut self, runs: &[Run], width: Option<f32>, align: Align, spacing: Spacing) -> Laid {
        self.fonts.lay_out(runs, width, align, spacing)
    }

    /// Adds a page, and lets `draw` put things on it.
    pub fn page(&mut self, width: f32, height: f32, draw: impl FnOnce(&mut Page)) -> Result<()> {
        let settings = PageSettings::from_wh(width, height).ok_or(Error("a page has no size".into()))?;
        let mut page = self.document.start_page_with(settings);
        let links = {
            let mut on = Page { surface: page.surface(), fonts: &mut self.fonts, links: vec![] };
            draw(&mut on);
            let Page { surface, links, .. } = on;
            surface.finish();
            links
        };
        for (area, address) in links {
            use krilla::action::{Action, LinkAction};
            use krilla::annotation::{LinkAnnotation, Target};
            use krilla::destination::XyzDestination;
            let to = match address.strip_prefix('#') {
                Some(name) => match self.places.get(name) {
                    Some((page, down)) => Target::Destination(XyzDestination::new(*page, Point::from_xy(0.0, *down)).into()),
                    None => continue,
                },
                None => Target::Action(Action::Link(LinkAction::new(address))),
            };
            page.add_annotation(LinkAnnotation::new(area, to).into());
        }
        page.finish();
        self.pages += 1;
        Ok(())
    }

    pub fn finish(mut self) -> Result<Vec<u8>> {
        if self.pages == 0 {
            return Err(Error("it has no pages".into()));
        }
        if let Some(title) = self.title.take() {
            self.document.set_metadata(krilla::metadata::Metadata::new().title(title));
        }
        self.outline();
        self.document.finish().map_err(|_| Error("it could not be made into a PDF".into()))
    }

    /// Makes bookmarks of the headings.
    fn outline(&mut self) {
        use krilla::destination::XyzDestination;
        use krilla::outline::{Outline, OutlineNode};
        let mut outline = Outline::new();
        // Those that more can still go into, each with its level.
        let mut open: Vec<(usize, OutlineNode)> = vec![];
        let mut close = |open: &mut Vec<(usize, OutlineNode)>, level: usize| {
            while open.last().is_some_and(|o| o.0 >= level) {
                let Some((_, done)) = open.pop() else { break };
                match open.last_mut() {
                    Some((_, parent)) => parent.push_child(done),
                    None => outline.push_child(done),
                }
            }
        };
        for heading in &self.headings {
            let Some((page, down)) = self.places.get(&heading.name) else { continue };
            close(&mut open, heading.level);
            open.push((heading.level, OutlineNode::new(heading.text.clone(), XyzDestination::new(*page, Point::from_xy(0.0, *down)))));
        }
        close(&mut open, 0);
        if !self.headings.is_empty() {
            self.document.set_outline(outline);
        }
    }
}

/// A page that is being filled.
pub struct Page<'a> {
    /// For everything that has no function here, such as paths, clipping and turning.
    pub surface: Surface<'a>,
    fonts: &'a mut Fonts,
    links: Vec<(Rect, String)>,
}

pub fn fill(color: Rgb, alpha: f32) -> Fill {
    let [r, g, b] = color;
    Fill { paint: rgb::Color::new(r, g, b).into(), opacity: opacity(alpha), rule: Default::default() }
}

pub fn stroke(color: Rgb, alpha: f32, width: f32) -> Stroke {
    let [r, g, b] = color;
    Stroke { paint: rgb::Color::new(r, g, b).into(), opacity: opacity(alpha), width, ..Default::default() }
}

fn opacity(v: f32) -> NormalizedF32 {
    NormalizedF32::new(v.clamp(0.0, 1.0)).unwrap_or(NormalizedF32::ONE)
}

impl Page<'_> {
    pub fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: Rgb) {
        let Some(rect) = Rect::from_xywh(x, y, w, h) else { return };
        let mut path = PathBuilder::new();
        path.push_rect(rect);
        if let Some(path) = path.finish() {
            self.surface.set_stroke(None);
            self.surface.set_fill(Some(fill(color, 1.0)));
            self.surface.draw_path(&path);
        }
    }

    pub fn image(&mut self, image: Image, x: f32, y: f32, w: f32, h: f32) {
        let Some(size) = Size::from_wh(w, h) else { return };
        self.surface.push_transform(&Transform::from_translate(x, y));
        self.surface.draw_image(image, size);
        self.surface.pop();
    }

    /// Lays out one line of text that is only known now, as in pictures that have text.
    pub fn lay_out(&mut self, run: Run) -> Laid {
        self.fonts.lay_out(&[run], None, Align::Left, Spacing::Lines(1.0))
    }

    /// Puts all lines of a text below each other.
    pub fn text(&mut self, laid: &Laid, x: f32, y: f32) {
        let mut top = y;
        for (i, line) in laid.lines.iter().enumerate() {
            self.line(laid, i, x, top);
            top += line.height;
        }
    }

    /// Puts one line of a text at a place, given by the left edge of the paragraph and the top of the line.
    pub fn line(&mut self, laid: &Laid, index: usize, x: f32, top: f32) {
        let (Some(line), Some(size)) = (laid.layout.lines().nth(index), laid.lines.get(index)) else { return };
        let baseline = top + size.baseline;
        let mut x = x + line.metrics().offset;
        for run in line.runs() {
            let font = self.font(run.font());
            let size = run.font_size();
            let (ascent, descent) = (run.font_metrics().ascent, run.font_metrics().descent);
            // Parts that look the same: where each starts, its look and its glyphs.
            let mut parts: Vec<(f32, usize, Vec<KrillaGlyph>)> = vec![];
            for cluster in run.visual_clusters() {
                if cluster.is_ligature_continuation() {
                    if let Some(glyph) = parts.last_mut().and_then(|p| p.2.last_mut()) {
                        glyph.text_range.end = cluster.text_range().end;
                    }
                    continue;
                }
                let look = cluster.style().brush;
                for glyph in cluster.glyphs() {
                    if parts.last().is_none_or(|p| p.1 != look) {
                        parts.push((x, look, vec![]));
                    }
                    let (dx, dy) = (glyph.x / size, glyph.y / size);
                    let id = GlyphId::new(glyph.id as u32);
                    let glyph_there = KrillaGlyph::new(id, glyph.advance / size, dx, dy, 0.0, cluster.text_range(), None);
                    parts.last_mut().expect("just added").2.push(glyph_there);
                    x += glyph.advance;
                }
            }
            let ends: Vec<f32> = parts.iter().skip(1).map(|p| p.0).chain([x]).collect();
            for ((start, look, glyphs), end) in parts.into_iter().zip(ends) {
                let look = &laid.looks[look];
                let base = baseline - look.rise;
                self.part(&laid.text, look, font.as_ref(), size, &glyphs, [start, base - ascent, end, base + descent], base);
            }
        }
    }

    /// The font that parley found, as the PDF needs it.
    pub(crate) fn font(&mut self, font: &parley::FontData) -> Option<Font> {
        let (data, id) = font.data.clone().into_raw_parts();
        self.fonts.known.entry((id, font.index)).or_insert_with(|| Font::new(data.into(), font.index)).clone()
    }

    /// Makes an area lead to an address: its left, top, right and bottom, as the surface is now.
    pub fn link(&mut self, [left, top, right, bottom]: [f32; 4], address: &str) {
        // Links know nothing of how the surface is moved or turned.
        let area = Rect::from_ltrb(left, top, right, bottom).and_then(|area| area.transform(self.surface.ctm()));
        self.links.extend(area.map(|area| (area, address.to_string())));
    }

    /// Glyphs that look the same, with everything that belongs to them. `area` has the left, top, right and bottom.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn part(&mut self, text: &str, look: &Look, font: Option<&Font>, size: f32, glyphs: &[KrillaGlyph], area: [f32; 4], base: f32) {
        let [start, top, end, bottom] = area;
        if let Some(color) = look.background {
            self.rect(start, top, end - start, bottom - top, color);
        }
        if let Some(font) = font.filter(|_| !glyphs.is_empty()) {
            self.surface.set_stroke(None);
            self.surface.set_fill(Some(fill(look.color, look.alpha)));
            self.surface.draw_glyphs(Point::from_xy(start, base), glyphs, font.clone(), text, size, false);
        }
        let thick = (size / 18.0).max(0.4);
        if look.underline {
            self.rect(start, base + size * 0.1, end - start, thick, look.color);
        }
        if look.strike {
            self.rect(start, base - size * 0.28, end - start, thick, look.color);
        }
        if let Some(address) = &look.link {
            self.link([start, top, end, bottom], address);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_goes_on_a_page() {
        let mut writer = Writer::new(&[]);
        let plain = Look { font: "Arial".into(), size: 12.0, ..Default::default() };
        let bold = Look { bold: true, link: Some("https://example.org".into()), ..plain.clone() };
        let runs = [Run { text: "Some words that need more than ".into(), look: plain }, Run { text: "one line".into(), look: bold }];
        let laid = writer.lay_out(&runs, Some(100.0), Align::Left, Spacing::Lines(1.0));
        assert!(laid.lines.len() > 1 && laid.lines.iter().all(|l| l.width <= 100.0));
        writer.page(200.0, 300.0, |page| page.text(&laid, 20.0, 30.0)).unwrap();
        let document = pdfrond_pdf::Document::open(writer.finish().unwrap()).unwrap();
        assert_eq!((document.page_count(), document.page_size(0)), (1, (200.0, 300.0)));
        let text = document.page_text(0).slice(0..usize::MAX).split_whitespace().collect::<Vec<_>>().join(" ");
        assert_eq!(text, "Some words that need more than one line");
        assert!(!document.links(0).is_empty());
    }
}
