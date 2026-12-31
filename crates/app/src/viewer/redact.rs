//! Redaction: areas are marked first, by dragging over text or around something, and then removed from the file all at once.
use super::markup::{Spot, Tool, bar, line_box};
use super::*;

/// The shortest side of an area in points.
const LEAST: f32 = 2.0;
/// Rows of text overlap a little, and only the row itself is meant.
const INSET: f32 = 0.08;

/// A marked part of a page, with what the page looked like then: its size and how far it is turned.
#[derive(Clone, Copy)]
struct Area {
    page: usize,
    rect: [f32; 4],
    size: (f32, f32),
    turn: u16,
}

#[derive(Clone, Copy)]
enum Action {
    /// Around something, from this point.
    Box(usize, Spot),
    /// Along the text, from this character.
    Text(usize, usize),
}

#[derive(Default)]
pub(super) struct Redaction {
    areas: Vec<Area>,
    /// How they were before each step, and after those that were undone.
    past: Vec<Vec<Area>>,
    future: Vec<Vec<Area>>,
    action: Option<Action>,
    /// Whether the panel that asks is open.
    asking: bool,
    working: bool,
}

impl Redaction {
    /// Follows pages to their new places. Areas on pages that are gone go too.
    pub(super) fn renumber(&mut self, to: &HashMap<usize, usize>) {
        let moved = |all: &Vec<Area>| all.iter().filter_map(|a| Some(Area { page: *to.get(&a.page)?, ..*a })).collect();
        self.areas = moved(&self.areas);
        self.past.iter_mut().chain(&mut self.future).for_each(|a| *a = moved(a));
    }

    /// Makes a step of a change, if it changes something.
    fn step(&mut self, before: Vec<Area>) {
        let same = before.len() == self.areas.len() && before.iter().zip(&self.areas).all(|(a, b)| (a.page, a.rect) == (b.page, b.rect));
        if !same {
            self.past.push(before);
            self.future.clear();
        }
    }

    /// Without any, and without steps, as they are redacted now or given up.
    fn forget(&mut self) {
        (self.areas, self.past, self.future) = Default::default();
    }
}

fn holds(r: [f32; 4], (x, y): Spot) -> bool {
    (r[0]..=r[2]).contains(&x) && (r[1]..=r[3]).contains(&y)
}

/// Numbers of pages in a sentence: "2, 3 and 7".
fn listed(pages: &[usize]) -> String {
    const MOST: usize = 6;
    let all: Vec<String> = pages.iter().take(MOST).map(|p| (p + 1).to_string()).collect();
    match (&all[..], pages.len().saturating_sub(MOST)) {
        ([one], 0) => format!("page {one}"),
        ([first @ .., last], 0) => format!("pages {} and {last}", first.join(", ")),
        (_, more) => format!("pages {} and {more} more", all.join(", ")),
    }
}

fn counted(count: usize) -> String {
    if count == 1 { "1 area".into() } else { format!("{count} areas") }
}

impl Viewer {
    pub(super) fn is_redacting(&self) -> bool {
        self.markup.tool() == Some(Tool::Redact)
    }

    /// Whether marking an area can be undone or done again, which only counts while the tool is in use.
    pub(super) fn can_step_marks(&self, redo: bool) -> bool {
        self.is_redacting() && !if redo { &self.redaction.future } else { &self.redaction.past }.is_empty()
    }

    pub(super) fn step_marks(&mut self, redo: bool, cx: &mut Context<Self>) -> bool {
        if !self.can_step_marks(redo) || self.redaction.working {
            return false;
        }
        let r = &mut self.redaction;
        let (from, to) = if redo { (&mut r.future, &mut r.past) } else { (&mut r.past, &mut r.future) };
        if let Some(areas) = from.pop() {
            to.push(std::mem::replace(&mut r.areas, areas));
        }
        cx.notify();
        true
    }

    /// The areas that still fit their pages, which can have been turned or resized since.
    fn redactions(&self) -> Vec<(usize, [f32; 4])> {
        let Some(document) = &self.document else { return vec![] };
        let fits = |a: &&Area| document.page_size(a.page) == a.size && document.page_turn(a.page) == a.turn;
        self.redaction.areas.iter().filter(fits).map(|a| (a.page, a.rect)).collect()
    }

    /// Asks about areas that are marked and not redacted yet, before the document goes anywhere. Whether there are some.
    pub(super) fn has_open_redactions(&mut self, cx: &mut Context<Self>) -> bool {
        let open = !self.redactions().is_empty();
        if open {
            self.redaction.asking = true;
            cx.notify();
        }
        open
    }

    fn mark_area(&mut self, page: usize, rect: [f32; 4]) {
        let Some(document) = &self.document else { return };
        let (w, h) = document.page_size(page);
        let rect = [rect[0].max(0.0), rect[1].max(0.0), rect[2].min(w), rect[3].min(h)];
        if rect[2] - rect[0] >= LEAST && rect[3] - rect[1] >= LEAST {
            self.redaction.areas.push(Area { page, rect, size: (w, h), turn: document.page_turn(page) });
        }
    }

    fn mark_text(&mut self, page: usize, range: std::ops::Range<usize>) {
        let Some(document) = &self.document else { return };
        let text = self.texts.get(&page).cloned().unwrap_or_else(|| document.page_text(page).into());
        let sideways = text.turn() % 2 == 1;
        for [l, t, r, b] in text.rects(range) {
            let (x, y) = if sideways { (INSET * (r - l), 0.0) } else { (0.0, INSET * (b - t)) };
            self.mark_area(page, [l + x, t + y, r - x, b - y]);
        }
    }

    // The mouse

    pub(super) fn redact_down(&mut self, e: &MouseDownEvent, cx: &mut Context<Self>) {
        self.message = None;
        cx.notify();
        if self.redaction.working {
            return;
        }
        let (page, x, y) = self.point_on_page(e.position);
        if let Some(i) = self.redaction.areas.iter().rposition(|a| a.page == page && holds(a.rect, (x, y))) {
            // The second press of a double click marks the word, and this would take it away again.
            if e.click_count == 1 {
                let before = self.redaction.areas.clone();
                self.redaction.areas.remove(i);
                self.redaction.step(before);
            }
            return;
        }
        let text = self.texts.get(&page).cloned();
        let over = text.filter(|text| text.is_over(x, y));
        if let (Some(text), 2) = (&over, e.click_count) {
            let before = self.redaction.areas.clone();
            self.mark_text(page, text.word(x, y));
            return self.redaction.step(before);
        }
        self.drag = Some(Drag::Markup);
        self.redaction.action = Some(match over {
            Some(text) if !e.modifiers.shift => Action::Text(page, text.position(x, y)),
            _ => Action::Box(page, (x, y)),
        });
    }

    /// The characters between where the mouse was pressed and where it is.
    pub(super) fn dragged_text(&self, page: usize, from: usize) -> std::ops::Range<usize> {
        let (x, y) = self.mouse_on(page);
        let to = self.texts.get(&page).map_or(from, |text| text.position(x, y));
        from.min(to)..from.max(to)
    }

    pub(super) fn redact_up(&mut self, cx: &mut Context<Self>) {
        let steps = self.redaction.areas.clone();
        match self.redaction.action.take() {
            Some(Action::Box(page, from)) => self.mark_area(page, self.dragged_rect(page, from, false)),
            Some(Action::Text(page, from)) => self.mark_text(page, self.dragged_text(page, from)),
            None => {}
        }
        self.redaction.step(steps);
        cx.notify();
    }

    /// Whether something at a point is marked already, which a press takes away again.
    pub(super) fn is_redacted_at(&self, page: usize, at: Spot) -> bool {
        self.redaction.areas.iter().any(|a| a.page == page && holds(a.rect, at))
    }

    pub(super) fn redact_cursor(&self) -> CursorStyle {
        let (page, x, y) = self.point_on_page(self.mouse);
        if self.is_redacted_at(page, (x, y)) {
            return CursorStyle::PointingHand;
        }
        let over = self.texts.get(&page).is_some_and(|text| text.is_over(x, y));
        if over { self.cursor_of_text(page) } else { CursorStyle::Crosshair }
    }

    /// The Escape key. Whether there was something to leave.
    pub(super) fn redact_release(&mut self, cx: &mut Context<Self>) -> bool {
        let was_busy = std::mem::take(&mut self.redaction.asking) || self.redaction.action.take().is_some();
        if was_busy {
            self.drag = None;
            cx.notify();
        }
        was_busy
    }

    // Applying

    fn mark_matches(&mut self, cx: &mut Context<Self>) {
        let hits: Vec<(usize, std::ops::Range<usize>)> =
            self.search.hits.iter().flat_map(|(page, hits)| hits.iter().map(|h| (*page, h.clone()))).collect();
        let start = self.redaction.areas.clone();
        for (page, range) in hits {
            let before = self.redaction.areas.len();
            self.mark_text(page, range);
            // Not what was marked already.
            let new = self.redaction.areas.split_off(before);
            let is_new = |a: &Area| !self.redaction.areas.iter().any(|b| b.page == a.page && b.rect == a.rect);
            let new: Vec<Area> = new.into_iter().filter(is_new).collect();
            self.redaction.areas.extend(new);
        }
        self.redaction.step(start);
        cx.notify();
    }

    fn apply_redactions(&mut self, cx: &mut Context<Self>) {
        self.finish_markup(cx);
        self.redaction.asking = false;
        let areas = self.redactions();
        let Some(document) = self.document.clone().filter(|_| !areas.is_empty() && !self.redaction.working) else { return };
        self.redaction.working = true;
        self.say("Redacting...", cx);
        let old = document.clone();
        let count = areas.len();
        let work = cx.background_executor().spawn(async move {
            let done = document.redact(&areas)?;
            let pages = done.document.pages_with(&done.texts);
            Ok::<_, pdfrond::Error>((done.document, pages, done.fonts))
        });
        cx.spawn(async move |this, cx| {
            let done = work.await;
            let _ = this.update(cx, |this, cx| {
                this.redaction.working = false;
                // Something else happened to the document in between.
                if !this.document.as_ref().is_some_and(|d| Arc::ptr_eq(d, &old)) {
                    return this.say("The document has changed. Apply the redactions again.", cx);
                }
                match done {
                    Ok((new, pages, fonts)) => {
                        this.redaction.forget();
                        this.edit(new, "redact", cx);
                        let also = if pages.is_empty() { String::new() } else { format!(" The same text is still on {}.", listed(&pages)) };
                        let fonts = match &fonts[..] {
                            [] => String::new(),
                            [font] => format!(" The embedded font {font} may still show which letters were used."),
                            all => format!(" The embedded fonts {} may still show which letters were used.", all.join(", ")),
                        };
                        this.say(format!("Redacted {}. It becomes permanent when you save.{also}{fonts}", counted(count)), cx);
                    }
                    Err(e) => this.say(format!("Nothing was redacted: {}", e.0), cx),
                }
            });
        })
        .detach();
    }

    // What is shown

    pub(super) fn draw_redactions(&self, page: usize) -> Vec<AnyElement> {
        let zoom = self.zoom;
        let red = Hsla::from(rgb(0xd3302f));
        let boxed = |rect: [f32; 4]| {
            let [l, t, r, b] = rect.map(|v| v * zoom);
            let place = div().absolute().left(px(l)).top(px(t)).w(px(r - l)).h(px(b - t));
            place.bg(black().opacity(0.28)).border_1().border_color(red).into_any_element()
        };
        let mut out: Vec<AnyElement> = self.redactions().into_iter().filter(|a| a.0 == page).map(|a| boxed(a.1)).collect();
        match self.redaction.action {
            Some(Action::Box(on, from)) if on == page => out.push(line_box(self.dragged_rect(page, from, false).map(|v| v * zoom), red)),
            Some(Action::Text(on, from)) if on == page => {
                let rects = self.texts.get(&page).map(|text| text.rects(self.dragged_text(page, from))).unwrap_or_default();
                out.extend(rects.into_iter().map(boxed));
            }
            _ => {}
        }
        out
    }

    pub(super) fn redact_bar(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        let count = self.redactions().len();
        let label = |text: String| div().flex_none().px_2().text_color(t.faint).child(text);
        let hits = self.search.open && self.search.count() > 0;
        let status = if count == 0 { "Drag over text or an area".to_string() } else { format!("{} marked", counted(count)) };
        bar(t)
            .gap_2()
            .child(label(status))
            .when(hits, |d| {
                d.child(text_button("redact-matches", "Mark search results", false, t).on_click(cx.listener(|this, _, _, cx| this.mark_matches(cx))))
            })
            .when(count > 0, |d| {
                d.child(text_button("redact-clear", "Clear", false, t).on_click(cx.listener(|this, _, _, cx| {
                    let before = std::mem::take(&mut this.redaction.areas);
                    this.redaction.step(before);
                    cx.notify();
                })))
                .child(text_button("redact-apply", "Apply...", true, t).on_click(cx.listener(|this, _, _, cx| {
                    this.redaction.asking = true;
                    cx.notify();
                })))
            })
    }

    pub(super) fn redact_panel(&self, t: Theme, cx: &mut Context<Self>) -> Option<Div> {
        let count = self.redactions().len();
        if !self.redaction.asking || count == 0 {
            return None;
        }
        let faint = |text: &'static str| div().text_color(t.faint).child(text);
        let panel = Self::panel(t)
            .w(px(420.0))
            .child(Self::panel_title("Apply redactions?"))
            .child(format!("{} {} marked and not redacted yet.", counted(count), if count == 1 { "is" } else { "are" }))
            .child(faint("Text, images and drawings in marked areas are removed from the document, also from hidden layers and metadata. Comments and form fields that overlap them are deleted."))
            .child(faint("This can be undone until you close the document. The original file keeps its content until you save over it."))
            .when(!self.signed.is_empty(), |d| d.child("This file is signed. Redaction will invalidate the signature."))
            .child(
                div()
                    .pt_1()
                    .flex()
                    .gap_2()
                    // Where there is no room, they go on below.
                    .flex_wrap()
                    .justify_end()
                    .child(text_button("redact-discard", "Discard marks", false, t).on_click(cx.listener(|this, _, _, cx| {
                        this.redaction.asking = false;
                        this.redaction.forget();
                        cx.notify();
                    })))
                    .child(div().flex_1())
                    .child(text_button("redact-cancel", "Cancel", false, t).on_click(cx.listener(|this, _, _, cx| {
                        this.redaction.asking = false;
                        cx.notify();
                    })))
                    .child(text_button("redact-now", "Apply", true, t).on_click(cx.listener(|this, _, _, cx| this.apply_redactions(cx)))),
            );
        Some(Self::over_pages().child(panel))
    }
}

#[cfg(test)]
mod tests {
    use super::{Area, Redaction, listed};

    #[test]
    fn pages_in_a_sentence() {
        assert_eq!([&[0][..], &[0, 6], &[1, 2, 6]].map(listed), ["page 1", "pages 1 and 7", "pages 2, 3 and 7"]);
        assert_eq!(listed(&[0, 1, 2, 3, 4, 5, 6, 7]), "pages 1, 2, 3, 4, 5, 6 and 2 more");
    }

    #[test]
    fn only_changes_are_steps() {
        let area = Area { page: 0, rect: [0.0, 0.0, 9.0, 9.0], size: (99.0, 99.0), turn: 0 };
        let mut r = Redaction::default();
        r.step(vec![]);
        assert!(r.past.is_empty());
        r.areas.push(area);
        r.step(vec![]);
        assert_eq!((r.past.len(), r.past[0].len()), (1, 0));
        // Its page went behind another one.
        r.renumber(&[(0, 1)].into());
        assert_eq!((r.areas[0].page, r.past.len()), (1, 1));
        r.forget();
        assert!(r.areas.is_empty() && r.past.is_empty());
    }
}
