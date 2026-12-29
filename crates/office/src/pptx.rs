//! PowerPoint files.
//!
//! A shape on a slide often says little about itself. If it fills a placeholder, the rest comes from the shape with the same
//! placeholder on the layout of the slide, then from that on the master of the layout, and then from the styles of the master.
mod body;
mod tables;
#[cfg(test)]
mod tests;

use crate::chart::{self, Chart};
use crate::drawing::{self, Frame, Group, Paint, Picture, Pictures, Shape, Source, geometry, geometry::Geometry};
use crate::package::{Package, Relation, Xml, emu, parse};
use crate::text::{Page, Writer};
use crate::theme::Theme;
use crate::{Error, Result};
use body::{Base, Setting, Styles, Text};
use krilla::geom::Transform;
use roxmltree::{Document, Node};
use std::collections::HashMap;
use tables::Table;

/// More slides than this are not shown.
const MOST_SLIDES: usize = 5000;
/// Groups inside of groups further in than this are left out.
const DEEPEST: usize = 32;
/// More shapes than this on one slide, or on all of them, are left out.
const MOST_SHAPES: usize = 50_000;
const MOST_IN_ALL: usize = 2_000_000;

type Relations = HashMap<String, Relation>;

/// The root of a slide, a layout or a master, or something in there, with the relations of that part.
#[derive(Clone, Copy)]
struct Place<'a> {
    node: Node<'a, 'a>,
    relations: &'a Relations,
}

/// What all slides share.
struct Deck<'a> {
    package: &'a Package,
    pictures: Pictures,
    /// The style of text that has no other, and the styles of tables.
    defaults: Option<Node<'a, 'a>>,
    tables: Option<Node<'a, 'a>>,
}

pub fn write(package: &Package, writer: &mut Writer) -> Result<()> {
    let damaged = || Error("the file is damaged".into());
    let main = package.main().ok_or_else(damaged)?;
    let text = package.text(&main).ok_or_else(damaged)?;
    let presentation = parse(&text)?;
    let root = presentation.root_element();
    let relations = package.relations(&main);
    let size = |name| root.child("sldSz").and_then(|s| s.num(name)).map(|v| emu(v).clamp(10.0, 14_400.0));
    let (width, height) = (size("cx").unwrap_or(960.0), size("cy").unwrap_or(540.0));

    // The parts of each slide are found first, as many slides share the same layouts and masters, which are then read only once.
    let target = |relations: &Relations, kind: &str| relations.values().find(|r| r.kind == kind && !r.external).map(|r| r.target.clone());
    let of_slide = |id: Node| {
        let part = relations.get(relation_id(id)?).filter(|r| !r.external)?.target.clone();
        let own = package.relations(&part);
        let layout = target(&own, "slideLayout");
        let master = layout.as_ref().and_then(|l| target(&package.relations(l), "slideMaster"));
        Some((part, own, layout, master))
    };
    let ids = root.child("sldIdLst").into_iter().flat_map(|l| l.children().filter(|n| n.is("sldId")));
    let slides: Vec<_> = ids.take(MOST_SLIDES).map(of_slide).collect();
    let mut sheets: HashMap<&str, (String, Relations)> = HashMap::new();
    for name in slides.iter().flatten().flat_map(|s| [&s.2, &s.3]).flatten() {
        if !sheets.contains_key(name.as_str()) {
            sheets.extend(package.text(name).map(|text| (name.as_str(), (text, package.relations(name)))));
        }
    }
    let documents: HashMap<&str, Document> = sheets.iter().filter_map(|(name, (text, _))| Some((*name, parse(text).ok()?))).collect();
    let theme = |relations: &Relations| Some(Theme::read(package, &target(relations, "theme")?));
    let themes: HashMap<&str, Theme> = sheets.iter().filter_map(|(name, (_, relations))| Some((*name, theme(relations)?))).collect();
    let sheet = |name: &Option<String>| {
        let name = name.as_ref()?.as_str();
        Some(Place { node: documents.get(name)?.root_element(), relations: &sheets.get(name)?.1 })
    };

    let styles = target(&relations, "tableStyles").and_then(|part| package.text(&part));
    let styles = styles.as_ref().and_then(|t| parse(t).ok());
    let tables = styles.as_ref().map(|d| d.root_element());
    let deck = Deck { package, pictures: Pictures::default(), defaults: root.child("defaultTextStyle"), tables };
    let first = root.num("firstSlideNum").unwrap_or(1.0).clamp(0.0, 1e6) as usize;
    let no_theme = Theme::default();
    let mut in_all = MOST_IN_ALL;
    for (i, slide) in slides.iter().enumerate() {
        let text = slide.as_ref().and_then(|s| package.text(&s.0));
        let document = text.as_ref().and_then(|t| parse(t).ok());
        // A slide that is missing or damaged is an empty page, so that the others keep their places.
        let mut items = vec![];
        if let (Some((_, relations, layout, master)), Some(document)) = (slide, &document) {
            let node = document.root_element();
            if matches!(node.attr("show"), Some("0" | "false")) {
                continue;
            }
            let theme = master.as_ref().and_then(|m| themes.get(m.as_str())).unwrap_or(&no_theme);
            let slide = Slide::new(&deck, Place { node, relations }, sheet(layout), sheet(master), theme, first + i);
            items = slide.items(writer, [width, height], &mut in_all);
        }
        writer.page(width, height, |page| items.iter().for_each(|item| item.draw(page)))?;
    }
    Ok(())
}

/// The `r:id` of an element, which can also have an `id` of its own.
fn relation_id<'a>(node: Node<'a, '_>) -> Option<&'a str> {
    node.attributes().find(|a| a.name() == "id" && a.namespace().is_some()).map(|a| a.value())
}

/// Something to draw.
enum Item {
    Shape(Shape),
    Text(Text),
    Table(Table),
    Chart(Chart, Frame),
    /// An address for all of a shape.
    Link(Frame, String),
}

impl Item {
    fn draw(&self, page: &mut Page) {
        match self {
            Item::Shape(shape) => shape.draw(page),
            Item::Text(text) => text.draw(page),
            Item::Table(table) => table.draw(page),
            Item::Chart(chart, frame) => {
                page.surface.push_transform(&frame.text_transform());
                chart.draw(page);
                page.surface.pop();
            }
            Item::Link(frame, address) => {
                page.surface.push_transform(&frame.transform());
                page.link([0.0, 0.0, frame.w, frame.h], address);
                page.surface.pop();
            }
        }
    }
}

/// The element with the name of a shape and such, which is called differently for each kind of shape.
fn names<'a, 'i>(shape: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    shape.children().find(|n| n.is_element() && n.tag_name().name().starts_with("nv"))
}

/// What a shape is a placeholder for: its kind, and its number if it has one.
fn placeholder<'a>(shape: Node<'a, '_>) -> Option<(&'a str, Option<&'a str>)> {
    let node = names(shape)?.child("nvPr")?.child("ph")?;
    Some((node.attr("type").unwrap_or("obj"), node.attr("idx")))
}

/// The kind of placeholder on a master that stands for a kind on a slide.
fn general(kind: &str) -> &str {
    match kind {
        "ctrTitle" | "title" => "title",
        "dt" | "ftr" | "sldNum" | "hdr" => kind,
        _ => "body",
    }
}

/// One slide while it is being read.
struct Slide<'a> {
    deck: &'a Deck<'a>,
    slide: Place<'a>,
    layout: Option<Place<'a>>,
    master: Option<Place<'a>>,
    theme: &'a Theme,
    /// What the names of colours stand for.
    map: HashMap<&'a str, &'a str>,
    number: usize,
}

impl<'a> Slide<'a> {
    fn new(
        deck: &'a Deck<'a>,
        slide: Place<'a>,
        layout: Option<Place<'a>>,
        master: Option<Place<'a>>,
        theme: &'a Theme,
        number: usize,
    ) -> Slide<'a> {
        let mut map: HashMap<&str, &str> = [("tx1", "dk1"), ("bg1", "lt1"), ("tx2", "dk2"), ("bg2", "lt2")].into();
        let own = |place: Place<'a>| place.node.child("clrMapOvr")?.child("overrideClrMapping");
        for node in [master.and_then(|m| m.node.child("clrMap")), layout.and_then(own), own(slide)].into_iter().flatten() {
            map.extend(node.attributes().map(|a| (a.name(), a.value())));
        }
        Slide { deck, slide, layout, master, theme, map, number }
    }

    fn source<'b>(&'b self, relations: &'b Relations, map: &'b dyn Fn(&str) -> String) -> Source<'b> {
        Source { package: self.deck.package, relations, theme: self.theme, map, pictures: &self.deck.pictures }
    }

    fn color_name(&self, name: &str) -> String {
        self.map.get(name).copied().unwrap_or(name).to_string()
    }

    fn items(&self, writer: &mut Writer, size: [f32; 2], in_all: &mut usize) -> Vec<Item> {
        let mut items = vec![];
        items.extend(self.background(size).map(Item::Shape));
        let shows = |place: &Place| !matches!(place.node.attr("showMasterSp"), Some("0" | "false"));
        let layout = self.layout.filter(|_| shows(&self.slide));
        let master = self.master.filter(|_| layout.as_ref().is_some_and(shows));
        let most = MOST_SHAPES.min(*in_all);
        let mut left = most;
        for (sheet, own) in [(master, false), (layout, false), (Some(self.slide), true)] {
            let Some(sheet) = sheet else { continue };
            let Some(tree) = sheet.node.child("cSld").and_then(|c| c.child("spTree")) else { continue };
            let map = |n: &str| self.color_name(n);
            let source = self.source(sheet.relations, &map);
            let mut reader = Reader { slide: self, source, writer, own, left: &mut left, items: &mut items };
            reader.shapes(tree, &[], &Paint::Nothing, 0);
        }
        *in_all -= most - left;
        items
    }

    fn background(&self, [w, h]: [f32; 2]) -> Option<Shape> {
        let paint = [Some(self.slide), self.layout, self.master].into_iter().flatten().find_map(|place| {
            let node = place.node.child("cSld")?.child("bg")?;
            let map = |n: &str| self.color_name(n);
            let source = self.source(place.relations, &map);
            node.child("bgPr").and_then(|p| source.paint(p)).or_else(|| source.styled(node.child("bgRef")?))
        })?;
        let frame = Frame { w, h, ..Default::default() };
        Some(Shape { frame, geometry: geometry::Geometry::rectangle(w, h), paint, line: None })
    }

    /// The shapes on the layout and the master that say more about a placeholder, and the general kind that it is.
    fn behind(&self, shape: Node) -> (Vec<Place<'a>>, Option<&'static str>) {
        let Some((kind, index)) = placeholder(shape) else { return (vec![], None) };
        let find = |sheet: Option<Place<'a>>, tests: &[&dyn Fn(&str, Option<&str>) -> bool]| {
            let sheet = sheet?;
            let tree = sheet.node.child("cSld")?.child("spTree")?;
            let all: Vec<_> = tree.children().filter_map(|n| Some((n, placeholder(n)?))).collect();
            let (node, _) = tests.iter().find_map(|test| all.iter().find(|(_, (kind, index))| test(kind, *index)))?;
            Some(Place { node: *node, ..sheet })
        };
        let tests: [&dyn Fn(&str, Option<&str>) -> bool; 4] = [
            &|k, i| index.is_some() && i == index && general(k) == general(kind),
            &|_, i| index.is_some_and(|n| n != "0") && i == index,
            &|k, _| k == kind,
            &|k, _| general(k) != "body" && general(k) == general(kind),
        ];
        let layout = find(self.layout, &tests);
        // The layout knows better what it is, as slides often only have the number.
        let kind = layout.and_then(|l| placeholder(l.node)).map_or(kind, |(k, _)| if kind == "obj" { k } else { kind });
        let master = find(self.master, &[&|k, _| general(k) == general(kind)]);
        let kind = match general(kind) {
            "title" => "title",
            "body" => "body",
            _ => "other",
        };
        (layout.into_iter().chain(master).collect(), Some(kind))
    }
}

/// Goes through the shapes of a slide, a layout, a master or a diagram.
struct Reader<'s, 'w> {
    slide: &'s Slide<'s>,
    source: Source<'s>,
    writer: &'w mut Writer,
    /// Whether this is the slide itself. Placeholders of the others only say where those of the slide go.
    own: bool,
    /// How many more shapes there can be.
    left: &'w mut usize,
    items: &'w mut Vec<Item>,
}

impl<'s> Reader<'s, '_> {
    /// Reads the shapes in a tree or a group. `groups` are those around it, the outermost first, and `fill` is what the innermost has.
    fn shapes(&mut self, tree: Node<'s, 's>, groups: &[Group], fill: &Paint, depth: usize) {
        for node in tree.children().filter(|n| n.is_element()) {
            if *self.left == 0 || depth > DEEPEST {
                return;
            }
            *self.left -= 1;
            let hidden = names(node).and_then(|n| n.child("cNvPr")).is_some_and(|n| matches!(n.attr("hidden"), Some("1" | "true")));
            if hidden || (!self.own && placeholder(node).is_some()) {
                continue;
            }
            match node.tag_name().name() {
                "sp" | "cxnSp" => self.shape(node, groups, fill),
                "pic" => self.picture(node, groups),
                "graphicFrame" => self.graphic(node, groups, depth),
                "grpSp" => {
                    let properties = node.child("grpSpPr");
                    let mut inner = groups.to_vec();
                    inner.extend(properties.and_then(|p| p.child("xfrm")).and_then(Group::read));
                    let own = properties.and_then(|p| self.source.paint(p)).filter(|p| !matches!(p, Paint::Group));
                    self.shapes(node, &inner, own.as_ref().unwrap_or(fill), depth + 1);
                }
                "AlternateContent" => {
                    if let Some(inside) = alternative(node) {
                        self.shapes(inside, groups, fill, depth + 1);
                    }
                }
                _ => {}
            }
        }
    }

    /// Where a shape is on the page, which its placeholders say if it does not itself.
    fn frame(&self, own: Option<Node>, behind: &[Place], groups: &[Group]) -> Option<Frame> {
        let of_behind = |p: &Place| Frame::read(p.node.child("spPr")?.child("xfrm")?);
        let frame = own.and_then(Frame::read).or_else(|| behind.iter().find_map(of_behind))?;
        Some(groups.iter().rev().fold(frame, |frame, group| group.place(frame)))
    }

    fn shape(&mut self, node: Node<'s, 's>, groups: &[Group], fill: &Paint) {
        let (behind, kind) = if self.own { self.slide.behind(node) } else { (vec![], None) };
        let Some(frame) = self.frame(node.child("spPr").and_then(|p| p.child("xfrm")), &behind, groups) else { return };
        // The nearest first, each with the relations of its own part.
        let places = [Place { node, relations: self.source.relations }].into_iter().chain(behind);
        let places: Vec<Place<'s>> = places.collect();
        let properties = || places.iter().filter_map(|p| Some((p.node.child("spPr")?, p.relations)));
        let style = places.iter().find_map(|p| p.node.child("style"));
        let reference = |name| style.and_then(|s| s.child(name));

        let shaped = properties().map(|p| p.0).find(|p| p.child("prstGeom").is_some() || p.child("custGeom").is_some());
        let rectangle = || geometry::Geometry::rectangle(frame.w, frame.h);
        let geometry = shaped.map_or_else(rectangle, |p| geometry::read(p, frame.w, frame.h));
        let paint = properties().find_map(|(node, relations)| Source { relations, ..self.source }.paint(node));
        let paint = match paint.or_else(|| self.source.styled(reference("fillRef")?)) {
            Some(Paint::Group) => fill.clone(),
            paint => paint.unwrap_or(Paint::Nothing),
        };
        let lines: Vec<Node> = properties().filter_map(|p| p.0.child("ln")).collect();
        let line = self.source.line(&lines, reference("lnRef"));

        let mut area = geometry.text;
        if frame.flip_h != frame.flip_v {
            // The shape is mirrored, but its text is not.
            area = [frame.w - area[2], area[1], frame.w - area[0], area[3]];
        }
        self.items.push(Item::Shape(Shape { frame, geometry, paint, line }));
        self.link(node, frame);

        let mut to = frame.text_transform();
        // The drawings of diagrams say where the text is.
        if let Some(place) = node.child("txXfrm").and_then(Frame::read) {
            let place = groups.iter().rev().fold(place, |frame, group| group.place(frame));
            (area, to) = ([0.0, 0.0, place.w, place.h], place.text_transform());
        }
        let bodies: Vec<Node> = places.iter().filter_map(|p| p.node.child("txBody")).collect();
        if let Some(body) = node.child("txBody") {
            self.text(body, &bodies, kind, reference("fontRef"), area, to);
        }
    }

    /// Text in a shape. `bodies` are that of the shape and those of its placeholders.
    fn text(&mut self, body: Node<'s, 's>, bodies: &[Node<'s, 's>], kind: Option<&str>, font: Option<Node>, area: [f32; 4], to: Transform) {
        if !body.descendants().any(|n| n.is("t") || n.is("fld")) {
            return;
        }
        let settings: Vec<Node> = bodies.iter().filter_map(|b| b.child("bodyPr")).collect();
        let setting = Setting::read(&settings);
        // The first list must be that of the shape itself, so something without levels stands for one that is missing.
        let mut lists = vec![body.child("lstStyle").unwrap_or(body)];
        lists.extend(bodies.iter().skip(1).filter_map(|b| b.child("lstStyle")));
        lists.extend(self.lists(kind));
        let mut base = Base::default();
        if let Some(font) = font {
            base.color = self.source.color(font);
            base.font = match font.attr("idx") {
                Some("major") => Some(self.source.theme.major.clone()),
                Some("minor") => Some(self.source.theme.minor.clone()),
                _ => None,
            };
        }
        let styles = Styles { lists, base, number: self.slide.number.to_string(), shrink: setting.shrink };
        self.items.push(Item::Text(Text::new(self.writer, &self.source, body, &styles, setting, area, to)));
    }

    /// The styles for text that come after those of the shape and its placeholders.
    fn lists(&self, kind: Option<&str>) -> Vec<Node<'s, 's>> {
        let styles = self.slide.master.and_then(|m| m.node.child("txStyles"));
        let style = |name| styles.and_then(|s| s.child(name));
        let defaults = self.slide.deck.defaults;
        let lists = match kind {
            Some("title") => [style("titleStyle"), defaults],
            Some("body") => [style("bodyStyle"), defaults],
            Some(_) => [style("otherStyle"), defaults],
            None => [defaults, style("otherStyle")],
        };
        lists.into_iter().flatten().collect()
    }

    /// The address that a click on all of a shape leads to.
    fn link(&mut self, node: Node, frame: Frame) {
        let click = names(node).and_then(|n| n.child("cNvPr")).and_then(|n| n.child("hlinkClick"));
        let relation = click.and_then(|c| self.source.relations.get(relation_id(c)?)).filter(|r| r.external);
        self.items.extend(relation.map(|r| Item::Link(frame, r.target.clone())));
    }

    fn picture(&mut self, node: Node<'s, 's>, groups: &[Group]) {
        let behind = if self.own { self.slide.behind(node).0 } else { vec![] };
        let Some(frame) = self.frame(node.child("spPr").and_then(|p| p.child("xfrm")), &behind, groups) else { return };
        self.items.extend(drawing::picture(&self.source, node, frame).map(Item::Shape));
        self.link(node, frame);
    }

    /// Tables, charts, diagrams, and things from other programs, which all come in the same kind of frame.
    fn graphic(&mut self, node: Node<'s, 's>, groups: &[Group], depth: usize) {
        let behind = if self.own { self.slide.behind(node).0 } else { vec![] };
        let Some(frame) = self.frame(node.child("xfrm"), &behind, groups) else { return };
        let Some(data) = node.child("graphic").and_then(|g| g.child("graphicData")) else { return };
        self.link(node, frame);
        if let Some(table) = data.child("tbl") {
            let styles = Styles { lists: self.lists(None), number: self.slide.number.to_string(), ..Default::default() };
            let table = tables::read(self.writer, &self.source, table, self.slide.deck.tables, &styles, frame.x, frame.y);
            return self.items.push(Item::Table(table));
        }
        let size = [frame.w, frame.h];
        if let Some(chart) = data.child("chart") {
            let part = relation_id(chart).and_then(|id| self.source.relations.get(id)).filter(|r| !r.external);
            if let Some(chart) = part.and_then(|r| chart::read(self.writer, &self.source, &r.target, size)) {
                return self.items.push(Item::Chart(chart, frame));
            }
        }
        if data.child("relIds").is_some_and(|ids| self.diagram(ids, frame, depth).is_some()) {
            return;
        }
        // Things from other programs come with a picture of how they look there.
        let inside = data.child("AlternateContent").and_then(alternative).unwrap_or(data);
        if let Some(pic) = inside.child("oleObj").and_then(|o| o.child("pic")) {
            return self.items.extend(drawing::picture(&self.source, pic, frame).map(Item::Shape));
        }
        if let Some(shape) = inside.child("oleObj").and_then(|o| self.preview(o, frame)) {
            return self.items.push(Item::Shape(shape));
        }
        let name = names(node).and_then(|n| n.child("cNvPr")).and_then(|n| n.attr("name")).unwrap_or_default();
        self.items.push(Item::Chart(chart::empty(self.writer, &self.source, name, size), frame));
    }

    /// How something from another program looks there, which older files keep in a drawing of its own (VML).
    fn preview(&self, object: Node, frame: Frame) -> Option<Shape> {
        let (package, id) = (self.source.package, object.attr("spid")?);
        let part = &self.source.relations.values().find(|r| r.kind == "vmlDrawing" && !r.external)?.target;
        let text = package.text(part)?;
        let xml = parse(&text).ok()?;
        let shape = xml.descendants().find(|n| n.is("shape") && n.attributes().any(|a| matches!(a.name(), "id" | "spid") && a.value() == id))?;
        let relations = package.relations(part);
        let image = relations.get(shape.child("imagedata")?.attr("relid")?).filter(|r| !r.external)?;
        let image = self.source.pictures.get(package, &image.target)?;
        let paint = Paint::Picture(Picture { image, crop: [0.0; 4], inset: [0.0; 4], opacity: 1.0, tile: None });
        Some(Shape { frame, geometry: Geometry::rectangle(frame.w, frame.h), paint, line: None })
    }

    /// The shapes that PowerPoint made of a SmartArt diagram and saved along with it.
    fn diagram(&mut self, ids: Node, frame: Frame, depth: usize) -> Option<()> {
        let (package, relations) = (self.source.package, self.source.relations);
        // The data of the diagram names its drawing. If the slide has only one, there is no doubt either.
        let named = || {
            let text = package.text(&relations.get(ids.attr("dm")?)?.target)?;
            let xml = parse(&text).ok()?;
            let id = xml.descendants().find(|n| n.is("dataModelExt"))?.attr("relId")?;
            relations.get(id).filter(|r| r.kind == "diagramDrawing").cloned()
        };
        let only = || {
            let mut all = relations.values().filter(|r| r.kind == "diagramDrawing");
            all.next().filter(|_| all.next().is_none()).cloned()
        };
        let part = named().or_else(only)?.target;
        let text = package.text(&part)?;
        let xml = parse(&text).ok()?;
        let tree = xml.root_element().child("spTree")?;
        let own = package.relations(&part);
        let group = Group { frame, x: 0.0, y: 0.0, w: frame.w, h: frame.h };
        let source = Source { relations: &own, ..self.source };
        let mut reader = Reader { slide: self.slide, source, writer: self.writer, own: false, left: self.left, items: self.items };
        reader.shapes(tree, &[group], &Paint::Nothing, depth + 1);
        Some(())
    }
}

/// What programs that lack the newest features should show, which is often a picture.
fn alternative<'a>(node: Node<'a, 'a>) -> Option<Node<'a, 'a>> {
    let filled = |n: &Node| n.children().any(|n| n.is_element());
    node.child("Fallback").filter(filled).or_else(|| node.child("Choice"))
}
