//! Marking up pages: the tools, and choosing, moving, resizing, turning and cropping what is on a page.
use super::*;
use std::time::Duration;
use pdfrond_pdf::{Annotation, Change, Kind, LINE, Mark, New, PADDING, Picture, Rgb, Shape};

/// Colours to choose from, in the order of the rainbow. As many of each kind, so that the bar keeps its width.
type Palette = [Rgb; 7];
/// For highlights and comments, over text: pink, orange, yellow, green, turquoise, blue and purple.
const LIGHT: Palette =
    [[255, 176, 200], [255, 192, 120], [255, 214, 10], [155, 226, 138], [140, 226, 216], [156, 208, 255], [208, 184, 255]];
/// For text and lines: black, red, orange, yellow, green, blue and purple.
const STRONG: Palette =
    [[26, 26, 26], [211, 48, 47], [232, 116, 20], [240, 190, 0], [46, 125, 79], [31, 95, 191], [122, 63, 160]];
/// Looks like the Helvetica that text boxes are saved with, and has the same widths.
const TEXT_FONT: &str = if cfg!(target_os = "macos") {
    "Helvetica"
} else if cfg!(target_os = "windows") {
    "Arial"
} else {
    "Liberation Sans"
};
/// How close the mouse has to be to a handle, and how far the one for turning is from the frame, in window pixels.
const REACH: f32 = 9.0;
const KNOB: f32 = 24.0;
/// Strokes this soon after each other are one drawing.
const PAUSE: Duration = Duration::from_millis(1200);

pub(super) type Spot = (f32, f32);

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Tool {
    Mark(Mark),
    Comment,
    Text,
    Draw,
    /// Moving what is part of the page.
    Arrange,
    /// Dragging the place of a certificate signature.
    Certify,
}

/// What the mouse is doing while its button is down.
enum Action {
    /// From this point.
    Move(Spot, Annotation),
    /// Which sides are held: -1 for left or top, 1 for right or bottom, 0 for neither.
    Resize(Spot, Annotation),
    Turn(Annotation),
    Draw,
    /// Selecting text to mark.
    Mark(Mark),
    /// Dragging out a new text box.
    Text(usize, Spot),
}

#[derive(Clone, PartialEq)]
enum Editing {
    /// What a field of a form says.
    Form(usize, usize),
    NewText(usize, Shape),
    Text(usize, usize),
    NewComment(usize, Spot),
    Comment(usize, usize),
}

/// How text that is typed on a page looks, in points from the top left of the page.
struct TextLook {
    at: Spot,
    wide: f32,
    /// Only for fields of forms. Text boxes grow.
    high: Option<f32>,
    size: f32,
    ink: Rgb,
    multiline: bool,
    align: f32,
}

/// What was just added to a page, which does not show it yet.
enum Kept {
    Strokes(Vec<Vec<Spot>>, f32, Rgb),
    Text(TextLook, String),
}

/// Text that was being typed when the document was saved.
pub(super) struct Typing {
    editing: Editing,
    text: String,
    selection: std::ops::Range<usize>,
}

pub(super) struct Markup {
    /// Whether the tools are shown.
    pub(super) open: bool,
    pub(super) tool: Option<Tool>,
    light: Rgb,
    strong: Rgb,
    /// Whether the last tool was one with light colours.
    lately_light: bool,
    pub(super) picker: Option<super::color::Picker>,
    text_size: f32,
    pen: f32,
    /// Page and id.
    chosen: Option<(usize, usize)>,
    cropping: bool,
    action: Option<Action>,
    /// A drawing not yet added to its page, and how many times it changed.
    strokes: Option<(usize, Vec<Vec<Spot>>, u64)>,
    field: Entity<Field>,
    /// With the page, the number of the edit, and the frames since the page shows it.
    kept: Vec<(usize, u64, u8, Kept)>,
    editing: Option<Editing>,
    /// The text in the field when editing started.
    was: String,
    /// The version that a double click with a marking tool made. A third click marks the line instead.
    marked_word: Option<Arc<Document>>,
    clicks: usize,
    known: HashMap<usize, Arc<Vec<Annotation>>>,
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
            open: false,
            tool: None,
            light: LIGHT[2],
            strong: STRONG[1],
            lately_light: true,
            picker: None,
            text_size: 12.0,
            pen: 2.0,
            chosen: None,
            cropping: false,
            action: None,
            strokes: None,
            field,
            kept: vec![],
            editing: None,
            was: String::new(),
            marked_word: None,
            clicks: 0,
            known: HashMap::new(),
        }
    }

    pub(super) fn tool(&self) -> Option<Tool> {
        self.tool
    }

    pub(super) fn set_tool(&mut self, tool: Tool) {
        self.tool = Some(tool);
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
    }

    fn color(&self, tool: Tool) -> Rgb {
        if Self::is_light(tool) { self.light } else { self.strong }
    }

    fn is_light(tool: Tool) -> bool {
        matches!(tool, Tool::Mark(Mark::Highlight) | Tool::Comment)
    }

    /// Whether the bar has the light colours: those of what is being made, or else of the last tool.
    fn shows_light(&self) -> bool {
        match (&self.editing, self.tool) {
            (Some(Editing::NewText(..) | Editing::Text(..)), _) => false,
            (Some(Editing::NewComment(..)), _) => true,
            (_, Some(tool)) => Self::is_light(tool),
            _ => self.lately_light,
        }
    }
}

pub(super) fn color(c: Rgb) -> Hsla {
    rgb((c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32).into()
}

/// What an error means for the user.
fn failed(e: pdfrond_pdf::Error) -> String {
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

impl Viewer {
    pub(super) fn reset_markup(&mut self, cx: &mut Context<Self>) {
        let old = std::mem::replace(&mut self.markup, Markup::new(cx));
        self.markup = Markup {
            known: HashMap::new(),
            chosen: None,
            cropping: false,
            action: None,
            strokes: None,
            kept: vec![],
            editing: None,
            marked_word: None,
            picker: None,
            ..old
        };
    }

    fn annotations(&mut self, page: usize) -> Arc<Vec<Annotation>> {
        let Some(document) = &self.document else { return Default::default() };
        self.markup.known.entry(page).or_insert_with(|| document.annotations(page).into()).clone()
    }

    fn annotation(&mut self, (page, id): (usize, usize)) -> Option<Annotation> {
        self.annotations(page).iter().find(|a| a.id == id).cloned()
    }

    fn chosen(&mut self) -> Option<(usize, Annotation)> {
        let place = self.markup.chosen?;
        Some((place.0, self.annotation(place)?))
    }

    fn change(&mut self, page: usize, id: usize, change: Change, cx: &mut Context<Self>) {
        let Some(document) = &self.document else { return };
        match document.change_annotation(page, id, change) {
            Ok(new) => self.edit(new, cx),
            Err(e) => self.say(failed(e), cx),
        }
    }

    fn add(&mut self, page: usize, new: New, cx: &mut Context<Self>) -> Option<usize> {
        match self.document.as_ref()?.annotate(page, new) {
            Ok((document, id)) => {
                self.edit(document, cx);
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
            cx.notify();
        }
    }

    pub(super) fn pick(&mut self, tool: Option<Tool>, cx: &mut Context<Self>) {
        if self.document.is_none() {
            return;
        }
        self.finish_markup(cx);
        if let Some(tool) = tool {
            self.markup.lately_light = Markup::is_light(tool);
        }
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
        let color = self.markup.color(Tool::Mark(mark));
        let mut new: Option<Document> = None;
        // One for each page, but a single step to undo.
        for page in from.0..=to.0 {
            let text = self.texts.get(&page).cloned().unwrap_or_else(|| document.page_text(page).into());
            let parts = text.rects(self.selected_on(page, text.len()));
            if parts.is_empty() {
                continue;
            }
            let last = new.as_ref().unwrap_or(&document);
            match last.annotate(page, New::Mark { mark, parts: &parts, turn: text.turn(), color }) {
                Ok((marked, _)) => new = Some(marked),
                Err(e) => return self.say(failed(e), cx),
            }
        }
        if let Some(new) = new {
            self.edit(new, cx);
        }
        self.selection = None;
        cx.notify();
    }

    /// Adds what is being typed or drawn to the page, and lets go of everything.
    pub(super) fn finish_markup(&mut self, cx: &mut Context<Self>) {
        self.complete_markup(cx);
        self.markup.chosen = None;
        self.markup.cropping = false;
        self.markup.picker = None;
        self.form_menu = None;
    }

    /// Puts what is being typed, drawn or moved in the document. What is chosen stays chosen.
    pub(super) fn complete_markup(&mut self, cx: &mut Context<Self>) {
        self.markup.action = None;
        self.finish_strokes(cx);
        self.finish_editing(cx);
        self.settle(cx);
    }

    /// Whether something is being typed or drawn that is not in the document yet.
    pub(super) fn has_unfinished(&self, cx: &App) -> bool {
        self.markup.strokes.is_some()
            || self.markup.editing.is_some() && self.markup.field.read(cx).text().trim_end() != self.markup.was.trim_end()
    }

    /// Like `complete_markup`, and returns how to go on typing afterwards.
    pub(super) fn pause_typing(&mut self, cx: &mut Context<Self>) -> Option<Typing> {
        let field = self.markup.field.read(cx);
        let (text, selection) = (field.text().to_string(), field.selection());
        let before = self.markup.editing.clone();
        self.markup.action = None;
        self.finish_strokes(cx);
        let written = self.finish_editing(cx);
        self.settle(cx);
        // Nothing typed yet is nowhere in the document, so there it goes on as it was.
        let editing = match before? {
            new @ (Editing::NewText(..) | Editing::NewComment(..)) if text.trim().is_empty() => new,
            _ => written?,
        };
        Some(Typing { editing, text, selection })
    }

    pub(super) fn resume_typing(&mut self, typing: Option<Typing>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Typing { editing, text, selection }) = typing else { return };
        if let Editing::Form(page, id) = editing {
            let Some(field) = self.form_field(page, id) else { return };
            self.type_in(page, &field, window, cx);
        } else if let Editing::Text(page, id) | Editing::Comment(page, id) = editing {
            let Some(a) = self.annotation((page, id)) else { return };
            self.markup.chosen = Some((page, id));
            if a.kind == Kind::Text { self.edit_text(page, &a, window, cx) } else { self.start_comment(page, &a, window, cx) }
        } else {
            self.start_editing(editing, String::new(), window, cx);
        }
        self.markup.field.update(cx, |f, cx| {
            f.set_text(text, cx);
            f.select(selection, cx);
        });
    }

    /// Gives the focus back to the pages when nothing is being typed.
    pub(super) fn leave_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.markup.editing.is_none() && self.markup.field.read(cx).is_focused(window) {
            self.focus.focus(window, cx);
        }
    }

    /// The Escape key. Whether there was something to leave.
    pub(super) fn leave_markup(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.form_menu.take().is_some() || self.close_page_menu() {
            cx.notify();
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
        let m = &mut self.markup;
        if m.picker.is_some() {
            m.picker = None;
        } else if m.action.is_some() {
            m.action = None;
            self.drag = None;
            self.abandon(cx);
        } else if m.editing.is_some() || m.strokes.is_some() {
            self.finish_strokes(cx);
            self.finish_editing(cx);
        } else if m.cropping {
            m.cropping = false;
        } else if m.chosen.is_some() {
            m.chosen = None;
        } else if m.tool.is_some() {
            m.tool = None;
        } else {
            return false;
        }
        self.focus.focus(window, cx);
        cx.notify();
        true
    }

    pub(super) fn remove_chosen(&mut self, cx: &mut Context<Self>) {
        if self.arrange_remove(cx) {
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
        self.abandon(cx);
        self.markup.chosen = None;
        self.markup.cropping = false;
        let Some(document) = &self.document else { return };
        match document.remove_annotation(page, a.id) {
            Ok(new) => self.edit(new, cx),
            Err(e) => self.say(failed(e), cx),
        }
    }

    // Typing

    fn start_editing(&mut self, editing: Editing, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.markup.editing = Some(editing);
        self.markup.was = text.clone();
        self.markup.field.update(cx, |f, cx| {
            (f.multiline, f.masked) = (true, false);
            (f.longest, f.tallest, f.align) = (None, None, 0.0);
            f.set_text("", cx);
            f.take_focus(window, cx);
            f.set_text(text, cx);
        });
        cx.notify();
    }

    /// Starts typing in a field of a form.
    pub(super) fn type_in(&mut self, page: usize, field: &pdfrond_pdf::FormField, window: &mut Window, cx: &mut Context<Self>) {
        self.start_editing(Editing::Form(page, field.id), field.text.clone(), window, cx);
        let (multiline, masked) = match field.input {
            pdfrond_pdf::Input::Text { multiline, password, .. } => (multiline, password),
            _ => (false, false),
        };
        let longest = match field.input {
            pdfrond_pdf::Input::Text { max, .. } => max,
            _ => None,
        };
        let align = field.align;
        self.markup.field.update(cx, |f, _| {
            (f.multiline, f.masked) = (multiline, masked);
            (f.longest, f.align) = (longest, align);
        });
    }

    fn edit_text(&mut self, page: usize, a: &Annotation, window: &mut Window, cx: &mut Context<Self>) {
        // Out of sight while its text is in the field.
        if let Some(document) = &self.document
            && let Ok(hidden) = document.change_annotation(page, a.id, Change::Text(""))
        {
            self.preview(hidden, cx);
        }
        self.start_editing(Editing::Text(page, a.id), a.text.clone(), window, cx);
    }

    /// Returns what the text belongs to now, if it is still there.
    fn finish_editing(&mut self, cx: &mut Context<Self>) -> Option<Editing> {
        let look = self.typing_look();
        let field = self.markup.field.read(cx);
        let shown = if field.masked { "*".repeat(field.text().chars().count()) } else { field.text().to_string() };
        let result = self.write_typed(cx);
        if let Some((page, look)) = look.filter(|_| !shown.trim().is_empty() && result.is_some()) {
            self.keep_until_drawn(page, Kept::Text(look, shown));
        }
        result
    }

    fn write_typed(&mut self, cx: &mut Context<Self>) -> Option<Editing> {
        let editing = self.markup.editing.take()?;
        let text = self.markup.field.read(cx).text().to_string();
        let blank = text.trim().is_empty();
        cx.notify();
        match editing {
            Editing::Form(page, id) => {
                if text != self.markup.was {
                    self.fill(page, id, pdfrond_pdf::Fill::Text(&text), cx);
                }
                Some(editing)
            }
            Editing::NewText(page, shape) if !blank => {
                let (size, color) = (self.markup.text_size, self.markup.strong);
                let id = self.add(page, New::Text { shape, text: &text, size, color }, cx);
                self.markup.chosen = id.map(|id| (page, id));
                Some(Editing::Text(page, id?))
            }
            Editing::NewComment(page, at) if !blank => {
                let color = self.markup.light;
                let id = self.add(page, New::Comment { at, text: text.trim_end(), color }, cx)?;
                Some(Editing::Comment(page, id))
            }
            Editing::Text(page, id) => {
                self.abandon(cx);
                let old = self.annotation((page, id))?;
                if blank {
                    self.markup.chosen = Some((page, id));
                    self.remove_chosen(cx);
                    return None;
                } else if old.text != text {
                    self.change(page, id, Change::Text(&text), cx);
                }
                Some(editing)
            }
            Editing::Comment(page, id) => {
                let text = text.trim_end();
                if self.annotation((page, id)).is_some_and(|old| old.text.trim_end() != text) {
                    self.change(page, id, Change::Text(text), cx);
                }
                Some(editing)
            }
            _ => None,
        }
    }

    pub(super) fn markup_event(&mut self, _: &Entity<Field>, event: &FieldEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            FieldEvent::Changed => cx.notify(),
            FieldEvent::Tab { back } => {
                if let Some(Editing::Form(page, id)) = self.markup.editing {
                    self.finish_editing(cx);
                    self.form_menu = None;
                    self.next_field(page, id, *back, window, cx);
                }
            }
            FieldEvent::Enter { .. } | FieldEvent::Escape => {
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

    fn finish_strokes(&mut self, cx: &mut Context<Self>) {
        if let Some((page, strokes, _)) = self.markup.strokes.take() {
            let (width, color) = (self.markup.pen, self.markup.strong);
            if self.add(page, New::Drawing { strokes: &strokes, width, color }, cx).is_some() {
                self.keep_until_drawn(page, Kept::Strokes(strokes, width, color));
            }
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
        self.markup.chosen = self.add(page, new, cx).map(|id| (page, id));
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
            let picture = cx
                .background_executor()
                .spawn(async move {
                    item.entries().iter().find_map(|entry| match entry {
                        ClipboardEntry::Image(image) => read_picture(&image.bytes),
                        #[cfg(not(target_family = "wasm"))]
                        ClipboardEntry::ExternalPaths(paths) => read_picture(&std::fs::read(paths.paths().first()?).ok()?),
                        _ => None,
                    })
                })
                .await;
            let _ = this.update(cx, |this, cx| match picture {
                Some(picture) => this.place_picture(&picture, cx),
                None => this.say("No picture to paste", cx),
            });
        })
        .detach();
    }

    pub(super) fn insert_picture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = platform::choose(platform::Files::Pictures, window, cx);
        cx.spawn(async move |this, cx| {
            let chosen = match chosen.await {
                Ok(Some(file)) => file,
                Ok(None) => return,
                Err(e) => return drop(this.update(cx, |this, cx| this.say(e, cx))),
            };
            let picture = cx.background_executor().spawn(async move { read_picture(&chosen.data).ok_or(chosen.name) }).await;
            let _ = this.update(cx, |this, cx| match picture {
                Ok(picture) => this.place_picture(&picture, cx),
                Err(name) => this.say(format!("Can't read {name}"), cx),
            });
        })
        .detach();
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
            Kind::Picture | Kind::Drawing => &CORNERS,
            Kind::Text => &[(-1.0, 0.0), (1.0, 0.0)],
            _ => &[],
        }
    }

    fn can_turn(&self, a: &Annotation) -> bool {
        matches!(a.kind, Kind::Picture | Kind::Text) && !a.locked && !self.markup.cropping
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

    /// Whether the press was for marking up rather than for selecting text or following links.
    pub(super) fn markup_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let (page, x, y) = self.point_on_page(e.position);
        let at = self.local(e.position);
        let near = |p: Spot| (p.0 - at.0).hypot(p.1 - at.1) <= REACH;

        // The handles of what is chosen come first.
        if self.markup.editing.is_none()
            && let Some((on, a)) = self.chosen()
        {
            let action = if self.can_turn(&a) && near(self.on_view(on, self.knob_place(&a))) {
                Some(Action::Turn(a))
            } else {
                let held = self.handles(&a).iter().find(|side| near(self.on_view(on, Self::handle_place(&a, **side))));
                held.map(|side| Action::Resize(*side, a))
            };
            if action.is_some() {
                self.markup.action = action;
                self.drag = Some(Drag::Markup);
                return true;
            }
        }
        self.form_menu = None;
        let was_editing = self.markup.editing.is_some();
        if self.markup.tool != Some(Tool::Draw) || self.markup.strokes.as_ref().is_some_and(|(on, ..)| *on != page) {
            let (tool, cropping, chosen) = (self.markup.tool, self.markup.cropping, self.markup.chosen);
            self.finish_markup(cx);
            self.markup.tool = tool;
            (self.markup.cropping, self.markup.chosen) = (cropping, chosen);
        }

        let (w, h) = self.sizes[page];
        let inside = (0.0..=w).contains(&x) && (0.0..=h).contains(&y);
        match self.markup.tool {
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
            Some(Tool::Comment) if inside => {
                // The tip of the bubble goes to the mouse.
                let at = ((x - 5.0).clamp(0.0, (w - 20.0).max(0.0)), (y - 18.0).clamp(0.0, (h - 20.0).max(0.0)));
                self.markup.tool = None;
                self.markup.chosen = None;
                self.start_editing(Editing::NewComment(page, at), String::new(), window, cx);
                return true;
            }
            Some(Tool::Text) if inside => {
                self.markup.chosen = None;
                self.markup.action = Some(Action::Text(page, (x, y)));
                self.drag = Some(Drag::Markup);
                return true;
            }
            Some(Tool::Certify) => {
                if inside {
                    self.certify_down(page, (x, y), cx);
                }
                return true;
            }
            Some(Tool::Arrange) => {
                self.markup.chosen = None;
                self.arrange_down(page, (x, y), e.click_count, cx);
                return true;
            }
            Some(Tool::Draw) if inside => {
                let strokes = self.markup.strokes.get_or_insert_with(|| (page, vec![], 0));
                strokes.1.push(vec![(x, y)]);
                strokes.2 += 1;
                self.markup.action = Some(Action::Draw);
                self.drag = Some(Drag::Markup);
                cx.notify();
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

        // The lines of a drawing are thin, but once it is chosen it can be held anywhere in its frame.
        let framed = self.chosen().filter(|(on, a)| {
            *on == page && a.kind == Kind::Drawing && (a.rect[0]..=a.rect[2]).contains(&x) && (a.rect[1]..=a.rect[3]).contains(&y)
        });
        let found = framed.map(|(_, a)| a).or_else(|| self.annotations(page).iter().rev().find(|a| a.contains((x, y))).cloned());
        let old = self.markup.chosen;
        self.markup.chosen = found.as_ref().map(|a| (page, a.id));
        if self.markup.chosen != old {
            self.markup.cropping = false;
        }
        // Finishing with a click beside it is not also a click on what is there.
        let Some(a) = found else { return was_editing };
        if a.kind == Kind::Text && e.click_count == 2 && !a.locked {
            self.edit_text(page, &a, window, cx);
            return true;
        }
        match a.kind {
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
                    self.markup.action = Some(Action::Move((x, y), a));
                    self.drag = Some(Drag::Markup);
                }
                cx.notify();
                true
            }
        }
    }

    /// Shows the comment of something, ready to change.
    fn start_comment(&mut self, page: usize, a: &Annotation, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(super) fn markup_move(&mut self, cx: &mut Context<Self>) {
        if self.is_arranging() {
            return self.arrange_move(cx);
        }
        if self.is_certifying() {
            return cx.notify();
        }
        let (page, x, y) = self.point_on_page(self.mouse);
        match &mut self.markup.action {
            Some(Action::Draw) => {
                let zoom = self.zoom;
                let Some((on, strokes, _)) = &mut self.markup.strokes else { return };
                let Some(stroke) = strokes.last_mut().filter(|_| *on == page) else { return };
                let (w, h) = self.sizes[page];
                let p = (x.clamp(0.0, w), y.clamp(0.0, h));
                // Points closer than this only add noise.
                if stroke.last().is_none_or(|l| (l.0 - p.0).hypot(l.1 - p.1) * zoom > 2.0) {
                    stroke.push(p);
                }
                cx.notify();
                return;
            }
            Some(Action::Text(..)) | None => return cx.notify(),
            Some(Action::Mark(_)) => return,
            _ => {}
        }
        let Some((on, id)) = self.markup.chosen else { return };
        let p = self.mouse_on(on);
        let Some(base) = self.base() else { return };
        let change = match &self.markup.action {
            Some(Action::Move(from, a)) => {
                let (w, h) = self.sizes[on];
                // Its middle stays on the page.
                let middle = ((a.rect[0] + a.rect[2]) / 2.0, (a.rect[1] + a.rect[3]) / 2.0);
                let to = ((middle.0 + p.0 - from.0).clamp(0.0, w), (middle.1 + p.1 - from.1).clamp(0.0, h));
                let by = (to.0 - middle.0, to.1 - middle.1);
                if by.0.hypot(by.1) * self.zoom < 3.0 && Arc::ptr_eq(&base, self.document.as_ref().unwrap_or(&base)) {
                    return;
                }
                Change::Move(by.0, by.1)
            }
            Some(Action::Turn(a)) => {
                Change::Shape(Shape { angle: turned_to(&a.shape, p), ..a.shape })
            }
            Some(Action::Resize(side, a)) if self.markup.cropping => Change::Shape(crop(&a.shape, *side, p)),
            Some(Action::Resize(side, a)) => Change::Shape(resize(&a.shape, *side, p, a.kind != Kind::Text, 8.0 / self.zoom)),
            _ => return,
        };
        match base.change_annotation(on, id, change) {
            Ok(new) => self.preview(new, cx),
            Err(e) => self.say(failed(e), cx),
        }
    }

    pub(super) fn markup_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_arranging() {
            return self.arrange_up(cx);
        }
        if self.is_certifying() {
            return self.certify_up(window, cx);
        }
        match self.markup.action.take() {
            Some(Action::Mark(mark)) => {
                let before = self.document.clone();
                self.mark_selection(mark, cx);
                let new = self.document.clone().filter(|d| before.is_some_and(|b| !Arc::ptr_eq(&b, d)));
                self.markup.marked_word = new.filter(|_| self.markup.clicks > 1);
            }
            Some(Action::Text(page, from)) => {
                let (x, y) = self.mouse_on(page);
                let (w, h) = self.sizes[page];
                let left = from.0.min(x).max(0.0);
                let dragged = (x - from.0).abs();
                let width = if dragged * self.zoom > 20.0 { dragged } else { 200.0 }.min(w - left).max(30.0);
                let height = 2.0 * PADDING + self.markup.text_size * LINE;
                let top = (if dragged * self.zoom > 20.0 { from.1.min(y) } else { from.1 - height / 2.0 }).clamp(0.0, (h - height).max(0.0));
                self.markup.tool = None;
                let shape = Shape::new([left, top, left + width, top + height]);
                self.start_editing(Editing::NewText(page, shape), String::new(), window, cx);
            }
            Some(Action::Draw) => {
                // Added once there is a pause, so that a word or signature is one drawing.
                let Some((_, _, changed)) = self.markup.strokes else { return };
                let pause = cx.background_executor().timer(PAUSE);
                cx.spawn(async move |this, cx| {
                    pause.await;
                    let _ = this.update(cx, |this, cx| {
                        if this.markup.action.is_none() && this.markup.strokes.as_ref().is_some_and(|s| s.2 == changed) {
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
    pub(super) fn markup_cursor(&mut self) -> Option<CursorStyle> {
        if self.document.is_none() {
            return None;
        }
        match self.markup.tool {
            Some(Tool::Mark(_)) => return Some(CursorStyle::IBeam),
            Some(Tool::Arrange) => return Some(self.arrange_cursor()),
            Some(_) => return Some(CursorStyle::Crosshair),
            None => {}
        }
        let at = self.local(self.mouse);
        let near = |p: Spot| (p.0 - at.0).hypot(p.1 - at.1) <= REACH;
        if let Some((page, a)) = self.chosen().filter(|_| self.markup.editing.is_none()) {
            if self.can_turn(&a) && near(self.on_view(page, self.knob_place(&a))) {
                return Some(CursorStyle::PointingHand);
            }
            if let Some(side) = self.handles(&a).iter().find(|s| near(self.on_view(page, Self::handle_place(&a, **s)))) {
                // The direction in which it pulls, turned with the frame.
                let angle = side.1.atan2(side.0).to_degrees() + a.shape.angle;
                return Some(match (angle / 45.0).round().rem_euclid(4.0) as u8 {
                    0 => CursorStyle::ResizeLeftRight,
                    1 => CursorStyle::ResizeUpLeftDownRight,
                    2 => CursorStyle::ResizeUpDown,
                    _ => CursorStyle::ResizeUpRightDownLeft,
                });
            }
        }
        let (page, x, y) = self.point_on_page(self.mouse);
        let list = self.annotations(page);
        let Some(a) = list.iter().rev().find(|a| a.contains((x, y))) else {
            let fields = self.form_fields(page);
            let field = fields.iter().rev().find(|f| !f.read_only && super::forms::holds(f, (x, y)))?;
            let typed = matches!(field.input, pdfrond_pdf::Input::Text { .. });
            return Some(if typed { CursorStyle::IBeam } else { CursorStyle::PointingHand });
        };
        Some(match a.kind {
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
        if let Some((on, strokes, _)) = &self.markup.strokes
            && *on == page
        {
            out.push(draw_strokes(strokes.clone(), self.markup.pen, self.markup.strong, zoom));
        }
        out.extend(self.draw_kept(page));
        if let Some(Editing::NewComment(on, at)) = &self.markup.editing
            && *on == page
        {
            // Where the comment will be.
            let (x, y, side) = (at.0 * zoom, at.1 * zoom, 20.0 * zoom);
            let bubble = div().absolute().left(px(x)).top(px(y)).size(px(side)).rounded(px(side * 0.2)).bg(color(self.markup.light));
            out.push(bubble.border_1().border_color(black().opacity(0.4)).into_any_element());
        }
        if let Some(Action::Text(on, from)) = &self.markup.action
            && *on == page
        {
            let ((x, y), (w, h)) = (self.mouse_on(page), self.sizes[page]);
            let (x, y) = (x.clamp(0.0, w), y.clamp(0.0, h));
            let (a, b) = (((from.0.min(x)) * zoom, from.1.min(y) * zoom), (from.0.max(x) * zoom, from.1.max(y) * zoom));
            out.push(lines(move |at| vec![vec![at(a), at((b.0, a.1)), at(b), at((a.0, b.1)), at(a)]], 1.0, t.accent));
        }
        if let Some((on, a)) = self.chosen()
            && on == page
            && !matches!(self.markup.editing, Some(Editing::Text(..)))
        {
            out.extend(self.draw_frame(&a, t));
        }
        out
    }

    /// The field for the text of a text box, where the text will be.
    pub(super) fn draw_typing(&mut self, t: Theme, cx: &mut Context<Self>) -> Option<Div> {
        let (page, look) = self.typing_look()?;
        if let Some(h) = look.high {
            self.markup.field.update(cx, |f, _| f.tallest = Some(px((h * self.zoom).max(1.0))));
        }
        let (left, top) = self.on_view(page, look.at);
        let frame = div().absolute().inset(px(if look.high.is_some() { 0.0 } else { -1.0 })).border_1().border_color(t.accent);
        let field = self.draw_look(&look, self.markup.field.clone().into_any_element());
        Some(field.left(px(left)).top(px(top)).occlude().cursor(CursorStyle::IBeam).child(frame))
    }

    /// How the text that is being typed looks, and on which page.
    fn typing_look(&mut self) -> Option<(usize, TextLook)> {
        let boxed = |shape: Shape, size: f32, ink: Rgb| TextLook {
            at: (shape.center.0 - shape.size.0 / 2.0, shape.center.1 - shape.size.1 / 2.0),
            wide: shape.size.0,
            high: None,
            size,
            ink,
            multiline: true,
            align: 0.0,
        };
        Some(match self.markup.editing.clone()? {
            Editing::Form(page, id) => {
                let form = self.form_field(page, id)?;
                let (mut w, mut h) = (form.rect[2] - form.rect[0], form.rect[3] - form.rect[1]);
                if form.on_side {
                    // Upright while typing, as long as the field is.
                    (w, h) = (h, w);
                }
                let multiline = matches!(form.input, pdfrond_pdf::Input::Text { multiline: true, .. });
                let size = match form.text_size {
                    s if s > 0.0 && s < h * 1.2 => s,
                    _ if multiline => 12.0_f32.min(h * 0.7),
                    _ => (h * 0.7).clamp(4.0, 144.0),
                };
                let at = (form.rect[0], form.rect[1]);
                (page, TextLook { at, wide: w, high: Some(h), size, ink: [0; 3], multiline, align: form.align })
            }
            Editing::NewText(page, shape) => (page, boxed(shape, self.markup.text_size, self.markup.strong)),
            Editing::Text(page, id) => {
                // As it was before its text was hidden.
                let old = self.base()?.annotations(page).into_iter().find(|a| a.id == id)?;
                (page, boxed(old.shape, old.text_size, old.color))
            }
            _ => return None,
        })
    }

    /// Text on a page, for a while drawn by the app itself.
    fn draw_look(&self, look: &TextLook, text: AnyElement) -> Div {
        let zoom = self.zoom;
        let area = div()
            .absolute()
            .w(px(look.wide * zoom))
            .font_family(TEXT_FONT)
            .text_color(color(look.ink))
            .text_size(px(look.size * zoom))
            .line_height(px(look.size * LINE * zoom));
        match look.high {
            Some(h) => area
                .h(px(h * zoom))
                .px(px(2.0 * zoom))
                .flex()
                .when(!look.multiline, |d| d.items_center())
                .overflow_hidden()
                .bg(white())
                .child(div().w_full().child(text)),
            None => area.p(px(PADDING * zoom)).bg(white().opacity(0.9)).child(text),
        }
    }

    // From the app to the page

    /// Keeps showing something until the page is drawn with it, so that it does not vanish for a moment.
    fn keep_until_drawn(&mut self, page: usize, what: Kept) {
        let edit = self.edit_of(page);
        self.markup.kept.push((page, edit, 0, what));
    }

    /// Lets go of what the pages show themselves by now. Called once for each frame.
    pub(super) fn drop_drawn(&mut self) {
        let kept = std::mem::take(&mut self.markup.kept);
        self.markup.kept = kept
            .into_iter()
            .filter_map(|(page, edit, frames, what)| {
                let fresh = |map: &HashMap<usize, Bitmap>| map.get(&page).map(|b| b.edit >= edit);
                let drawn = fresh(&self.pages) == Some(true) && fresh(&self.details) != Some(false);
                let seen = self.visible().contains(&page);
                // A new picture shows one frame after it is there.
                (seen && frames < 2).then_some((page, edit, if drawn { frames + 1 } else { 0 }, what))
            })
            .collect();
    }

    pub(super) fn is_keeping(&self) -> bool {
        !self.markup.kept.is_empty()
    }

    pub(super) fn forget_kept(&mut self) {
        self.markup.kept.clear();
    }

    fn draw_kept(&self, page: usize) -> Vec<AnyElement> {
        let zoom = self.zoom;
        let draw = |what: &Kept| match what {
            Kept::Strokes(strokes, width, ink) => draw_strokes(strokes.clone(), *width, *ink, zoom),
            Kept::Text(look, text) => {
                let line = div().w_full().map(|d| match look.align {
                    a if a > 0.9 => d.text_right(),
                    a if a > 0.1 => d.text_center(),
                    _ => d,
                });
                let line = if look.multiline { line } else { line.whitespace_nowrap() };
                let text = self.draw_look(look, line.child(text.clone()).into_any_element());
                text.left(px(look.at.0 * zoom)).top(px(look.at.1 * zoom)).into_any_element()
            }
        };
        self.markup.kept.iter().filter(|k| k.0 == page).map(|k| draw(&k.3)).collect()
    }

    pub(super) fn draw_frame(&self, a: &Annotation, t: Theme) -> Vec<AnyElement> {
        let zoom = self.zoom;
        let view = move |p: Spot| (p.0 * zoom, p.1 * zoom);
        let mut out = vec![];
        if let (Kind::Mark(_), false) = (a.kind, a.parts.is_empty()) {
            for r in a.parts.clone() {
                let corners = [(r[0], r[1]), (r[2], r[1]), (r[2], r[3]), (r[0], r[3]), (r[0], r[1])].map(view);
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
        let turns = matches!(a.kind, Kind::Picture | Kind::Text);
        let [p, q, r, s] = if turns { a.shape } else { Shape::new(a.rect) }.corners().map(view);
        out.push(lines(move |at| vec![[p, q, r, s, p].map(at).to_vec()], 1.5, t.accent));
        let dot = |p: Spot, round: bool| {
            div()
                .absolute()
                .left(px(p.0 - 5.0))
                .top(px(p.1 - 5.0))
                .size(px(10.0))
                .rounded(px(if round { 5.0 } else { 2.0 }))
                .bg(white())
                .border(px(1.5))
                .border_color(t.accent)
                .into_any_element()
        };
        if self.can_turn(a) {
            let (from, to) = (view(Self::handle_place(a, (0.0, -1.0))), view(self.knob_place(a)));
            out.push(lines(move |at| vec![vec![at(from), at(to)]], 1.5, t.accent));
            out.push(dot(to, true));
        }
        out.extend(self.handles(a).iter().map(|side| dot(view(Self::handle_place(a, *side)), false)));
        out
    }

    /// Uses a colour for what is chosen, or for what is made from now on.
    pub(super) fn use_color(&mut self, chosen: bool, c: Rgb, cx: &mut Context<Self>) {
        if !chosen {
            // What is already drawn keeps its colour.
            self.finish_strokes(cx);
            let light = self.markup.shows_light();
            *(if light { &mut self.markup.light } else { &mut self.markup.strong }) = c;
        }
        let retypes = matches!(self.markup.editing, Some(Editing::Text(..)));
        if retypes {
            self.complete_markup(cx);
        }
        if (chosen || retypes)
            && let Some((page, a)) = self.chosen()
            && a.color != c
        {
            self.change(page, a.id, Change::Color(c), cx);
        }
        cx.notify();
    }

    /// The colour that the bar or the card of what is chosen shows.
    pub(super) fn color_now(&mut self, chosen: bool) -> Option<Rgb> {
        if chosen {
            return self.chosen().map(|(_, a)| a.color);
        }
        Some(if self.markup.shows_light() { self.markup.light } else { self.markup.strong })
    }

    /// A row of colours to choose from, the last of which can be any.
    fn colors(all: Palette, now: Rgb, chosen: bool, t: Theme, cx: &mut Context<Self>) -> Div {
        let own = !all.contains(&now);
        let any = div()
            .id("any-color")
            .size(px(20.0))
            .rounded_full()
            .border_2()
            .border_color(if own { t.accent } else { gpui::transparent_black() })
            .p(px(2.0))
            .child(if own {
                div().size_full().rounded_full().bg(color(now)).into_any_element()
            } else {
                div().size_full().rounded_full().border_1().border_color(t.faint).flex().items_center().justify_center()
                    .child(svg().path("plus").size(px(10.0)).text_color(t.text)).into_any_element()
            })
            .tooltip(|_, cx| cx.new(|_| crate::style::Tip("Another colour".into())).into())
            .on_click(cx.listener(move |this, _, window, cx| this.toggle_picker(chosen, window, cx)));
        let row = div().flex().items_center().gap(px(5.0)).px(px(4.0));
        row.children(all.into_iter().enumerate().map(|(i, c)| {
            div()
                .id(("color", i))
                .size(px(20.0))
                .rounded_full()
                .border_2()
                .border_color(if c == now { t.accent } else { gpui::transparent_black() })
                .p(px(2.0))
                .child(div().size_full().rounded_full().bg(color(c)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.markup.picker = None;
                    this.use_color(chosen, c, cx);
                }))
        }))
        .child(any)
    }

    /// The bar of tools at the bottom of the pages. Always the same size.
    pub(super) fn tools(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        let tool = |icon: &'static str, tip: &'static str, tool: Tool, cx: &mut Context<Self>| {
            let look = if self.markup.tool == Some(tool) { Look::On } else { Look::Normal };
            icon_button(icon, tip, look, t).on_click(cx.listener(move |this, _, _, cx| this.pick(Some(tool), cx)))
        };
        let (all, now) = if self.markup.shows_light() { (LIGHT, self.markup.light) } else { (STRONG, self.markup.strong) };
        let line = || div().w(px(1.0)).h(px(20.0)).mx_1().bg(t.line);
        let bar = div()
            .p(px(5.0))
            .flex()
            .items_center()
            .gap(px(2.0))
            .rounded(px(10.0))
            .bg(t.panel)
            .border_1()
            .border_color(t.line)
            .shadow_lg()
            .occlude()
            .child(tool("highlight", "Highlight text (Ctrl+H)", Tool::Mark(Mark::Highlight), cx))
            .child(tool("underline", "Underline text (Ctrl+U)", Tool::Mark(Mark::Underline), cx))
            .child(tool("strike", "Strike out text", Tool::Mark(Mark::StrikeOut), cx))
            .child(line())
            .child(tool("comment", "Add a comment", Tool::Comment, cx))
            .child(tool("text", if cfg!(target_family = "wasm") { "Add a text box" } else { "Add a text box (Ctrl+T)" }, Tool::Text, cx))
            .child(tool("pen", "Draw", Tool::Draw, cx))
            .child(
                icon_button("picture", "Add a picture (paste one with Ctrl+V)", Look::Normal, t)
                    .on_click(cx.listener(|this, _, window, cx| this.insert_picture(window, cx))),
            )
            .child(
                icon_button("sign", "Add your signature", Look::Normal, t)
                    .on_click(cx.listener(|this, _, window, cx| this.sign(window, cx))),
            )
            .child(line())
            .child(tool("arrange", "Move text and pictures", Tool::Arrange, cx))
            .child(line())
            .child(Self::colors(all, now, false, t, cx));
        div().absolute().bottom(px(16.0)).w_full().flex().justify_center().child(bar)
    }

    /// Beside what is chosen: its comment, colours and other things to do with it.
    pub(super) fn card(&mut self, t: Theme, cx: &mut Context<Self>) -> Option<Div> {
        let (rect, page, comment, a) = match self.markup.editing.clone() {
            Some(Editing::NewComment(page, (x, y))) => ([x, y, x + 20.0, y + 20.0], page, true, None),
            Some(Editing::NewText(..) | Editing::Text(..) | Editing::Form(..)) => return None,
            editing => {
                let (page, a) = self.chosen()?;
                let shape = if self.can_turn(&a) { bounds(a.shape.corners()) } else { a.rect };
                (shape, page, matches!(editing, Some(Editing::Comment(..))), Some(a))
            }
        };
        if matches!(self.markup.action, Some(Action::Move(..) | Action::Resize(..) | Action::Turn(_))) && self.is_changing() {
            return None;
        }
        let (from, to) = (self.on_view(page, (rect[0], rect[1])), self.on_view(page, (rect[2], rect[3])));
        if to.1 < 0.0 || from.1 > self.view.1 {
            return None;
        }
        let small = icon_button;
        let locked = a.as_ref().is_some_and(|a| a.locked);
        let kind = a.as_ref().map(|a| a.kind);
        let palette = match kind {
            Some(Kind::Mark(Mark::Highlight) | Kind::Comment) => Some(LIGHT),
            Some(Kind::Mark(_) | Kind::Text | Kind::Drawing) => Some(STRONG),
            _ => None,
        };
        let row = div().flex().items_center().gap(px(2.0)).when(!locked, |d| {
            d.children(palette.zip(a.as_ref()).map(|(all, a)| Self::colors(all, a.color, true, t, cx)))
                .when(kind == Some(Kind::Text), |d| {
                    let step = |by: f32| {
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if let Some((page, a)) = this.chosen() {
                                let size = (a.text_size + by).round().clamp(4.0, 144.0);
                                this.markup.text_size = size;
                                this.change(page, a.id, Change::TextSize(size), cx);
                            }
                        })
                    };
                    let size = a.as_ref().map_or(0.0, |a| a.text_size.round());
                    d.child(small("minus", "Smaller text", Look::Normal, t).on_click(step(-1.0)))
                        .child(div().w(px(24.0)).text_center().child(size.to_string()))
                        .child(small("plus", "Larger text", Look::Normal, t).on_click(step(1.0)))
                })
                .when(kind == Some(Kind::Picture), |d| {
                    let look = if self.markup.cropping { Look::On } else { Look::Normal };
                    d.child(small("crop", "Crop", look, t).on_click(cx.listener(|this, _, _, cx| {
                        this.markup.cropping = !this.markup.cropping;
                        cx.notify();
                    })))
                })
                .child(div().flex_1())
                .when(a.is_some(), |d| {
                    d.child(small("delete", "Delete (Del)", Look::Normal, t).on_click(cx.listener(|this, _, window, cx| {
                        this.remove_chosen(cx);
                        this.focus.focus(window, cx);
                    })))
                })
        });
        let fixed = a.as_ref().filter(|a| a.fixed_text).map(|a| a.text.clone());
        let is_fixed = fixed.is_some();
        let author = a.as_ref().map(|a| a.author.clone()).filter(|a| !a.is_empty());
        let card = div()
            .absolute()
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
            const WIDTH: f32 = 264.0;
            // Beside it, or below if there is no room.
            let left = if to.0 + 10.0 + WIDTH < self.view.0 - SCROLLBAR { to.0 + 10.0 } else { (self.view.0 - SCROLLBAR - WIDTH - 8.0).max(8.0) };
            let below = to.0 + 10.0 + WIDTH >= self.view.0 - SCROLLBAR;
            let top = if below { to.1 + 8.0 } else { from.1 }.clamp(8.0, (self.view.1 - 190.0).max(8.0));
            card.left(px(left))
                .top(px(top))
                .w(px(WIDTH))
                .children(author.map(|a| div().text_color(t.faint).text_size(px(12.0)).truncate().child(a)))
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
                .child(row)
        } else {
            let left = ((from.0 + to.0) / 2.0 - 90.0).clamp(8.0, (self.view.0 - SCROLLBAR - 240.0).max(8.0));
            let top = if to.1 + 12.0 + 42.0 < self.view.1 { to.1 + 12.0 } else { (from.1 - 90.0).max(8.0) };
            card.left(px(left)).top(px(top)).child(row)
        })
    }
}

/// The angle at which the knob above something is at a point. It snaps to quarter turns.
pub(super) fn turned_to(shape: &Shape, p: Spot) -> f32 {
    let angle = (p.1 - shape.center.1).atan2(p.0 - shape.center.0).to_degrees() + 90.0;
    let straight = (angle / 90.0).round() * 90.0;
    if (angle - straight).abs() < 4.0 { straight } else { angle }.rem_euclid(360.0)
}

fn draw_strokes(strokes: Vec<Vec<Spot>>, width: f32, ink: Rgb, zoom: f32) -> AnyElement {
    let points = move |at: &dyn Fn(Spot) -> Point<Pixels>| {
        strokes.iter().map(|s| s.iter().map(|p| at((p.0 * zoom, p.1 * zoom))).collect()).collect()
    };
    lines(points, width * zoom, color(ink))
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
                let mut path = PathBuilder::stroke(px(width.max(0.5)));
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
