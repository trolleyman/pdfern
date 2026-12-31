//! Typing in the text that is part of a page, with the tool for that or a double click with the one for page content. A hidden field takes the keys, and the passage lays out the text.
//! While somebody types, the app draws that part of the page itself, so that the letters and the cursor are always in the same frame.
use super::markup::{Kept, Spot, Tool, lines};
use super::steps::{Did, Steps};
use super::*;
use crate::field::Placed;
use pdfrond::{Items, Kind, Looks, Passage, PassageState, Restyle, Rgb, Shape};
use std::ops::Range;
use std::time::Duration;

/// Pages that take longer than this are drawn in the background, as elsewhere.
const SLOW: Duration = Duration::from_millis(80);

/// How many pixels the frame is away from the text.
const MORE: f32 = 5.0;

/// Text of a page that is being typed in.
pub(super) struct TextEdit {
    page: usize,
    passage: Passage,
    /// The version that it is in without the changes.
    base: Arc<Document>,
    /// Whether the mouse is selecting.
    selecting: bool,
    /// The mouse makes it wider or narrower, and is this far from its right side.
    widening: Option<f32>,
    /// The part of the page around the text as it is now, in pixels at a scale.
    picture: Option<(Arc<RenderImage>, [u32; 4], f32)>,
    /// The version that the picture is of.
    shown: Option<Arc<Document>>,
    slow: bool,
    /// What was already said about its letters.
    told: (bool, bool),
    note: Option<SharedString>,
    /// Where the cursor and what is selected are, as corners in points on the page, and the colour of the letters there.
    cursor: Option<[Spot; 2]>,
    selected: Vec<[Spot; 4]>,
    /// Words that may be wrong, in the same way.
    wrong: Vec<[Spot; 4]>,
    ink: Rgb,
    /// How it was after the last change, with what was selected in the last frame.
    known: (PassageState, Range<usize>),
    steps: Steps<(PassageState, Range<usize>)>,
}

/// Where to go on typing after saving.
struct Paused {
    page: usize,
    at: Spot,
    text: String,
    selection: Range<usize>,
}

/// Text that is being turned by the knob of its frame. The typing goes on afterwards.
struct Turning {
    page: usize,
    /// A point on the text before.
    at: Spot,
    /// How it lay on the page before, and how much more its letters are turned than that.
    shape: Shape,
    more: f32,
}

/// What of the frame around the text is at the mouse.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    Knob,
    Side,
}

#[derive(Default)]
pub(super) struct Typed {
    turning: Option<Turning>,
    now: Option<TextEdit>,
    paused: Option<Paused>,
    /// The field, and what listens to it.
    field: Option<(Entity<Field>, Subscription)>,
}

impl Viewer {
    pub(super) fn is_typing_over(&self) -> bool {
        self.typed.now.is_some()
    }

    /// Whether the app draws the text on a page itself, so that the page does not have to be drawn for each letter.
    pub(super) fn draws_typing_on(&self, page: usize) -> bool {
        self.typed.now.as_ref().is_some_and(|t| t.page == page && !t.slow)
    }

    /// Whether the text differs from how it is in the document.
    pub(super) fn has_typed_over(&self) -> bool {
        self.typed.now.as_ref().is_some_and(|t| t.passage.is_changed())
    }

    fn text_field(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<Field> {
        let (field, _) = self.typed.field.get_or_insert_with(|| {
            let field = cx.new(|cx| {
                let mut field = Field::new("", cx);
                field.multiline = true;
                field
            });
            let listen = cx.subscribe_in(&field, window, Self::text_event);
            (field, listen)
        });
        field.clone()
    }

    fn selection_in_text(&self, cx: &App) -> Range<usize> {
        self.typed.field.as_ref().map_or(0..0, |(f, _)| f.read(cx).selection())
    }

    /// Begins to edit the text at a point. Whether there is some, or why it can't be edited was said.
    pub(super) fn type_over(&mut self, page: usize, at: Spot, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let (Some(base), Some(items)) = (self.base(), self.items(page)) else { return false };
        match self.passage_at(&base, page, &items, at) {
            Ok(Some(passage)) => {
                let field = self.text_field(window, cx);
                let text = passage.text().to_string();
                let known = (passage.state(), text.len()..text.len());
                let edit = TextEdit {
                    page,
                    passage,
                    base,
                    selecting: false,
                    widening: None,
                    picture: None,
                    shown: None,
                    slow: false,
                    told: (false, false),
                    note: None,
                    cursor: None,
                    selected: vec![],
                    wrong: vec![],
                    ink: [0; 3],
                    known,
                    steps: Steps::default(),
                };
                self.typed.now = Some(edit);
                self.arrange_release();
                field.update(cx, |f, cx| {
                    f.set_text("", cx);
                    f.take_focus(window, cx);
                    f.set_text(text, cx);
                });
                self.guide_text(cx);
                cx.notify();
                true
            }
            Ok(None) => false,
            Err(e) => {
                self.say(format!("This text can't be edited: {}", e.0), cx);
                true
            }
        }
    }

    fn passage_at(&self, base: &Arc<Document>, page: usize, items: &Arc<Items>, at: Spot) -> Result<Option<Passage>, pdfrond::Error> {
        base.passage(page, items, at)
    }

    /// Tells the field where the letters are.
    fn guide_text(&mut self, cx: &mut Context<Self>) {
        let (Some(edit), Some((field, _))) = (&self.typed.now, &self.typed.field) else { return };
        let zoom = self.zoom;
        let rows = edit.passage.rows();
        let first = rows.first().map_or(0.0, |r| r.top);
        let guide = Placed {
            row: px(rows.first().map_or(1.0, |r| r.height) * zoom),
            tops: rows.iter().map(|r| (px((r.top - first) * zoom), px(r.height * zoom))).collect(),
            rows: rows.into_iter().map(|r| r.places.into_iter().map(|(i, x)| (i, px(x * zoom))).collect()).collect(),
        };
        let guide = Some(Arc::new(guide));
        field.update(cx, |f, _| {
            if f.guide != guide {
                f.guide = guide;
            }
        });
    }

    /// Where the mouse is in the text, from its top left in window pixels, and whether it is on it.
    fn mouse_over_text(&self) -> Option<(Point<Pixels>, bool)> {
        let edit = self.typed.now.as_ref()?;
        let rows = edit.passage.rows();
        let (first, last) = (rows.first()?, rows.last()?);
        let (x, y) = edit.passage.to_local(self.mouse_on(edit.page));
        let near = 4.0 / self.zoom + 0.3 * first.height;
        let sides = rows.iter().flat_map(|r| r.places.iter().map(|p| p.1)).fold((f32::MAX, f32::MIN), |s, x| (s.0.min(x), s.1.max(x)));
        let on = x > sides.0 - near && x < sides.1 + near && y > first.top - near && y < last.top + last.height + near;
        Some((point(px(x * self.zoom), px((y - first.top) * self.zoom)), on))
    }

    /// The frame around the text in its own coordinates.
    fn text_frame(&self, edit: &TextEdit) -> [f32; 4] {
        let rows = edit.passage.rows();
        let sides = rows.iter().flat_map(|r| r.places.iter().map(|p| p.1)).fold((f32::MAX, f32::MIN), |s, x| (s.0.min(x), s.1.max(x)));
        let (top, last) = (rows.first().map_or(0.0, |r| r.top), rows.last().map_or(0.0, |r| r.top + r.height));
        let more = MORE / self.zoom;
        [sides.0 - more, top - more, edit.passage.reach().unwrap_or(sides.1) + more, last + more]
    }

    /// Where the handle for the width is on the page, and the knob for turning. Text in a form only turns with all of that.
    fn text_handles(&self, edit: &TextEdit) -> Vec<(Part, Spot)> {
        let [l, t, r, b] = self.text_frame(edit);
        let knob = edit.passage.to_page(((l + r) / 2.0, t - markup::KNOB / self.zoom));
        let knob = (!edit.passage.is_in_form()).then_some((Part::Knob, knob));
        knob.into_iter().chain([(Part::Side, edit.passage.to_page((r, (t + b) / 2.0)))]).collect()
    }

    fn frame_part(&self) -> Option<Part> {
        let edit = self.typed.now.as_ref()?;
        let at = self.local(self.mouse);
        let near = |p: Spot| {
            let p = self.on_view(edit.page, p);
            (p.0 - at.0).hypot(p.1 - at.1) <= 8.0
        };
        self.text_handles(edit).into_iter().find(|h| near(h.1)).map(|h| h.0)
    }

    pub(super) fn is_turning_text(&self) -> bool {
        self.typed.turning.is_some()
    }

    /// The angle for the frame of what is turned, from that of the knob.
    pub(super) fn turned_typing(&self, angle: f32) -> f32 {
        (angle - self.typed.turning.as_ref().map_or(0.0, |t| t.more)).rem_euclid(360.0)
    }

    /// Puts the text in the document to turn it there, as with the one for page content.
    fn turn_typing(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = &self.typed.now else { return };
        let (page, angle) = (edit.page, edit.passage.angle());
        let Some(row) = edit.passage.rows().into_iter().find(|r| r.places.len() > 1) else { return };
        let at = edit.passage.to_page(((row.places[0].1 + row.places[1].1) / 2.0, row.top + row.height / 2.0));
        self.finish_text(cx);
        let Some(framed) = self.arrange_turn_text(page, at) else {
            return self.say("This text can't be turned", cx);
        };
        if let Some(shape) = self.arrange_shape() {
            self.typed.turning = Some(Turning { page, at, shape, more: angle - framed });
        }
        self.drag = Some(Drag::Markup);
        cx.notify();
    }

    /// The mouse was let go after turning text, and typing in it goes on. Whether that was so.
    pub(super) fn turned_text(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(turning) = &self.typed.turning else { return false };
        let (page, at, shape) = (turning.page, turning.at, turning.shape);
        self.arrange_up(cx);
        self.typed.turning = None;
        if let Some(now) = self.arrange_shape() {
            let at = now.to_page(shape.to_local(at));
            self.type_over(page, at, window, cx);
        }
        self.arrange_release();
        cx.notify();
        true
    }

    /// The cursor over the text that is being typed in.
    pub(super) fn cursor_while_typing(&self) -> Option<CursorStyle> {
        let angle = self.typed.now.as_ref()?.passage.angle();
        match self.frame_part() {
            Some(Part::Knob) => return Some(CursorStyle::OpenHand),
            Some(Part::Side) if (angle / 90.0).round() as i32 % 2 == 0 => return Some(CursorStyle::ResizeLeftRight),
            Some(Part::Side) => return Some(CursorStyle::ResizeUpDown),
            None => {}
        }
        self.mouse_over_text().filter(|m| m.1).map(|_| text_cursor(angle))
    }

    pub(super) fn is_editing_text(&self) -> bool {
        self.markup.tool() == Some(Tool::Edit)
    }

    /// Takes the tool for it, if that is not in use already.
    pub(super) fn start_editing_text(&mut self, cx: &mut Context<Self>) {
        if !self.is_editing_text() {
            self.pick(Some(Tool::Edit), cx);
        }
    }

    /// The cursor of that tool.
    pub(super) fn edit_cursor(&mut self) -> CursorStyle {
        if let Some(cursor) = self.cursor_while_typing() {
            return cursor;
        }
        let (page, x, y) = self.point_on_page(self.mouse);
        let added = self.annotations(page).iter().rev().find(|a| a.kind == Kind::Text && !a.locked && a.contains((x, y))).map(|a| a.shape.angle);
        let angle = added.or_else(|| self.text_angle_at(page, (x, y))).or_else(|| self.is_free(page, (x, y)).then_some(0.0));
        angle.map_or(CursorStyle::Arrow, text_cursor)
    }

    /// A press while text is being edited: it moves the cursor, or ends the editing. Whether it was for that.
    pub(super) fn text_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match self.frame_part() {
            Some(Part::Knob) => {
                self.turn_typing(cx);
                return true;
            }
            Some(Part::Side) => {
                let x = self.typed.now.as_ref().map_or(0.0, |edit| edit.passage.to_local(self.mouse_on(edit.page)).0 - self.text_frame(edit)[2]);
                if let Some(edit) = &mut self.typed.now {
                    edit.widening = Some(x);
                }
                self.drag = Some(Drag::Markup);
                return true;
            }
            None => {}
        }
        let Some((at, on)) = self.mouse_over_text() else { return false };
        if !on {
            self.finish_text(cx);
            self.focus.focus(window, cx);
            if self.is_editing_text() {
                // It may be on other text, which is next.
                return false;
            }
            // The second press of a double click begins to edit something else.
            return e.click_count == 1;
        }
        self.press_letter(at, e.modifiers.shift, e.click_count, window, cx);
        true
    }

    /// Puts the cursor at the mouse after the editing began there.
    pub(super) fn cursor_to_mouse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((at, _)) = self.mouse_over_text() {
            self.press_letter(at, false, 1, window, cx);
        }
    }

    fn press_letter(&mut self, at: Point<Pixels>, shift: bool, clicks: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((field, _)) = &self.typed.field {
            field.clone().update(cx, |f, cx| f.press(at, shift, clicks, window, cx));
        }
        if let Some(edit) = &mut self.typed.now {
            edit.selecting = clicks == 1;
        }
        self.drag = Some(Drag::Markup);
        cx.notify();
    }

    /// The mouse moves with its button down. Whether that selects text.
    pub(super) fn text_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(edit) = &self.typed.now else { return false };
        if let Some(from) = edit.widening {
            let right = edit.passage.to_local(self.mouse_on(edit.page)).0 - from - MORE / self.zoom;
            if let Some(edit) = self.typed.now.as_mut().filter(|e| e.passage.reach().is_none_or(|r| (r - right).abs() > 0.1)) {
                edit.passage.set_reach(&edit.base, right);
                self.show_text(cx);
            }
            return true;
        }
        if edit.selecting
            && let (Some((at, _)), Some((field, _))) = (self.mouse_over_text(), &self.typed.field)
        {
            field.clone().update(cx, |f, cx| f.drag(at, window, cx));
            cx.notify();
        }
        true
    }

    pub(super) fn text_up(&mut self, cx: &mut Context<Self>) -> bool {
        if self.typed.now.as_mut().is_some_and(|t| t.widening.take().is_some()) {
            // All of the dragging is one step.
            self.show_typed(cx);
        }
        self.typed.now.as_mut().map(|t| t.selecting = false).is_some()
    }

    fn text_event(&mut self, field: &Entity<Field>, event: &FieldEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = &mut self.typed.now else { return };
        match event {
            FieldEvent::Changed => {
                let (text, cursor) = (field.read(cx).text().to_string(), field.read(cx).selection().end);
                if edit.passage.text() == text {
                    return;
                }
                edit.passage.retype(&edit.base, &text, cursor);
                self.show_typed(cx);
            }
            FieldEvent::Tab { .. } => {}
            FieldEvent::Enter { .. } | FieldEvent::Escape => {
                self.finish_text(cx);
                self.focus.focus(window, cx);
            }
        }
    }

    /// Shows a version of the document with the text as it is now.
    fn show_typed(&mut self, cx: &mut Context<Self>) {
        let held = self.is_dragging_color();
        let Some(edit) = &mut self.typed.now else { return };
        let state = (edit.passage.state(), self.typed.field.as_ref().map_or(0..0, |(f, _)| f.read(cx).selection()));
        let did = Did::between(edit.known.0.text(), state.0.text(), held);
        let before = std::mem::replace(&mut edit.known, state);
        edit.steps.note(before, did, Instant::now());
        self.show_text(cx);
    }

    /// Whether there is a step of the typing to go back to, or forward.
    pub(super) fn can_step_text(&self, redo: bool) -> bool {
        self.typed.now.as_ref().is_some_and(|t| t.steps.has(redo))
    }

    pub(super) fn step_text(&mut self, redo: bool, cx: &mut Context<Self>) -> bool {
        let Some(edit) = &mut self.typed.now else { return false };
        let Some((state, selection)) = edit.steps.go(redo, edit.known.clone()) else { return false };
        edit.known = (state.clone(), selection.clone());
        edit.passage.restore(state);
        let text = edit.passage.text().to_string();
        if let Some((field, _)) = &self.typed.field {
            field.clone().update(cx, |f, cx| {
                f.set_text(text, cx);
                f.select(selection, cx);
            });
        }
        self.show_text(cx);
        true
    }

    /// Shows a version with the text as it is.
    fn show_text(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = &mut self.typed.now else { return };
        let made = edit.passage.written(&edit.base);
        let borrowed = !edit.passage.borrowed().is_empty() && !std::mem::replace(&mut edit.told.0, true);
        let lacking = edit.passage.lacking().last().copied().filter(|_| !std::mem::replace(&mut edit.told.1, true));
        let note: Option<SharedString> = if let Some(c) = lacking {
            Some(format!("No font available for \u{201C}{c}\u{201D}, so it shows as a question mark").into())
        } else {
            borrowed.then(|| "Some characters use a substitute font, as the embedded font does not include them".into())
        };
        if let Some(note) = note {
            edit.note = Some(note.clone());
            self.say(note, cx);
        }
        match made {
            Ok(new) => self.preview(new, "edit text", cx),
            Err(e) => self.say(format!("Could not change the text: {}", e.0), cx),
        }
        self.guide_text(cx);
        cx.notify();
    }

    /// Ends the editing, as one step to undo.
    pub(super) fn finish_text(&mut self, cx: &mut Context<Self>) -> bool {
        if self.typed.now.is_some() {
            self.close_picker(cx);
        }
        let Some(mut edit) = self.typed.now.take() else { return false };
        self.drag = None;
        // It was about the typing.
        if edit.note.is_some() && self.message == edit.note {
            self.message = None;
        }
        if edit.passage.is_changed() {
            self.settle(cx);
        } else {
            self.abandon(cx);
        }
        self.arrange.forget();
        if let Some((image, area, scale)) = edit.picture.take() {
            self.keep_until_drawn(edit.page, Kept::Part(image, area, scale));
        }
        cx.notify();
        true
    }

    /// Drops it without a trace, as another version of the document is shown.
    pub(super) fn drop_text(&mut self) {
        if let Some(edit) = self.typed.now.take() {
            self.retired.extend(edit.picture.map(|p| p.0));
        }
    }

    /// Puts the text in the document, and remembers how to go on.
    pub(super) fn pause_text(&mut self, cx: &mut Context<Self>) {
        self.typed.paused = self.typed.now.as_ref().and_then(|edit| {
            let row = edit.passage.rows().into_iter().find(|r| r.places.len() > 1)?;
            let at = edit.passage.to_page(((row.places[0].1 + row.places[1].1) / 2.0, row.top + row.height / 2.0));
            let selection = self.selection_in_text(cx);
            Some(Paused { page: edit.page, at, text: edit.passage.text().into(), selection })
        });
        self.finish_text(cx);
    }

    pub(super) fn resume_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Paused { page, at, text, selection }) = self.typed.paused.take() else { return };
        if !self.type_over(page, at, window, cx) {
            return;
        }
        let (Some(edit), Some((field, _))) = (&mut self.typed.now, &self.typed.field) else { return };
        // Line breaks can read differently now, and a space at the end is not in the file.
        let plain = |t: &str| t.trim_end().replace('\n', " ");
        if plain(edit.passage.text()) != plain(&text) {
            return;
        }
        let end = &text[text.trim_end().len()..];
        let text = format!("{}{end}", edit.passage.text().trim_end());
        edit.passage.retype(&edit.base, &text, text.len());
        field.clone().update(cx, |f, cx| {
            f.set_text(text, cx);
            f.select(selection, cx);
        });
        self.guide_text(cx);
    }

    /// The field no longer shows once the editing has ended.
    pub(super) fn leave_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.typed.now.is_none() && self.typed.field.as_ref().is_some_and(|(f, _)| f.read(cx).is_focused(window)) {
            self.focus.focus(window, cx);
        }
    }

    /// What takes the keys while text of a page is being edited.
    pub(super) fn typed_field(&self) -> Option<&Entity<Field>> {
        self.typed.now.as_ref()?;
        self.typed.field.as_ref().map(|f| &f.0)
    }

    /// Where the mouse is in that text, from its top left in window pixels, if it is there.
    pub(super) fn mouse_in_typed(&self) -> Option<Point<Pixels>> {
        self.mouse_over_text().filter(|m| m.1).map(|m| m.0)
    }

    pub(super) fn focus_text(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((field, _)) = self.typed.field.as_ref().filter(|_| self.typed.now.is_some()) else { return false };
        field.focus_handle(cx).focus(window, cx);
        true
    }

    // Looks

    /// Changes how the selected part looks. Whether text is being edited.
    fn restyle_text(&mut self, change: impl Fn(Looks) -> Restyle, cx: &mut Context<Self>) -> bool {
        let part = self.selection_in_text(cx);
        let Some(edit) = &mut self.typed.now else { return false };
        if !part.is_empty()
            && let Some(now) = edit.passage.looks(&edit.base, part.clone())
        {
            edit.passage.restyle(&edit.base, part, change(now));
            self.show_typed(cx);
        }
        true
    }

    /// The colour of what is selected in it, if text of a page is being edited.
    pub(super) fn text_color(&mut self, cx: &App) -> Option<Rgb> {
        let part = self.selection_in_text(cx);
        let edit = self.typed.now.as_mut()?;
        Some(edit.passage.looks(&edit.base, part)?.color.unwrap_or_default())
    }

    pub(super) fn color_text(&mut self, c: Rgb, cx: &mut Context<Self>) -> bool {
        self.restyle_text(|_| Restyle::Color(c), cx)
    }

    /// The keys for bold and italic.
    pub(super) fn toggle_text_face(&mut self, bold: bool, cx: &mut Context<Self>) -> bool {
        self.restyle_text(|now| if bold { Restyle::Bold(!now.bold) } else { Restyle::Italic(!now.italic) }, cx)
    }

    fn step_text_size(&mut self, by: f32, cx: &mut Context<Self>) {
        // Whole numbers, whatever it was.
        let next = move |now: f32| if by > 0.0 { (now + 1.01).floor() } else { (now - 1.01).ceil() }.clamp(1.0, 400.0);
        self.restyle_text(|now| Restyle::Size(next(now.size)), cx);
    }

    /// Beside the selected text: how it looks.
    pub(super) fn text_card(&mut self, t: Theme, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let part = self.selection_in_text(cx);
        let edit = self.typed.now.as_mut().filter(|e| !e.selecting && !part.is_empty())?;
        let now = edit.passage.looks(&edit.base, part.clone())?;
        // Around the selected rows, so that it does not cover them.
        let rows = edit.passage.rows();
        let inside = |r: &&pdfrond::PassageRow| r.places.first().is_some_and(|p| p.0 < part.end) && r.places.last().is_some_and(|p| p.0 > part.start);
        let (mut from, mut to) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
        for row in rows.iter().filter(inside) {
            for (_, x) in row.places.iter().filter(|p| (part.start..=part.end).contains(&p.0)) {
                for y in [row.top, row.top + row.height] {
                    let p = edit.passage.to_page((*x, y));
                    (from, to) = ((from.0.min(p.0), from.1.min(p.1)), (to.0.max(p.0), to.1.max(p.1)));
                }
            }
        }
        let page = edit.page;
        let (from, to) = (self.on_view(page, from), self.on_view(page, to));
        if to.1 < 0.0 || from.1 > self.view.1 || from.0 > to.0 {
            return None;
        }
        const WIDE: f32 = 385.0;
        let left = ((from.0 + to.0 - WIDE) / 2.0).min(self.view.0 - SCROLLBAR - 8.0 - WIDE).max(8.0);
        // Above it, where it is not in the way of reading on, or else below.
        let above = from.1 > 58.0;
        let top = if above { from.1 - 52.0 } else { to.1 + 12.0 };
        let button = |id: &'static str, label: &'static str, tip: &'static str, on: bool| {
            div()
                .id(id)
                .size(px(30.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.0))
                .map(|d| if on { d.bg(t.pressed) } else { d.hover(|s| s.bg(t.hover)).active(|s| s.bg(t.pressed)) })
                .child(label)
                .tooltip(crate::style::tip(tip.into()))
        };
        let colors = self.colors(markup::STRONG, Some(now.color.unwrap_or_default()), true, markup::Opens::of(above), t, cx);
        let step = |by: f32| cx.listener(move |this, _: &ClickEvent, _, cx| this.step_text_size(by, cx));
        let size = format!("{}", (now.size * 10.0).round() / 10.0);
        let line = || div().w(px(1.0)).h(px(18.0)).mx(px(3.0)).bg(t.line);
        let card = div().id("text-card").absolute().left(px(left)).top(px(top)).p(px(4.0)).flex().items_center().gap(px(2.0));
        let card = card.rounded(px(10.0)).bg(t.panel).border_1().border_color(t.line).shadow_lg().occlude();
        Some(
            card.on_mouse_down(MouseButton::Left, |_, window, cx| {
                // The text keeps the focus.
                window.prevent_default();
                cx.stop_propagation();
            })
            .child(button("text-bold", "B", "Bold (Ctrl+B)", now.bold).font_weight(FontWeight::BOLD).on_click(cx.listener(|this, _, _, cx| {
                this.toggle_text_face(true, cx);
            })))
            .child(button("text-italic", "I", "Italic (Ctrl+I)", now.italic).italic().on_click(cx.listener(|this, _, _, cx| {
                this.toggle_text_face(false, cx);
            })))
            .child(line())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .on_scroll(cx.listener(|this, e: &ScrollEvent, _, cx| {
                        cx.stop_propagation();
                        let by = this.markup.wheel.turned(e);
                        if by != 0.0 {
                            this.step_text_size(by, cx);
                        }
                    }))
                    .child(icon_button("minus", "Smaller text", Look::Normal, t).on_click(step(-1.0)))
                    .child(div().min_w(px(30.0)).text_center().child(size))
                    .child(icon_button("plus", "Larger text", Look::Normal, t).on_click(step(1.0))),
            )
            .child(line())
            .child(colors),
        )
    }

    // What is shown

    /// Draws the part of the page around the text, if that changed since the last time.
    fn picture_text(&mut self) {
        let scale = self.zoom * self.pixels;
        let Some(document) = self.document.clone() else { return };
        let Some(edit) = &mut self.typed.now else { return };
        let fresh = edit.shown.as_ref().is_some_and(|d| Arc::ptr_eq(d, &document)) && edit.picture.as_ref().is_none_or(|p| p.2 == scale);
        // Until something changes, the page shows the same.
        if edit.slow || fresh || edit.shown.is_none() && !edit.passage.is_changed() {
            return;
        }
        edit.shown = Some(document.clone());
        let (area, _) = float::area_of(edit.passage.rect(), document.page_size(edit.page), scale);
        if area[2] == 0 || area[3] == 0 {
            return;
        }
        let started = Instant::now();
        let Ok(mut r) = document.render_area(edit.page, scale, area) else { return };
        // GPUI wants BGRA.
        r.rgba.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
        let Some(pixels) = image::RgbaImage::from_raw(r.width, r.height, r.rgba) else { return };
        let image = Arc::new(RenderImage::new([image::Frame::new(pixels)]));
        let old = edit.picture.replace((image, area, scale));
        self.retired.extend(old.map(|p| p.0));
        if started.elapsed() > SLOW {
            // From now on, the page itself catches up. Until then, the picture stays.
            edit.slow = true;
            let (page, picture) = (edit.page, edit.picture.take());
            self.redraw_page(page);
            if let Some((image, area, scale)) = picture {
                self.keep_until_drawn(page, Kept::Part(image, area, scale));
            }
        }
    }

    /// Part of a page as a picture that was drawn before.
    pub(super) fn draw_part(&self, image: &Arc<RenderImage>, area: [u32; 4], scale: f32) -> AnyElement {
        let exact = scale == self.zoom * self.pixels;
        let [x, y, w, h] = area.map(|v| if exact { px(v as f32 / self.pixels) } else { px(v as f32 / scale * self.zoom) });
        img(image.clone()).absolute().left(x).top(y).w(w).h(h).object_fit(ObjectFit::Fill).into_any_element()
    }

    /// Follows the text and the zoom. Called before each frame.
    pub(super) fn update_text(&mut self, cx: &mut Context<Self>) {
        if self.typed.now.is_none() {
            return;
        }
        self.picture_text();
        // The zoom may be different.
        self.guide_text(cx);
        let selection = self.selection_in_text(cx);
        let Some((field, _)) = &self.typed.field else { return };
        let (cursor, selected) = field.read(cx).marks();
        let (wrong, _) = self.wrong_words(cx);
        let zoom = self.zoom;
        let Some(edit) = &mut self.typed.now else { return };
        edit.known.1 = selection.clone();
        edit.ink = edit.passage.looks(&edit.base, selection).and_then(|l| l.color).unwrap_or_default();
        let first = edit.passage.rows().first().map_or(0.0, |r| r.top);
        let at = |p: Point<Pixels>| edit.passage.to_page((f32::from(p.x) / zoom, f32::from(p.y) / zoom + first));
        let corners = |b: &Bounds<Pixels>| [b.origin, b.top_right(), b.bottom_right(), b.bottom_left()].map(at);
        edit.selected = selected.iter().map(corners).collect();
        edit.wrong = wrong.iter().map(corners).collect();
        edit.cursor = cursor.map(|c| [at(c.origin), at(c.bottom_left())]);
    }

    /// The text being edited, with the cursor or what is selected.
    pub(super) fn draw_typing_over(&self, page: usize, t: Theme) -> Vec<AnyElement> {
        let Some(edit) = self.typed.now.as_ref().filter(|t| t.page == page) else { return vec![] };
        let zoom = self.zoom;
        let at = move |p: Spot| (p.0 * zoom, p.1 * zoom);
        let picture = edit.picture.as_ref();
        let mut out: Vec<AnyElement> = picture.map(|(image, area, scale)| self.draw_part(image, *area, *scale)).into_iter().collect();
        // What belongs to the text, so that it is clear where it is and that it is being changed.
        let [l, top, r, b] = self.text_frame(edit);
        let frame = [(l, top), (r, top), (r, b), (l, b), (l, top)].map(|p| at(edit.passage.to_page(p)));
        let handles: Vec<(Part, Spot)> = self.text_handles(edit).into_iter().map(|h| (h.0, at(h.1))).collect();
        let knob = handles.iter().find(|h| h.0 == Part::Knob).map(|h| [at(edit.passage.to_page(((l + r) / 2.0, top))), h.1]);
        out.push(lines(move |to| std::iter::once(frame.map(to).to_vec()).chain(knob.map(|k| k.map(to).to_vec())).collect(), 1.0, t.accent));
        out.extend(handles.into_iter().map(|(part, p)| {
            if part == Part::Knob {
                return markup::turning_knob(p, t).into_any_element();
            }
            let dot = div().absolute().left(px(p.0 - 5.0)).top(px(p.1 - 5.0)).size(px(10.0)).rounded(px(2.0));
            dot.bg(white()).border(px(1.5)).border_color(t.accent).into_any_element()
        }));
        if !edit.wrong.is_empty() {
            let waves: Vec<Vec<Spot>> = edit.wrong.iter().map(|c| super::spelling::wave_between(c.map(at))).collect();
            out.push(lines(move |to| waves.iter().map(|w| w.iter().map(|p| to(*p)).collect()).collect(), 1.0, super::spelling::WAVE.into()));
        }
        out.push(markup::areas(edit.selected.iter().map(|s| s.map(at)).collect(), rgba(0x2a7fff50).into()));
        out.extend(edit.cursor.map(|c| lines(move |to| vec![c.map(|p| to(at(p))).to_vec()], 1.5, markup::color(edit.ink))));
        out
    }

    /// The field itself, which only takes the keys. It is not inside the pages, whose keys would get in the way.
    pub(super) fn draw_text_field(&mut self) -> Option<Div> {
        let edit = self.typed.now.as_ref()?;
        let first = edit.passage.rows().first().map_or(0.0, |r| r.top);
        let (left, top) = self.on_view(edit.page, edit.passage.to_page((0.0, first)));
        let (field, _) = self.typed.field.as_ref()?;
        Some(div().absolute().left(px(left)).top(px(top)).w(px(200.0)).child(field.clone()))
    }
}
