//! Marking up pages: the tools, and choosing, moving, resizing, turning and cropping what is on a page.
mod shape_bar;

pub(super) use crate::tool_options::STRONG;
use crate::tool_options::{ToolOptions, LIGHT, Paint, Palette};
use super::steps::{Did, Steps};
use super::*;
use std::time::Duration;
use pdfrond::{Annotation, Change, Dash, End, Face, Family, Figure, Kind, LINE, Mark, New, PADDING, Picture, Rgb, Shape, Stack, TextRow, Typed, TypedRow};

/// Colours to choose from, in the order of the rainbow. As many of each kind, so that the bar keeps its width.
/// How close the mouse has to be to a handle, and how far the one for turning is from the frame, in window pixels.
const REACH: f32 = 9.0;
pub(super) const KNOB: f32 = 24.0;
/// How much higher the bar for a text box is with its row for the font.
const FACES: f32 = 34.0;
/// The largest that the dot beside the size of the pen gets.
const DOT: f32 = 24.0;
/// How wide the panel of a comment is, in which its colours and the button to delete it fit side by side.
const COMMENT: f32 = 300.0;
/// Strokes this soon after each other are one drawing.
const PAUSE: Duration = Duration::from_millis(1200);

pub(super) type Spot = (f32, f32);

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Tool {
    Mark(Mark),
    Comment,
    Text,
    Draw,
    /// Rubbing out parts of drawings.
    Erase,
    Figure(Figure),
    /// Typing in the text of the page.
    Edit,
    /// Selecting what is part of the page, to move and change it.
    Arrange,
    /// Making a form.
    Field,
    /// Marking what is to be redacted.
    Redact,
    /// Dragging the place of a link.
    Link,
    /// Dragging the place of a certificate signature.
    Certify,
    /// Putting a signature, stamp or image where the mouse is.
    Place(super::shelf::Stock),
    /// Typing the header and footer.
    Lines,
    /// A text or picture across pages.
    Watermark,
}

/// What the mouse is doing while its button is down.
enum Action {
    /// From this point.
    Move(Spot, Annotation),
    /// Which sides are held: -1 for left or top, 1 for right or bottom, 0 for neither.
    Resize(Spot, Annotation),
    Turn(Annotation),
    Draw,
    /// The page and place where the eraser is, and whether it rubs. Until the mouse moves, it is a click, which takes a whole stroke.
    Erase(usize, Spot, bool),
    /// Selecting text to mark.
    Mark(Mark),
    /// Dragging out a new text box.
    Text(usize, Spot),
    /// Or a new figure.
    Figure(usize, Spot, Figure),
    /// Selecting in the text box that is being typed in.
    Select,
}

#[derive(Clone, PartialEq)]
pub(super) enum Editing {
    /// What a field of a form says. The rest is in `Markup::form`.
    Form(usize, usize),
    /// The rest of the next two is in `Markup::draft`.
    NewText(usize),
    Text(usize, usize),
    NewComment(usize, Spot),
    Comment(usize, usize),
}

/// A text box that is being typed in. The document does not have it like this yet.
#[derive(Clone)]
struct Draft {
    page: usize,
    /// As it is in the document, unless it is new.
    old: Option<Annotation>,
    /// Whether it becomes part of the page once it is typed, rather than a text box.
    on_page: bool,
    /// Where it was put, if it was moved. Its height follows from its text.
    place: Option<Shape>,
    /// Whether its width does too.
    grows: bool,
    size: f32,
    color: Rgb,
    opacity: f32,
    /// What it said when `faces` last fitted it.
    text: String,
    faces: Vec<(usize, Face)>,
    /// For what is typed next, if that was chosen with nothing selected.
    next_face: Option<Face>,
    /// How it was after the last change, and before the others.
    known: Option<DraftState>,
    steps: Steps<DraftState>,
    /// The part of the text that is selected, as of the last frame.
    selected: std::ops::Range<usize>,
    /// Whether it says nothing. Then a letter stands in for the text, to know how high it is.
    blank: bool,
    now: Annotation,
    /// A version of the document that has it like this.
    version: Option<Arc<Document>>,
    rows: Vec<TextRow>,
}

/// How a text box was at some time while somebody typed in it.
#[derive(Clone)]
struct DraftState {
    text: String,
    selection: std::ops::Range<usize>,
    look: (Option<Shape>, bool, f32, Rgb, f32, Vec<(usize, Face)>),
}

impl Draft {
    fn state(&self) -> DraftState {
        let look = (self.place, self.grows, self.size, self.color, self.opacity, self.faces.clone());
        DraftState { text: self.text.clone(), selection: self.selected.clone(), look }
    }

    /// Notes what changed since the last time, if anything did.
    fn note(&mut self, held: bool) {
        let now = self.state();
        if let Some(before) = self.known.take()
            && (before.text != now.text || before.look != now.look)
        {
            let did = Did::between(&before.text, &now.text, held);
            self.steps.note(before, did, Instant::now());
        }
        self.known = Some(now);
    }

    /// A version of a document with it, and which annotation it is there.
    fn put(&self, document: &Document, text: &str) -> Result<(Document, usize), pdfrond::Error> {
        let (page, size, color) = (self.page, self.size, self.color);
        let Some(old) = &self.old else {
            let shape = self.place.unwrap_or(self.now.shape);
            let new = document.annotate(page, New::Text { shape, text, faces: &self.faces, size, color, grows: self.grows })?;
            return see_through(new, page, self.opacity);
        };
        let mut new = document.change_annotation(page, old.id, Change::Styled(text, &self.faces))?;
        if size != old.text_size {
            new = new.change_annotation(page, old.id, Change::TextSize(size))?;
        }
        if color != old.color {
            new = new.change_annotation(page, old.id, Change::Color(color))?;
        }
        if self.opacity != old.opacity {
            new = new.change_annotation(page, old.id, Change::Opacity(self.opacity))?;
        }
        if self.grows != old.grows {
            new = new.change_annotation(page, old.id, Change::Grows(self.grows))?;
        }
        if let Some(shape) = self.place {
            new = new.change_annotation(page, old.id, Change::Shape(shape))?;
            let marks = super::group::marks_over(&document.annotations(page), old);
            new = super::group::carry_marks(new, page, &marks, &old.shape, &super::group::text_place(&old.shape, &shape))?;
        }
        Ok((new, old.id))
    }

    fn differs(&self, text: &str) -> bool {
        match &self.old {
            None => !text.trim().is_empty(),
            Some(old) => old.text != text || self.place.is_some_and(|p| p != old.shape) || self.grows != old.grows || (self.size, self.color, self.opacity) != (old.text_size, old.color, old.opacity) || self.faces != old.faces,
        }
    }

    /// Keeps the faces with their characters after the text changed, with the cursor behind the change.
    fn follow(&mut self, text: &str, cursor: usize) {
        if self.text == text {
            return;
        }
        let same = |a: &mut dyn Iterator<Item = (u8, u8)>| a.take_while(|(a, b)| a == b).count();
        let end = same(&mut self.text.bytes().rev().zip(text.bytes().rev())).min(text.len() - cursor.min(text.len()));
        let start = same(&mut self.text.bytes().zip(text.bytes())).min(self.text.len().min(text.len()) - end);
        let (old_end, new_end) = (self.text.len() - end, text.len() - end);
        // New text looks like what is before it, or what it replaced.
        let before = if old_end > start || start == 0 { start } else { start - 1 };
        let face = self.next_face.take().unwrap_or(Face::at(&self.faces, before));
        let mut faces: Vec<_> = self.faces.iter().copied().filter(|f| f.0 < start).collect();
        if new_end > start {
            faces.push((start, face));
        } else {
            // Nothing is there now, but more may be typed.
            self.next_face = Some(face);
        }
        faces.push((new_end, Face::at(&self.faces, old_end)));
        faces.extend(self.faces.iter().filter(|f| f.0 > old_end).map(|f| (f.0 - old_end + new_end, f.1)));
        self.faces = Face::tidy(&faces, text.len());
        self.text = text.into();
    }
}

/// A field of a form that is being typed in. The document does not have it like this yet.
struct TypedForm {
    page: usize,
    id: usize,
    shape: Shape,
    color: Rgb,
    rows: Vec<TypedRow>,
    scroll: Spot,
    /// Where the cursor was when it was drawn.
    cursor: usize,
    version: Arc<Document>,
}

/// Makes something that was just added see-through.
fn see_through((document, id): (Document, usize), page: usize, opacity: f32) -> Result<(Document, usize), pdfrond::Error> {
    if opacity >= 1.0 { Ok((document, id)) } else { Ok((document.change_annotation(page, id, Change::Opacity(opacity))?, id)) }
}

/// A drawing that is not on its page yet.
struct Strokes {
    page: usize,
    lines: Vec<Vec<Spot>>,
    /// Those that were undone, the last one first.
    undone: Vec<Vec<Spot>>,
    /// How many times it changed.
    changes: u64,
    look: Ink,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Ink {
    width: f32,
    color: Rgb,
    opacity: f32,
    /// What is below shows through.
    marker: bool,
}

impl Ink {
    /// How the app itself draws it. It can not blend like a marker, so for that moment it only lets some through.
    fn shown(self) -> Hsla {
        color(self.color).opacity(self.opacity * if self.marker { 0.7 } else { 1.0 })
    }
}

/// What a number in one of the bars is for.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Measure {
    Text,
    /// In a field of a form, where 0 means as large as fits.
    Field,
    Pen,
    /// The highlighter where there is no text.
    Marker,
    Eraser,
    /// The line around a figure.
    Edge,
    /// The corners of a box.
    Round,
    /// The text of headers and footers.
    Header,
    /// How much of the page a watermark takes up, its angle and how opaque it is.
    Share,
    Angle,
    Opacity,
}

impl Measure {
    fn choices(self) -> &'static [f32] {
        match self {
            Measure::Text => &[8.0, 10.0, 12.0, 14.0, 16.0, 18.0, 24.0, 32.0, 48.0, 72.0, 96.0],
            Measure::Header => &[6.0, 7.0, 8.0, 9.0, 10.0, 11.0, 12.0, 14.0, 16.0, 18.0, 24.0, 32.0],
            Measure::Share => &[25.0, 50.0, 60.0, 70.0, 80.0, 90.0, 100.0, 150.0],
            Measure::Angle => &[90.0, 60.0, 45.0, 30.0, 0.0, -30.0, -45.0, -60.0, -90.0],
            Measure::Opacity => &[5.0, 10.0, 15.0, 20.0, 25.0, 30.0, 40.0, 50.0, 75.0, 100.0],
            Measure::Field => &[0.0, 6.0, 8.0, 9.0, 10.0, 11.0, 12.0, 14.0, 16.0, 18.0, 24.0, 32.0],
            Measure::Marker => &[6.0, 8.0, 10.0, 12.0, 14.0, 18.0, 24.0, 32.0, 48.0, 96.0, 200.0],
            Measure::Eraser => &[4.0, 6.0, 8.0, 12.0, 16.0, 24.0, 32.0, 48.0, 72.0],
            Measure::Edge => &[0.0, 0.5, 1.0, 2.0, 3.0, 4.0, 6.0, 8.0, 12.0],
            Measure::Round => &[0.0, 4.0, 8.0, 12.0, 16.0, 24.0, 32.0, 48.0],
            Measure::Pen => &[0.5, 1.0, 2.0, 3.0, 4.0, 6.0, 8.0, 12.0, 16.0, 24.0],
        }
    }

    fn limits(self) -> (f32, f32) {
        match self {
            Measure::Text => (1.0, 400.0),
            Measure::Header => (1.0, 200.0),
            Measure::Share => (1.0, 500.0),
            Measure::Angle => (-180.0, 180.0),
            Measure::Opacity => (1.0, 100.0),
            Measure::Field => (0.0, 144.0),
            Measure::Pen => (0.25, 100.0),
            Measure::Marker => (0.25, 1000.0),
            Measure::Eraser => (1.0, 200.0),
            Measure::Edge => (0.0, 100.0),
            Measure::Round => (0.0, 1000.0),
        }
    }

    /// How far a press on - or + goes for what is not a size in points.
    fn step(self) -> Option<f32> {
        matches!(self, Measure::Share | Measure::Angle | Measure::Opacity).then_some(5.0)
    }

    fn label(self, size: f32) -> String {
        if self.step().is_some() {
            return super::watermark::with_unit(self, size);
        }
        if self == Measure::Field && size == 0.0 { "Auto".into() } else { short(size) }
    }
}

/// Without decimals that say nothing.
fn short(v: f32) -> String {
    format!("{}", (v * 100.0).round() / 100.0)
}

/// Where the bar beside something is, and for what, so that it stays under the mouse.
struct CardPlace {
    of: (usize, usize),
    at: Spot,
    scroll: (f32, f32),
    zoom: f32,
}

/// What was just added to a page, which does not show it yet.
pub(super) enum Kept {
    Strokes(Vec<Vec<Spot>>, Ink),
    /// Lines of text that were marked, with their corners as the text sees them.
    Marks(Mark, Vec<[Spot; 4]>, Ink),
    Float(float::Float),
    /// Part of the page, in pixels at a scale.
    Part(Arc<RenderImage>, [u32; 4], f32),
}

/// Text that was being typed when the document was saved.
pub(super) struct Typing {
    editing: Editing,
    text: String,
    selection: std::ops::Range<usize>,
    draft: Option<Draft>,
    answer: Option<super::comments::Paused>,
}

/// The lists that buttons in the bars open.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum List {
    /// How a line looks, or what is at one of its ends.
    Line(LinePart),
    /// How round the corners are.
    Corners,
    /// Tools without a button of their own.
    More,
    /// The fonts, in an upright bar.
    Font,
    /// What is seldom changed about headers, footers and watermarks.
    Pages,
    /// The text of a watermark, in an upright bar.
    Words,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum LinePart {
    Start,
    Middle,
    End,
}

/// Something in the bar at the bottom.
#[derive(Clone, Copy)]
enum Slot {
    /// No tool: selecting text and choosing what was added.
    Pointer,
    Tool(&'static str, &'static str, Tool),
    /// Opens a panel.
    Panel(&'static str, &'static str, fn(&mut Viewer, &mut Window, &mut Context<Viewer>)),
}

impl Slot {
    fn look(&self) -> (&'static str, &'static str) {
        match self {
            Slot::Pointer => ("pointer", "Select (Esc)"),
            Slot::Tool(icon, name, _) | Slot::Panel(icon, name, _) => (icon, name),
        }
    }
}

/// Where the lists of a bar open. Those of an upright one, beside the tools, open to a side.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Opens {
    Up,
    Down,
    Left,
    Right,
}

impl Opens {
    pub(super) fn of(up: bool) -> Opens {
        if up { Opens::Up } else { Opens::Down }
    }

    pub(super) fn is_upright(self) -> bool {
        matches!(self, Opens::Left | Opens::Right)
    }

    /// Where a list is that a button opens.
    pub(super) fn list(self, list: impl IntoElement) -> Div {
        match self {
            Opens::Left | Opens::Right => self.beside(6.0, list),
            Opens::Up => div().absolute().left_0().bottom(px(34.0)).child(deferred(list)),
            Opens::Down => div().absolute().left_0().top(px(34.0)).child(deferred(list)),
        }
    }

    /// A place beside a button of an upright bar for a list.
    pub(super) fn beside(self, above: f32, list: impl IntoElement) -> Div {
        let (place, anchor) = if self == Opens::Left { (div().right(px(38.0)), Anchor::TopRight) } else { (div().left(px(38.0)), Anchor::TopLeft) };
        place.absolute().top(px(-above)).child(deferred(anchored().anchor(anchor).snap_to_window_with_margin(px(8.0)).child(list)))
    }
}

/// How wide a button in that bar is with the room after it, and a line between groups.
const SLOT: f32 = 32.0;
const BETWEEN: f32 = 11.0;

/// Whether a colour is not one of those that are always there.
pub(super) fn is_custom(all: &Palette, c: Rgb, opacity: f32) -> bool {
    opacity < 0.995 || !all.contains(&c)
}

/// The mouse wheel over a number.
#[derive(Default)]
pub(super) struct Wheel {
    /// How far it was turned since the last step.
    turned: f32,
    /// The version that the last step made, and when.
    made: Option<(Arc<Document>, Instant)>,
}

impl Wheel {
    /// Which way the number goes: 1 for up, -1 for down, and 0 as long as it was not turned far enough.
    pub(super) fn turned(&mut self, e: &ScrollEvent) -> f32 {
        // One notch is a line or more. A touchpad gives pixels, and fine wheels parts of a line.
        self.turned += match e.delta {
            ScrollDelta::Lines(lines) => lines.y,
            ScrollDelta::Pixels(pixels) => f32::from(pixels.y) / 24.0,
        };
        if self.turned.abs() < 0.99 {
            return 0.0;
        }
        std::mem::take(&mut self.turned).signum()
    }
}

pub(super) struct Markup {
    /// Whether the tools are shown.
    pub(super) open: bool,
    pub(super) tool: Option<Tool>,
    /// What the tools make things with.
    pub(super) options: ToolOptions,
    /// The one in the settings when this was last compared with it.
    options_seen: ToolOptions,
    pub(super) picker: Option<super::color::Picker>,
    /// The next press takes a colour from the page: for what is chosen, or for the tool.
    pub(super) dropper: Option<bool>,
    /// The symbol of a comment, with its colour and size.
    symbol: Option<(Rgb, u32, Arc<RenderImage>)>,
    /// The colours are for the inside of a figure rather than its line.
    for_inside: bool,
    /// Page and id.
    chosen: Option<(usize, usize)>,
    cropping: bool,
    action: Option<Action>,
    strokes: Option<Strokes>,
    field: Entity<Field>,
    /// With the page, the number of the edit, and the frames since the page shows it.
    pub(super) kept: Vec<(usize, u64, u8, Kept)>,
    editing: Option<Editing>,
    /// Goes with editing a text box.
    form: Option<TypedForm>,
    draft: Option<Draft>,
    /// The open list of sizes, and whether it is for what is chosen.
    sizes: Option<(Measure, bool)>,
    over_sizes: bool,
    card: Option<CardPlace>,
    over_card: bool,
    /// Where something was when it was pressed, by page and id, as dragging can take it to another page.
    origin: Option<(usize, usize)>,
    /// Whether the menu for the order of things is open.
    stacking: bool,
    /// A list that is open.
    pub(super) list: Option<List>,
    pub(super) over_list: bool,
    /// Whether Shift was held when the mouse last moved.
    shift: bool,
    over_stacking: bool,
    /// Whether what was pressed was chosen before.
    was_chosen: bool,
    /// The text in the field when editing started.
    was: String,
    /// The version that a double click with a marking tool made. A third click marks the line instead.
    marked_word: Option<Arc<Document>>,
    clicks: usize,
    known: HashMap<usize, Arc<Vec<Annotation>>>,
    pub(super) wheel: Wheel,
}

impl Markup {
    pub(super) fn new(cx: &mut Context<Viewer>) -> Markup {
        // Nothing is filled in or suggested.
        let field = cx.new(|cx| {
            let mut field = Field::new("", cx);
            field.multiline = true;
            field
        });
        Markup {
            open: Settings::of(cx).tools == crate::settings::Tools::Shown,
            tool: None,
            options: Settings::of(cx).tool_options.clone(),
            options_seen: Settings::of(cx).tool_options.clone(),
            picker: None,
            dropper: None,
            symbol: None,
            list: None,
            over_list: false,
            for_inside: false,
            chosen: None,
            cropping: false,
            action: None,
            strokes: None,
            field,
            kept: vec![],
            editing: None,
            draft: None,
            form: None,
            sizes: None,
            over_sizes: false,
            card: None,
            over_card: false,
            origin: None,
            stacking: false,
            shift: false,
            over_stacking: false,
            was_chosen: false,
            was: String::new(),
            marked_word: None,
            clicks: 0,
            known: HashMap::new(),
            wheel: Wheel::default(),
        }
    }

    pub(super) fn tool(&self) -> Option<Tool> {
        self.tool
    }

    /// Whether a list or the colours are open.
    pub(super) fn has_open_list(&self) -> bool {
        self.list.is_some() || self.sizes.is_some() || self.picker.is_some()
    }

    pub(super) fn set_tool(&mut self, tool: Tool) {
        self.tool = Some(tool);
    }

    /// Lets go of what is chosen, and says what that was.
    pub(super) fn take_chosen(&mut self) -> Option<(usize, usize)> {
        self.editing = None;
        self.chosen.take()
    }

    pub(super) fn choose(&mut self, one: (usize, usize)) {
        self.chosen = Some(one);
    }

    pub(super) fn chosen_place(&self) -> Option<(usize, usize)> {
        self.chosen
    }

    /// The comment that is open has another number now.
    pub(super) fn follow_comment(&mut self, page: usize, id: usize) {
        self.chosen = Some((page, id));
        self.editing = Some(Editing::Comment(page, id));
    }

    pub(super) fn field(&self) -> &Entity<Field> {
        &self.field
    }

    /// Follows pages to their new places.
    pub(super) fn renumber(&mut self, to: &HashMap<usize, usize>) {
        self.known = std::mem::take(&mut self.known).into_iter().filter_map(|(p, a)| Some((*to.get(&p)?, a))).collect();
        self.chosen = self.chosen.and_then(|(p, id)| Some((*to.get(&p)?, id)));
    }

    pub(super) fn forget(&mut self, page: usize) {
        self.known.remove(&page);
    }

    /// Drops what is being typed.
    pub(super) fn stop_typing(&mut self) {
        self.editing = None;
        self.draft = None;
        self.form = None;
    }

    /// Whether something chosen is being moved, turned or resized.
    pub(super) fn is_dragging(&self) -> bool {
        matches!(self.action, Some(Action::Move(..) | Action::Resize(..) | Action::Turn(_)))
    }

    /// Whether that is in a text box.
    pub(super) fn is_typing_text(&self) -> bool {
        self.draft.is_some()
    }

    /// Whether it is a text box that says nothing yet.
    pub(super) fn is_typing_form(&self) -> bool {
        self.form.is_some()
    }

    /// Whether the colours that were used last are for the inside of a figure.
    pub(super) fn for_inside(&self) -> bool {
        self.for_inside
    }

    pub(super) fn is_blank(&self) -> bool {
        self.draft.as_ref().is_some_and(|d| d.blank)
    }

    /// The colour that a tool uses, and how opaque that is.
    pub(super) fn ink_of(&self, tool: Tool) -> (Rgb, f32) {
        let paint = self.paint(tool);
        (paint.color, paint.opacity)
    }

    /// How thick the lines of the pen or the highlighter are.
    pub(super) fn line_of(&self, tool: Tool) -> f32 {
        if tool == Tool::Draw { self.options.pen } else { self.options.marker }
    }

    /// Each tool has its own.
    fn paint(&self, tool: Tool) -> Paint {
        self.options.paints[Self::paint_of(tool)]
    }

    fn paint_mut(&mut self, tool: Tool) -> &mut Paint {
        &mut self.options.paints[Self::paint_of(tool)]
    }

    fn paint_of(tool: Tool) -> usize {
        match tool {
            Tool::Mark(Mark::Highlight) => 0,
            Tool::Mark(Mark::Underline) => 1,
            Tool::Mark(Mark::StrikeOut) => 2,
            Tool::Comment => 3,
            Tool::Text => 4,
            Tool::Figure(_) => 6,
            Tool::Lines => 7,
            Tool::Watermark => 8,
            _ => 5,
        }
    }

    /// The tool that makes something, and so what its colours are for.
    fn tool_for(&self, kind: Kind) -> Tool {
        match kind {
            Kind::Mark(mark) => Tool::Mark(mark),
            Kind::Comment => Tool::Comment,
            Kind::Text => Tool::Text,
            Kind::Figure(figure) => Tool::Figure(figure),
            _ => Tool::Draw,
        }
    }

    pub(super) fn palette(tool: Tool) -> Palette {
        if Self::is_light(tool) { LIGHT } else { STRONG }
    }

    fn is_light(tool: Tool) -> bool {
        matches!(tool, Tool::Mark(Mark::Highlight) | Tool::Comment)
    }
}

pub(super) fn color(c: Rgb) -> Hsla {
    rgb((c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32).into()
}

/// Where a new comment goes for a press at a point of a page of this size.
pub(super) fn comment_place((x, y): Spot, (w, h): Spot) -> Spot {
    ((x - 5.0).clamp(0.0, (w - 20.0).max(0.0)), (y - 18.0).clamp(0.0, (h - 20.0).max(0.0)))
}

/// What an error means for the user.
fn failed(e: pdfrond::Error) -> String {
    format!("Could not change the page: {}", e.0)
}

/// Reads a picture file. Photos stay as they are unless they have to be turned.
pub(super) fn read_picture(data: &[u8]) -> Option<Picture> {
    use image::ImageDecoder;
    let reader = image::ImageReader::new(std::io::Cursor::new(data)).with_guessed_format().ok()?;
    let is_jpeg = reader.format() == Some(image::ImageFormat::Jpeg);
    let mut decoder = reader.into_decoder().ok()?;
    let orientation = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    if is_jpeg && let Some(picture) = Picture::from_jpeg(data.to_vec()) {
        // Decoding and compressing it again would make the file many times larger.
        return Some(picture.oriented(orientation.to_exif()));
    }
    let mut picture = image::DynamicImage::from_decoder(decoder).ok()?;
    picture.apply_orientation(orientation);
    let rgba = picture.into_rgba8();
    Picture::from_rgba(rgba.width(), rgba.height(), &rgba)
}

/// What something is called in the name of a step to undo.
fn noun(kind: Kind) -> &'static str {
    match kind {
        Kind::Mark(Mark::Highlight) => "highlight",
        Kind::Mark(Mark::Underline) => "underline",
        Kind::Mark(Mark::StrikeOut) => "strikethrough",
        Kind::Comment => "comment",
        Kind::Text => "text box",
        Kind::Drawing => "drawing",
        Kind::Picture => "picture",
        Kind::Figure(figure) if figure.is_line() => "line",
        Kind::Figure(_) => "shape",
        Kind::Other => "annotation",
    }
}

impl Viewer {
    /// Keeps what the tools use in the settings, or takes over what another document changed there. Called before each frame.
    pub(super) fn share_options(&mut self, cx: &mut Context<Self>) {
        let stored = &Settings::of(cx).tool_options;
        let options = &self.markup.options;
        if *stored != self.markup.options_seen {
            let stored = stored.clone();
            self.markup.options = stored.clone();
            self.markup.options_seen = stored;
        } else if options != stored && !self.is_dragging_color() {
            let (options, this) = (options.clone(), cx.weak_entity());
            cx.defer(move |cx| {
                if let Err(e) = Settings::change(cx, |s| s.tool_options = options) {
                    let _ = this.update(cx, |this, cx| this.say(e, cx));
                }
            });
        }
    }

    pub(super) fn reset_markup(&mut self, cx: &mut Context<Self>) {
        self.forget_kept();
        self.drop_float();
        let old = std::mem::replace(&mut self.markup, Markup::new(cx));
        self.markup = Markup {
            known: HashMap::new(),
            chosen: None,
            cropping: false,
            action: None,
            strokes: None,
            kept: vec![],
            editing: None,
            draft: None,
            form: None,
            sizes: None,
            card: None,
            marked_word: None,
            picker: None,
            dropper: None,
            symbol: None,
            ..old
        };
    }

    pub(super) fn annotations(&mut self, page: usize) -> Arc<Vec<Annotation>> {
        let Some(document) = &self.document else { return Default::default() };
        self.markup.known.entry(page).or_insert_with(|| document.annotations(page).into()).clone()
    }

    fn annotation(&mut self, (page, id): (usize, usize)) -> Option<Annotation> {
        self.annotations(page).iter().find(|a| a.id == id).cloned()
    }

    pub(super) fn has_annotation(&mut self, page: usize, id: usize) -> bool {
        self.has_field(page, id) || self.form_field(page, id).is_some() || self.annotation((page, id)).is_some()
    }

    /// What floats above its page: which one the page has to leave out, how it is now, and a version that has it like that.
    pub(super) fn to_float(&mut self) -> Option<(usize, Option<usize>, Annotation, Arc<Document>)> {
        if let Some(f) = &self.markup.form {
            let [a, b, c, d] = f.shape.corners();
            let (x, y) = ([a.0, b.0, c.0, d.0], [a.1, b.1, c.1, d.1]);
            let least = |v: [f32; 4]| v.into_iter().fold(f32::MAX, f32::min);
            let most = |v: [f32; 4]| v.into_iter().fold(f32::MIN, f32::max);
            let now = super::form_maker::as_annotation(f.id, [least(x), least(y), most(x), most(y)], false);
            return Some((f.page, Some(f.id), now, f.version.clone()));
        }
        if let Some(d) = &self.markup.draft {
            return Some((d.page, d.old.as_ref().map(|a| a.id), d.now.clone(), d.version.clone()?));
        }
        if self.is_making_forms() {
            return self.field_to_float();
        }
        let (page, a) = self.chosen()?;
        let moves = matches!(a.kind, Kind::Text | Kind::Picture | Kind::Drawing | Kind::Comment | Kind::Figure(_)) && !a.locked;
        Some((page, Some(a.id), a, self.document.clone()?)).filter(|_| moves)
    }

    fn chosen(&mut self) -> Option<(usize, Annotation)> {
        if let Some(d) = &self.markup.draft {
            return Some((d.page, d.now.clone()));
        }
        let place = self.markup.chosen?;
        Some((place.0, self.annotation(place)?))
    }

    fn change(&mut self, page: usize, id: usize, change: Change, cx: &mut Context<Self>) {
        let Some(document) = &self.document else { return };
        let kind = document.annotations(page).iter().find(|a| a.id == id).map(|a| a.kind);
        let what = kind.map_or(String::new(), |k| format!("change {}", noun(k)));
        match document.change_annotation(page, id, change) {
            Ok(new) => self.edit(new, what, cx),
            Err(e) => self.say(failed(e), cx),
        }
    }

    fn add(&mut self, page: usize, new: New, opacity: f32, cx: &mut Context<Self>) -> Option<usize> {
        // In a review it matters whose they are.
        let is_comment = matches!(new, New::Comment { .. });
        let what = match &new {
            New::Mark { mark, .. } | New::MarkQuads { mark, .. } => format!("add {}", noun(Kind::Mark(*mark))),
            New::Comment { .. } => "add comment".into(),
            New::Text { .. } => "add text box".into(),
            New::Drawing { .. } => "add drawing".into(),
            New::Marker { .. } => "add highlight".into(),
            New::Picture { .. } => "add picture".into(),
            New::Stamp { .. } => "add stamp".into(),
            New::Figure { figure, .. } => format!("add {}", noun(Kind::Figure(*figure))),
        };
        let added = self.document.as_ref()?.annotate(page, new).and_then(|new| see_through(new, page, opacity));
        let added = added.and_then(|(d, id)| Ok((if is_comment { self.sign_comment(d, page, id, true, cx)? } else { d }, id)));
        match added {
            Ok((document, id)) => {
                self.edit(document, what, cx);
                Some(id)
            }
            Err(e) => {
                self.say(failed(e), cx);
                None
            }
        }
    }

    // The tools

    pub(super) fn toggle_markup(&mut self, cx: &mut Context<Self>) {
        if self.document.is_some() {
            self.markup.open = !self.markup.open;
            if !self.markup.open {
                self.finish_markup(cx);
                self.markup.tool = None;
            }
            // The same the next time.
            let tools = if self.markup.open { crate::settings::Tools::Shown } else { crate::settings::Tools::Hidden };
            if let Err(e) = Settings::change(cx, |s| s.tools = tools) {
                self.say(e, cx);
            }
            cx.notify();
        }
    }

    pub(super) fn pick(&mut self, tool: Option<Tool>, cx: &mut Context<Self>) {
        if self.document.is_none() {
            return;
        }
        self.finish_markup(cx);
        // Text that is already selected is marked right away.
        if let Some(Tool::Mark(mark)) = tool
            && self.selected().is_some()
        {
            self.mark_selection(mark, cx);
            return;
        }
        self.markup.open |= tool.is_some();
        self.markup.tool = tool.filter(|t| self.markup.tool != Some(*t));
        self.markup.chosen = None;
        self.arrange.leave();
        self.selection = None;
        self.over_link = None;
        cx.notify();
    }

    fn mark_selection(&mut self, mark: Mark, cx: &mut Context<Self>) {
        let (Some((from, to)), Some(document)) = (self.selected(), self.document.clone()) else { return };
        let color = self.markup.paint(Tool::Mark(mark)).color;
        let mut new: Option<Document> = None;
        let mut last_one = None;
        let mut shown = vec![];
        let look = Ink { width: 0.0, color, opacity: self.markup.paint(Tool::Mark(mark)).opacity, marker: mark == Mark::Highlight };
        // One for each page, but a single step to undo.
        for page in from.0..=to.0 {
            let text = self.texts.get(&page).cloned().unwrap_or_else(|| document.page_text(page).into());
            // Without the spaces around the words, which are easy to select along with them.
            let mut range = self.selected_on(page, text.len());
            let blank = |i: usize| text.slice(i..i + 1).trim().is_empty();
            while !range.is_empty() && blank(range.end - 1) {
                range.end -= 1;
            }
            while !range.is_empty() && blank(range.start) {
                range.start += 1;
            }
            let quads = text.quads(range);
            if quads.is_empty() {
                continue;
            }
            let last = new.as_ref().unwrap_or(&document);
            let opacity = self.markup.paint(Tool::Mark(mark)).opacity;
            match last.annotate(page, New::MarkQuads { mark, quads: &quads, color }).and_then(|new| see_through(new, page, opacity))
                .and_then(|(d, id)| Ok((self.sign_comment(d, page, id, true, cx)?, id)))
            {
                Ok((marked, id)) => {
                    new = Some(marked);
                    last_one = Some((page, id));
                    shown.push((page, Kept::Marks(mark, quads, look)));
                }
                Err(e) => return self.say(failed(e), cx),
            }
        }
        if let Some(new) = new {
            let what = format!("add {}", noun(Kind::Mark(mark)));
            self.edit(new, what, cx);
            shown.into_iter().for_each(|(page, marks)| self.keep_until_drawn(page, marks));
            if self.markup.tool.is_none() {
                // Its bar has the colours.
                self.markup.chosen = last_one;
            }
        }
        self.selection = None;
        cx.notify();
    }

    /// Adds what is being typed or drawn to the page, and lets go of everything.
    pub(super) fn finish_markup(&mut self, cx: &mut Context<Self>) {
        self.complete_markup(cx);
        self.group.clear();
        self.maker.leave();
        self.markup.chosen = None;
        self.markup.cropping = false;
        self.close_picker(cx);
        self.markup.sizes = None;
        self.markup.list = None;
        self.form_menu = None;
    }

    /// Puts what is being typed, drawn or moved in the document. What is chosen stays chosen.
    pub(super) fn complete_markup(&mut self, cx: &mut Context<Self>) {
        self.keep_typed(cx);
        self.finish_naming(cx);
        self.markup.action = None;
        self.finish_text(cx);
        self.finish_strokes(cx);
        self.finish_editing(cx);
        self.settle(cx);
    }

    /// The document with the text box that is being typed.
    #[cfg(not(target_family = "wasm"))]
    pub(super) fn typed_version(&self) -> Option<Arc<Document>> {
        let shown = || if self.beside.is_some() { self.base() } else { self.document.clone() };
        self.markup.draft.as_ref().and_then(|d| d.version.clone()).or_else(shown)
    }

    /// Whether something is being typed or drawn that is not in the document yet.
    pub(super) fn has_unfinished(&self, cx: &App) -> bool {
        if self.repeated_differs() || self.typed_title(cx).is_some() || self.typed_details(cx).is_some() || self.is_typing_setting() || self.is_answering(cx) || self.has_typed_over() || self.is_naming(cx) {
            return true;
        }
        if let Some(draft) = &self.markup.draft {
            return draft.differs(self.markup.field.read(cx).text());
        }
        self.markup.strokes.as_ref().is_some_and(|s| !s.lines.is_empty())
            || self.markup.editing.is_some() && self.markup.field.read(cx).text().trim_end() != self.markup.was.trim_end()
    }

    /// Like `complete_markup`, and returns how to go on typing afterwards.
    pub(super) fn pause_typing(&mut self, cx: &mut Context<Self>) -> Option<Typing> {
        self.pause_text(cx);
        let field = self.markup.field.read(cx);
        let (text, selection) = (field.text().to_string(), field.selection());
        let (before, draft) = (self.markup.editing.clone(), self.markup.draft.clone());
        self.markup.action = None;
        self.finish_strokes(cx);
        // While somebody types on, what is saved has it as a text box.
        if let Some(draft) = &mut self.markup.draft {
            draft.on_page = false;
        }
        let answer = self.pause_answer(cx);
        if text.trim().is_empty() && draft.as_ref().is_some_and(|d| d.old.is_some()) {
            // Cleared to type something else. Until then the old text stays in the document.
            self.markup.stop_typing();
            self.settle(cx);
            return Some(Typing { editing: before?, text, selection, draft, answer });
        }
        let written = self.finish_editing(cx);
        self.settle(cx);
        // Nothing typed yet is nowhere in the document, so there it goes on as it was.
        let editing = match before? {
            new @ (Editing::NewText(..) | Editing::NewComment(..)) if text.trim().is_empty() => new,
            _ => written?,
        };
        Some(Typing { editing, text, selection, draft, answer })
    }

    pub(super) fn resume_typing(&mut self, typing: Option<Typing>, window: &mut Window, cx: &mut Context<Self>) {
        self.resume_text(window, cx);
        let Some(Typing { editing, text, selection, draft, answer }) = typing else { return };
        if let Editing::Form(page, id) = editing {
            let Some(field) = self.form_field(page, id) else { return };
            self.type_in(page, &field, window, cx);
        } else if let Editing::Text(page, id) | Editing::Comment(page, id) = editing {
            let Some(a) = self.annotation((page, id)) else { return };
            self.markup.chosen = Some((page, id));
            if a.kind == Kind::Text { self.edit_text(page, &a, window, cx) } else { self.start_comment(page, &a, window, cx) }
            if let (Some(now), Some(before)) = (&mut self.markup.draft, draft) {
                now.on_page = before.on_page;
            }
        } else {
            if matches!(editing, Editing::NewText(_)) {
                self.markup.draft = draft;
            }
            self.start_editing(editing, String::new(), window, cx);
        }
        self.markup.field.update(cx, |f, cx| {
            f.set_text(text, cx);
            f.select(selection, cx);
        });
        self.resume_answer(answer, window, cx);
        self.redraft(cx);
    }

    /// Gives the focus back to the text box being typed in, or else to the pages.
    pub(super) fn refocus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.focus_text(window, cx) {
            return;
        }
        if let Some(field) = self.repeated_field(cx) {
            return field.focus_handle(cx).focus(window, cx);
        }
        let focus = if self.markup.draft.is_some() { self.markup.field.focus_handle(cx) } else { self.focus.clone() };
        focus.focus(window, cx);
    }

    /// Puts a text box that is being dragged while typing back.
    fn put_back(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.markup.is_dragging() {
            return false;
        }
        let (Some(draft), Some(Action::Move(_, a) | Action::Resize(_, a) | Action::Turn(a))) =
            (&mut self.markup.draft, &self.markup.action)
        else {
            return false;
        };
        draft.place = Some(a.shape);
        self.markup.action = None;
        self.drag = None;
        self.redraft(cx);
        true
    }

    /// Gives the focus back to the pages when nothing is being typed.
    pub(super) fn leave_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_text(window, cx);
        if self.markup.editing.is_none() && (self.markup.field.read(cx).is_focused(window) || self.comments.fields()[0].read(cx).is_focused(window)) {
            self.focus.focus(window, cx);
        }
    }

    /// The Escape key. Whether there was something to leave.
    pub(super) fn leave_markup(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.markup.list.take().is_some() || self.form_menu.take().is_some() || self.close_page_menu() || self.close_popup() || self.put_bookmark_back() {
            cx.notify();
            return true;
        }
        if self.markup.dropper.take().is_some() {
            cx.notify();
            return true;
        }
        if self.finish_text(cx) {
            self.focus.focus(window, cx);
            return true;
        }
        // While something is dragged, it goes back.
        if self.is_arranging() && self.is_changing() {
            self.abandon(cx);
        }
        if self.arrange_release() {
            self.drag = None;
            cx.notify();
            return true;
        }
        if self.markup.sizes.is_some() {
            self.close_sizes(window, cx);
            return true;
        }
        if self.redact_release(cx) || self.link_release(cx) || self.maker_release(cx) {
            return true;
        }
        if self.close_picker(cx) {
            self.refocus(window, cx);
            return true;
        }
        if self.put_back(cx) {
            return true;
        }
        if self.group.clear() {
            // Things that were being moved go back.
            self.abandon(cx);
            self.drag = None;
            cx.notify();
            return true;
        }
        if std::mem::take(&mut self.markup.stacking) {
            cx.notify();
            return true;
        }
        let m = &mut self.markup;
        if m.action.is_some() {
            m.action = None;
            if let Some(origin) = m.origin.take() {
                m.chosen = Some(origin);
            }
            self.drag = None;
            self.abandon(cx);
        } else if m.editing.is_some() || m.strokes.is_some() {
            self.finish_strokes(cx);
            self.finish_editing(cx);
        } else if m.cropping {
            m.cropping = false;
        } else if m.chosen.is_some() {
            m.chosen = None;
        } else if self.drop_thing(cx) || self.leave_repeated(window, cx) {
            return true;
        } else if self.markup.tool.is_some() {
            let m = &mut self.markup;
            m.tool = None;
        } else {
            return false;
        }
        self.focus.focus(window, cx);
        cx.notify();
        true
    }

    pub(super) fn remove_chosen(&mut self, cx: &mut Context<Self>) {
        if self.remove_extra(cx) || self.remove_field(cx) || self.arrange_remove(cx) || self.remove_group(cx) {
            return;
        }
        if matches!(self.markup.editing, Some(Editing::Text(..) | Editing::NewText(..) | Editing::NewComment(..) | Editing::Form(..))) {
            // The key was meant for the text.
            return;
        }
        if self.markup.chosen.is_none() && self.has_picked() {
            return self.delete_picked(cx);
        }
        let Some((page, a)) = self.chosen().filter(|(_, a)| !a.locked) else { return };
        self.markup.editing = None;
        self.drop_answer();
        self.abandon(cx);
        self.markup.chosen = None;
        self.markup.cropping = false;
        // Its page does not have it any more.
        self.drop_float();
        let Some(document) = &self.document else { return };
        let mut ids = super::group::marks_over(&document.annotations(page), &a);
        ids.push(a.id);
        let removed = if ids.len() > 1 { document.remove_several(page, &ids) } else { document.remove_annotation(page, a.id) };
        match removed {
            Ok(new) => self.edit(new, format!("delete {}", noun(a.kind)), cx),
            Err(e) => self.say(failed(e), cx),
        }
    }

    /// Makes annotations and what forms are filled in with a part of the pages.
    pub(super) fn flatten(&mut self, cx: &mut Context<Self>) {
        self.finish_markup(cx);
        let Some(document) = self.document.clone() else { return };
        let old = document.clone();
        let work = cx.background_executor().spawn(async move { document.flatten() });
        cx.spawn(async move |this, cx| {
            let done = work.await;
            let _ = this.update(cx, |this, cx| {
                if !this.document.as_ref().is_some_and(|d| Arc::ptr_eq(d, &old)) {
                    return this.say("The document has changed. Flatten it again.", cx);
                }
                match done {
                    Ok(Some(done)) => {
                        this.finish_markup(cx);
                        this.markup.chosen = None;
                        this.markup.cropping = false;
                        this.drop_float();
                        this.edit(done.document, "flatten", cx);
                        let things = if done.count == 1 { "annotation or form field" } else { "annotations and form fields" };
                        let lost = match done.lost {
                            0 => String::new(),
                            1 => " 1 comment on them was removed.".into(),
                            n => format!(" {n} comments on them were removed."),
                        };
                        this.say(format!("Flattened {} {things}.{lost}", done.count), cx);
                    }
                    Ok(None) => this.say("There are no annotations or form fields to flatten.", cx),
                    Err(e) => this.say(format!("Could not flatten the document: {}", e.0), cx),
                }
            });
        })
        .detach();
    }

    /// Deletes everything that was added to any page, as one step to undo.
    pub(super) fn delete_annotations(&mut self, cx: &mut Context<Self>) {
        self.finish_markup(cx);
        let Some(document) = self.document.clone() else { return };
        match document.remove_annotations() {
            Ok((new, count)) => {
                self.markup.chosen = None;
                self.markup.cropping = false;
                self.drop_float();
                self.edit(new, "delete all annotations", cx);
                let (things, them) = if count == 1 { ("annotation", "it") } else { ("annotations", "them") };
                self.say(format!("Deleted {count} {things}. Undo brings {them} back."), cx);
            }
            Err(e) => self.say(format!("Could not delete the annotations: {}", e.0), cx),
        }
    }

    /// The button for it, also while it is being typed in.
    fn delete_chosen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        cx.notify();
        if let Some(draft) = self.markup.draft.take() {
            self.markup.editing = None;
            self.markup.chosen = draft.old.map(|a| (draft.page, a.id));
        }
        if self.markup.chosen.is_some() {
            self.remove_chosen(cx);
        }
    }

    // Typing

    fn start_editing(&mut self, editing: Editing, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.markup.editing = Some(editing);
        self.markup.was = text.clone();
        self.markup.field.update(cx, |f, cx| {
            (f.multiline, f.masked) = (true, false);
            (f.longest, f.align, f.guide) = (None, 0.0, None);
            f.set_text("", cx);
            f.take_focus(window, cx);
            f.set_text(text, cx);
        });
        cx.notify();
    }

    /// Starts typing in a field of a form.
    pub(super) fn type_in(&mut self, page: usize, field: &pdfrond::FormField, window: &mut Window, cx: &mut Context<Self>) {
        self.start_editing(Editing::Form(page, field.id), field.text.clone(), window, cx);
        let (multiline, masked) = match field.input {
            pdfrond::Input::Text { multiline, password, .. } => (multiline, password),
            _ => (false, false),
        };
        let longest = match field.input {
            pdfrond::Input::Text { max, .. } => max,
            _ => None,
        };
        let align = field.align;
        self.markup.field.update(cx, |f, _| {
            (f.multiline, f.masked) = (multiline, masked);
            (f.longest, f.align) = (longest, align);
        });
        self.markup.form = None;
        self.type_form(cx);
        if self.markup.form.is_none() {
            self.markup.stop_typing();
            self.say("Could not fill this in: this page is stored in a way that can't be edited", cx);
            self.focus.focus(window, cx);
        }
    }

    /// Works out how the field that is being typed in looks now.
    fn type_form(&mut self, cx: &mut Context<Self>) {
        let (Some(Editing::Form(page, id)), Some(document)) = (self.markup.editing.clone(), &self.document) else { return };
        let field = self.markup.field.read(cx);
        let cursor = field.cursor();
        let scroll = self.markup.form.as_ref().map_or((0.0, 0.0), |f| f.scroll);
        let typed = document.typed(page, id, field.text(), cursor, scroll);
        self.markup.form = typed.map(|Typed { document, shape, color, rows, scroll }| {
            TypedForm { page, id, shape, color, rows, scroll, cursor, version: document.into() }
        });
        self.guide_typing(cx);
        cx.notify();
    }

    /// Starts typing where a field of a form was pressed.
    pub(super) fn type_at_mouse(&mut self, page: usize, field: &pdfrond::FormField, clicks: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.type_in(page, field, window, cx);
        // Long text shows from its start, as it did when it was pressed.
        self.markup.field.update(cx, |f, cx| f.select(0..0, cx));
        self.type_form(cx);
        self.press_form(false, clicks, window, cx);
    }

    fn press_form(&mut self, shift: bool, clicks: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(at) = self.mouse_in_text() {
            self.markup.field.update(cx, |f, cx| f.press(at, shift, clicks, window, cx));
            self.markup.action = Some(Action::Select);
            self.drag = Some(Drag::Markup);
        }
    }

    /// Starts typing in a text box: one that is there, or a new one.
    fn edit_text(&mut self, page: usize, a: &Annotation, window: &mut Window, cx: &mut Context<Self>) {
        self.start_draft(page, Some(a.clone()), a.clone(), window, cx);
    }

    fn start_draft(&mut self, page: usize, old: Option<Annotation>, now: Annotation, window: &mut Window, cx: &mut Context<Self>) {
        let editing = old.as_ref().map_or(Editing::NewText(page), |a| Editing::Text(page, a.id));
        let (size, color, opacity, text, faces) = (now.text_size, now.color, now.opacity, now.text.clone(), now.faces.clone());
        let next_face = old.is_none().then_some(self.markup.options.face);
        let grows = now.grows;
        self.markup.draft = Some(Draft { page, old, on_page: false, place: None, grows, size, color, opacity, text: text.clone(), faces, next_face, known: None, steps: Steps::default(), selected: 0..0, blank: false, now, version: None, rows: vec![] });
        self.start_editing(editing, text, window, cx);
        self.redraft(cx);
        if self.markup.draft.as_ref().is_some_and(|d| d.version.is_none()) {
            // It can not be changed, and why was said.
            self.markup.stop_typing();
            self.focus.focus(window, cx);
        }
    }

    /// Works out how the text box that is being typed in looks now.
    fn redraft(&mut self, cx: &mut Context<Self>) {
        self.type_form(cx);
        let held = self.is_dragging_color() || self.markup.is_dragging();
        let (Some(draft), Some(document)) = (&mut self.markup.draft, &self.document) else { return };
        let field = self.markup.field.read(cx);
        let text = field.text().to_string();
        draft.follow(&text, field.selection().end);
        draft.note(held);
        draft.selected = field.selection();
        draft.blank = text.trim().is_empty();
        let made = draft.put(document, if draft.blank { "x" } else { &text }).map(|(new, id)| {
            let now = new.annotations(draft.page).into_iter().find(|a| a.id == id);
            (new.text_rows(draft.page, id, &text), now, new)
        });
        match made {
            Ok((rows, Some(now), new)) => {
                draft.now = Annotation { text_size: draft.size, color: draft.color, opacity: draft.opacity, ..now };
                draft.rows = rows;
                draft.version = Some(new.into());
                self.guide_typing(cx);
            }
            Ok(_) => {}
            Err(e) => self.say(failed(e), cx),
        }
        cx.notify();
    }

    /// Whether text on a page has the keys, rather than another field.
    pub(super) fn is_typing_on_page(&self) -> bool {
        self.markup.draft.is_some() || self.is_typing_over()
    }

    /// Whether there is a step of the typing to undo, or to do again.
    pub(super) fn can_step(&self, redo: bool) -> bool {
        self.can_step_strokes(redo) || self.can_step_text(redo) || self.markup.draft.as_ref().is_some_and(|d| d.steps.has(redo))
    }

    /// Goes one step back in what is being typed, or forward again. Whether there was one.
    pub(super) fn step_typing(&mut self, redo: bool, cx: &mut Context<Self>) -> bool {
        if self.step_strokes(redo, cx) || self.step_text(redo, cx) {
            return true;
        }
        let Some(draft) = &mut self.markup.draft else { return false };
        let now = draft.state();
        let Some(state) = draft.steps.go(redo, now) else { return false };
        (draft.place, draft.grows, draft.size, draft.color, draft.opacity, draft.faces) = state.look.clone();
        (draft.text, draft.next_face) = (state.text.clone(), None);
        draft.known = Some(state.clone());
        self.markup.field.update(cx, |f, cx| {
            f.set_text(state.text, cx);
            f.select(state.selection, cx);
        });
        self.redraft(cx);
        true
    }

    /// Tells the field where the text is.
    fn guide_typing(&mut self, cx: &mut Context<Self>) {
        let zoom = self.zoom;
        let row = |places: &[(usize, f32)]| places.iter().map(|(i, x)| (*i, px(x * zoom))).collect();
        let guide = if let Some(form) = &self.markup.form {
            let tops = form.rows.iter().map(|r| (px(r.top * zoom), px(r.height * zoom))).collect();
            Placed { rows: form.rows.iter().map(|r| row(&r.places)).collect(), row: px(12.0), tops }
        } else if let Some(draft) = &self.markup.draft {
            Placed { rows: draft.rows.iter().map(|r| row(&r.places)).collect(), row: px(draft.size * LINE * zoom), tops: vec![] }
        } else {
            return;
        };
        let guide = Some(Arc::new(guide));
        self.markup.field.update(cx, |f, _| {
            if f.guide != guide {
                f.guide = guide;
            }
        });
    }

    /// Where the mouse is in the text that is being typed, from its top left in window pixels.
    pub(super) fn mouse_in_text(&self) -> Option<Point<Pixels>> {
        let form = self.markup.form.as_ref().map(|f| (f.page, f.shape, 0.0));
        let (page, shape, padding) = form.or_else(|| self.markup.draft.as_ref().map(|d| (d.page, d.now.shape, PADDING)))?;
        let (x, y) = shape.to_local(self.mouse_on(page));
        Some(point(px((x + shape.size.0 / 2.0 - padding) * self.zoom), px((y + shape.size.1 / 2.0 - padding) * self.zoom)))
    }

    /// Whether the mouse is on the text box being typed in: on its text, or else on its edge.
    fn on_draft(&self) -> Option<bool> {
        let d = self.markup.draft.as_ref()?;
        let shape = d.now.shape;
        let (x, y) = shape.to_local(self.mouse_on(d.page));
        // How far outside.
        let out = (x.abs() - shape.size.0 / 2.0).max(y.abs() - shape.size.1 / 2.0) * self.zoom;
        (out <= REACH).then_some(out < -1.5)
    }

    fn press_text(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(draft) = &mut self.markup.draft {
            // That was for the place where the cursor was.
            draft.next_face = None;
        }
        if let Some(at) = self.mouse_in_text() {
            self.markup.field.update(cx, |f, cx| f.press(at, e.modifiers.shift, e.click_count, window, cx));
        }
    }

    /// Replaces a part of what is being typed in a text box. The new part looks like the old one.
    pub(super) fn replace_typed(&mut self, part: std::ops::Range<usize>, new: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(field) = self.typed_field().cloned() {
            field.update(cx, |f, cx| f.replace(part, new, window, cx));
            return self.refocus(window, cx);
        }
        let Some(draft) = &mut self.markup.draft else { return };
        if draft.text.get(part.clone()).is_none() || self.markup.field.read(cx).text() != draft.text {
            return;
        }
        draft.next_face = None;
        draft.text.replace_range(part.clone(), new);
        draft.faces = super::spelling::replace_faces(&draft.faces, &part, new.len(), draft.text.len());
        // This reports the change, and the text box is drawn again.
        self.markup.field.update(cx, |f, cx| f.replace(part, new, window, cx));
        self.refocus(window, cx);
    }

    /// Returns what the text belongs to now, if it is still there.
    pub(super) fn finish_editing(&mut self, cx: &mut Context<Self>) -> Option<Editing> {
        let result = self.write_typed(cx);
        self.finish_answer(cx);
        result
    }

    fn write_typed(&mut self, cx: &mut Context<Self>) -> Option<Editing> {
        let editing = self.markup.editing.take()?;
        let draft = self.markup.draft.take();
        self.markup.form = None;
        let text = self.markup.field.read(cx).text().to_string();
        let blank = text.trim().is_empty();
        cx.notify();
        match editing {
            Editing::Form(page, id) => {
                if text != self.markup.was {
                    self.fill(page, id, pdfrond::Fill::Text(&text), cx);
                }
                Some(editing)
            }
            Editing::NewText(_) | Editing::Text(..) => {
                let draft = draft?;
                let page = draft.page;
                if blank {
                    self.markup.chosen = Some((page, draft.old?.id));
                    self.remove_chosen(cx);
                    return None;
                }
                if !draft.differs(&text) && !draft.on_page {
                    return Some(editing);
                }
                match draft.put(self.document.as_ref()?, &text) {
                    Ok((new, id)) if draft.on_page => {
                        let (new, what) = match new.text_onto_page(page, id) {
                            Ok(Some(on_page)) => (on_page, "add text"),
                            // It stays a text box if the page can not have it.
                            _ => (new, "add text box"),
                        };
                        self.edit(new, what, cx);
                        self.markup.chosen = None;
                        // Until the page is drawn with it.
                        if let Some(float) = self.float.take() {
                            self.keep_until_drawn(page, Kept::Float(float));
                        }
                        None
                    }
                    Ok((new, id)) => {
                        self.edit(new, if draft.old.is_some() { "edit text box" } else { "add text box" }, cx);
                        self.markup.chosen = Some((page, id));
                        self.float_has_id(id);
                        Some(Editing::Text(page, id))
                    }
                    Err(e) => {
                        self.say(failed(e), cx);
                        None
                    }
                }
            }
            Editing::NewComment(page, at) if !blank => {
                let Paint { color, opacity, .. } = self.markup.paint(Tool::Comment);
                let id = self.add(page, New::Comment { at, text: text.trim_end(), color }, opacity, cx)?;
                Some(Editing::Comment(page, id))
            }
            Editing::Comment(page, id) => {
                let text = text.trim_end();
                let old = self.annotation((page, id)).filter(|old| old.text.trim_end() != text && old.kind != Kind::Text);
                if let (Some(old), Some(document)) = (old, self.document.clone()) {
                    let new = document.change_annotation(page, id, Change::Text(text));
                    match new.and_then(|new| self.sign_comment(new, page, id, old.text.trim().is_empty(), cx)) {
                        Ok(new) => self.edit(new, "edit comment", cx),
                        Err(e) => self.say(failed(e), cx),
                    }
                }
                Some(editing)
            }
            _ => None,
        }
    }

    pub(super) fn markup_event(&mut self, _: &Entity<Field>, event: &FieldEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            FieldEvent::Changed => {
                // The bar goes out of the way of the text.
                self.markup.over_card = false;
                self.redraft(cx);
                cx.notify();
            }
            FieldEvent::Tab { back } => {
                if let Some(Editing::Form(page, id)) = self.markup.editing {
                    self.finish_editing(cx);
                    self.form_menu = None;
                    self.next_field(page, id, *back, window, cx);
                }
            }
            FieldEvent::Enter { .. } | FieldEvent::Escape => {
                if self.close_spelling_menu(cx) || self.put_back(cx) {
                    return;
                }
                self.form_menu = None;
                self.finish_editing(cx);
                if !matches!(self.chosen(), Some((_, Annotation { kind: Kind::Text, .. }))) {
                    self.markup.chosen = None;
                }
                self.focus.focus(window, cx);
            }
        }
    }

    // Drawing

    /// Whether a stroke can be undone or redone that is not part of the document yet.
    pub(super) fn can_step_strokes(&self, redo: bool) -> bool {
        let strokes = self.markup.strokes.as_ref().filter(|s| !s.look.marker && !matches!(self.markup.action, Some(Action::Draw)));
        strokes.is_some_and(|s| !(if redo { &s.undone } else { &s.lines }).is_empty())
    }

    fn step_strokes(&mut self, redo: bool, cx: &mut Context<Self>) -> bool {
        if !self.can_step_strokes(redo) {
            return false;
        }
        if let Some(strokes) = &mut self.markup.strokes {
            // What is left waits for more, or for something else to be done.
            strokes.changes += 1;
            let (from, to) = if redo { (&mut strokes.undone, &mut strokes.lines) } else { (&mut strokes.lines, &mut strokes.undone) };
            to.extend(from.pop());
        }
        cx.notify();
        true
    }

    fn finish_strokes(&mut self, cx: &mut Context<Self>) {
        if let Some(Strokes { page, lines, look, .. }) = self.markup.strokes.take().filter(|s| !s.lines.is_empty()) {
            let Ink { width, color, opacity, marker } = look;
            let strokes = &lines;
            let new = if marker { New::Marker { strokes, width, color } } else { New::Drawing { strokes, width, color } };
            if self.add(page, new, opacity, cx).is_some() {
                self.keep_until_drawn(page, Kept::Strokes(lines, look));
            }
        }
    }

    pub(super) fn is_erasing(&self) -> bool {
        self.markup.tool == Some(Tool::Erase)
    }

    /// Whether the tool for text starts new text at a point of a page, rather than missing a line that is there by a little.
    pub(super) fn is_free(&self, page: usize, (x, y): Spot) -> bool {
        let (w, h) = self.sizes[page];
        (0.0..=w).contains(&x) && (0.0..=h).contains(&y) && self.texts.get(&page).is_some_and(|t| !t.is_near(x, y))
    }

    /// The drawing and which of its strokes a click with the eraser takes.
    fn stroke_under(&mut self, page: usize, at: Spot) -> Option<(usize, usize)> {
        let radius = self.markup.options.eraser / 2.0;
        self.annotations(page).iter().rev().find_map(|a| Some((a.id, a.stroke_at(at, radius)?)))
    }

    /// Rubs out what is along a path. Until the mouse is let go, all of it is one step to undo.
    fn erase(&mut self, page: usize, path: &[Spot], cx: &mut Context<Self>) {
        cx.notify();
        let Some(document) = &self.document else { return };
        match document.erase(page, path, self.markup.options.eraser / 2.0) {
            Ok(Some(new)) => {
                // It would show what goes now.
                self.forget_kept();
                self.preview(new, "erase", cx);
            }
            Ok(None) => {}
            Err(e) => self.say(failed(e), cx),
        }
    }

    // Pictures

    /// Puts a picture in the middle of what is visible, as large as on the screen it came from if there is room.
    pub(super) fn place_picture(&mut self, picture: &Picture, cx: &mut Context<Self>) {
        self.put_picture(picture, 0.75, cx);
    }

    pub(super) fn put_picture(&mut self, picture: &Picture, scale: f32, cx: &mut Context<Self>) {
        if self.document.is_none() {
            return;
        }
        let (w, h) = (picture.width as f32 * scale, picture.height as f32 * scale);
        let (page, (x, y), fit) = self.spot_for(w, h);
        let (w, h) = (w * fit, h * fit);
        let shape = Shape::new([x - w / 2.0, y - h / 2.0, x + w / 2.0, y + h / 2.0]);
        self.add_chosen(page, New::Picture { shape, picture }, cx);
    }

    /// Adds something and chooses it.
    pub(super) fn add_chosen(&mut self, page: usize, new: New, cx: &mut Context<Self>) {
        self.finish_markup(cx);
        self.markup.tool = None;
        self.markup.chosen = self.add(page, new, 1.0, cx).map(|id| (page, id));
    }

    /// Where something of this size goes: the page, the middle of what is visible, and how much smaller it has to be.
    pub(super) fn spot_for(&self, w: f32, h: f32) -> (usize, Spot, f32) {
        let page = self.current_page();
        let (pw, ph) = self.sizes[page];
        let fit = (pw * 0.8 / w).min(ph * 0.8 / h).min(1.0);
        let (w, h) = (w * fit, h * fit);
        let (left, top) = self.place(page);
        let middle = |start: f32, view: f32, side: f32, page: f32| {
            ((view / 2.0 - start) / self.zoom).clamp((side / 2.0).min(page / 2.0), (page - side / 2.0).max(page / 2.0))
        };
        (page, (middle(left, self.view.0, w, pw), middle(top, self.view.1, h, ph)), fit)
    }

    pub(super) fn paste(&mut self, cx: &mut Context<Self>) {
        if self.document.is_none() {
            return;
        }
        let read = cx.read_from_clipboard_async();
        cx.spawn(async move |this, cx| {
            let Ok(Some(item)) = read.await else { return };
            let _ = this.update(cx, |this, cx| this.pasted(item, cx));
        })
        .detach();
    }

    fn pasted(&mut self, item: ClipboardItem, cx: &mut Context<Self>) {
        let text = item.text();
        let files = cx.background_executor().spawn(async move {
            let mut files = vec![];
            for entry in item.entries() {
                match entry {
                    ClipboardEntry::Image(image) => files.push(Chosen { name: "Pasted image".into(), path: None, data: image.bytes.clone(), stamp: None }),
                    #[cfg(not(target_family = "wasm"))]
                    ClipboardEntry::ExternalPaths(paths) => {
                        // Folders and what can not be read are left out.
                        files.extend(paths.paths().iter().filter(|p| p.is_file()).filter_map(|p| platform::read(p).ok()));
                        // Some systems add a picture of the file, or its symbol.
                        files.retain(|f| f.path.is_some());
                        break;
                    }
                    _ => {}
                }
            }
            files
        });
        cx.spawn(async move |this, cx| {
            let files = files.await;
            let _ = this.update(cx, |this, cx| this.pasted_files(text, files, cx));
        })
        .detach();
    }

    /// Takes what comes from the clipboard: text for a field, copied pages, or files. In the sidebar, files become pages. Elsewhere,
    /// images go on the page, and only other files become pages.
    pub fn pasted_files(&mut self, text: Option<String>, files: Vec<Chosen>, cx: &mut Context<Self>) {
        if self.document.is_none() || self.paste_field(text.clone(), cx) {
            return;
        }
        let copied = cx.try_global::<pages::Copied>().filter(|c| Some(&c.text) == text.as_ref()).map(|c| c.document.clone());
        if let Some(document) = copied {
            return self.paste_pages(&document, cx);
        }
        if self.paste_things(text.as_ref(), cx) {
            return;
        }
        if files.is_empty() {
            let Some(text) = text.filter(|t| !t.trim().is_empty()) else { return self.say("Nothing to paste", cx) };
            return self.paste_text(text.trim_end().replace("\r\n", "\n"), cx);
        }
        if self.has_picked() {
            return self.insert_all(files, self.after_picked(), cx);
        }
        let read = cx.background_executor().spawn(async move {
            files.into_iter().map(|file| read_picture(&file.data).ok_or(file)).collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| {
                let mut others = vec![];
                for one in read {
                    match one {
                        Ok(picture) => this.place_picture(&picture, cx),
                        Err(file) => others.push(file),
                    }
                }
                this.insert_all(others, this.after_picked(), cx);
            });
        })
        .detach();
    }

    /// Adds a text box with text from the clipboard.
    fn paste_text(&mut self, text: String, cx: &mut Context<Self>) {
        let (size, color) = (self.markup.options.text_size, self.markup.paint(Tool::Text).color);
        let long = text.lines().map(|l| l.chars().count()).max().unwrap_or(0) > 60;
        let (page, (x, y), fit) = self.spot_for(if long { 360.0 } else { 120.0 }, size * 2.0);
        let half = if long { 180.0 } else { 60.0 } * fit;
        let shape = Shape::new([x - half, y - size, x + half, y + size]);
        self.add_chosen(page, New::Text { shape, text: &text, faces: &[], size, color, grows: !long }, cx);
    }

    // The mouse

    pub(super) fn on_view(&self, page: usize, (x, y): Spot) -> Spot {
        let (left, top) = self.place(page);
        (left + x * self.zoom, top + y * self.zoom)
    }

    /// The sides of the handles that something has.
    fn handles(&self, a: &Annotation) -> &'static [Spot] {
        const CORNERS: [Spot; 4] = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
        const ALL: [Spot; 8] = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0), (0.0, -1.0), (1.0, 0.0), (0.0, 1.0), (-1.0, 0.0)];
        match a.kind {
            _ if a.locked => &[],
            Kind::Picture if self.markup.cropping => &ALL,
            Kind::Figure(f) if f.is_line() => &[(-1.0, 0.0), (1.0, 0.0)],
            Kind::Figure(_) => &ALL,
            Kind::Picture | Kind::Drawing => &CORNERS,
            Kind::Text if a.id == super::arrange::PART => &[],
            Kind::Text => &[(-1.0, 0.0), (1.0, 0.0)],
            _ => &[],
        }
    }

    /// Where a bar goes that is for something with a frame, from its corners in the view: below, or above if there is no room. The knob for
    /// turning stays free.
    pub(super) fn place_beside(&self, page: usize, a: &Annotation, (from, to): (Spot, Spot), (wide, high): Spot) -> Spot {
        let most = (self.view.0 - SCROLLBAR - 8.0 - wide).max(8.0);
        let left = ((from.0 + to.0 - wide) / 2.0).min(most).max(8.0);
        let lowest = self.view.1 - if self.markup.open { 64.0 } else { 0.0 };
        if to.1 + 12.0 + high < lowest {
            return (left, to.1 + 12.0);
        }
        let turns = self.can_turn(a);
        let top = (from.1 - high - if turns { KNOB + 20.0 } else { 12.0 }).max(8.0);
        let knob = self.on_view(page, self.knob_place(a));
        const FREE: f32 = 16.0;
        let covers = turns && (left - FREE..left + wide + FREE).contains(&knob.0) && (top - FREE..top + high + FREE).contains(&knob.1);
        if !covers {
            return (left, top);
        }
        // Beside the knob, on the side with room.
        let right = knob.0 + FREE + 4.0;
        (if right <= most { right } else { (knob.0 - FREE - 4.0 - wide).max(8.0) }, top)
    }

    fn can_turn(&self, a: &Annotation) -> bool {
        let turns = match a.kind {
            // Its ends can go anywhere.
            Kind::Figure(f) => !f.is_line(),
            Kind::Picture | Kind::Text | Kind::Drawing => true,
            _ => false,
        };
        turns && !a.locked && !self.markup.cropping
    }

    fn handle_place(a: &Annotation, (sx, sy): Spot) -> Spot {
        a.shape.to_page((sx * a.shape.size.0 / 2.0, sy * a.shape.size.1 / 2.0))
    }

    fn knob_place(&self, a: &Annotation) -> Spot {
        a.shape.to_page((0.0, -a.shape.size.1 / 2.0 - KNOB / self.zoom))
    }

    /// The part of a frame at the mouse: a side or corner, or the knob for turning as an inner `None`.
    pub(super) fn held_part(&self, page: usize, a: &Annotation) -> Option<Option<Spot>> {
        let at = self.local(self.mouse);
        let near = |p: Spot| (p.0 - at.0).hypot(p.1 - at.1) <= REACH;
        if self.can_turn(a) && near(self.on_view(page, self.knob_place(a))) {
            return Some(None);
        }
        self.handles(a).iter().find(|side| near(self.on_view(page, Self::handle_place(a, **side)))).map(|side| Some(*side))
    }

    /// Whether the mouse is on a handle of what is chosen, or else on the thing itself.
    pub(super) fn finger_on_chosen(&mut self) -> Option<bool> {
        let (page, a) = self.chosen()?;
        if self.held_part(page, &a).is_some() {
            return Some(true);
        }
        let (on, x, y) = self.point_on_page(self.mouse);
        (self.markup.draft.is_none() && on == page && a.contains((x, y))).then_some(false)
    }

    /// Gives up what a finger began, as a second one came to zoom.
    pub(super) fn drop_drag(&mut self, cx: &mut Context<Self>) {
        let was = self.drag.take();
        if let Some(Action::Draw) = self.markup.action.take()
            && let Some(strokes) = &mut self.markup.strokes
        {
            strokes.lines.pop();
            strokes.changes += 1;
            if strokes.lines.is_empty() {
                self.markup.strokes = None;
            }
        }
        match was {
            Some(Drag::Markup) => {
                self.group.let_go();
                if !self.maker_release(cx) {
                    self.abandon(cx);
                }
            }
            Some(Drag::Select(..)) => self.selection = None,
            Some(Drag::Pages(..)) => {
                self.put_pages_back(cx);
            }
            _ => {}
        }
        cx.notify();
    }

    /// Whether the press was for marking up rather than for selecting text or following links.
    pub(super) fn markup_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // The colour that was picked stays.
        self.close_picker(cx);
        if self.is_making_forms() {
            self.maker_down(e, cx);
            return true;
        }
        if self.is_redacting() {
            self.redact_down(e, cx);
            return true;
        }
        if self.is_linking() {
            self.link_down(e, window, cx);
            return true;
        }
        if self.text_down(e, window, cx) {
            return true;
        }
        let (page, x, y) = self.point_on_page(e.position);
        let at = self.local(e.position);
        let near = |p: Spot| (p.0 - at.0).hypot(p.1 - at.1) <= REACH;

        // The handles of what is chosen come first.
        if (matches!(self.markup.editing, None | Some(Editing::Comment(..))) || self.markup.draft.is_some())
            && let Some((on, a)) = self.chosen()
        {
            let (a_is_text, a_id) = (a.kind == Kind::Text, a.id);
            let a_grows = self.markup.draft.as_ref().map_or(a.grows, |d| d.grows);
            let action = if self.can_turn(&a) && near(self.on_view(on, self.knob_place(&a))) {
                Some(Action::Turn(a))
            } else {
                // The start of the text is right beside the handle. While somebody types, that is for the cursor.
                let types = self.on_draft() == Some(true);
                let held = self.handles(&a).iter().find(|side| !types && near(self.on_view(on, Self::handle_place(&a, **side))));
                held.map(|side| Action::Resize(*side, a))
            };
            if action.is_some() {
                if e.click_count == 2 && a_is_text && !a_grows {
                    // Twice on a side makes it as wide as its text again.
                    if let Some(draft) = &mut self.markup.draft {
                        draft.grows = true;
                        self.redraft(cx);
                    } else {
                        self.change(on, a_id, Change::Grows(true), cx);
                    }
                    return true;
                }
                self.markup.action = action;
                self.drag = Some(Drag::Markup);
                self.refocus(window, cx);
                return true;
            }
        }
        if let Some(form) = &self.markup.form
            && form.shape.contains(self.mouse_on(form.page))
        {
            self.press_form(e.modifiers.shift, e.click_count, window, cx);
            return true;
        }
        if let Some(on_text) = self.on_draft()
            && let Some((page, a)) = self.chosen()
        {
            self.drag = Some(Drag::Markup);
            if on_text {
                self.press_text(e, window, cx);
                self.markup.action = Some(Action::Select);
            } else {
                self.markup.action = Some(Action::Move(self.mouse_on(page), a));
                self.refocus(window, cx);
            }
            return true;
        }
        if self.markup.editing.is_none() && self.group_down(e, page, (x, y), cx) {
            return true;
        }
        self.form_menu = None;
        let was_editing = self.markup.editing.is_some();
        if self.markup.tool != Some(Tool::Draw) || self.markup.strokes.as_ref().is_some_and(|s| s.page != page) {
            let (tool, cropping, chosen) = (self.markup.tool, self.markup.cropping, self.markup.chosen);
            self.finish_markup(cx);
            self.markup.tool = tool;
            (self.markup.cropping, self.markup.chosen) = (cropping, chosen);
        }

        let (w, h) = self.sizes[page];
        let inside = (0.0..=w).contains(&x) && (0.0..=h).contains(&y);
        let on_comment = self.annotations(page).iter().any(|a| a.kind == Kind::Comment && a.contains((x, y)));
        let on_figure = matches!(self.markup.tool, Some(Tool::Figure(_))) && self.figure_at(page, (x, y));
        let arranging = self.markup.tool == Some(Tool::Arrange);
        // With the tool for page content, a press on a mark is for that, unless what is below was chosen already. Two presses are for the text.
        let marked = arranging && e.click_count == 1 && self.mark_at(page, (x, y));
        let added = arranging && (marked || self.added_at(page, (x, y)));
        let below = arranging && !marked;
        match self.markup.tool {
            Some(Tool::Mark(Mark::Highlight)) if inside && self.marks_freely(page) => {
                self.markup.chosen = None;
                let paint = self.markup.paint(Tool::Mark(Mark::Highlight));
                let look = Ink { width: self.markup.options.marker, color: paint.color, opacity: paint.opacity, marker: true };
                self.markup.strokes = Some(Strokes { page, lines: vec![vec![(x, y)]], undone: vec![], changes: 0, look });
                self.markup.action = Some(Action::Draw);
                self.drag = Some(Drag::Markup);
                cx.notify();
                return true;
            }
            Some(Tool::Mark(mark)) => {
                self.markup.chosen = None;
                if e.click_count > 2
                    && let Some(version) = self.markup.marked_word.take()
                {
                    self.retract(&version, cx);
                }
                self.markup.clicks = e.click_count;
                self.markup.action = Some(Action::Mark(mark));
                return false;
            }
            // One that is there already is opened below.
            Some(Tool::Comment) if inside && !on_comment => {
                // The tip of the bubble goes to the mouse.
                let at = comment_place((x, y), (w, h));
                self.markup.chosen = None;
                self.start_editing(Editing::NewComment(page, at), String::new(), window, cx);
                return true;
            }
            Some(tool @ (Tool::Text | Tool::Edit)) if inside => {
                if was_editing {
                    // This press only finished the last one.
                    self.markup.chosen = None;
                    return true;
                }
                let there = self.annotations(page).iter().rev().find(|a| a.kind == Kind::Text && !a.locked && a.contains((x, y))).cloned();
                if let Some(a) = there {
                    self.markup.chosen = Some((page, a.id));
                    self.edit_text(page, &a, window, cx);
                    self.press_text(e, window, cx);
                    self.markup.action = Some(Action::Select);
                    self.drag = Some(Drag::Markup);
                    return true;
                }
                self.markup.chosen = None;
                if tool == Tool::Edit {
                    if self.type_over(page, (x, y), window, cx) {
                        self.cursor_to_mouse(window, cx);
                    } else if self.on_running(page, (x, y)) && self.running_at(page, (x, y), window, cx) {
                        window.prevent_default();
                    } else if self.is_free(page, (x, y)) {
                        self.markup.action = Some(Action::Text(page, (x, y)));
                        self.drag = Some(Drag::Markup);
                    }
                    cx.notify();
                    return true;
                }
                self.markup.action = Some(Action::Text(page, (x, y)));
                self.drag = Some(Drag::Markup);
                return true;
            }
            // One that is there already is chosen below.
            Some(Tool::Figure(_)) if on_figure => {}
            Some(Tool::Figure(figure)) if inside => {
                self.markup.chosen = None;
                self.markup.action = Some(Action::Figure(page, (x, y), figure));
                self.drag = Some(Drag::Markup);
                return true;
            }
            Some(Tool::Certify) => {
                if inside {
                    self.certify_down(page, (x, y), cx);
                }
                return true;
            }
            // What was added is moved as without a tool.
            Some(Tool::Arrange) if added => self.arrange.leave(),
            Some(Tool::Arrange) => {
                self.markup.chosen = None;
                self.arrange_down(page, (x, y), e.click_count, window, cx);
                return true;
            }
            Some(Tool::Draw) if inside => {
                let paint = self.markup.paint(Tool::Draw);
                let look = Ink { width: self.markup.options.pen, color: paint.color, opacity: paint.opacity, marker: false };
                let strokes = self.markup.strokes.get_or_insert_with(|| Strokes { page, lines: vec![], undone: vec![], changes: 0, look });
                strokes.lines.push(vec![(x, y)]);
                strokes.undone.clear();
                strokes.changes += 1;
                self.markup.action = Some(Action::Draw);
                self.drag = Some(Drag::Markup);
                cx.notify();
                return true;
            }
            Some(Tool::Erase) if inside => {
                self.markup.chosen = None;
                self.markup.action = Some(Action::Erase(page, (x, y), false));
                self.drag = Some(Drag::Markup);
                return true;
            }
            Some(Tool::Comment) if inside => {}
            Some(Tool::Place(_)) => {
                if inside {
                    self.place_thing(page, (x, y), cx);
                }
                return true;
            }
            Some(_) => return true,
            None => {}
        }

        let marked = self.annotations(page).iter().any(|a| a.contains((x, y)));
        if e.click_count == 1 && !marked && self.signature_down(page, (x, y), cx) {
            return true;
        }
        if !marked && self.form_down(page, (x, y), e.click_count, window, cx) {
            self.markup.chosen = None;
            return true;
        }

        // The lines of a drawing are thin, but once it is chosen it can be held anywhere in its frame where nothing else is.
        let framed = self.chosen().filter(|(on, a)| {
            *on == page && a.kind == Kind::Drawing && (a.rect[0]..=a.rect[2]).contains(&x) && (a.rect[1]..=a.rect[3]).contains(&y)
        });
        let direct = framed.clone().filter(|(_, a)| a.contains((x, y))).map(|(_, a)| a);
        let direct = direct.or_else(|| self.added_under(page, (x, y), !below));
        let found = direct.or(framed.map(|(_, a)| a));
        let old = self.markup.chosen;
        self.markup.was_chosen = found.as_ref().map(|a| (page, a.id)) == old && old.is_some();
        self.markup.chosen = found.as_ref().map(|a| (page, a.id));
        if self.markup.chosen != old {
            self.markup.cropping = false;
        }
        // Finishing with a click beside it is not also a click on what is there.
        let Some(a) = found else { return was_editing };
        if a.kind == Kind::Text && e.click_count == 2 && !a.locked {
            self.edit_text(page, &a, window, cx);
            self.press_text(e, window, cx);
            self.markup.action = Some(Action::Select);
            self.drag = Some(Drag::Markup);
            return true;
        }
        match a.kind {
            Kind::Mark(_) if marked => {
                if !a.locked {
                    self.markup.origin = Some((page, a.id));
                    self.markup.action = Some(Action::Move((x, y), a));
                    self.drag = Some(Drag::Markup);
                }
                cx.notify();
                true
            }
            // Text under a highlight can still be selected.
            Kind::Mark(_) if e.click_count == 1 => {
                self.start_comment(page, &a, window, cx);
                false
            }
            Kind::Mark(_) => {
                self.markup.chosen = None;
                false
            }
            _ => {
                if a.kind == Kind::Comment || a.kind == Kind::Other {
                    self.start_comment(page, &a, window, cx);
                }
                if !a.locked {
                    self.markup.origin = Some((page, a.id));
                    self.markup.action = Some(Action::Move((x, y), a));
                    self.drag = Some(Drag::Markup);
                }
                cx.notify();
                true
            }
        }
    }

    /// Shows the comment of something, ready to change.
    pub(super) fn start_comment(&mut self, page: usize, a: &Annotation, window: &mut Window, cx: &mut Context<Self>) {
        self.open_answer(cx);
        self.start_editing(Editing::Comment(page, a.id), a.text.clone(), window, cx);
        // Delete removes a highlight. A comment is there to be typed in.
        if a.kind != Kind::Comment || a.fixed_text {
            self.focus.focus(window, cx);
        }
    }

    /// Where the mouse is as seen from a page, also when it is outside of it.
    pub(super) fn mouse_on(&self, page: usize) -> Spot {
        let ((left, top), at) = (self.place(page), self.local(self.mouse));
        ((at.0 - left) / self.zoom, (at.1 - top) / self.zoom)
    }

    pub(super) fn markup_move(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_making_forms() {
            return self.maker_move(cx);
        }
        if self.is_redacting() || self.is_linking() {
            return cx.notify();
        }
        if self.text_drag(window, cx) {
            return;
        }
        if self.group_move(cx) {
            return;
        }
        if (self.is_arranging() || self.is_turning_text()) && self.markup.action.is_none() {
            return self.arrange_move(cx);
        }
        if self.is_certifying() {
            return cx.notify();
        }
        self.markup.shift = window.modifiers().shift;
        let (page, x, y) = self.point_on_page(self.mouse);
        match &mut self.markup.action {
            Some(Action::Draw) => {
                let zoom = self.zoom;
                // Past its edge, the mouse is over another page or none, and the line goes along the edge.
                let Some(on) = self.markup.strokes.as_ref().map(|s| s.page) else { return };
                let ((x, y), (w, h)) = (self.mouse_on(on), self.sizes[on]);
                let Some(stroke) = self.markup.strokes.as_mut().and_then(|s| s.lines.last_mut()) else { return };
                let p = (x.clamp(0.0, w), y.clamp(0.0, h));
                // Points closer than this only add noise.
                if stroke.last().is_none_or(|l| (l.0 - p.0).hypot(l.1 - p.1) * zoom > 2.0) {
                    stroke.push(p);
                }
                cx.notify();
                return;
            }
            Some(Action::Erase(on, last, rubs)) => {
                if !*rubs && *on == page && (x - last.0).hypot(y - last.1) * self.zoom < 4.0 {
                    return;
                }
                *rubs = true;
                // On the way to another page there is nothing.
                let path = if *on == page { vec![*last, (x, y)] } else { vec![(x, y)] };
                (*on, *last) = (page, (x, y));
                return self.erase(page, &path, cx);
            }
            Some(Action::Text(..) | Action::Figure(..)) | None => return cx.notify(),
            Some(Action::Mark(_)) => return,
            _ => {}
        }
        if matches!(self.markup.action, Some(Action::Select)) {
            if let Some(at) = self.mouse_in_text() {
                self.markup.field.update(cx, |f, cx| f.drag(at, window, cx));
            }
            return cx.notify();
        }
        if let Some(on) = self.markup.draft.as_ref().map(|d| d.page) {
            let p = self.mouse_on(on);
            let place = match &self.markup.action {
                Some(Action::Move(from, a)) => {
                    let by = self.distance(on, a, *from, p);
                    Shape { center: (a.shape.center.0 + by.0, a.shape.center.1 + by.1), ..a.shape }
                }
                Some(Action::Turn(a)) => Shape { angle: turned_to(&a.shape, p), ..a.shape },
                Some(Action::Resize(side, a)) => resize(&a.shape, *side, p, false, 8.0 / self.zoom),
                _ => return,
            };
            let pulled = matches!(self.markup.action, Some(Action::Resize(..)));
            if let Some(draft) = &mut self.markup.draft {
                draft.place = Some(place);
                draft.grows &= !pulled;
            }
            return self.redraft(cx);
        }
        let Some(base) = self.base() else { return };
        // A change always starts from how it was, also after a visit to another page.
        let moves = matches!(self.markup.action, Some(Action::Move(..)));
        let Some((on, id)) = self.markup.origin.filter(|_| moves).or(self.markup.chosen) else { return };
        if moves && self.move_to_page((on, id), page, (x, y), &base, cx) {
            return;
        }
        let p = self.mouse_on(on);
        let change = match &self.markup.action {
            Some(Action::Move(from, a)) => {
                let by = self.distance(on, a, *from, p);
                if by.0.hypot(by.1) * self.zoom < 3.0 && Arc::ptr_eq(&base, self.document.as_ref().unwrap_or(&base)) {
                    return;
                }
                Change::Move(by.0, by.1)
            }
            Some(Action::Turn(a)) => {
                Change::Shape(Shape { angle: turned_to(&a.shape, p), ..a.shape })
            }
            Some(Action::Resize(side, a)) if self.markup.cropping => Change::Shape(crop(&a.shape, *side, p)),
            Some(Action::Resize(side, Annotation { kind: Kind::Figure(figure), shape, width, .. })) if figure.is_line() => {
                let other = shape.to_page((-side.0 * shape.size.0 / 2.0, 0.0));
                let end = if window.modifiers().shift { straight(other, p) } else { p };
                Change::Shape(if side.0 > 0.0 { figure.between(other, end, *width) } else { figure.between(end, other, *width) })
            }
            Some(Action::Resize(side, a)) => {
                // Figures only keep their ratio with Shift.
                let keeps = if let Kind::Figure(_) = a.kind { window.modifiers().shift && side.0 * side.1 != 0.0 } else { a.kind != Kind::Text };
                Change::Shape(resize(&a.shape, *side, p, keeps, 8.0 / self.zoom))
            }
            _ => return,
        };
        let what = match &self.markup.action {
            Some(Action::Move(_, a)) => format!("move {}", noun(a.kind)),
            Some(Action::Turn(a)) => format!("rotate {}", noun(a.kind)),
            Some(Action::Resize(_, a)) if self.markup.cropping => format!("crop {}", noun(a.kind)),
            Some(Action::Resize(_, a)) => format!("resize {}", noun(a.kind)),
            _ => String::new(),
        };
        // Whoever pulls at a side of a text box wants it to stay like that.
        let fixes = matches!(&self.markup.action, Some(Action::Resize(_, a)) if a.kind == Kind::Text && a.grows);
        let fixed = if fixes { base.change_annotation(on, id, Change::Grows(false)).map(Some) } else { Ok(None) };
        let all = base.annotations(on);
        let a = all.iter().find(|a| a.id == id).filter(|_| !self.markup.cropping);
        let marks = a.map(|a| super::group::marks_over(&all, a)).unwrap_or_default();
        let to = match (&change, a) {
            (Change::Move(x, y), Some(a)) => Some(Shape { center: (a.shape.center.0 + x, a.shape.center.1 + y), ..a.shape }),
            (Change::Shape(to), Some(a)) if a.kind == Kind::Text => Some(super::group::text_place(&a.shape, to)),
            (Change::Shape(to), _) => Some(*to),
            _ => None,
        };
        let made = fixed.and_then(|f| f.as_ref().unwrap_or(&base).change_annotation(on, id, change));
        let made = made.and_then(|new| match (a, to) {
            (Some(a), Some(to)) => super::group::carry_marks(new, on, &marks, &a.shape, &to),
            _ => Ok(new),
        });
        match made {
            Ok(new) => self.preview(new, what, cx),
            Err(e) => self.say(failed(e), cx),
        }
    }

    /// Takes what is dragged to another page if the mouse is on one. Whether it is on another page now.
    fn move_to_page(&mut self, origin: (usize, usize), page: usize, (x, y): Spot, base: &Arc<Document>, cx: &mut Context<Self>) -> bool {
        let Some(Action::Move(from, a)) = &self.markup.action else { return false };
        let (w, h) = self.sizes[page];
        let inside = (0.0..=w).contains(&x) && (0.0..=h).contains(&y);
        let now_on = self.markup.chosen.map_or(origin.0, |c| c.0);
        // Between two pages it stays where it is.
        let to = if inside { page } else { now_on };
        if to == origin.0 {
            if now_on != to {
                self.drop_float();
                self.markup.chosen = Some(origin);
            }
            return false;
        }
        if !inside {
            return true;
        }
        let middle = ((a.rect[0] + a.rect[2]) / 2.0 - from.0 + x, (a.rect[1] + a.rect[3]) / 2.0 - from.1 + y);
        let middle = (middle.0.clamp(0.0, w), middle.1.clamp(0.0, h));
        let what = format!("move {}", noun(a.kind));
        let all = base.annotations(origin.0);
        let marks: Vec<&Annotation> = super::group::marks_over(&all, a).into_iter().filter_map(|id| all.iter().find(|m| m.id == id)).collect();
        let by = (middle.0 - (a.rect[0] + a.rect[2]) / 2.0, middle.1 - (a.rect[1] + a.rect[3]) / 2.0);
        let moved = base.transfer(origin.0, origin.1, to, middle).and_then(|(new, id)| {
            // They have other numbers after each that went.
            let mut new = new;
            for mark in marks {
                let there = new.annotations(origin.0).into_iter().find(|m| m.kind == mark.kind && m.parts == mark.parts);
                let at = ((mark.rect[0] + mark.rect[2]) / 2.0 + by.0, (mark.rect[1] + mark.rect[3]) / 2.0 + by.1);
                if let Some(there) = there {
                    new = new.transfer(origin.0, there.id, to, at)?.0;
                }
            }
            Ok((new, id))
        });
        match moved {
            Ok((new, id)) => {
                if now_on != to {
                    self.drop_float();
                }
                self.preview(new, what, cx);
                self.markup.chosen = Some((to, id));
            }
            Err(e) => self.say(failed(e), cx),
        }
        true
    }

    /// How far something goes if it is dragged from one point to another. Its middle stays on the page.
    fn distance(&self, page: usize, a: &Annotation, from: Spot, to: Spot) -> Spot {
        let (w, h) = self.sizes[page];
        let middle = ((a.rect[0] + a.rect[2]) / 2.0, (a.rect[1] + a.rect[3]) / 2.0);
        let to = ((middle.0 + to.0 - from.0).clamp(0.0, w), (middle.1 + to.1 - from.1).clamp(0.0, h));
        (to.0 - middle.0, to.1 - middle.1)
    }

    /// Moves what is dragged to where the mouse is by now, if that waits for the next frame.
    pub(super) fn catch_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.move_waits) && self.markup.is_dragging() {
            self.markup_move(window, cx);
        }
    }

    pub(super) fn markup_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.catch_up(window, cx);
        if self.is_making_forms() {
            return self.maker_up(cx);
        }
        if self.is_redacting() {
            return self.redact_up(cx);
        }
        if self.is_linking() {
            return self.link_up(window, cx);
        }
        if self.text_up(cx) {
            return cx.notify();
        }
        if self.turned_text(window, cx) {
            return;
        }
        if self.group_up(cx) {
            return;
        }
        if self.is_arranging() && self.markup.action.is_none() {
            return self.arrange_up(cx);
        }
        if self.is_certifying() {
            return self.certify_up(window, cx);
        }
        match self.markup.action.take() {
            Some(Action::Erase(page, at, false)) => {
                if let (Some((id, stroke)), Some(document)) = (self.stroke_under(page, at), self.document.clone()) {
                    self.forget_kept();
                    match document.remove_stroke(page, id, stroke) {
                        Ok(new) => self.edit(new, "erase", cx),
                        Err(e) => self.say(failed(e), cx),
                    }
                }
            }
            Some(Action::Mark(mark)) => {
                let before = self.document.clone();
                self.mark_selection(mark, cx);
                let new = self.document.clone().filter(|d| before.is_some_and(|b| !Arc::ptr_eq(&b, d)));
                self.markup.marked_word = new.filter(|_| self.markup.clicks > 1);
            }
            Some(Action::Text(page, from)) => {
                let (x, y) = self.mouse_on(page);
                let (w, h) = self.sizes[page];
                let dragged = (x - from.0).abs();
                // One that was only clicked is as wide as its text.
                let grows = dragged * self.zoom <= 20.0;
                let left = if grows { from.0.min(w - 30.0) } else { from.0.min(x) }.max(0.0);
                let width = if grows { 30.0 } else { dragged.min(w - left).max(30.0) };
                let height = 2.0 * PADDING + self.markup.options.text_size * LINE;
                let top = (if dragged * self.zoom > 20.0 { from.1.min(y) } else { from.1 - height / 2.0 }).clamp(0.0, (h - height).max(0.0));
                let shape = Shape::new([left, top, left + width, top + height]);
                let now = Annotation {
                    id: usize::MAX,
                    kind: Kind::Text,
                    rect: [left, top, left + width, top + height],
                    parts: vec![],
                    quads: vec![],
                    shape,
                    text: String::new(),
                    author: String::new(),
                    color: self.markup.paint(Tool::Text).color,
                    text_size: self.markup.options.text_size,
                    grows,
                    faces: vec![],
                    width: 0.0,
                    opacity: self.markup.paint(Tool::Text).opacity,
                    fill: None,
                    fill_opacity: 1.0,
                    round: 0.0,
                    dash: Default::default(),
                    ends: Default::default(),
                    locked: false,
                    tints: false,
                    fixed_text: false,
                    strokes: Default::default(),
                };
                self.start_draft(page, None, now, window, cx);
                if let Some(draft) = &mut self.markup.draft {
                    draft.on_page = self.markup.tool == Some(Tool::Edit);
                }
            }
            Some(Action::Figure(page, from, figure)) => {
                let (width, color, fill, round) = (self.markup.options.edge, self.markup.paint(Tool::Figure(figure)).color, self.markup.options.fill(), self.markup.options.round);
                let rect = self.dragged_rect(page, from, window.modifiers().shift);
                let small = (rect[2] - rect[0]).max(rect[3] - rect[1]) * self.zoom < 5.0;
                let (w, h) = self.sizes[page];
                // A click makes one of a usual size.
                let rect = if small { [from.0, from.1, (from.0 + 120.0).min(w), (from.1 + 80.0).min(h)] } else { rect };
                let shape = if !figure.is_line() {
                    Shape::new(rect)
                } else if small {
                    figure.between(from, ((from.0 + 120.0).min(w), from.1), width)
                } else {
                    figure.between(from, self.dragged_end(page, from, window.modifiers().shift), width)
                };
                let ends = if figure == Figure::Arrow { self.markup.options.ends } else { [End::None; 2] };
                let new = New::Figure { figure, shape, width, color, fill, fill_opacity: self.markup.options.inside.opacity, round, dash: self.markup.options.dash, ends };
                self.markup.chosen = self.add(page, new, self.markup.paint(Tool::Figure(figure)).opacity, cx).map(|id| (page, id));
            }
            // One more click on a text box, without moving it.
            Some(Action::Move(_, a))
                if a.kind == Kind::Text && !a.locked && self.markup.was_chosen && self.markup.draft.is_none() && !self.is_changing() =>
            {
                let Some((page, _)) = self.markup.chosen else { return };
                self.edit_text(page, &a, window, cx);
                if let Some(at) = self.mouse_in_text() {
                    self.markup.field.update(cx, |f, cx| f.press(at, false, 1, window, cx));
                }
            }
            // One more click on a mark chooses what it is on.
            Some(Action::Move(at, a)) if matches!(a.kind, Kind::Mark(_)) && self.markup.was_chosen && !self.is_changing() => {
                let Some((page, _)) = self.markup.chosen.take() else { return };
                let below = self.annotations(page).iter().rev().find(|b| !matches!(b.kind, Kind::Mark(_)) && b.contains(at)).map(|b| b.id);
                match below {
                    Some(id) => self.markup.chosen = Some((page, id)),
                    None => self.arrange_choose(page, at),
                }
            }
            Some(Action::Select) => {}
            Some(_) if self.markup.draft.is_some() => {}
            Some(Action::Draw) => {
                // Added once there is a pause, so that a word or signature is one drawing.
                let Some(strokes) = &self.markup.strokes else { return };
                if strokes.look.marker {
                    // Each is one of its own, and a click without moving makes none.
                    if strokes.lines.iter().all(|l| l.len() < 2) {
                        self.markup.strokes = None;
                        return cx.notify();
                    }
                    return self.finish_strokes(cx);
                }
                let changed = strokes.changes;
                let pause = cx.background_executor().timer(PAUSE);
                cx.spawn(async move |this, cx| {
                    pause.await;
                    let _ = this.update(cx, |this, cx| {
                        if this.markup.action.is_none() && this.markup.strokes.as_ref().is_some_and(|s| s.changes == changed) {
                            this.finish_strokes(cx);
                        }
                    });
                })
                .detach();
            }
            Some(_) => self.settle(cx),
            None => {}
        }
        cx.notify();
    }

    /// The shape of the mouse over a place, if it is for marking up.
    /// Where a line that is dragged out ends, in one of eight directions if wanted.
    fn dragged_end(&self, page: usize, from: Spot, straight_only: bool) -> Spot {
        let ((x, y), (w, h)) = (self.mouse_on(page), self.sizes[page]);
        let end = (x.clamp(0.0, w), y.clamp(0.0, h));
        if straight_only { straight(from, end) } else { end }
    }

    /// What was dragged out on a page, with equal sides if wanted.
    pub(super) fn dragged_rect(&self, page: usize, from: Spot, even: bool) -> [f32; 4] {
        let ((x, y), (w, h)) = (self.mouse_on(page), self.sizes[page]);
        let (mut x, mut y) = (x.clamp(0.0, w), y.clamp(0.0, h));
        if even {
            let side = (x - from.0).abs().min((y - from.1).abs());
            (x, y) = (from.0 + side * (x - from.0).signum(), from.1 + side * (y - from.1).signum());
        }
        [from.0.min(x), from.1.min(y), from.0.max(x), from.1.max(y)]
    }

    /// Whether there is a shape at a point that can be changed.
    fn figure_at(&mut self, page: usize, at: Spot) -> bool {
        self.annotations(page).iter().any(|a| matches!(a.kind, Kind::Figure(_)) && !a.locked && a.contains(at))
    }

    /// What was added to a page and is at a point: the topmost thing that shows there. Only where nothing does, it is one that is around
    /// the point, such as a box without a filling or the empty part of a text box. `marks` is whether highlights and the like count.
    pub(super) fn added_under(&mut self, page: usize, at: Spot, marks: bool) -> Option<Annotation> {
        let list = self.annotations(page);
        let list = || list.iter().rev().filter(|a| marks || !matches!(a.kind, Kind::Mark(_)));
        if let Some(a) = list().find(|a| a.contains(at) && (a.kind != Kind::Text || self.is_on_words(page, a, at))) {
            return Some(a.clone());
        }
        // Text of the page and links inside of a box can still be reached.
        let covers = !self.is_arranging() && self.link_there(page, at).is_none() && !self.texts.get(&page).is_some_and(|t| t.is_near(at.0, at.1));
        list().find(|a| if a.kind == Kind::Text { a.contains(at) } else { covers && a.surrounds(at) }).cloned()
    }

    /// Whether a point is on the lines of a text box, rather than beside them.
    fn is_on_words(&self, page: usize, a: &Annotation, at: Spot) -> bool {
        let Some(document) = &self.document else { return true };
        let (x, y) = a.shape.to_local(at);
        let (x, y) = (x + a.shape.size.0 / 2.0 - PADDING, y + a.shape.size.1 / 2.0 - PADDING);
        let (high, near) = (a.text_size * LINE, 3.0 / self.zoom);
        let rows = document.text_rows(page, a.id, &a.text);
        rows.iter().enumerate().any(|(i, row)| {
            let sides = row.places.iter().fold((f32::MAX, f32::MIN), |s, p| (s.0.min(p.1), s.1.max(p.1)));
            let top = high * i as f32;
            sides.1 > sides.0 && x >= sides.0 - near && x <= sides.1 + near && y >= top - near && y <= top + high + near
        })
    }

    /// Whether something that was added to a page is at a point, or the frame of what is chosen there.
    fn added_at(&mut self, page: usize, at: Spot) -> bool {
        let framed = self.chosen().is_some_and(|(on, a)| {
            on == page && !matches!(a.kind, Kind::Mark(_)) && (a.rect[0]..=a.rect[2]).contains(&at.0) && (a.rect[1]..=a.rect[3]).contains(&at.1)
        });
        framed || self.annotations(page).iter().any(|a| !matches!(a.kind, Kind::Mark(_)) && a.contains(at))
    }

    /// Whether a mark is what the tool for page content would take at a point. What is chosen comes before the marks on it.
    pub(super) fn mark_at(&mut self, page: usize, at: Spot) -> bool {
        let chosen = self.chosen().is_some_and(|(on, a)| on == page && !matches!(a.kind, Kind::Mark(_)) && a.contains(at));
        let top = self.annotations(page).iter().rev().find(|a| a.contains(at)).is_some_and(|a| matches!(a.kind, Kind::Mark(_)) && !a.locked);
        top && !chosen && !self.arrange_holds(page, at)
    }

    fn over_added(&mut self) -> bool {
        let (page, x, y) = self.point_on_page(self.mouse);
        if self.mark_at(page, (x, y)) {
            return true;
        }
        self.added_at(page, (x, y)) || self.chosen().is_some_and(|(page, a)| self.held_part(page, &a).is_some())
    }

    /// Whether the highlighter draws rather than marking text. On a page without text, such as a scan, there is nothing else that it could do.
    pub(super) fn marks_freely(&self, page: usize) -> bool {
        self.markup.options.freehand || self.texts.get(&page).is_some_and(|t| t.slice(0..t.len()).trim().is_empty())
    }

    pub(super) fn markup_cursor(&mut self) -> Option<CursorStyle> {
        if self.document.is_none() {
            return None;
        }
        if self.markup.dropper.is_some() {
            return Some(CursorStyle::Crosshair);
        }
        let over_added = self.markup.tool == Some(Tool::Arrange) && self.over_added();
        match self.markup.tool {
            Some(Tool::Mark(mark)) => {
                let (page, ..) = self.point_on_page(self.mouse);
                let draws = mark == Mark::Highlight && self.marks_freely(page);
                return Some(if draws { CursorStyle::Crosshair } else { self.cursor_of_text(page) });
            }
            Some(Tool::Arrange) if !over_added => return Some(self.arrange_cursor()),
            Some(Tool::Arrange) => {}
            Some(Tool::Field) => return Some(self.maker_cursor()),
            Some(Tool::Redact) => return Some(self.redact_cursor()),
            Some(Tool::Link) => return Some(self.link_cursor()),
            Some(Tool::Edit) if self.markup.draft.is_none() => return Some(self.edit_cursor()),
            // What is chosen or typed in comes first, as it does for a press.
            Some(Tool::Edit | Tool::Text | Tool::Figure(_) | Tool::Draw) | None => {}
            Some(_) => return Some(CursorStyle::Crosshair),
        }
        let at = self.local(self.mouse);
        let near = |p: Spot| (p.0 - at.0).hypot(p.1 - at.1) <= REACH;
        if let Some((page, a)) = self.chosen().filter(|_| self.markup.editing.is_none() || self.markup.draft.is_some()) {
            if self.can_turn(&a) && near(self.on_view(page, self.knob_place(&a))) {
                return Some(CursorStyle::OpenHand);
            }
            let types = self.on_draft() == Some(true);
            if let Some(side) = self.handles(&a).iter().find(|s| !types && near(self.on_view(page, Self::handle_place(&a, **s)))) {
                // The direction in which it pulls, turned with the frame.
                let angle = side.1.atan2(side.0).to_degrees() + a.shape.angle;
                return Some(match (angle / 45.0).round().rem_euclid(4.0) as u8 {
                    0 => CursorStyle::ResizeLeftRight,
                    1 => crate::style::corner_cursor(true),
                    2 => CursorStyle::ResizeUpDown,
                    _ => crate::style::corner_cursor(false),
                });
            }
        }
        if let Some(on_text) = self.on_draft() {
            let angle = self.markup.draft.as_ref().map_or(0.0, |d| d.now.shape.angle);
            return Some(if on_text { text_cursor(angle) } else { CursorStyle::OpenHand });
        }
        let (page, x, y) = self.point_on_page(self.mouse);
        let list = self.annotations(page);
        if let Some(tool @ (Tool::Text | Tool::Figure(_) | Tool::Draw)) = self.markup.tool {
            if matches!(tool, Tool::Figure(_)) && self.figure_at(page, (x, y)) {
                return Some(CursorStyle::OpenHand);
            }
            // A press on another text box starts typing in it.
            let types = list.iter().rev().find(|a| tool == Tool::Text && a.kind == Kind::Text && !a.locked && a.contains((x, y)));
            return Some(types.map_or(CursorStyle::Crosshair, |a| text_cursor(a.shape.angle)));
        }
        if self.is_editing_text() {
            // A text box is open, and the mouse is beside it.
            return Some(self.edit_cursor());
        }
        let arranging = self.is_arranging();
        let Some(a) = self.added_under(page, (x, y), true) else {
            // A chosen drawing can be held anywhere in its frame, not only on its lines.
            let held = |a: &Annotation| (a.rect[0]..=a.rect[2]).contains(&x) && (a.rect[1]..=a.rect[3]).contains(&y);
            if self.chosen().is_some_and(|(on, a)| on == page && a.kind == Kind::Drawing && !a.locked && held(&a)) {
                return Some(CursorStyle::OpenHand);
            }
            let fields = self.form_fields(page);
            let field = fields.iter().rev().find(|f| !f.read_only && super::forms::holds(f, (x, y)))?;
            let typed = matches!(field.input, pdfrond::Input::Text { .. });
            return Some(if typed { CursorStyle::IBeam } else { CursorStyle::PointingHand });
        };
        Some(match a.kind {
            Kind::Mark(_) if arranging && !a.locked => CursorStyle::OpenHand,
            Kind::Mark(_) => CursorStyle::PointingHand,
            _ if a.locked => CursorStyle::PointingHand,
            _ => CursorStyle::OpenHand,
        })
    }

    // What is shown

    /// On top of a page: the frame of what is chosen, strokes being drawn, and text being typed.
    pub(super) fn draw_markup(&mut self, page: usize, t: Theme) -> Vec<AnyElement> {
        let zoom = self.zoom;
        let mut out: Vec<AnyElement> = vec![];
        if let Some(strokes) = &self.markup.strokes
            && strokes.page == page
        {
            out.push(draw_strokes(strokes.lines.clone(), strokes.look, zoom));
        }
        out.extend(self.draw_kept(page));
        if let Some(Editing::NewComment(on, at)) = &self.markup.editing
            && *on == page
        {
            // Where the comment will be.
            let ((x, y), Paint { color, opacity, .. }) = (*at, self.markup.paint(Tool::Comment));
            if let Some(image) = self.comment_picture(color) {
                out.push(img(image).absolute().left(px(x * zoom)).top(px(y * zoom)).size(px(20.0 * zoom)).opacity(opacity).into_any_element());
            }
        }
        if let Some(Action::Text(on, from)) = &self.markup.action
            && *on == page
        {
            let ((x, y), (w, h)) = (self.mouse_on(page), self.sizes[page]);
            let (x, y) = (x.clamp(0.0, w), y.clamp(0.0, h));
            let (a, b) = (((from.0.min(x)) * zoom, from.1.min(y) * zoom), (from.0.max(x) * zoom, from.1.max(y) * zoom));
            out.push(lines(move |at| vec![vec![at(a), at((b.0, a.1)), at(b), at((a.0, b.1)), at(a)]], 1.0, t.accent));
        }
        if let Some(Action::Figure(on, from, figure)) = self.markup.action
            && on == page
        {
            let rect = self.dragged_rect(page, from, self.markup.shift);
            let end = self.dragged_end(page, from, self.markup.shift);
            let points = if figure.is_line() { vec![from, end] } else { outline(figure, rect, self.markup.options.round) };
            let outline: Vec<Spot> = points.into_iter().map(|p| (p.0 * zoom, p.1 * zoom)).collect();
            let ink = color(self.markup.paint(Tool::Figure(figure)).color).opacity(self.markup.paint(Tool::Figure(figure)).opacity);
            out.push(lines(move |at| vec![outline.iter().map(|p| at(*p)).collect()], self.markup.options.edge.max(0.5) * zoom, ink));
        }
        if self.is_erasing() && self.over_pages && self.point_on_page(self.mouse).0 == page {
            let ((x, y), (w, h), side) = (self.mouse_on(page), self.sizes[page], self.markup.options.eraser * zoom);
            if (0.0..=w).contains(&x) && (0.0..=h).contains(&y) {
                if !matches!(self.markup.action, Some(Action::Erase(_, _, true)))
                    && let Some((id, stroke)) = self.stroke_under(page, (x, y))
                    && let Some(a) = self.annotation((page, id))
                {
                    // What a click takes.
                    let points: Vec<Spot> = a.strokes[stroke].iter().map(|p| (p.0 * zoom, p.1 * zoom)).collect();
                    out.push(lines(move |at| vec![points.iter().map(|p| at(*p)).collect()], a.width * zoom + 4.0, t.accent.opacity(0.5)));
                }
                let ring = div().absolute().left(px(x * zoom - side / 2.0)).top(px(y * zoom - side / 2.0)).size(px(side)).rounded_full();
                out.push(ring.border_1().border_color(black().opacity(0.6)).bg(white().opacity(0.5)).into_any_element());
            }
        }
        if let Some((on, a)) = self.chosen()
            && on == page
        {
            out.extend(self.draw_frame(&a, t));
        }
        out
    }

    /// The symbol of a comment, drawn as it will be on the page.
    pub(super) fn comment_picture(&mut self, color: Rgb) -> Option<Arc<RenderImage>> {
        let side = (20.0 * self.zoom * self.pixels).round().clamp(1.0, 2000.0) as u32;
        if let Some((_, _, image)) = self.markup.symbol.as_ref().filter(|s| (s.0, s.1) == (color, side)) {
            return Some(image.clone());
        }
        let (page, id) = Document::blank(20.0, 20.0).ok()?.annotate(0, New::Comment { at: (0.0, 0.0), text: "", color }).ok()?;
        let mut r = page.render_some(0, side as f32 / 20.0, [0, 0, side, side], pdfrond::Show::Only(vec![id])).ok()?;
        // GPUI wants BGRA.
        r.rgba.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
        let image = Arc::new(RenderImage::new([image::Frame::new(image::RgbaImage::from_raw(r.width, r.height, r.rgba)?)]));
        let old = self.markup.symbol.replace((color, side, image.clone()));
        self.retired.extend(old.map(|o| o.2));
        Some(image)
    }

    /// The field for what is typed on a page. For a text box, only its cursor and what is selected show.
    pub(super) fn draw_typing(&mut self, t: Theme, cx: &mut Context<Self>) -> Option<Div> {
        if let Some((page, a)) = self.chosen().filter(|_| self.markup.draft.is_some()) {
            // The zoom may be different.
            self.guide_typing(cx);
            let (zoom, shape) = (self.zoom, a.shape);
            let (left, top) = self.place(page);
            let at = move |p: Point<Pixels>| {
                let p = (f32::from(p.x) / zoom + PADDING - shape.size.0 / 2.0, f32::from(p.y) / zoom + PADDING - shape.size.1 / 2.0);
                let (x, y) = shape.to_page(p);
                (x * zoom, y * zoom)
            };
            let (wrong, red) = self.wrong_words(cx);
            let waves = (!wrong.is_empty()).then(|| {
                lines(move |to| super::spelling::waves(&wrong).iter().map(|w| w.iter().map(|p| to(at(*p))).collect()).collect(), 1.0, red)
            });
            let corners = |b: &Bounds<Pixels>| [b.origin, b.top_right(), b.bottom_right(), b.bottom_left()].map(at);
            let field = self.markup.field.read(cx);
            let (cursor, selected) = field.marks();
            if let Some(draft) = &mut self.markup.draft {
                draft.selected = field.selection();
                if let Some(known) = &mut draft.known {
                    known.selection = draft.selected.clone();
                }
            }
            let selected: Vec<_> = selected.iter().map(corners).collect();
            let cursor = cursor.map(|c| lines(move |to| vec![vec![to(at(c.origin)), to(at(c.bottom_left()))]], 1.5, color(a.color)));
            let origin = (shape.center.0 - shape.size.0 / 2.0 + PADDING, shape.center.1 - shape.size.1 / 2.0 + PADDING);
            let field = div()
                .absolute()
                .left(px(origin.0 * zoom))
                .top(px(origin.1 * zoom))
                .w(px((shape.size.0 - 2.0 * PADDING).max(1.0) * zoom))
                .child(self.markup.field.clone());
            let (w, h) = self.sizes[page];
            let area = div().absolute().left(px(left)).top(px(top)).w(px(w * zoom)).h(px(h * zoom));
            return Some(area.child(field).child(areas(selected, rgba(0x2a7fff50).into())).children(waves).children(cursor));
        }
        let cursor = self.markup.field.read(cx).cursor();
        if self.markup.form.as_ref()?.cursor != cursor {
            // It may be out of sight.
            self.type_form(cx);
        }
        self.guide_typing(cx);
        let form = self.markup.form.as_ref()?;
        let (zoom, shape, page) = (self.zoom, form.shape, form.page);
        let (w, h) = (shape.size.0 * zoom, shape.size.1 * zoom);
        // From the top left of the field before it is turned.
        let at = move |x: f32, y: f32| {
            let (x, y) = shape.to_page((x.clamp(0.0, w) / zoom - shape.size.0 / 2.0, y.clamp(0.0, h) / zoom - shape.size.1 / 2.0));
            (x * zoom, y * zoom)
        };
        let corners = |b: &Bounds<Pixels>| [b.origin, b.top_right(), b.bottom_right(), b.bottom_left()].map(|p| at(f32::from(p.x), f32::from(p.y)));
        let (cursor, selected) = self.markup.field.read(cx).marks();
        let selected: Vec<_> = selected.iter().map(corners).collect();
        let cursor = cursor.map(|c| {
            let [from, _, _, to] = corners(&c);
            lines(move |view| vec![vec![view(from), view(to)]], 1.5, color(form.color))
        });
        let frame = lines(move |view| vec![[(0.0, 0.0), (w, 0.0), (w, h), (0.0, h), (0.0, 0.0)].map(|p| view(at(p.0, p.1))).to_vec()], 1.0, t.accent);
        let (left, top) = self.place(page);
        let (x, y) = (shape.center.0 * zoom - w / 2.0, shape.center.1 * zoom - h / 2.0);
        // It draws nothing itself, and only takes keys.
        let field = div().absolute().left(px(x)).top(px(y)).w(px(w)).child(self.markup.field.clone());
        let (wide, high) = self.sizes[page];
        let area = div().absolute().left(px(left)).top(px(top)).w(px(wide * zoom)).h(px(high * zoom));
        Some(area.child(field).child(areas(selected, rgba(0x2a7fff50).into())).child(frame).children(cursor))
    }

    // From the app to the page

    /// Keeps showing something until the page is drawn with it, so that it does not vanish for a moment.
    pub(super) fn keep_until_drawn(&mut self, page: usize, what: Kept) {
        let edit = self.edit_of(page);
        self.markup.kept.push((page, edit, 0, what));
    }

    /// Lets go of what the pages show themselves by now. Called once for each frame.
    pub(super) fn drop_drawn(&mut self) {
        let kept = std::mem::take(&mut self.markup.kept);
        let (shown, gone): (Vec<_>, Vec<_>) = kept
            .into_iter()
            .map(|(page, edit, frames, what)| {
                let fresh = |map: &HashMap<usize, Bitmap>| map.get(&page).map(|b| b.edit >= edit);
                let drawn = fresh(&self.pages) == Some(true) && fresh(&self.details) != Some(false);
                let seen = self.visible().contains(&page);
                // A new picture shows one frame after it is there.
                (page, edit, if !seen { 3 } else if drawn { frames + 1 } else { 0 }, what)
            })
            .partition(|k| k.2 < 3);
        self.markup.kept = shown;
        self.retire_kept(gone);
    }

    pub(super) fn retire_kept(&mut self, gone: Vec<(usize, u64, u8, Kept)>) {
        self.retired.extend(gone.into_iter().flat_map(|k| match k.3 {
            Kept::Float(f) => f.into_images().collect(),
            Kept::Part(image, ..) => vec![image],
            _ => vec![],
        }));
    }

    pub(super) fn is_keeping(&self) -> bool {
        !self.markup.kept.is_empty()
    }

    pub(super) fn forget_kept(&mut self) {
        let gone = std::mem::take(&mut self.markup.kept);
        self.retire_kept(gone);
    }

    fn draw_kept(&self, page: usize) -> Vec<AnyElement> {
        let zoom = self.zoom;
        let draw = |what: &Kept| match what {
            Kept::Strokes(strokes, look) => draw_strokes(strokes.clone(), *look, zoom),
            Kept::Marks(mark, quads, look) => {
                let across = match mark {
                    Mark::Highlight => None,
                    Mark::Underline => Some(0.93),
                    Mark::StrikeOut => Some(0.56),
                };
                let bars = quads.iter().map(|quad| {
                    let [tl, tr, bl, br] = across.map_or(*quad, |at| line_across(*quad, at));
                    [tl, tr, br, bl].map(|p| (p.0 * zoom, p.1 * zoom))
                });
                areas(bars.collect(), look.shown())
            }
            Kept::Part(image, area, scale) => self.draw_part(image, *area, *scale),
            Kept::Float(float) => div().absolute().size_full().overflow_hidden().children(float.draw(zoom, self.pixels)).children(float.draw_above(zoom, self.pixels)).into_any_element(),
        };
        self.markup.kept.iter().filter(|k| k.0 == page).map(|k| draw(&k.3)).collect()
    }

    pub(super) fn draw_frame(&self, a: &Annotation, t: Theme) -> Vec<AnyElement> {
        let zoom = self.zoom;
        let view = move |p: Spot| (p.0 * zoom, p.1 * zoom);
        let mut out = vec![];
        if let (Kind::Mark(_), false) = (a.kind, a.parts.is_empty()) {
            for q in a.quads.clone() {
                let corners = [q[0], q[1], q[2], q[3], q[0]].map(view);
                out.push(lines(move |at| vec![corners.map(at).to_vec()], 1.5, t.accent));
            }
            return out;
        }
        if self.markup.cropping {
            // The whole picture, to see how much is hidden.
            let [l, top, r, b] = a.shape.crop;
            let full = (a.shape.size.0 / (r - l), a.shape.size.1 / (b - top));
            let (x, y) = (-a.shape.size.0 / 2.0 - l * full.0, -a.shape.size.1 / 2.0 - top * full.1);
            let corners = [(x, y), (x + full.0, y), (x + full.0, y + full.1), (x, y + full.1), (x, y)].map(|p| view(a.shape.to_page(p)));
            out.push(lines(move |at| vec![corners.map(at).to_vec()], 1.0, t.faint));
        }
        // While a drawing is turned, its frame turns too. Its lines have no angle of their own, so afterwards it is upright again.
        let turning = match &self.markup.action {
            Some(Action::Turn(from)) if a.kind == Kind::Drawing => {
                let on = self.markup.chosen.map_or(0, |c| c.0);
                Some(Annotation { shape: Shape { angle: turned_to(&from.shape, self.mouse_on(on)), ..from.shape }, ..a.clone() })
            }
            _ => None,
        };
        let a = turning.as_ref().unwrap_or(a);
        let turns = matches!(a.kind, Kind::Picture | Kind::Text | Kind::Figure(_)) || turning.is_some();
        let [p, q, r, s] = if turns { a.shape } else { Shape::new(a.rect) }.corners().map(view);
        out.push(lines(move |at| vec![[p, q, r, s, p].map(at).to_vec()], 1.5, t.accent));
        let dot = |p: Spot| {
            div()
                .absolute()
                .left(px(p.0 - 5.0))
                .top(px(p.1 - 5.0))
                .size(px(10.0))
                .rounded(px(2.0))
                .bg(white())
                .border(px(1.5))
                .border_color(t.accent)
                .into_any_element()
        };
        if self.can_turn(a) {
            let (from, to) = (view(Self::handle_place(a, (0.0, -1.0))), view(self.knob_place(a)));
            out.push(lines(move |at| vec![vec![at(from), at(to)]], 1.5, t.accent));
            out.push(turning_knob(to, t).into_any_element());
        }
        out.extend(self.handles(a).iter().map(|side| dot(view(Self::handle_place(a, *side)))));
        out
    }

    /// Uses a colour for what is chosen, or for what is made from now on.
    pub(super) fn use_color(&mut self, chosen: bool, c: Rgb, opacity: f32, cx: &mut Context<Self>) {
        self.set_color(chosen, c, opacity, false, cx);
    }

    /// The same while it is still being picked.
    pub(super) fn try_color(&mut self, chosen: bool, c: Rgb, opacity: f32, cx: &mut Context<Self>) {
        self.set_color(chosen, c, opacity, true, cx);
    }

    /// The tool whose colours a bar is about.
    fn painting(&mut self, chosen: bool) -> Tool {
        if chosen && self.is_typing_over() {
            return Tool::Text;
        }
        let kind = self.chosen().filter(|_| chosen && self.group.is_empty()).map(|c| c.1.kind);
        kind.map(|k| self.markup.tool_for(k)).or(self.markup.tool.filter(|_| !chosen)).unwrap_or(Tool::Draw)
    }

    /// The custom colour of what a bar is about.
    pub(super) fn custom_now(&mut self, chosen: bool) -> Option<(Rgb, f32)> {
        if self.colors_inside(chosen) {
            return self.markup.options.inside.custom;
        }
        let tool = self.painting(chosen);
        self.markup.paint(tool).custom
    }

    /// Whether a change is also for what is made next: with the tool that makes such things, but not when something is only chosen.
    fn keeps(&mut self, chosen: bool) -> bool {
        let tool = self.markup.tool;
        let is_new = self.markup.draft.as_ref().is_some_and(|d| d.old.is_none());
        let fits = |a: &Annotation, markup: &Markup| {
            let made_by = markup.tool_for(a.kind);
            tool.is_some_and(|t| std::mem::discriminant(&t) == std::mem::discriminant(&made_by) && Markup::paint_of(t) == Markup::paint_of(made_by))
        };
        !chosen || is_new || self.chosen().is_some_and(|(_, a)| fits(&a, &self.markup))
    }

    /// The tool gets the colour for what it makes next, if `keeps`. A custom one is there to be used again in any case.
    fn remember_paint(&mut self, tool: Tool, keeps: bool, c: Rgb, opacity: f32) {
        let paint = self.markup.paint_mut(tool);
        if keeps {
            (paint.color, paint.opacity) = (c, opacity);
        }
        if is_custom(&Markup::palette(tool), c, opacity) {
            paint.custom = Some((c, opacity));
        }
    }

    /// Whether the colours are for the inside of a figure now.
    fn colors_inside(&mut self, chosen: bool) -> bool {
        let around = |f: Figure| !f.is_line();
        let figure = if chosen {
            self.chosen().is_some_and(|(_, a)| matches!(a.kind, Kind::Figure(f) if around(f)))
        } else {
            matches!(self.markup.tool, Some(Tool::Figure(f)) if around(f))
        };
        figure && self.markup.for_inside
    }

    /// Fills a figure with a colour that is as opaque as that says, or takes its filling away.
    fn set_inside(&mut self, chosen: bool, c: Option<(Rgb, f32)>, trying: bool, cx: &mut Context<Self>) {
        cx.notify();
        let keeps = self.keeps(chosen);
        if keeps {
            self.markup.options.filled = c.is_some();
        }
        if let Some((c, opacity)) = c {
            if keeps {
                (self.markup.options.inside.color, self.markup.options.inside.opacity) = (c, opacity);
            }
            if is_custom(&STRONG, c, opacity) {
                self.markup.options.inside.custom = Some((c, opacity));
            }
        }
        let Some((page, a)) = self.chosen().filter(|_| chosen) else { return };
        let changed = self.base().map(|b| {
            let new = b.change_annotation(page, a.id, Change::Fill(c.map(|c| c.0)))?;
            match c {
                Some((_, opacity)) if (a.fill_opacity - opacity).abs() > 0.004 => new.change_annotation(page, a.id, Change::FillOpacity(opacity)),
                _ => Ok(new),
            }
        });
        changed.into_iter().for_each(|new| self.show_change(new, trying, cx));
    }

    fn set_color(&mut self, chosen: bool, c: Rgb, opacity: f32, trying: bool, cx: &mut Context<Self>) {
        cx.notify();
        if chosen && self.color_text(c, cx) {
            if !trying {
                self.remember_paint(Tool::Text, false, c, 1.0);
            }
            return;
        }
        if chosen && !self.group.is_empty() {
            return self.change_group_look(|| vec![Change::Color(c), Change::Opacity(opacity)], trying, cx);
        }
        if self.colors_inside(chosen) {
            return self.set_inside(chosen, Some((c, opacity)), trying, cx);
        }
        if !chosen && self.repeated.is_some() {
            let tool = self.painting(false);
            self.remember_paint(tool, true, c, 1.0);
            return self.use_repeated_color(c, trying, cx);
        }
        if !chosen {
            // What is already drawn keeps its colour.
            self.finish_strokes(cx);
            let tool = self.painting(false);
            if matches!(tool, Tool::Figure(_)) && self.markup.options.edge == 0.0 {
                self.markup.options.edge = self.markup.options.last_edge;
            }
            return self.remember_paint(tool, true, c, opacity);
        }
        let keeps = self.keeps(chosen);
        if let Some(draft) = &mut self.markup.draft {
            let selection = self.markup.field.read(cx).selection();
            let part = if selection.is_empty() { 0..draft.text.len() } else { selection.clone() };
            // All of the text has the colour of the box, and a part of it one of its own.
            let own = (!selection.is_empty()).then_some(c);
            draft.faces = Face::set(&draft.faces, part, draft.text.len(), |f| Face { color: own, ..f });
            if own.is_none() {
                (draft.color, draft.opacity) = (c, opacity);
                draft.next_face = draft.next_face.map(|f| Face { color: None, ..f });
                self.remember_paint(Tool::Text, keeps, c, opacity);
            }
            return self.redraft(cx);
        }
        let Some((page, a)) = self.chosen() else { return };
        self.remember_paint(self.markup.tool_for(a.kind), keeps, c, opacity);
        // A colour for an outline that is not there brings it back.
        let gone = matches!(a.kind, Kind::Figure(_)) && a.width == 0.0;
        let edge = self.markup.options.last_edge;
        if gone && keeps {
            self.markup.options.edge = edge;
        }
        let faded = |new: Result<Document, pdfrond::Error>| {
            let new = if gone { new?.change_annotation(page, a.id, Change::Width(edge)) } else { new };
            match new {
                Ok(new) if (a.opacity - opacity).abs() > 0.004 => new.change_annotation(page, a.id, Change::Opacity(opacity)),
                other => other,
            }
        };
        if a.faces.iter().any(|f| f.1.color.is_some())
            && let Some(base) = self.base()
        {
            let faces = Face::set(&a.faces, 0..a.text.len(), a.text.len(), |f| Face { color: None, ..f });
            let plain = base.change_annotation(page, a.id, Change::Styled(&a.text, &faces));
            return self.show_change(faded(plain.and_then(|p| p.change_annotation(page, a.id, Change::Color(c)))), trying, cx);
        }
        if trying || gone || a.color != c || (a.opacity - opacity).abs() > 0.004 {
            let changed = self.base().map(|b| faded(b.change_annotation(page, a.id, Change::Color(c))));
            changed.into_iter().for_each(|new| self.show_change(new, trying, cx));
        }
    }

    /// Shows a change, which goes on if it is still being tried out.
    pub(super) fn show_change(&mut self, new: Result<Document, pdfrond::Error>, trying: bool, cx: &mut Context<Self>) {
        let what = self.chosen().map_or("change items".into(), |(_, a)| format!("change {}", noun(a.kind)));
        match new {
            Ok(new) if trying => self.preview(new, what, cx),
            Ok(new) => self.edit(new, what, cx),
            Err(e) => self.say(failed(e), cx),
        }
    }

    pub(super) fn opacity_now(&mut self, chosen: bool) -> f32 {
        if chosen && self.is_typing_over() {
            return 1.0;
        }
        if chosen && !self.group.is_empty() {
            return self.group_opacity();
        }
        if self.colors_inside(chosen) {
            return if chosen { self.chosen().map_or(1.0, |(_, a)| a.fill_opacity) } else { self.markup.options.inside.opacity };
        }
        if chosen {
            return self.chosen().map_or(1.0, |(_, a)| a.opacity);
        }
        let tool = self.painting(false);
        self.markup.paint(tool).opacity
    }

    /// The colour that a bar shows.
    pub(super) fn color_now(&mut self, chosen: bool) -> Option<Rgb> {
        if chosen && !self.group.is_empty() {
            return self.group_color();
        }
        if self.colors_inside(chosen) {
            let inside = if chosen { self.chosen().and_then(|(_, a)| a.fill) } else { self.markup.options.fill() };
            return Some(inside.unwrap_or([255; 3]));
        }
        if chosen {
            if let Some(draft) = &self.markup.draft
                && !draft.selected.is_empty()
            {
                return Some(Face::at(&draft.faces, draft.selected.start).color.unwrap_or(draft.color));
            }
            return self.chosen().map(|(_, a)| a.color);
        }
        if let Some(color) = self.repeated_color() {
            return Some(color);
        }
        let tool = self.painting(false);
        Some(self.markup.paint(tool).color)
    }

    // The order of things

    fn restack(&mut self, to: Stack, cx: &mut Context<Self>) {
        self.markup.stacking = false;
        cx.notify();
        // What is being typed goes into the document first, which leaves the box chosen.
        self.finish_editing(cx);
        let (Some((page, a)), Some(document)) = (self.chosen(), self.document.clone()) else { return };
        match document.restack(page, a.id, to) {
            Ok(Some((new, id))) => {
                self.drop_float();
                self.edit(new, "change order", cx);
                self.markup.chosen = Some((page, id));
            }
            Ok(None) => {}
            Err(e) => self.say(failed(e), cx),
        }
    }

    /// A button with a menu for what lies on top of what.
    fn stack_control(&mut self, opens: Opens, t: Theme, cx: &mut Context<Self>) -> Div {
        let open = self.markup.stacking;
        let button = icon_button("layers", "Order", if open { Look::On } else { Look::Normal }, t)
            .on_hover(cx.listener(|this, over: &bool, _, _| this.markup.over_stacking = *over))
            .on_click(cx.listener(|this, _, _, cx| {
                this.markup.stacking = !this.markup.stacking;
                cx.notify();
            }));
        let list = open.then(|| {
            let rows = [("to-top", "Move to top", Stack::Front), ("to-up", "Move up", Stack::Forward), ("to-down", "Move down", Stack::Backward), ("to-bottom", "Move to bottom", Stack::Back)];
            let rows = rows.map(|(icon, name, to)| {
                div()
                    .id(name)
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py(px(4.0))
                    .rounded(px(5.0))
                    .hover(|s| s.bg(t.hover))
                    .child(svg().path(icon).size(px(18.0)).flex_none().text_color(t.text))
                    .child(name)
                    .on_click(cx.listener(move |this, _, _, cx| this.restack(to, cx)))
            });
            let panel = div().w(px(164.0)).p(px(5.0)).flex().flex_col().rounded(px(8.0)).bg(t.panel).border_1().border_color(t.line).shadow_lg();
            let panel = panel
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    // A click on the button closes it too, by itself.
                    if !this.markup.over_stacking {
                        this.markup.stacking = false;
                        cx.notify();
                    }
                }))
                .children(rows);
            if opens.is_upright() {
                return opens.beside(100.0, panel);
            }
            let place = div().absolute().right_0().map(|d| if opens == Opens::Up { d.bottom(px(34.0)) } else { d.top(px(34.0)) });
            place.child(deferred(panel))
        });
        div().relative().child(button).children(list)
    }

    // Faces of text

    /// The face that a bar shows: that of what is selected or chosen, or what is typed next.
    fn face_now(&mut self, chosen: bool, cx: &App) -> Face {
        if !chosen {
            return self.markup.options.face;
        }
        if let Some(draft) = &self.markup.draft {
            let selection = self.markup.field.read(cx).selection();
            let at = if selection.is_empty() { selection.start.saturating_sub(1) } else { selection.start };
            return draft.next_face.filter(|_| selection.is_empty()).unwrap_or(Face::at(&draft.faces, at));
        }
        self.chosen().map_or(self.markup.options.face, |(_, a)| Face::at(&a.faces, 0))
    }

    fn change_face(&mut self, chosen: bool, change: impl Fn(Face) -> Face, cx: &mut Context<Self>) {
        cx.notify();
        let now = self.face_now(chosen, cx);
        if self.keeps(chosen) {
            // The colour is that of the tool.
            self.markup.options.face = Face { color: None, ..change(now) };
        }
        if !chosen {
            return;
        }
        if let Some(draft) = &mut self.markup.draft {
            let selection = self.markup.field.read(cx).selection();
            if selection.is_empty() {
                draft.next_face = Some(change(now));
            } else {
                draft.faces = Face::set(&draft.faces, selection, draft.text.len(), change);
            }
            return self.redraft(cx);
        }
        if let Some((page, a)) = self.chosen().filter(|(_, a)| a.kind == Kind::Text && !a.locked) {
            let faces = Face::set(&a.faces, 0..a.text.len(), a.text.len(), change);
            self.change(page, a.id, Change::Styled(&a.text, &faces), cx);
        }
    }

    /// Makes text bold, or else italic, or takes that away. For what is chosen, if there is something and nothing is said about it.
    pub(super) fn toggle_face(&mut self, chosen: Option<bool>, bold: bool, cx: &mut Context<Self>) -> bool {
        if self.toggle_text_face(bold, cx) {
            return true;
        }
        let text = self.markup.draft.is_some() || self.chosen().is_some_and(|(_, a)| a.kind == Kind::Text);
        if chosen.is_none() && !text && self.markup.tool != Some(Tool::Text) {
            return false;
        }
        let chosen = chosen.unwrap_or(text);
        let now = self.face_now(chosen, cx);
        let on = !if bold { now.bold } else { now.italic };
        self.change_face(chosen, move |f| if bold { Face { bold: on, ..f } } else { Face { italic: on, ..f } }, cx);
        true
    }

    fn choose_font(&mut self, chosen: bool, family: Family, cx: &mut Context<Self>) {
        self.markup.list = None;
        self.change_face(chosen, move |f| Face { family, ..f }, cx);
    }

    /// Buttons for the font, and for bold and italic.
    fn face_control(&mut self, chosen: bool, opens: Opens, t: Theme, cx: &mut Context<Self>) -> Div {
        let now = self.face_now(chosen, cx);
        let upright = opens.is_upright();
        let row = || div().flex().when(upright, |d| d.flex_col()).items_center().gap(px(2.0));
        let button = |id: &'static str, label: &'static str, tip: &'static str, on: bool| {
            div()
                .id(id)
                .h(px(30.0))
                .min_w(px(30.0))
                .px(px(7.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.0))
                .map(|d| if on { d.bg(t.pressed) } else { d.hover(|s| s.bg(t.hover)).active(|s| s.bg(t.pressed)) })
                .child(label)
                .tooltip(crate::style::tip(tip.into()))
        };
        let families = [(Family::Sans, "sans", "Sans", "Helvetica"), (Family::Serif, "serif", "Serif", "Times"), (Family::Mono, "mono", "Mono", "Courier")];
        let in_font = |d: Stateful<Div>, name: &'static str| d.font_family(name);
        let fonts: Vec<AnyElement> = if upright {
            // There is only room for one, so the others are in a list.
            let open = self.markup.list == Some(List::Font);
            let own = system_font(now.family);
            let shown = in_font(button("font", "Aa", if open { "" } else { "Font" }, open), own).text_size(px(15.0));
            let shown = shown.on_hover(cx.listener(|this, over: &bool, _, _| this.markup.over_list = *over)).on_click(cx.listener(|this, _, _, cx| {
                this.markup.list = (this.markup.list != Some(List::Font)).then_some(List::Font);
                cx.notify();
            }));
            let list = open.then(|| {
                let rows = families.map(|(family, id, label, _)| {
                    let row = in_font(div().id(id), system_font(family)).h(px(30.0)).px_3().flex().items_center().rounded(px(5.0)).text_size(px(15.0));
                    row.map(|d| if now.family == family { d.bg(t.pressed) } else { d.hover(|s| s.bg(t.hover)) }).child(label).on_click(cx.listener(move |this, _, _, cx| this.choose_font(chosen, family, cx)))
                });
                opens.beside(4.0, self.list_panel_of(t, cx).min_w(px(100.0)).children(rows))
            });
            vec![div().relative().child(shown).children(list).into_any_element()]
        } else {
            families.map(|(family, id, label, tip)| button(id, label, tip, now.family == family).on_click(cx.listener(move |this, _, _, cx| this.choose_font(chosen, family, cx))).into_any_element()).into()
        };
        row()
            .children(fonts)
            .when(!upright, |d| d.child(between(t)))
            .child(
                button("bold", "B", "Bold (Ctrl+B)", now.bold)
                    .font_weight(FontWeight::BOLD)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_face(Some(chosen), true, cx);
                    })),
            )
            .child(
                button("italic", "I", "Italic (Ctrl+I)", now.italic)
                    .italic()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_face(Some(chosen), false, cx);
                    })),
            )
    }

    // Figures

    /// Stands for no filling, first among the colours.
    /// The figures to choose from, which stay there as long as the tool is in use.
    fn figures(&self, now: Figure, t: Theme, cx: &mut Context<Self>) -> Div {
        bar(t).children(self.figure_buttons(now, t, cx))
    }

    fn figure_buttons(&self, now: Figure, t: Theme, cx: &mut Context<Self>) -> [Stateful<Div>; 5] {
        let all = [("box", "Box", Figure::Box), ("oval", "Oval", Figure::Oval), ("triangle", "Triangle", Figure::Triangle), ("line", "Line", Figure::Line), ("arrow", "Arrow", Figure::Arrow)];
        all.map(|(icon, tip, which)| {
            let look = if now == which { Look::On } else { Look::Normal };
            icon_button(icon, tip, look, t).on_click(cx.listener(move |this, _, _, cx| {
                this.finish_markup(cx);
                this.markup.options.figure = which;
                this.markup.tool = Some(Tool::Figure(which));
                cx.notify();
            }))
        })
    }

    /// Closes with a press anywhere else.
    pub(super) fn list_panel_of(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        let panel = div().p(px(5.0)).flex().flex_col().rounded(px(8.0)).bg(t.panel).border_1().border_color(t.line).shadow_lg().occlude();
        panel.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_mouse_down_out(cx.listener(|this, _, _, cx| {
            // A click on the button closes it too, by itself.
            if !this.markup.over_list {
                this.markup.list = None;
                cx.notify();
            }
        }))
    }

    fn use_dash(&mut self, chosen: bool, dash: Dash, cx: &mut Context<Self>) {
        if self.keeps(chosen) {
            self.markup.options.dash = dash;
        }
        if let Some((page, a)) = self.chosen().filter(|_| chosen) {
            self.change(page, a.id, Change::Dash(dash), cx);
        }
    }

    fn use_ends(&mut self, chosen: bool, ends: [End; 2], cx: &mut Context<Self>) {
        let figure = Figure::with_ends(ends);
        if figure == Figure::Arrow && self.keeps(chosen) {
            self.markup.options.ends = ends;
        }
        if let Some((page, a)) = self.chosen().filter(|_| chosen) {
            return self.change(page, a.id, Change::Ends(ends), cx);
        }
        // A line with an end is an arrow, and the other way around.
        if let Some(Tool::Figure(_)) = self.markup.tool {
            (self.markup.options.figure, self.markup.tool) = (figure, Some(Tool::Figure(figure)));
        }
    }

    // Sizes

    /// How lines look, also while the colours are for the inside.
    fn line_ink(&mut self, chosen: bool) -> Hsla {
        let inside = std::mem::take(&mut self.markup.for_inside);
        let ink = color(self.color_now(chosen).unwrap_or(STRONG[2])).opacity(self.opacity_now(chosen));
        self.markup.for_inside = inside;
        ink
    }

    fn size_now(&mut self, what: Measure, chosen: bool) -> f32 {
        let chosen = if chosen { self.chosen() } else { None };
        match (what, chosen) {
            (Measure::Field, _) => self.field_text_size(),
            (Measure::Header | Measure::Share | Measure::Angle | Measure::Opacity, _) => self.repeated_measure(what),
            (Measure::Text, Some((_, a))) => a.text_size,
            (Measure::Pen | Measure::Marker, Some((_, a))) => a.width,
            (Measure::Marker, None) => self.markup.options.marker,
            (Measure::Edge, Some((_, a))) => a.width,
            (Measure::Round, Some((_, a))) => a.round,
            (Measure::Edge, None) => self.markup.options.edge,
            (Measure::Round, None) => self.markup.options.round,
            (Measure::Text, None) => self.markup.options.text_size,
            (Measure::Pen, None) => self.markup.options.pen,
            (Measure::Eraser, _) => self.markup.options.eraser,
        }
    }

    fn use_size(&mut self, what: Measure, chosen: bool, size: f32, cx: &mut Context<Self>) {
        let (least, most) = what.limits();
        let least = if what == Measure::Edge { self.least_edge(chosen) } else { least };
        let size = size.clamp(least, most);
        cx.notify();
        if what == Measure::Field {
            return self.use_field_text_size(size, cx);
        }
        if what == Measure::Header || what.step().is_some() {
            return self.use_repeated_measure(what, size, cx);
        }
        if !chosen {
            self.finish_strokes(cx);
        }
        let keeps = self.keeps(chosen);
        match what {
            _ if !keeps => {}
            Measure::Text => self.markup.options.text_size = size,
            Measure::Pen => self.markup.options.pen = size,
            Measure::Marker => self.markup.options.marker = size,
            Measure::Eraser => self.markup.options.eraser = size,
            Measure::Edge => {
                self.markup.options.edge = size;
                if size > 0.0 {
                    self.markup.options.last_edge = size;
                }
            }
            Measure::Round => self.markup.options.round = size,
            Measure::Field | Measure::Header | Measure::Share | Measure::Angle | Measure::Opacity => {}
        }
        if !chosen {
            return;
        }
        if let Some(draft) = &mut self.markup.draft {
            draft.size = size;
            return self.redraft(cx);
        }
        if let Some((page, a)) = self.chosen() {
            let change = match what {
                Measure::Text => Change::TextSize(size),
                Measure::Round => Change::Round(size),
                _ => Change::Width(size),
            };
            self.change(page, a.id, change, cx);
        }
    }

    pub(super) fn size_event(&mut self, _: &Entity<Field>, event: &FieldEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            FieldEvent::Enter { .. } => {
                let text = self.size_field.read(cx).text().trim().trim_end_matches("pt").trim_end_matches(['%', '\u{B0}']).trim_end().replace(',', ".");
                let text = if text.eq_ignore_ascii_case("auto") { "0" } else { &text };
                if let (Ok(size), Some((what, chosen))) = (text.parse::<f32>(), self.markup.sizes)
                    && size.is_finite()
                    && (size > 0.0 || size >= what.limits().0)
                {
                    self.use_size(what, chosen, size, cx);
                    self.close_sizes(window, cx);
                }
            }
            FieldEvent::Escape => self.close_sizes(window, cx),
            FieldEvent::Tab { .. } | FieldEvent::Changed => {}
        }
    }

    /// Lets a size be typed.
    fn type_size(&mut self, what: Measure, chosen: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.markup.sizes = Some((what, chosen));
        let now = what.label(self.size_now(what, chosen));
        self.size_field.update(cx, |f, cx| {
            f.set_text(now, cx);
            f.take_focus(window, cx);
        });
        cx.notify();
    }

    fn close_sizes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.markup.sizes = None;
        self.refocus(window, cx);
        cx.notify();
    }

    /// Makes a size one larger or smaller.
    fn step_size(&mut self, what: Measure, chosen: bool, by: f32, cx: &mut Context<Self>) {
        let now = self.size_now(what, chosen);
        if let Some(step) = what.step() {
            let at = now / step;
            let next = if by > 0.0 { (at + 0.01).floor() + 1.0 } else { (at - 0.01).ceil() - 1.0 };
            return self.use_size(what, chosen, next * step, cx);
        }
        // Whole numbers, and below them a half.
        let next = if by > 0.0 { (now + 1.0).floor() } else { (now - 1.0).ceil() };
        let next = match next {
            // Text that small is not wanted, so what is as large as fits is next to 4.
            v if what == Measure::Field && v < 4.0 => if by > 0.0 { 4.0 } else { 0.0 },
            v if v >= 1.0 => v,
            // Half, and then nothing if that is possible.
            _ if by < 0.0 && now <= 0.5 => what.limits().0,
            _ if by > 0.0 && now >= 0.5 => 1.0,
            _ => 0.5,
        };
        self.use_size(what, chosen, next, cx);
    }

    /// The same with the wheel over it. Turning it on and on is one step to undo.
    fn wheel_size(&mut self, what: Measure, chosen: bool, e: &ScrollEvent, cx: &mut Context<Self>) {
        // The page below stays where it is.
        cx.stop_propagation();
        let by = self.markup.wheel.turned(e);
        // At the end of its range, nothing would change.
        let (now, (least, most)) = (self.size_now(what, chosen), what.limits());
        if by == 0.0 || self.markup.sizes.is_some() || by < 0.0 && now <= least || by > 0.0 && now >= most {
            return;
        }
        let goes_on = match (&self.markup.wheel.made, &self.document) {
            (Some((made, at)), Some(document)) => Arc::ptr_eq(made, document) && at.elapsed() < Duration::from_millis(1500),
            _ => false,
        };
        let before = self.undo_count();
        self.step_size(what, chosen, by, cx);
        if self.undo_count() > before {
            if goes_on {
                self.join_steps();
            }
            self.markup.wheel.made = self.document.clone().map(|d| (d, Instant::now()));
        }
    }

    /// A size with buttons to change it, and a list to choose from. The list has at most `room` above or below.
    pub(super) fn size_control(&mut self, what: Measure, chosen: bool, (opens, room): (Opens, f32), t: Theme, cx: &mut Context<Self>) -> Div {
        let now = self.size_now(what, chosen);
        let open = self.markup.sizes == Some((what, chosen));
        let step = |by: f32| cx.listener(move |this, _: &ClickEvent, _, cx| this.step_size(what, chosen, by, cx));
        let (smaller, larger) = match what {
            Measure::Text | Measure::Field | Measure::Header => ("Smaller text", "Larger text"),
            Measure::Round => ("Sharper corners", "Rounder corners"),
            Measure::Share => ("Smaller", "Larger"),
            Measure::Angle => ("Turn right", "Turn left"),
            Measure::Opacity => ("Fainter", "Stronger"),
            Measure::Eraser => ("Smaller eraser", "Larger eraser"),
            _ => ("Thinner line", "Thicker line"),
        };
        let button = div()
            .id(("size-button", what as usize))
            .min_w(px(34.0))
            .px(px(2.0))
            .py(px(5.0))
            .text_center()
            .rounded(px(6.0))
            .map(|d| if open { d.bg(t.pressed) } else { d.hover(|s| s.bg(t.hover)).active(|s| s.bg(t.pressed)) })
            .child(what.label(now))
            .on_hover(cx.listener(|this, over: &bool, _, _| this.markup.over_sizes = *over))
            .on_click(cx.listener(move |this, _, window, cx| {
                if this.markup.sizes == Some((what, chosen)) {
                    return this.close_sizes(window, cx);
                }
                this.close_picker(cx);
                this.type_size(what, chosen, window, cx);
            }));
        let list = open.then(|| {
            let rows = what.choices().iter().enumerate().map(|(i, size)| {
                div()
                    .id(("size", i))
                    .flex_none()
                    .px_2()
                    .py(px(3.0))
                    .rounded(px(5.0))
                    .map(|d| if *size == now { d.bg(t.pressed) } else { d.hover(|s| s.bg(t.hover)) })
                    .child(what.label(*size))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.use_size(what, chosen, *size, cx);
                        this.close_sizes(window, cx);
                    }))
            });
            let panel = div()
                .id("sizes")
                .w(px(84.0))
                .max_h(px(room.max(120.0)))
                .overflow_y_scroll()
                .p(px(5.0))
                .flex()
                .flex_col()
                .rounded(px(8.0))
                .bg(t.panel)
                .border_1()
                .border_color(t.line)
                .shadow_lg()
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                    // A click on the button closes it too, by itself.
                    if !this.markup.over_sizes {
                        this.close_sizes(window, cx);
                    }
                }))
                .child(boxed(&self.size_field, t).flex_none().mb(px(5.0)))
                .children(rows);
            if opens.is_upright() {
                return opens.beside(120.0, panel);
            }
            let place = div().absolute().left(px(-20.0)).map(|d| if opens == Opens::Up { d.bottom(px(34.0)) } else { d.top(px(34.0)) });
            place.child(deferred(panel))
        });
        // How thick the line is on the page, as it is shown now. A figure has a picture of its line for that.
        let mut dot = matches!(what, Measure::Pen | Measure::Marker).then(|| {
            let wide = px((now * self.zoom).clamp(1.0, DOT));
            let ink = self.line_ink(chosen);
            div().size(px(DOT)).mx(px(2.0)).flex_none().flex().items_center().justify_center().child(div().size(wide).rounded_full().bg(ink))
        });
        div()
            .flex()
            // Upright, more is at the top.
            .when(opens.is_upright(), |d| d.flex_col_reverse())
            .items_center()
            .gap(px(2.0))
            .on_scroll(cx.listener(move |this, e: &ScrollEvent, _, cx| this.wheel_size(what, chosen, e, cx)))
            .when(!opens.is_upright(), |d| d.children(dot.take()))
            .child(icon_button("minus", smaller, Look::Normal, t).on_click(step(-1.0)))
            .child(div().relative().child(button).children(list))
            .child(icon_button("plus", larger, Look::Normal, t).on_click(step(1.0)))
            .children(dot)
    }

    /// A row of colours to choose from, the last of which can be any.
    pub(super) fn colors(&mut self, all: Palette, now: Option<Rgb>, chosen: bool, opens: Opens, t: Theme, cx: &mut Context<Self>) -> Div {
        // A figure has a row for its inside and one for its line, and a press says which it is for.
        let inside = self.markup.for_inside;
        // Those of an outline have a hole, as an outline has.
        let hollow = !inside && self.figure_now(chosen).is_some_and(|f| !f.is_line());
        let hole = |white: bool| {
            let hole = div().size(px(6.0)).rounded_full().bg(t.panel).when(white, |d| d.border_1().border_color(t.line));
            div().absolute().inset_0().flex().items_center().justify_center().child(hole)
        };
        let opacity = self.opacity_now(chosen);
        let own = now.filter(|c| is_custom(&all, *c, opacity)).map(|c| (c, opacity));
        // The custom one stays there while another is in use.
        let custom = own.or_else(|| self.custom_now(chosen));
        let any = div()
            .id("any-color")
            .size(px(20.0))
            .rounded_full()
            .border_2()
            .border_color(if own.is_some() { t.accent } else { gpui::transparent_black() })
            .p(px(2.0))
            .child(if let Some((c, opacity)) = custom {
                super::color::swatch(c, opacity).relative().size_full().rounded_full().when(hollow, |d| d.child(hole(false))).into_any_element()
            } else {
                div().size_full().rounded_full().border_1().border_color(t.faint).flex().items_center().justify_center()
                    .child(svg().path("plus").size(px(10.0)).text_color(t.text)).into_any_element()
            })
            .tooltip(|_, cx| cx.new(|_| crate::style::Tip("Custom colour".into())).into())
            .on_click(cx.listener(move |this, _, window, cx| {
                // In the other row it is another one.
                if this.markup.for_inside != inside {
                    this.close_picker(cx);
                }
                this.markup.for_inside = inside;
                this.toggle_picker(chosen, custom, window, cx);
            }));
        let any = div().relative().child(any).children(self.color_picker(chosen, opens, t, cx).filter(|_| self.picks_inside() == inside));
        let row = div().flex().items_center().gap(px(5.0)).map(|d| if opens.is_upright() { d.flex_col().py(px(4.0)) } else { d.px(px(4.0)) });
        row.children(all.into_iter().enumerate().map(|(i, c)| {
            div()
                .id(("color", i))
                .size(px(20.0))
                .rounded_full()
                .border_2()
                .border_color(if Some(c) == now && own.is_none() { t.accent } else { gpui::transparent_black() })
                .p(px(2.0))
                // White would not show on a light bar.
                .child(div().relative().size_full().rounded_full().bg(color(c)).when(c == [255; 3], |d| d.border_1().border_color(t.line)).when(hollow, |d| d.child(hole(c == [255; 3]))))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.close_picker(cx);
                    this.markup.for_inside = inside;
                    this.use_color(chosen, c, 1.0, cx);
                }))
        }))
        .child(any)
    }

    /// The colours for several things at once.
    pub(super) fn group_colors(&mut self, now: Rgb, up: bool, t: Theme, cx: &mut Context<Self>) -> Div {
        self.colors(STRONG, Some(now), true, Opens::of(up), t, cx)
    }

    /// The bar of tools at the bottom of the pages, and above it what goes with the one in use.
    /// Whether what is chosen is what the tool in use makes. Then the bar of the tool is for it.
    fn fits_tool(&mut self) -> bool {
        let tool = self.markup.tool;
        self.markup.open && self.chosen().is_some_and(|(_, a)| {
            !a.locked && matches!((tool, a.kind), (Some(Tool::Text), Kind::Text) | (Some(Tool::Figure(_)), Kind::Figure(_)) | (Some(Tool::Draw), Kind::Drawing))
        })
    }

    pub(super) fn tools(&mut self, t: Theme, cx: &mut Context<Self>) -> Div {
        let room = self.view.1 - 120.0;
        // They are for what is chosen, if that is what the tool makes.
        let chosen = self.fits_tool();
        let beside = self.has_options_beside(cx);
        let options = match self.markup.tool {
            _ if beside => None,
            Some(tool @ (Tool::Mark(_) | Tool::Comment | Tool::Text | Tool::Draw | Tool::Figure(_))) => {
                let (all, now) = (Markup::palette(tool), self.color_now(chosen).unwrap_or(self.markup.paint(tool).color));
                let size = match tool {
                    Tool::Text => Some(Measure::Text),
                    // Text is marked as high as its line.
                    Tool::Mark(Mark::Highlight) => Some(Measure::Marker).filter(|_| self.marks_freely(self.current_page())),
                    Tool::Draw => Some(Measure::Pen),
                    _ => None,
                };
                let size = size.map(|what| self.size_control(what, chosen, (Opens::Up, room), t, cx));
                // On two rows, as one would be too wide for many windows.
                let faces = (tool == Tool::Text).then(|| self.face_control(chosen, Opens::Up, t, cx));
                let figure = if let Tool::Figure(figure) = tool { Some(figure) } else { None };
                // What is chosen can be another one than what the tool makes.
                let own = self.chosen().filter(|_| chosen).and_then(|(_, a)| if let Kind::Figure(f) = a.kind { Some(f) } else { None });
                let figure = own.or(figure);
                let more = matches!(tool, Tool::Text | Tool::Figure(_)).then(|| div().flex().flex_none().items_center().child(between(t)).child(self.order_and_delete(chosen, Opens::Up, false, t, cx)));
                let row = if let Some(figure) = figure {
                    self.figure_rows(figure, chosen, (Opens::Up, room), more.unwrap_or_else(div), t, cx)
                } else {
                    let row = div().flex().flex_wrap().items_center().gap(px(2.0)).child(self.colors(all, Some(now), chosen, Opens::Up, t, cx));
                    let freehand = (tool == Tool::Mark(Mark::Highlight)).then(|| self.freehand_switch(false, t, cx));
                    let row = row.when(size.is_some() || freehand.is_some(), |d| d.child(between(t))).children(freehand);
                    row.children(size).children(more)
                };
                Some(bar(t).flex_col().items_start().max_w(px(self.view.0 - 16.0)).children(faces).child(row))
            }
            Some(Tool::Erase) => Some(bar(t).child(self.size_control(Measure::Eraser, false, (Opens::Up, room), t, cx))),
            Some(Tool::Place(_)) => self.shelf_bar(false, t, cx),
            Some(Tool::Lines | Tool::Watermark) => self.repeated_bar(room - 30.0, t, cx),
            Some(Tool::Field) => self.field_bar(room - 50.0, t, cx),
            Some(Tool::Redact) => Some(self.redact_bar(t, cx)),
            Some(Tool::Link) => Some(self.link_bar(t)),
            _ => None,
        };
        let figures = match self.markup.tool {
            _ if beside => None,
            Some(Tool::Figure(now)) => Some(self.figures(now, t, cx)),
            Some(Tool::Field) => Some(self.field_kinds(t, cx)),
            _ => None,
        };
        let tools = self.draw_slots(t, cx);
        let below = div().absolute().bottom(px(16.0)).w_full().flex().flex_col().items_center().gap(px(8.0)).children(options).children(figures);
        // What has more to say than colours and sizes stays below the pages, as it is wide.
        let column = beside.then(|| self.options_beside(chosen, t, cx));
        let beside = div().absolute().top_0().h_full().flex().items_center().gap(px(8.0));
        match Settings::of(cx).tools_side {
            ToolsSide::Bottom => below.child(tools),
            ToolsSide::Left => div().absolute().top_0().left_0().size_full().child(below).child(beside.left(px(12.0)).child(tools).children(column)),
            ToolsSide::Right => div().absolute().top_0().left_0().size_full().child(below).child(beside.right(px(SCROLLBAR + 6.0)).children(column).child(tools)),
        }
    }

    /// Whether the options of the tool in use are in a column beside the tools, for which there has to be room.
    pub(super) fn has_options_beside(&self, cx: &App) -> bool {
        let tool = matches!(self.markup.tool, Some(Tool::Mark(_) | Tool::Comment | Tool::Text | Tool::Draw | Tool::Erase | Tool::Figure(_) | Tool::Place(_) | Tool::Lines | Tool::Watermark));
        tool && self.view.0 >= 420.0 && Settings::of(cx).tools_side != ToolsSide::Bottom
    }

    /// The same as in the bar at the bottom and in the same order, from top to bottom.
    fn options_beside(&mut self, chosen: bool, t: Theme, cx: &mut Context<Self>) -> Div {
        let Some(tool) = self.markup.tool else { return div() };
        let left = Settings::of(cx).tools_side == ToolsSide::Left;
        let opens = if left { Opens::Right } else { Opens::Left };
        if let Tool::Place(_) = tool {
            return div().children(self.shelf_bar(true, t, cx));
        }
        let room = self.view.1 - 60.0;
        // In a low window the last ones can be scrolled to.
        let column = bar(t).id("options-beside").flex_col().max_h(px(self.view.1 - 16.0)).overflow_y_scroll();
        if matches!(tool, Tool::Lines | Tool::Watermark) {
            return div().child(column.children(self.repeated_column(opens, room, t, cx)));
        }
        if let Tool::Figure(figure) = tool {
            let own = self.chosen().filter(|_| chosen).and_then(|(_, a)| if let Kind::Figure(f) = a.kind { Some(f) } else { None });
            let kinds = bar(t).flex_col().children(self.figure_buttons(figure, t, cx));
            let looks = self.figure_columns(own.unwrap_or(figure), chosen, (opens, room), t, cx);
            let looks = column.child(looks);
            let both = div().flex().items_center().gap(px(8.0));
            return if left { both.child(kinds).child(looks) } else { both.child(looks).child(kinds) };
        }
        let marks = tool == Tool::Mark(Mark::Highlight);
        let size = match tool {
            Tool::Text => Some(Measure::Text),
            Tool::Draw => Some(Measure::Pen),
            Tool::Erase => Some(Measure::Eraser),
            _ if marks && self.marks_freely(self.current_page()) => Some(Measure::Marker),
            _ => None,
        };
        let faces = (tool == Tool::Text).then(|| self.face_control(chosen, opens, t, cx));
        let colors = (tool != Tool::Erase).then(|| {
            let now = self.color_now(chosen).unwrap_or(self.markup.paint(tool).color);
            self.colors(Markup::palette(tool), Some(now), chosen, opens, t, cx)
        });
        let freehand = marks.then(|| self.freehand_switch(true, t, cx));
        let size = size.map(|what| self.size_control(what, chosen, (opens, room), t, cx));
        let more = (tool == Tool::Text).then(|| self.order_and_delete(chosen, opens, true, t, cx));
        // With a line between all of them.
        let parts = [faces.map(|d| d.into_any_element()), colors.map(|d| d.into_any_element()), freehand.map(|d| d.into_any_element()), size.map(|d| d.into_any_element()), more.map(|d| d.into_any_element())];
        let parts = parts.into_iter().flatten().enumerate().flat_map(|(i, part)| [(i > 0).then(|| across(t).into_any_element()), Some(part)]).flatten();
        div().child(column.children(parts))
    }

    /// In an upright bar it is a picture, as the word is too wide.
    fn freehand_switch(&self, upright: bool, t: Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let on = self.markup.options.freehand;
        let button = if upright {
            icon_button("pen", "Freehand: draw also over text", if on { Look::On } else { Look::Normal }, t)
        } else {
            let button = div().id("freehand").h(px(30.0)).px(px(8.0)).flex().items_center().rounded(px(6.0)).tooltip(tip("Draw freely, also over text".into()));
            button.map(|d| if on { d.bg(t.pressed) } else { d.hover(|s| s.bg(t.hover)) }).child("Freehand")
        };
        button.on_click(cx.listener(|this, _, _, cx| {
            this.markup.options.freehand = !this.markup.options.freehand;
            cx.notify();
        }))
    }

    /// For what is chosen, below each other if `upright`. They are always there, so that choosing something moves nothing.
    fn order_and_delete(&mut self, chosen: bool, opens: Opens, upright: bool, t: Theme, cx: &mut Context<Self>) -> Div {
        let stack = if chosen { self.stack_control(opens, t, cx) } else { div().child(icon_button("layers", "Order", Look::Disabled, t)) };
        let delete = icon_button("delete", "Delete (Del)", if chosen { Look::Normal } else { Look::Disabled }, t);
        let delete = delete.on_click(cx.listener(|this, _, window, cx| {
            if this.fits_tool() {
                this.delete_chosen(window, cx);
            }
        }));
        div().flex().when(upright, |d| d.flex_col()).flex_none().items_center().gap(px(2.0)).child(stack).child(delete)
    }

    /// The tools in their groups. Those that have no room go in the list at the end, before those that are always there.
    fn slots(&self, upright: bool) -> (Vec<Vec<Slot>>, Vec<Slot>) {
        use super::shelf::Stock;
        use Slot::Tool as One;
        let mut groups = vec![
            vec![
                Slot::Pointer,
                One("select", "Select page content", Tool::Arrange),
                One("edit-text", "Edit text", Tool::Edit),
            ],
            vec![
                One("highlight", "Highlight (Ctrl+H)", Tool::Mark(Mark::Highlight)),
                One("underline", "Underline (Ctrl+U)", Tool::Mark(Mark::Underline)),
                One("strike", "Strikethrough", Tool::Mark(Mark::StrikeOut)),
                One("comment", "Comment", Tool::Comment),
            ],
            vec![
                One("text", "Text box (T)", Tool::Text),
                One("pen", "Draw", Tool::Draw),
                One("eraser", "Erase", Tool::Erase),
                One("shapes", "Shape", Tool::Figure(self.markup.options.figure)),
            ],
            vec![
                One("picture", "Image", Tool::Place(Stock::Image)),
                One("sign", "Signature", Tool::Place(Stock::Signature)),
                One("stamp", "Stamp", Tool::Place(Stock::Stamp)),
            ],
            vec![One("form", "Form field", Tool::Field)],
        ];
        // With the edges of the bar and the button for the list.
        let long = if upright { self.view.1 - 16.0 } else { self.view.0 };
        let mut room = long - 16.0 - 12.0 - SLOT - BETWEEN;
        let mut left = vec![];
        for group in &mut groups {
            let fits = if left.is_empty() { ((room / SLOT).max(0.0) as usize).min(group.len()) } else { 0 };
            left.extend(group.split_off(fits));
            room -= fits as f32 * SLOT + BETWEEN;
        }
        groups.retain(|g| !g.is_empty());
        (groups, left)
    }

    fn draw_slots(&mut self, t: Theme, cx: &mut Context<Self>) -> Div {
        const ALWAYS: [Slot; 5] = [
            Slot::Tool("header-footer", "Header and footer", Tool::Lines),
            Slot::Tool("watermark", "Watermark", Tool::Watermark),
            Slot::Tool("link", "Links", Tool::Link),
            Slot::Tool("redact", "Redact", Tool::Redact),
            Slot::Panel("certificate", "Sign with certificate...", Viewer::sign_with_certificate),
        ];
        let side = Settings::of(cx).tools_side;
        let upright = side != ToolsSide::Bottom;
        let (groups, left) = self.slots(upright);
        let now = self.markup.tool;
        let is_on = |slot: &Slot| match slot {
            Slot::Tool(_, _, tool) => now == Some(*tool),
            Slot::Pointer => now.is_none(),
            Slot::Panel(..) => false,
        };
        let act = |slot: Slot, this: &mut Self, window: &mut Window, cx: &mut Context<Self>| match slot {
            Slot::Tool(_, _, Tool::Place(stock)) => this.open_shelf(stock, window, cx),
            Slot::Tool(_, _, Tool::Lines) if this.markup.tool != Some(Tool::Lines) => this.open_header_footer(false, window, cx),
            Slot::Tool(_, _, Tool::Watermark) if this.markup.tool != Some(Tool::Watermark) => this.open_watermark(window, cx),
            Slot::Tool(_, _, tool) => this.pick(Some(tool), cx),
            Slot::Pointer => this.pick(None, cx),
            Slot::Panel(_, _, open) => open(this, window, cx),
        };
        let mut row = bar(t).when(upright, |d| d.flex_col());
        for group in groups {
            for slot in group {
                let (icon, tip) = slot.look();
                let look = if is_on(&slot) { Look::On } else { Look::Normal };
                row = row.child(icon_button(icon, tip, look, t).on_click(cx.listener(move |this, _, window, cx| act(slot, this, window, cx))));
            }
            let line = div().flex_none().bg(t.line);
            row = row.child(if upright { line.h(px(1.0)).w(px(20.0)).my_1() } else { line.w(px(1.0)).h(px(20.0)).mx_1() });
        }
        let open = self.markup.list == Some(List::More);
        let hidden_on = left.iter().chain(&ALWAYS).any(is_on);
        let button = crate::style::icon_button_for("more", "more-tools", if open { String::new() } else { "More tools".into() }, if open || hidden_on { Look::On } else { Look::Normal }, t)
            .on_hover(cx.listener(|this, over: &bool, _, _| this.markup.over_list = *over))
            .on_click(cx.listener(|this, _, _, cx| {
                this.markup.list = (this.markup.list != Some(List::More)).then_some(List::More);
                cx.notify();
            }));
        let list = open.then(|| {
            let line = (!left.is_empty()).then_some(left.len());
            let rows = left.iter().copied().chain(ALWAYS).enumerate().flat_map(|(i, slot)| {
                let (icon, name) = slot.look();
                let line = (Some(i) == line).then(|| div().h(px(1.0)).mx_2().my(px(4.0)).flex_none().bg(t.line).into_any_element());
                let row = div().id(("more", i)).h(px(28.0)).px_2().flex().items_center().gap_3().rounded(px(5.0));
                let row = row
                    .map(|d| if is_on(&slot) { d.bg(t.pressed) } else { d.hover(|s| s.bg(t.hover)) })
                    .child(svg().path(icon).size(px(18.0)).flex_none().text_color(t.text))
                    // The keys are for hints, and there is no room for them here.
                    .child(div().whitespace_nowrap().child(name.split(" (").next().unwrap_or(name)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.markup.list = None;
                        act(slot, this, window, cx);
                        cx.notify();
                    }));
                line.into_iter().chain([row.into_any_element()])
            });
            let rows: Vec<_> = rows.collect();
            let place = match side {
                ToolsSide::Bottom => div().absolute().right_0().bottom(px(38.0)),
                ToolsSide::Left => div().absolute().left(px(38.0)).bottom_0(),
                ToolsSide::Right => div().absolute().right(px(38.0)).bottom_0(),
            };
            place.child(deferred(self.list_panel_of(t, cx).min_w(px(190.0)).children(rows)))
        });
        row.child(div().relative().child(button).children(list))
    }

    /// Beside what is chosen: its comment, colours and other things to do with it.
    pub(super) fn card(&mut self, t: Theme, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let (rect, page, comment, a) = match self.markup.editing.clone() {
            Some(Editing::NewComment(page, (x, y))) => ([x, y, x + 20.0, y + 20.0], page, true, None),
            Some(Editing::Form(..)) => return self.no_card(),
            editing => {
                let Some((page, a)) = self.chosen() else { return self.no_card() };
                let shape = if self.can_turn(&a) { bounds(a.shape.corners()) } else { a.rect };
                (shape, page, matches!(editing, Some(Editing::Comment(..))), Some(a))
            }
        };
        if self.markup.is_dragging() && (self.is_changing() || self.markup.draft.is_some()) {
            return self.no_card();
        }
        let (from, to) = (self.on_view(page, (rect[0], rect[1])), self.on_view(page, (rect[2], rect[3])));
        if to.1 < 0.0 || from.1 > self.view.1 {
            return self.no_card();
        }
        if !comment && self.fits_tool() {
            return self.no_card();
        }
        let small = icon_button;
        // What has a bar of its own has a button for its comment there.
        let button = a.as_ref().filter(|_| !comment).and_then(|a| self.comment_button(page, a));
        let line = a.as_ref().filter(|_| button == Some(true)).and_then(|a| self.comment_line(page, a, t, cx));
        let locked = a.as_ref().is_some_and(|a| a.locked);
        let kind = a.as_ref().map(|a| a.kind);
        let bare = comment && matches!(kind, Some(Kind::Text | Kind::Drawing | Kind::Picture | Kind::Figure(_)));
        let palette = match kind {
            _ if bare => None,
            Some(Kind::Mark(Mark::Highlight) | Kind::Comment) => Some(LIGHT),
            Some(Kind::Mark(_) | Kind::Text | Kind::Drawing | Kind::Figure(_)) => Some(STRONG),
            _ => None,
        };
        let measure = match kind {
            _ if bare => None,
            Some(Kind::Text) if !locked => Some(Measure::Text),
            _ => None,
        };
        let is_cropped = kind == Some(Kind::Picture) && !bare;
        let figure = if let Some(Kind::Figure(figure)) = kind { Some(figure).filter(|_| !locked && !bare) } else { None };
        let has_faces = kind == Some(Kind::Text) && !locked && !bare;
        let is_drawn = kind == Some(Kind::Drawing) && !locked && !bare;
        let more = a.as_ref().filter(|_| comment).map_or(0.0, |a| self.more_height(page, a.id));
        let at = if comment {
            const WIDTH: f32 = COMMENT;
            // Beside it, or below if there is no room.
            let below = to.0 + 10.0 + WIDTH >= self.view.0 - SCROLLBAR;
            let left = if below { (self.view.0 - SCROLLBAR - WIDTH - 8.0).max(8.0) } else { to.0 + 10.0 };
            (left, if below { to.1 + 8.0 } else { from.1 }.clamp(8.0, (self.view.1 - 190.0 - more).max(8.0)))
        } else {
            let wide = 74.0
                + if palette.is_some() { 230.0 } else { 0.0 }
                + if measure.is_some() { 100.0 } else { 0.0 }
                + if figure.is_some() || is_drawn { 78.0 } else { 0.0 }
                + if figure.is_some_and(|f| !f.is_line()) { 90.0 } else { 0.0 }
                + if is_cropped { 32.0 } else { 0.0 }
                + if button.is_some() { 32.0 } else { 0.0 };
            let high = 42.0 + if has_faces { FACES } else { 0.0 } + if line.is_some() { 28.0 } else { 0.0 } + if figure.is_some_and(|f| !f.is_line()) { 32.0 } else { 0.0 };
            match &a {
                Some(a) => self.place_beside(page, a, (from, to), (wide, high)),
                None => (from.0, to.1 + 12.0),
            }
        };
        // Under the mouse it stays where it is, also when what it is for gets larger.
        let id = a.as_ref().filter(|_| self.markup.editing != Some(Editing::NewText(page))).map_or(usize::MAX, |a| a.id);
        let place = CardPlace { of: (page, id), at, scroll: self.scroll, zoom: self.zoom };
        let held = self.markup.over_card || self.markup.sizes.is_some_and(|s| s.1) || self.is_picking(true) || matches!(self.markup.list, Some(List::Line(_) | List::Corners));
        let at = match &self.markup.card {
            Some(old) if held && !comment && (old.of, old.scroll, old.zoom) == (place.of, place.scroll, place.zoom) => old.at,
            _ => {
                self.markup.card = Some(place);
                at
            }
        };
        // Which side has more room for a list or for the colours.
        let row_at = at.1 + if comment { 120.0 } else { 0.0 };
        let up = row_at > self.view.1 - row_at - 42.0;
        let room = if up { row_at } else { self.view.1 - row_at - 42.0 } - 16.0;
        let now = if figure.is_none() { self.color_now(true) } else { None };
        let colors = palette.zip(a.as_ref()).filter(|_| !locked && figure.is_none()).map(|(all, a)| self.colors(all, now.or(Some(a.color)), true, Opens::of(up), t, cx));
        let pen = is_drawn.then(|| self.size_control(Measure::Pen, true, (Opens::of(up), room), t, cx));
        let size = measure.map(|what| self.size_control(what, true, (Opens::of(up), room), t, cx));
        let stack = (!locked && !comment).then(|| self.stack_control(Opens::of(up), t, cx));
        let crop = is_cropped.then(|| {
            let look = if self.markup.cropping { Look::On } else { Look::Normal };
            small("crop", "Crop", look, t).on_click(cx.listener(|this, _, _, cx| {
                this.markup.cropping = !this.markup.cropping;
                cx.notify();
            }))
        });
        let tail = div().flex().flex_none().items_center().gap(px(2.0));
        let tail = tail
            .when_some(a.clone().zip(button), |d, (a, _)| {
                d.child(small("comment", "Comment", Look::Normal, t).on_click(cx.listener(move |this, _, window, cx| {
                    this.open_comment(page, &a, window, cx);
                })))
            })
            .children(stack)
            .when_some(a.as_ref().filter(|a| !a.locked && a.kind == Kind::Drawing && a.strokes.len() > 1).map(|a| a.id), |d, id| {
                d.child(small("unjoin", "Split into strokes", Look::Normal, t).on_click(cx.listener(move |this, _, _, cx| this.split_drawing(page, id, cx))))
            })
            .when_some(a.as_ref().filter(|a| !a.locked && !matches!(a.kind, Kind::Comment | Kind::Mark(_))).map(|a| a.id), |d, id| {
                d.child(small("header-footer", "Repeat on all pages...", Look::Normal, t).on_click(cx.listener(move |this, _, window, cx| {
                    this.repeat_things(page, &[id], window, cx);
                })))
            })
            .when(a.is_some(), |d| {
                d.child(small("delete", "Delete (Del)", Look::Normal, t).on_click(cx.listener(|this, _, window, cx| {
                    this.delete_chosen(window, cx);
                })))
            });
        let row = if let Some(figure) = figure {
            self.figure_rows(figure, true, (Opens::of(up), room), tail, t, cx)
        } else {
            let row = div().flex().flex_wrap().items_center().gap(px(2.0));
            row.when(!locked, |d| d.children(colors).children(size).children(pen).children(crop).child(div().flex_1()).child(tail))
        };
        let faces = has_faces.then(|| self.face_control(true, Opens::Up, t, cx));

        let fixed = a.as_ref().filter(|a| a.fixed_text || a.kind == Kind::Text).map(|a| a.text.clone());
        let is_fixed = fixed.is_some();
        let head = a.as_ref().filter(|_| comment).and_then(|a| self.comment_head(page, a, t, cx));
        let answers = a.as_ref().filter(|_| comment).and_then(|a| self.draw_answers(page, a, t, cx));
        let card = div()
            .id("card")
            .absolute()
            .max_w(px((self.view.0 - SCROLLBAR - 16.0).max(200.0)))
            .left(px(at.0))
            .top(px(at.1))
            .on_hover(cx.listener(|this, over: &bool, _, _| this.markup.over_card = *over))
            .p(px(if comment { 8.0 } else { 4.0 }))
            .flex()
            .flex_col()
            .gap_1()
            .rounded(px(10.0))
            .bg(t.panel)
            .border_1()
            .border_color(t.line)
            .shadow_lg()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        Some(if comment {
            card.w(px(COMMENT))
                .children(head)
                .child(
                    div()
                        .id("comment")
                        .min_h(px(68.0))
                        .max_h(px(220.0))
                        .overflow_y_scroll()
                        .px_2()
                        .py_1()
                        .rounded(px(5.0))
                        .border_1()
                        .border_color(t.line)
                        .when(!is_fixed, |d| d.bg(t.field).cursor(CursorStyle::IBeam).child(self.markup.field.clone()))
                        .children(fixed)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if !is_fixed && !this.markup.field.read(cx).is_focused(window) {
                                this.markup.field.focus_handle(cx).focus(window, cx);
                            }
                        })),
                )
                .children(answers)
                // What there is besides that is for the thing that it is on, and deleting would take all of that.
                .when(!bare, |d| d.child(row))
        } else {
            card.children(faces).child(row).children(line)
        })
    }

    /// There is no bar, so the mouse is not on it either.
    fn no_card(&mut self) -> Option<Stateful<Div>> {
        self.markup.over_card = false;
        self.markup.card = None;
        None
    }
}

/// A line through a line of text, this far from its top to its bottom, as the PDF library draws it. `turn` is which way the text runs.
fn line_across([tl, tr, bl, br]: [Spot; 4], at: f32) -> [Spot; 4] {
    let high = (bl.0 - tl.0).hypot(bl.1 - tl.1).max(0.01);
    let half = (high / 14.0).max(0.5) / 2.0 / high;
    let down = |t: Spot, b: Spot, by: f32| (t.0 + (b.0 - t.0) * by, t.1 + (b.1 - t.1) * by);
    [down(tl, bl, at - half), down(tr, br, at - half), down(tl, bl, at + half), down(tr, br, at + half)]
}

/// The point closest to one, straight or diagonally from another.
fn straight(from: Spot, to: Spot) -> Spot {
    let (x, y) = (to.0 - from.0, to.1 - from.1);
    let angle = (y.atan2(x) / std::f32::consts::FRAC_PI_4).round() * std::f32::consts::FRAC_PI_4;
    let (sin, cos) = angle.sin_cos();
    let along = x * cos + y * sin;
    (from.0 + along * cos, from.1 + along * sin)
}

/// A thin line around something.
pub(super) fn line_box([l, t, r, b]: [f32; 4], color: Hsla) -> AnyElement {
    lines(move |at| vec![[(l, t), (r, t), (r, b), (l, b), (l, t)].map(at).to_vec()], 1.5, color)
}

/// The line around a figure, for while it is being dragged out.
fn outline(figure: Figure, [l, t, r, b]: [f32; 4], round: f32) -> Vec<Spot> {
    let (rx, ry) = match figure {
        Figure::Oval => ((r - l) / 2.0, (b - t) / 2.0),
        _ => [round.min((r - l) / 2.0).min((b - t) / 2.0); 2].into(),
    };
    if figure == Figure::Triangle {
        return vec![((l + r) / 2.0, t), (r, b), (l, b), ((l + r) / 2.0, t)];
    }
    let corners = [(r - rx, t + ry, -90.0_f32), (r - rx, b - ry, 0.0), (l + rx, b - ry, 90.0), (l + rx, t + ry, 180.0)];
    let mut out: Vec<Spot> = corners
        .into_iter()
        .flat_map(|(x, y, from)| {
            (0..=12).map(move |i| {
                let (sin, cos) = (from + i as f32 * 7.5).to_radians().sin_cos();
                (x + rx * cos, y + ry * sin)
            })
        })
        .collect();
    out.extend(out.first().copied());
    out
}

/// A line between things in a bar.
pub(super) fn between(t: Theme) -> Div {
    div().flex_none().w(px(1.0)).h(px(18.0)).mx(px(3.0)).bg(t.line)
}

/// A font that systems have which looks like one of those that are part of every PDF viewer.
fn system_font(family: Family) -> &'static str {
    let names = match () {
        _ if cfg!(windows) => ["Arial", "Times New Roman", "Courier New"],
        _ if cfg!(target_os = "macos") => ["Helvetica", "Times", "Courier"],
        _ => ["Liberation Sans", "Liberation Serif", "Liberation Mono"],
    };
    names[match family { Family::Sans => 0, Family::Serif => 1, Family::Mono => 2 }]
}

/// The same between the parts of an upright bar.
pub(super) fn across(t: Theme) -> Div {
    div().flex_none().h(px(1.0)).w(px(20.0)).my(px(3.0)).bg(t.line)
}

/// What something is turned by, with its middle at a point.
pub(super) fn turning_knob((x, y): Spot, t: Theme) -> Div {
    let side = 2.0 * REACH;
    let knob = div().absolute().left(px(x - REACH)).top(px(y - REACH)).size(px(side)).flex().items_center().justify_center().rounded_full();
    knob.bg(white()).border(px(1.5)).border_color(t.accent).child(svg().path("turn").size(px(12.0)).text_color(t.accent))
}

/// What tools and their options are on.
pub(super) fn bar(t: Theme) -> Div {
    let bar = div().p(px(5.0)).flex().items_center().gap(px(2.0)).rounded(px(10.0));
    bar.bg(t.panel).border_1().border_color(t.line).shadow_lg().occlude()
}

/// The angle at which the knob above something is at a point. It snaps to quarter turns.
pub(super) fn turned_to(shape: &Shape, p: Spot) -> f32 {
    let angle = (p.1 - shape.center.1).atan2(p.0 - shape.center.0).to_degrees() + 90.0;
    let straight = (angle / 90.0).round() * 90.0;
    if (angle - straight).abs() < 4.0 { straight } else { angle }.rem_euclid(360.0)
}

fn draw_strokes(strokes: Vec<Vec<Spot>>, look: Ink, zoom: f32) -> AnyElement {
    let points = move |at: &dyn Fn(Spot) -> Point<Pixels>| {
        strokes.iter().map(|s| s.iter().map(|p| at((p.0 * zoom, p.1 * zoom))).collect()).collect()
    };
    lines(points, look.width * zoom, look.shown())
}

fn bounds(points: [Spot; 4]) -> [f32; 4] {
    points.iter().fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |r, p| [r[0].min(p.0), r[1].min(p.1), r[2].max(p.0), r[3].max(p.1)])
}

/// Lines over a page, given where its points are in the window.
pub(super) fn lines(points: impl FnOnce(&dyn Fn(Spot) -> Point<Pixels>) -> Vec<Vec<Point<Pixels>>> + 'static, width: f32, color: Hsla) -> AnyElement {
    canvas(
        |_, _, _| (),
        move |area, _, window, _| {
            for line in points(&|p| area.origin + point(px(p.0), px(p.1))) {
                // Round as in the document. Otherwise sharp turns of a thick line stick out far.
                let round = StrokeOptions { line_width: width.max(0.5), line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() };
                let mut path = PathBuilder::stroke(px(1.0)).with_style(PathStyle::Stroke(round));
                let Some(first) = line.first() else { continue };
                path.move_to(*first);
                if line.len() == 1 {
                    path.line_to(*first + point(px(0.5), px(0.0)));
                }
                line[1..].iter().for_each(|p| path.line_to(*p));
                if let Ok(path) = path.build() {
                    window.paint_path(path, color);
                }
            }
        },
    )
    .absolute()
    .size_full()
    .into_any_element()
}

/// Moves one side or corner to a point, with the opposite one staying where it is.
pub(super) fn resize(shape: &Shape, (sx, sy): Spot, to: Spot, keep_ratio: bool, least: f32) -> Shape {
    let (w, h) = shape.size;
    let p = shape.to_local(to);
    let fixed = (-sx * w / 2.0, -sy * h / 2.0);
    let mut new = (if sx == 0.0 { w } else { (p.0 - fixed.0) * sx }, if sy == 0.0 { h } else { (p.1 - fixed.1) * sy });
    if keep_ratio {
        // How far along the line from the fixed corner. The longer side has a least size.
        let line = (sx * w, sy * h);
        let along = (p.0 - fixed.0) * line.0 + (p.1 - fixed.1) * line.1;
        let scale = (along / (line.0 * line.0 + line.1 * line.1)).max((least / w.max(h)).min(1.0));
        new = (w * scale, h * scale);
    } else {
        new = (new.0.max(least), new.1.max(least));
    }
    let center = shape.to_page((fixed.0 + sx * new.0 / 2.0, fixed.1 + sy * new.1 / 2.0));
    Shape { center, size: new, ..*shape }
}

/// Moves one side or corner to a point, hiding or showing more of the picture.
fn crop(shape: &Shape, (sx, sy): Spot, to: Spot) -> Shape {
    let [l, t, r, b] = shape.crop;
    let full = (shape.size.0 / (r - l), shape.size.1 / (b - t));
    let p = shape.to_local(to);
    // As fractions of the whole picture.
    let at = (l + (p.0 + shape.size.0 / 2.0) / full.0, t + (p.1 + shape.size.1 / 2.0) / full.1);
    const LEAST: f32 = 0.03;
    let new = [
        if sx < 0.0 { at.0.clamp(0.0, (r - LEAST).max(0.0)) } else { l },
        if sy < 0.0 { at.1.clamp(0.0, (b - LEAST).max(0.0)) } else { t },
        if sx > 0.0 { at.0.clamp((l + LEAST).min(1.0), 1.0) } else { r },
        if sy > 0.0 { at.1.clamp((t + LEAST).min(1.0), 1.0) } else { b },
    ];
    // The picture itself does not move.
    let middle = |a: f32, b: f32, old: (f32, f32), full: f32| ((a + b) - (old.0 + old.1)) / 2.0 * full;
    let center = shape.to_page((middle(new[0], new[2], (l, r), full.0), middle(new[1], new[3], (t, b), full.1)));
    Shape { center, size: ((new[2] - new[0]) * full.0, (new[3] - new[1]) * full.1), crop: new, ..*shape }
}

/// Areas with four corners over a page.
pub(super) fn areas(corners: Vec<[Spot; 4]>, color: Hsla) -> AnyElement {
    canvas(
        |_, _, _| (),
        move |area, _, window, _| {
            for corners in corners {
                let [a, b, c, d] = corners.map(|p| area.origin + point(px(p.0), px(p.1)));
                let mut path = PathBuilder::fill();
                path.move_to(a);
                [b, c, d].into_iter().for_each(|p| path.line_to(p));
                path.close();
                if let Ok(path) = path.build() {
                    window.paint_path(path, color);
                }
            }
        },
    )
    .absolute()
    .size_full()
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{Shape, Spot, crop, resize};

    fn close(a: Spot, b: Spot) -> bool {
        (a.0 - b.0).abs() < 0.01 && (a.1 - b.1).abs() < 0.01
    }

    #[test]
    fn resizing_keeps_the_opposite_corner() {
        let shape = Shape { angle: 30.0, ..Shape::new([100.0, 100.0, 200.0, 150.0]) };
        let new = resize(&shape, (1.0, 1.0), shape.to_page((100.0, 50.0)), true, 5.0);
        assert!(close(new.corners()[0], shape.corners()[0]));
        assert!(close(new.size, (150.0, 75.0)), "{:?}", new.size);
        // Not inside out.
        let new = resize(&shape, (1.0, 1.0), (0.0, 0.0), true, 5.0);
        assert!(close(new.size, (5.0, 2.5)), "{:?}", new.size);
        // Thin things do not jump.
        let shape = Shape::new([0.0, 0.0, 200.0, 2.0]);
        let new = resize(&shape, (1.0, 1.0), (200.0, 6.0), true, 8.0);
        assert!((new.size.0 - 200.0).abs() < 1.0, "{:?}", new.size);
        let new = resize(&shape, (1.0, 1.0), (100.0, 1.0), true, 8.0);
        assert!(close(new.size, (100.0, 1.0)), "{:?}", new.size);
    }

    #[test]
    fn cropping_does_not_move_the_picture() {
        let shape = Shape { angle: 90.0, ..Shape::new([0.0, 0.0, 200.0, 100.0]) };
        let left = crop(&shape, (-1.0, 0.0), shape.to_page((-50.0, 0.0)));
        assert!(close(left.size, (150.0, 100.0)) && (left.crop[0] - 0.25).abs() < 1e-3);
        assert!(close(left.corners()[2], shape.corners()[2]));
        let back = crop(&left, (-1.0, 0.0), shape.to_page((-500.0, 0.0)));
        assert!(close(back.size, shape.size) && close(back.center, shape.center));
    }
}
