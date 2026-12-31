//! A text field of one or more lines, adapted from the `input` example of GPUI (Apache-2.0).
use crate::style::bind;
use gpui::{
    App, AvailableSpace, Bounds, ClipboardItem, Context, CursorStyle, ElementId, ElementInputHandler, Entity, EntityInputHandler,
    EventEmitter, FocusHandle, Focusable, GlobalElementId, KeyBinding, LayoutId, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point, SharedString, Size, Style, TextRun, UTF16Selection, WrappedLine,
    UnderlineStyle, Window, actions, fill, point, prelude::*, px, relative, rgba, size,
};
use std::ops::Range;
use std::sync::Arc;
#[cfg(not(target_family = "wasm"))]
use std::time::Instant;
#[cfg(target_family = "wasm")]
use web_time::Instant;
use unicode_segmentation::*;

actions!(
    field,
    [Backspace, Delete, Left, Right, SelectLeft, SelectRight, SelectAll, SelectHome, SelectEnd, Home, End, Paste, Cut, Copy, Enter, ShiftEnter, Escape, Up, Down,
     SelectUp, SelectDown, Submit, Tab, ShiftTab, WordLeft, WordRight, SelectWordLeft, SelectWordRight, EraseWord, DeleteWord, EraseRow]
);

/// The keys that work while a field has the focus.
pub fn keys(cx: &App) -> Vec<KeyBinding> {
    macro_rules! bind {
        ($($key:literal $action:ident),* $(,)?) => { vec![$(bind($key, Box::new($action), Some("Field"), cx)),*] };
    }
    let mut keys = bind![
        "backspace" Backspace, "delete" Delete, "left" Left, "right" Right, "shift-left" SelectLeft,
        "shift-right" SelectRight, "secondary-a" SelectAll, "shift-home" SelectHome, "shift-end" SelectEnd, "home" Home,
        "end" End, "secondary-x" Cut, "secondary-c" Copy, "enter" Enter,
        "shift-enter" ShiftEnter, "escape" Escape, "up" Up, "down" Down, "shift-up" SelectUp, "shift-down" SelectDown,
        "secondary-enter" Submit, "tab" Tab, "shift-tab" ShiftTab,
    ];
    // Macs go by words with Option, and to the start of the line with Cmd, also in a browser.
    if gpui::Modifiers::secondary_key(cx).platform {
        keys.extend(bind![
            "alt-backspace" EraseWord, "alt-delete" DeleteWord, "alt-left" WordLeft, "alt-right" WordRight, "shift-alt-left" SelectWordLeft,
            "shift-alt-right" SelectWordRight, "cmd-backspace" EraseRow, "cmd-left" Home, "cmd-right" End, "shift-cmd-left" SelectHome,
            "shift-cmd-right" SelectEnd,
        ]);
    } else {
        keys.extend(bind![
            "ctrl-backspace" EraseWord, "ctrl-delete" DeleteWord, "ctrl-left" WordLeft, "ctrl-right" WordRight,
            "ctrl-shift-left" SelectWordLeft, "ctrl-shift-right" SelectWordRight,
        ]);
    }
    // A browser gives a field what is pasted by itself, without asking the user first.
    #[cfg(not(target_family = "wasm"))]
    keys.extend(bind!["secondary-v" Paste]);
    keys
}

pub struct Field {
    focus_handle: FocusHandle,
    content: SharedString,
    placeholder: SharedString,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    last_layout: Option<Layout>,
    last_bounds: Option<Bounds<Pixels>>,
    is_selecting: bool,
    /// Shows dots, for passwords.
    pub masked: bool,
    /// Wraps, grows with its text, and takes line breaks.
    pub multiline: bool,
    /// The most characters it takes.
    pub longest: Option<usize>,
    /// Where text on a single line goes: 0 for left, 1 for right.
    pub align: f32,
    /// Where characters are if something else draws the text, the selection and the cursor. The field then only takes keys.
    pub guide: Option<Arc<Placed>>,
    /// What the cursor goes past as if it was one character, such as what stands for the number of a page.
    pub wholes: &'static [&'static str],
    /// How far it is scrolled to show the cursor.
    scroll: Point<Pixels>,
    /// Its text can be selected and copied, and not changed.
    pub read_only: bool,
    /// When the cursor last moved. From then on it blinks.
    moved: Instant,
    /// Draws again whenever the cursor comes or goes, while the field has the focus.
    blinking: Option<gpui::Task<()>>,
}

/// How long the cursor shows, and then does not.
const BLINK: std::time::Duration = std::time::Duration::from_millis(530);

/// Text laid out elsewhere.
#[derive(Default, PartialEq)]
pub struct Placed {
    /// Where characters start, and how far from the left. The last of each row is its end.
    pub rows: Vec<Vec<(usize, Pixels)>>,
    /// The height of each.
    pub row: Pixels,
    /// Where each begins and how high it is, if they are not alike.
    pub tops: Vec<(Pixels, Pixels)>,
}

impl Placed {
    /// The row that a character is on, and how far from the left.
    fn find(&self, index: usize) -> (usize, Pixels) {
        let row = self.rows.iter().rposition(|r| r.first().is_some_and(|p| p.0 <= index)).unwrap_or(0);
        let place = self.rows.get(row).and_then(|r| r.iter().rfind(|p| p.0 <= index));
        (row, place.map_or(px(0.0), |p| p.1))
    }

    /// The top and the height of a row.
    fn place(&self, row: usize) -> (Pixels, Pixels) {
        self.tops.get(row).copied().unwrap_or((self.row * row as f32, self.row))
    }

    fn position(&self, index: usize) -> Point<Pixels> {
        let (row, x) = self.find(index);
        point(x, self.place(row).0)
    }

    fn index(&self, at: Point<Pixels>) -> usize {
        let last = self.rows.len().saturating_sub(1);
        // Between two rows, the nearer one.
        let middle = |i: usize| (self.tops[i].0 + self.tops[i].1 + self.tops[i + 1].0) / 2.0;
        let row = if self.tops.is_empty() {
            ((at.y / self.row).max(0.0) as usize).min(last)
        } else {
            (0..last.min(self.tops.len() - 1)).find(|i| at.y < middle(*i)).unwrap_or(last)
        };
        self.index_on(row, at)
    }

    /// The character on a row that is nearest from left to right.
    fn index_on(&self, row: usize, at: Point<Pixels>) -> usize {
        let Some(places) = self.rows.get(row) else { return 0 };
        // The end of a row that goes on below is already on the next one.
        let goes_on = self.rows.get(row + 1).and_then(|r| r.first()).map(|p| p.0) == places.last().map(|p| p.0);
        let places = &places[..places.len() - if goes_on && places.len() > 1 { 1 } else { 0 }];
        places.iter().min_by(|a, b| f32::from(a.1 - at.x).abs().total_cmp(&f32::from(b.1 - at.x).abs())).map_or(0, |p| p.0)
    }

    /// The first or last place on the row of a character.
    fn edge(&self, index: usize, end: bool) -> usize {
        let row = self.find(index).0;
        let Some(places) = self.rows.get(row) else { return 0 };
        let goes_on = self.rows.get(row + 1).and_then(|r| r.first()).map(|p| p.0) == places.last().map(|p| p.0);
        let last = places.len().saturating_sub(if goes_on && places.len() > 1 { 2 } else { 1 });
        places.get(if end { last } else { 0 }).map_or(0, |p| p.0)
    }

    fn rects(&self, range: Range<usize>) -> Vec<Bounds<Pixels>> {
        let mut out = vec![];
        for (i, places) in self.rows.iter().enumerate() {
            let inside = places.iter().filter(|p| (range.start..=range.end).contains(&p.0)).map(|p| p.1);
            let (from, to) = inside.fold((px(f32::MAX), px(f32::MIN)), |(a, b), x| (a.min(x), b.max(x)));
            if to > from {
                let (top, height) = self.place(i);
                out.push(Bounds::from_corners(point(from, top), point(to, top + height)));
            }
        }
        out
    }
}

/// How text looks where a field is. Only known while the elements around it are laid out.
#[derive(Clone, Copy)]
struct Looks {
    size: Pixels,
    row: Pixels,
}

impl Looks {
    fn of(window: &Window) -> Looks {
        Looks { size: window.text_style().font_size.to_pixels(window.rem_size()), row: window.line_height() }
    }
}

/// The lines as drawn. Each starts after a line break in the text and may wrap into several rows.
struct Layout {
    /// With where they start in the text.
    lines: Vec<(usize, WrappedLine)>,
    row: Pixels,
    guide: Option<Arc<Placed>>,
}

impl Layout {
    fn new(text: SharedString, runs: &[TextRun], width: Option<Pixels>, looks: Looks, window: &Window) -> Layout {
        let shaped = window.text_system().shape_text(text, looks.size, runs, width, None).unwrap_or_default();
        let mut start = 0;
        let lines = shaped.into_iter().map(|line| {
            let at = start;
            start += line.len() + 1;
            (at, line)
        });
        Layout { lines: lines.collect(), row: looks.row, guide: None }
    }

    /// The top of a line, from that of the field.
    fn top(&self, line: usize) -> Pixels {
        self.lines[..line].iter().map(|(_, l)| l.size(self.row).height).fold(px(0.0), |a, b| a + b)
    }

    fn width(&self) -> Pixels {
        self.lines.iter().map(|(_, l)| l.size(self.row).width).fold(px(0.0), |a, b| a.max(b))
    }

    fn height(&self) -> Pixels {
        if let Some(guide) = &self.guide {
            let (top, height) = guide.place(guide.rows.len().max(1) - 1);
            return top + height;
        }
        self.top(self.lines.len()).max(self.row)
    }

    /// The top left of the place before a character.
    fn position(&self, index: usize) -> Point<Pixels> {
        if let Some(guide) = &self.guide {
            return guide.position(index);
        }
        let Some(line) = self.lines.iter().rposition(|(start, _)| *start <= index) else { return Default::default() };
        let (start, shaped) = &self.lines[line];
        let within = shaped.position_for_index((index - start).min(shaped.len()), self.row).unwrap_or_default();
        point(within.x, within.y + self.top(line))
    }

    /// The character nearest to a position.
    fn index(&self, at: Point<Pixels>) -> usize {
        if let Some(guide) = &self.guide {
            return guide.index(at);
        }
        let line = (0..self.lines.len()).rev().find(|i| self.top(*i) <= at.y).unwrap_or(0);
        let Some((start, shaped)) = self.lines.get(line) else { return 0 };
        let lowest = shaped.size(self.row).height - px(1.0);
        let within = point(at.x, (at.y - self.top(line)).clamp(px(0.0), lowest));
        let (Ok(index) | Err(index)) = shaped.closest_index_for_position(within, self.row);
        start + index
    }

    /// The rectangles of the rows a range covers.
    fn rects(&self, range: Range<usize>) -> Vec<Bounds<Pixels>> {
        let mut out = vec![];
        for (i, (start, line)) in self.lines.iter().enumerate() {
            let breaks = line.wrap_boundaries().iter().filter_map(|b| Some(line.runs().get(b.run_ix)?.glyphs.get(b.glyph_ix)?.index));
            let edges: Vec<usize> = std::iter::once(0).chain(breaks).chain([line.len()]).collect();
            for (row, edge) in edges.windows(2).enumerate() {
                let (from, to) = (range.start.max(start + edge[0]), range.end.min(start + edge[1]));
                if from < to {
                    let x = |index: usize| line.unwrapped_layout.x_for_index(index) - line.unwrapped_layout.x_for_index(edge[0]);
                    let top = self.top(i) + self.row * row as f32;
                    out.push(Bounds::from_corners(point(x(from - start), top), point(x(to - start), top + self.row)));
                }
            }
        }
        out
    }
}

/// Where the word before a place starts, going past any spaces. A run of other signs counts as one too.
fn word_before(text: &str, at: usize) -> usize {
    let text = &text[..at];
    let end = text.trim_end_matches([' ', '\t', '\u{a0}']).len();
    // A line break is only taken by itself.
    let last = text[..end].split_word_bound_indices().next_back();
    match last {
        Some((_, "\n" | "\r\n")) if end < at => end,
        Some((start, word)) if !word.contains(char::is_alphanumeric) && !word.contains('\n') => {
            text[..start + word.len()].trim_end_matches(|c: char| !c.is_alphanumeric() && !c.is_whitespace()).len()
        }
        Some((start, _)) => start,
        None => 0,
    }
}

/// Where the word after a place ends.
fn word_after(text: &str, at: usize) -> usize {
    let rest = &text[at..];
    let start = rest.len() - rest.trim_start_matches([' ', '\t', '\u{a0}']).len();
    let first = rest[start..].split_word_bounds().next().unwrap_or_default();
    at + match first {
        "\n" | "\r\n" if start > 0 => start,
        word if !word.is_empty() && !word.contains(char::is_alphanumeric) && !word.contains('\n') => {
            rest.len() - rest[start..].trim_start_matches(|c: char| !c.is_alphanumeric() && !c.is_whitespace()).len()
        }
        word => start + word.len(),
    }
}

/// A place in a text, or if it is inside something that counts as one character, the start or end of that.
fn around(text: &str, wholes: &[&str], at: usize, forward: bool) -> usize {
    let inside = wholes.iter().find_map(|w| {
        let from = (at + 1).saturating_sub(w.len());
        (from..at).find(|i| text.is_char_boundary(*i) && text[*i..].starts_with(w)).map(|i| i..i + w.len())
    });
    inside.map_or(at, |w| if forward { w.end } else { w.start })
}

/// What the owner of a field may react to.
pub enum FieldEvent {
    Changed,
    Enter { shift: bool },
    Escape,
    Tab { back: bool },
}

impl EventEmitter<FieldEvent> for Field {}

impl Field {
    pub fn new(placeholder: &'static str, cx: &mut Context<Self>) -> Self {
        Field {
            focus_handle: cx.focus_handle().tab_stop(true),
            content: "".into(),
            placeholder: placeholder.into(),
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            last_layout: None,
            last_bounds: None,
            is_selecting: false,
            masked: false,
            multiline: false,
            longest: None,
            align: 0.0,
            guide: None,
            wholes: &[],
            scroll: Point::default(),
            read_only: false,
            moved: Instant::now(),
            blinking: None,
        }
    }

    /// Whether the cursor shows at this moment.
    fn shows_cursor(&self) -> bool {
        !self.read_only && self.moved.elapsed().as_millis() / BLINK.as_millis() % 2 == 0
    }

    /// Starts or ends the blinking. Called with each frame.
    fn blink(&mut self, focused: bool, cx: &mut Context<Self>) {
        if !focused || self.read_only {
            self.blinking = None;
        } else if self.blinking.is_none() {
            self.moved = Instant::now();
            self.blinking = Some(cx.spawn(async move |this, cx| {
                while let Ok(left) = this.read_with(cx, |f, _| BLINK.as_millis() - f.moved.elapsed().as_millis() % BLINK.as_millis()) {
                    cx.background_executor().timer(std::time::Duration::from_millis(left as u64 + 2)).await;
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        return;
                    }
                }
            }));
        }
    }

    fn left(&mut self, _: &Left, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.previous_boundary(self.cursor_offset()), window, cx);
        } else {
            self.move_to(self.selected_range.start, window, cx)
        }
    }

    fn right(&mut self, _: &Right, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.next_boundary(self.selected_range.end), window, cx);
        } else {
            self.move_to(self.selected_range.end, window, cx)
        }
    }

    fn select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous_boundary(self.cursor_offset()), window, cx);
    }

    fn select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next_boundary(self.cursor_offset()), window, cx);
    }

    fn select_all(&mut self, _: &SelectAll, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, window, cx);
        self.select_to(self.content.len(), window, cx)
    }

    fn home(&mut self, _: &Home, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.row_edge(false), window, cx);
    }

    fn end(&mut self, _: &End, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.row_edge(true), window, cx);
    }

    fn select_home(&mut self, _: &SelectHome, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.row_edge(false), window, cx);
    }

    fn select_end(&mut self, _: &SelectEnd, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.row_edge(true), window, cx);
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let prev = self.previous_boundary(self.cursor_offset());
            if self.cursor_offset() == prev {
                return;
            }
            self.select_to(prev, window, cx)
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    /// Where the word before the cursor starts, or the one after it ends. In a password, that would tell where its words are.
    fn word_edge(&self, forward: bool) -> usize {
        let at = self.cursor_offset();
        let edge = match (self.masked, forward) {
            (true, false) => 0,
            (true, true) => self.content.len(),
            (false, false) => word_before(&self.content, at),
            (false, true) => word_after(&self.content, at),
        };
        around(&self.content, self.wholes, edge, forward)
    }

    /// Deletes up to a place, or what is selected.
    fn erase_to(&mut self, to: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            if self.cursor_offset() == to {
                return;
            }
            self.select_to(to, window, cx)
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let next = self.next_boundary(self.cursor_offset());
            if self.cursor_offset() == next {
                return;
            }
            self.select_to(next, window, cx)
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.is_selecting = true;
        window.request_virtual_keyboard();

        if event.modifiers.shift {
            self.select_to(self.index_for_mouse_position(event.position), window, cx);
        } else {
            self.move_to(self.index_for_mouse_position(event.position), window, cx)
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _window: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_selecting {
            self.select_to(self.index_for_mouse_position(event.position), window, cx);
        }
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(item) = cx.read_from_clipboard() {
            self.insert_pasted(item, window, cx);
        }
    }

    fn insert_pasted(&mut self, item: ClipboardItem, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = item.text() {
            self.replace_text_in_range(None, &if self.multiline { text.replace("\r\n", "\n") } else { text.replace("\n", " ") }, window, cx);
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() && !self.masked {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
        }
    }
    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() && !self.masked {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
            self.replace_text_in_range(None, "", window, cx)
        }
    }

    fn move_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        self.moved = Instant::now();
        self.selected_range = offset..offset;
        self.selection_reversed = false;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify()
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    fn index_for_mouse_position(&self, position: Point<Pixels>) -> usize {
        if self.content.is_empty() {
            return 0;
        }

        let (Some(bounds), Some(layout)) = (self.last_bounds.as_ref(), self.last_layout.as_ref()) else { return 0 };
        if position.y < bounds.top() {
            return 0;
        }
        if position.y > bounds.bottom() {
            return self.content.len();
        }
        layout.index(position - bounds.origin).min(self.content.len())
    }

    /// The place a number of rows further down.
    fn rows_away(&self, rows: f32) -> usize {
        let Some(layout) = self.last_layout.as_ref().filter(|_| self.multiline) else { return self.cursor_offset() };
        let from = layout.position(self.cursor_offset());
        if let Some(guide) = self.guide.as_ref().filter(|g| !g.tops.is_empty()) {
            let row = guide.find(self.cursor_offset()).0 as f32 + rows;
            return match row {
                r if r < 0.0 => 0,
                r if r as usize >= guide.rows.len() => self.content.len(),
                r => guide.index_on(r as usize, from).min(self.content.len()),
            };
        }
        let y = from.y + layout.row * (rows + 0.5);
        if y < px(0.0) {
            0
        } else if y > layout.height() {
            self.content.len()
        } else {
            layout.index(point(from.x, y)).min(self.content.len())
        }
    }

    fn new_line(&mut self, shift: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.multiline && !self.read_only {
            self.replace_text_in_range(None, "\n", window, cx);
        } else {
            cx.emit(FieldEvent::Enter { shift });
        }
    }

    /// The row the cursor is in, from edge to edge.
    fn row_edge(&self, end: bool) -> usize {
        if let Some(guide) = &self.guide {
            return guide.edge(self.cursor_offset(), end).min(self.content.len());
        }
        let all = if end { self.content.len() } else { 0 };
        let Some(layout) = self.last_layout.as_ref().filter(|_| self.multiline) else { return all };
        let y = layout.position(self.cursor_offset()).y + layout.row / 2.0;
        layout.index(point(if end { px(1e6) } else { px(0.0) }, y)).min(self.content.len())
    }

    fn select_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        self.moved = Instant::now();
        if self.selection_reversed {
            self.selected_range.start = offset
        } else {
            self.selected_range.end = offset
        };
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify()
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut utf8_offset = 0;
        let mut utf16_count = 0;

        for ch in self.content.chars() {
            if utf16_count >= offset {
                break;
            }
            utf16_count += ch.len_utf16();
            utf8_offset += ch.len_utf8();
        }

        utf8_offset
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let mut utf16_offset = 0;
        let mut utf8_count = 0;

        for ch in self.content.chars() {
            if utf8_count >= offset {
                break;
            }
            utf8_count += ch.len_utf8();
            utf16_offset += ch.len_utf16();
        }

        utf16_offset
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range_utf16: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range_utf16.start)..self.offset_from_utf16(range_utf16.end)
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        let before = self.content
            .grapheme_indices(true)
            .rev()
            .find_map(|(idx, _)| (idx < offset).then_some(idx))
            .unwrap_or(0);
        around(&self.content, self.wholes, before, false)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        let after = self.content
            .grapheme_indices(true)
            .find_map(|(idx, _)| (idx > offset).then_some(idx))
            .unwrap_or(self.content.len());
        around(&self.content, self.wholes, after, true)
    }

    pub fn text(&self) -> &str {
        &self.content
    }

    pub fn set_placeholder(&mut self, text: impl Into<SharedString>) {
        self.placeholder = text.into();
    }

    /// Replaces the text without reporting a change.
    pub fn set_text(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.content = text.into();
        self.selected_range = self.content.len()..self.content.len();
        self.selection_reversed = false;
        self.marked_range = None;
        cx.notify();
    }

    pub fn selection(&self) -> Range<usize> {
        self.selected_range.clone()
    }

    /// The range has to be one that `selection` gave for the same text.
    pub fn select(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        self.selected_range = range;
        self.selection_reversed = false;
        cx.notify();
    }

    /// Focuses the field and selects what is in it.
    pub fn take_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_handle.focus(window, cx);
        self.move_to(0, window, cx);
        self.select_to(self.content.len(), window, cx);
    }

    /// A press where a guide says that text is, from its top left.
    pub fn press(&mut self, at: Point<Pixels>, shift: bool, clicks: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(guide) = self.guide.clone() else { return };
        self.focus_handle.focus(window, cx);
        let index = guide.index(at).min(self.content.len());
        match clicks {
            _ if shift => self.select_to(index, window, cx),
            0 | 1 => self.move_to(index, window, cx),
            2 => {
                let word = self.content.split_word_bound_indices().rfind(|(i, _)| *i <= index).map(|(i, w)| i..i + w.len());
                let word = word.unwrap_or(index..index);
                self.move_to(around(&self.content, self.wholes, word.start, false), window, cx);
                self.select_to(around(&self.content, self.wholes, word.end, true), window, cx);
            }
            _ => {
                self.move_to(0, window, cx);
                self.select_to(self.content.len(), window, cx);
            }
        }
    }

    /// Selects from where the last press was.
    pub fn drag(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(guide) = self.guide.clone() {
            self.select_to(guide.index(at).min(self.content.len()), window, cx);
        }
    }

    /// Where the cursor is, as a byte of the text.
    pub fn cursor(&self) -> usize {
        self.cursor_offset()
    }

    /// The cursor and what is selected, from the top left of the text that a guide is for.
    pub fn marks(&self) -> (Option<Bounds<Pixels>>, Vec<Bounds<Pixels>>) {
        let Some(guide) = &self.guide else { return Default::default() };
        if self.selected_range.is_empty() && !self.shows_cursor() {
            return Default::default();
        }
        if self.selected_range.is_empty() {
            let height = guide.place(guide.find(self.cursor_offset()).0).1;
            return (Some(Bounds::new(guide.position(self.cursor_offset()), size(px(1.0), height))), vec![]);
        }
        (None, guide.rects(self.selected_range.clone()))
    }

    /// The rows that a range covers, from the top left of the text that a guide is for.
    pub fn rects(&self, range: Range<usize>) -> Vec<Bounds<Pixels>> {
        self.guide.as_ref().map(|g| g.rects(range)).unwrap_or_default()
    }

    /// Replaces a part of the text as if it was typed.
    pub fn replace(&mut self, range: Range<usize>, new: &str, window: &mut Window, cx: &mut Context<Self>) {
        let range = self.range_to_utf16(&range);
        self.replace_text_in_range(Some(range), new, window, cx);
    }

    pub fn is_focused(&self, window: &Window) -> bool {
        self.focus_handle.is_focused(window)
    }
}

impl EntityInputHandler for Field {
    /// What the browser pastes.
    fn paste(&mut self, item: ClipboardItem, window: &mut Window, cx: &mut Context<Self>) {
        self.insert_pasted(item, window, cx);
    }

    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.content[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected_range),
            reversed: self.selection_reversed,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_range = self.range_from_utf16(&range_utf16);
        self.selection_reversed = false;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn text_length_utf16(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.content.encode_utf16().count())
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked_range = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.emit(FieldEvent::Changed);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.read_only {
            return;
        }
        self.moved = Instant::now();
        let range = range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());

        let new_text = self.fitting(&range, new_text);
        self.content =
            (self.content[0..range.start].to_owned() + new_text + &self.content[range.end..])
                .into();
        self.selected_range = range.start + new_text.len()..range.start + new_text.len();
        self.selection_reversed = false;
        self.marked_range.take();
        window.notify_text_input_changed(&self.focus_handle);
        cx.emit(FieldEvent::Changed);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.read_only {
            return;
        }
        self.moved = Instant::now();
        let range = range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());

        let new_text = self.fitting(&range, new_text);
        self.content =
            (self.content[0..range.start].to_owned() + new_text + &self.content[range.end..])
                .into();
        if !new_text.is_empty() {
            self.marked_range = Some(range.start..range.start + new_text.len());
        } else {
            self.marked_range = None;
        }
        let insertion_start_utf16 = self.offset_to_utf16(range.start);
        let inserted_length_utf16 = new_text.encode_utf16().count();
        self.selected_range = new_selected_range_utf16
            .map(|selected| {
                self.range_from_utf16(
                    &(insertion_start_utf16 + selected.start.min(inserted_length_utf16)
                        ..insertion_start_utf16 + selected.end.min(inserted_length_utf16)),
                )
            })
            .unwrap_or_else(|| range.start + new_text.len()..range.start + new_text.len());
        self.selection_reversed = false;

        window.notify_text_input_changed(&self.focus_handle);
        cx.emit(FieldEvent::Changed);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let layout = self.last_layout.as_ref()?;
        let range = self.range_from_utf16(&range_utf16);
        let (from, to) = (layout.position(range.start), layout.position(range.end));
        // Only its first row, if there are several.
        let right = if to.y == from.y { to.x } else { bounds.size.width };
        Some(Bounds::from_corners(bounds.origin + from, bounds.origin + point(right, from.y + layout.row)))
    }

    fn selection_bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        self.bounds_for_range(range_utf16, bounds, window, cx)
            .into_iter()
            .collect()
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let within = self.last_bounds?.localize(&point)?;
        let index = self.last_layout.as_ref()?.index(within).min(self.content.len());
        Some(self.offset_to_utf16(index))
    }
}

struct TextElement {
    input: Entity<Field>,
}

struct PrepaintState {
    layout: Option<Layout>,
    cursor: Option<PaintQuad>,
    selection: Vec<PaintQuad>,
    /// Around all of the text, whether it shows or not.
    bounds: Bounds<Pixels>,
}

impl Field {
    /// As much of new text as there is room for.
    fn fitting<'a>(&self, range: &Range<usize>, new: &'a str) -> &'a str {
        let Some(longest) = self.longest else { return new };
        let others = self.content[..range.start].chars().count() + self.content[range.end..].chars().count();
        let end = new.char_indices().nth(longest.saturating_sub(others)).map_or(new.len(), |(i, _)| i);
        &new[..end]
    }

    /// The text to draw, with its colour and the marks of input methods.
    fn runs(&self, window: &Window) -> (SharedString, Vec<TextRun>) {
        let style = window.text_style();
        // A dot for each byte would be wrong to look at, but an asterisk keeps indices the same.
        let content: SharedString = if self.masked { "*".repeat(self.content.len()).into() } else { self.content.clone() };
        let (text, color) =
            if content.is_empty() { (self.placeholder.clone(), style.color.opacity(0.45)) } else { (content, style.color) };
        let run = |len: usize| TextRun { len, font: style.font(), color, background_color: None, underline: None, strikethrough: None };
        let runs = match self.marked_range.clone().filter(|m| m.end <= text.len()) {
            Some(marked) => {
                let underline = Some(UnderlineStyle { color: Some(color), thickness: px(1.0), wavy: false });
                vec![run(marked.start), TextRun { underline, ..run(marked.len()) }, run(text.len() - marked.end)]
            }
            None => vec![run(text.len())],
        };
        (text, runs.into_iter().filter(|r| r.len > 0).collect())
    }
}

impl Element for TextElement {
    type RequestLayoutState = ();
    type PrepaintState = PrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        if self.input.read(cx).multiline {
            let input = self.input.clone();
            // Measuring happens later, without the style of what is around it.
            let (looks, (text, runs)) = (Looks::of(window), input.read(cx).runs(window));
            let measure = move |known: Size<Option<Pixels>>, space: Size<AvailableSpace>, window: &mut Window, _: &mut App| {
                let width = known.width.or(match space.width {
                    AvailableSpace::Definite(w) => Some(w),
                    _ => None,
                });
                let height = Layout::new(text.clone(), &runs, width, looks, window).height();
                size(width.unwrap_or_default(), height)
            };
            return (window.request_measured_layout(style, measure), ());
        }
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let input = self.input.read(cx);
        if let Some(guide) = input.guide.clone() {
            let layout = Layout { lines: vec![], row: guide.row, guide: Some(guide) };
            return PrepaintState { layout: Some(layout), cursor: None, selection: vec![], bounds };
        }
        let (text, runs) = input.runs(window);
        let layout = Layout::new(text, &runs, input.multiline.then_some(bounds.size.width), Looks::of(window), window);
        let selected = input.selected_range.clone();
        let whole = size(if input.multiline { bounds.size.width } else { layout.width() }, layout.height());
        let scrolled;
        let origin = {
            // Only as far as needed to show the cursor.
            let at = layout.position(input.cursor_offset());
            let most = point((whole.width + px(2.0) - bounds.size.width).max(px(0.0)), (whole.height - bounds.size.height).max(px(0.0)));
            let mut scroll = input.scroll;
            scroll.x = scroll.x.min(at.x).max(at.x + px(2.0) - bounds.size.width).max(px(0.0)).min(most.x);
            scroll.y = scroll.y.min(at.y).max(at.y + layout.row - bounds.size.height).max(px(0.0)).min(most.y);
            let spare = (bounds.size.width - whole.width - px(1.0)).max(px(0.0)) * if input.multiline { 0.0 } else { input.align };
            scrolled = scroll;
            bounds.origin - scroll + point(spare, px(0.0))
        };
        let bounds = Bounds::new(origin, size(whole.width.max(bounds.size.width), whole.height.max(bounds.size.height)));
        let cursor = selected.is_empty().then(|| {
            let at = bounds.origin + layout.position(input.cursor_offset());
            fill(Bounds::new(at, size(px(1.), layout.row)), window.text_style().color)
        });
        let selection = layout.rects(selected).into_iter().map(|r| fill(r + bounds.origin, rgba(0x2a7fff50))).collect();
        self.input.update(cx, |input, _| input.scroll = scrolled);
        PrepaintState { layout: Some(layout), cursor, selection, bounds }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let bounds = prepaint.bounds;
        let focus_handle = self.input.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.input.clone()),
            cx,
        );
        // What was selected to be copied is not of interest later.
        // The one that was left keeps its selection for when it is used again, but only shows it then.
        let hidden = !focus_handle.is_focused(window);
        for quad in prepaint.selection.drain(..).filter(|_| !hidden) {
            window.paint_quad(quad)
        }
        let layout = prepaint.layout.take().expect("made just before");
        for (i, (_, line)) in layout.lines.iter().enumerate() {
            let at = bounds.origin + point(px(0.0), layout.top(i));
            let _ = line.paint(at, layout.row, gpui::TextAlign::Left, None, window, cx);
        }

        let focused = focus_handle.is_focused(window);
        self.input.update(cx, |input, cx| input.blink(focused, cx));
        if focused && self.input.read(cx).shows_cursor()
            && let Some(cursor) = prepaint.cursor.take()
        {
            window.paint_quad(cursor);
        }

        self.input.update(cx, |input, _cx| {
            input.last_layout = Some(layout);
            input.last_bounds = Some(bounds);
        });
    }
}

impl Render for Field {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        gpui::div()
            .w_full()
            .overflow_hidden()
            .key_context("Field")
            .track_focus(&self.focus_handle(cx))
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(|this, _: &EraseWord, window, cx| this.erase_to(this.word_edge(false), window, cx)))
            .on_action(cx.listener(|this, _: &DeleteWord, window, cx| this.erase_to(this.word_edge(true), window, cx)))
            .on_action(cx.listener(|this, _: &EraseRow, window, cx| this.erase_to(this.row_edge(false), window, cx)))
            .on_action(cx.listener(|this, _: &WordLeft, window, cx| this.move_to(this.word_edge(false), window, cx)))
            .on_action(cx.listener(|this, _: &WordRight, window, cx| this.move_to(this.word_edge(true), window, cx)))
            .on_action(cx.listener(|this, _: &SelectWordLeft, window, cx| this.select_to(this.word_edge(false), window, cx)))
            .on_action(cx.listener(|this, _: &SelectWordRight, window, cx| this.select_to(this.word_edge(true), window, cx)))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::select_home))
            .on_action(cx.listener(Self::select_end))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            // From the menus.
            .on_action(cx.listener(|this, _: &crate::viewer::CopyText, window, cx| this.copy(&Copy, window, cx)))
            .on_action(cx.listener(|this, _: &crate::viewer::PastePicture, window, cx| this.paste(&Paste, window, cx)))
            .on_action(cx.listener(|this, _: &crate::viewer::SelectAll, window, cx| this.select_all(&SelectAll, window, cx)))
            .when(self.guide.is_none(), |d| {
                d.cursor(CursorStyle::IBeam)
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
                    .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
                    .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
                    .on_mouse_move(cx.listener(Self::on_mouse_move))
            })
            .on_action(cx.listener(|this, _: &Enter, window, cx| this.new_line(false, window, cx)))
            .on_action(cx.listener(|this, _: &ShiftEnter, window, cx| this.new_line(true, window, cx)))
            .on_action(cx.listener(|_, _: &Tab, _, cx| cx.emit(FieldEvent::Tab { back: false })))
            .on_action(cx.listener(|_, _: &ShiftTab, _, cx| cx.emit(FieldEvent::Tab { back: true })))
            .on_action(cx.listener(|_, _: &Submit, _, cx| cx.emit(FieldEvent::Enter { shift: false })))
            .on_action(cx.listener(|this, _: &Up, window, cx| this.move_to(this.rows_away(-1.0), window, cx)))
            .on_action(cx.listener(|this, _: &Down, window, cx| this.move_to(this.rows_away(1.0), window, cx)))
            .on_action(cx.listener(|this, _: &SelectUp, window, cx| this.select_to(this.rows_away(-1.0), window, cx)))
            .on_action(cx.listener(|this, _: &SelectDown, window, cx| this.select_to(this.rows_away(1.0), window, cx)))
            .on_action(cx.listener(|_, _: &Escape, _, cx| cx.emit(FieldEvent::Escape)))
            .child(TextElement { input: cx.entity() })
    }
}

impl Focusable for Field {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn goes_by_words() {
        let back = |text: &str| text[..word_before(text, text.len())].to_string();
        assert_eq!([back("page numbers"), back("page numbers  "), back("page"), back("")], ["page ", "page ", "", ""]);
        assert_eq!([back("don't"), back("f(x) :="), back("a\n"), back("a\n  "), back("gr\u{fc}\u{df} dich")], ["", "f(x) ", "a", "a\n", "gr\u{fc}\u{df} "]);
        let on = |text: &str, at: usize| word_after(text, at);
        assert_eq!([on("page numbers", 0), on("page numbers", 4), on("a := b", 1), on("a\nb", 1), on("a  \nb", 1), on("a", 1)], [4, 12, 4, 2, 3, 1]);
        // Always at the edge of a character.
        for text in ["\u{1F469}\u{200D}\u{1F4BB} x", "\u{6f22}\u{5b57} \u{e4}", "..\u{e4}.."] {
            for at in (0..=text.len()).filter(|i| text.is_char_boundary(*i)) {
                assert!(text.is_char_boundary(word_before(text, at)) && text.is_char_boundary(word_after(text, at)), "{text} {at}");
            }
        }
    }

    #[test]
    fn some_words_count_as_one_character() {
        let (text, wholes) = ("\u{e4}{page}{pages}", ["{page}", "{pages}"]);
        let at = |i: usize| (around(text, &wholes, i, false), around(text, &wholes, i, true));
        assert_eq!([at(0), at(2), at(3), at(7), at(8), at(9), at(14), at(15)], [(0, 0), (2, 2), (2, 8), (2, 8), (8, 8), (8, 15), (8, 15), (15, 15)]);
    }

    #[test]
    fn follows_a_guide() {
        // "ab cd" broken after the space, then a line break and "e".
        let row = |places: &[(usize, f32)]| places.iter().map(|p| (p.0, px(p.1))).collect::<Vec<_>>();
        let rows = vec![row(&[(0, 0.0), (1, 10.0), (2, 20.0), (3, 30.0)]), row(&[(3, 0.0), (4, 10.0), (5, 20.0)]), row(&[(6, 0.0), (7, 10.0)])];
        let guide = Placed { rows, row: px(12.0), tops: vec![] };
        assert_eq!(guide.position(3), point(px(0.0), px(12.0)), "the break belongs to the next row");
        assert_eq!(guide.position(5), point(px(20.0), px(12.0)));
        assert_eq!(guide.index(point(px(99.0), px(2.0))), 2, "stays on its row");
        assert_eq!(guide.index(point(px(99.0), px(14.0))), 5);
        assert_eq!(guide.index(point(px(12.0), px(-5.0))), 1);
        assert_eq!(guide.index(point(px(4.0), px(99.0))), 6);
        assert_eq!(guide.rects(1..4).len(), 2);
        assert_eq!([guide.edge(1, false), guide.edge(1, true), guide.edge(4, false), guide.edge(4, true)], [0, 2, 3, 5]);
        // From right to left.
        let back = Placed { rows: vec![row(&[(0, 20.0), (2, 10.0), (4, 0.0)])], row: px(12.0), tops: vec![] };
        assert_eq!([back.edge(2, false), back.edge(2, true)], [0, 4]);
        assert_eq!(Placed { rows: vec![], row: px(12.0), tops: vec![] }.index(point(px(4.0), px(4.0))), 0);
    }
}
