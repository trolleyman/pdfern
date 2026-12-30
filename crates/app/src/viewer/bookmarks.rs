//! Bookmarks in the sidebar: the list, and adding, renaming, moving and deleting them.
use super::comments::small;
use super::popup::Subject;
use super::*;
use pdfrond_pdf::layout::Reader;
use pdfrond_pdf::{BookmarkPlace, NewBookmark};

const ROW: f32 = 28.0;
/// How far each level is indented, and the first one.
const INDENT: f32 = 14.0;
const LEFT: f32 = 6.0;
/// The most characters of selected text that become a title.
const LONGEST: usize = 200;

/// Where a dragged bookmark would go.
#[derive(Clone, Copy)]
struct Gap {
    place: BookmarkPlace,
    /// Before which row, and how deep. Otherwise it goes inside another one.
    line: Option<(usize, usize)>,
}

pub(super) struct Marking {
    field: Entity<Field>,
    /// The one whose title is being typed.
    naming: Option<u32>,
    /// One is being dragged, rather than only pressed.
    held: bool,
    gap: Option<Gap>,
    /// Headings are being looked for.
    finding: bool,
}

impl Marking {
    pub(super) fn new(cx: &mut Context<Viewer>) -> Marking {
        Marking { field: cx.new(|cx| Field::new("Title", cx)), naming: None, held: false, gap: None, finding: false }
    }

    pub(super) fn field(&self) -> &Entity<Field> {
        &self.field
    }

    /// For another document.
    pub(super) fn reset(&mut self) {
        (self.naming, self.held, self.gap, self.finding) = (None, false, None, false);
    }
}

/// Text on one line, without spaces around it.
fn on_one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The place in the list after a bookmark and those inside it.
fn end_of(all: &[Bookmark], at: usize) -> usize {
    all[at + 1..].iter().position(|b| b.depth <= all[at].depth).map_or(all.len(), |n| at + 1 + n)
}

/// Where the bookmark at `at` is now.
fn place_of(all: &[Bookmark], at: usize) -> BookmarkPlace {
    let depth = all[at].depth;
    let inside = all[..at].iter().rev().find(|b| b.depth < depth).map(|b| b.id);
    BookmarkPlace { inside, before: all.get(end_of(all, at)).filter(|b| b.depth == depth).map(|b| b.id) }
}

/// Where the bookmark `own` goes if it is let go in the list. `row` is how many rows are above the mouse, with a part of one,
/// `shown` the rows by their places in the list, and `deeper` how many levels further in it was dragged.
fn gap_at(all: &[Bookmark], shown: &[usize], own: usize, row: f32, deeper: i32) -> Gap {
    let taken = own..end_of(all, own);
    let row = row.max(0.0);
    let (at, part) = (row as usize, row.fract());
    if let Some(over) = shown.get(at).filter(|i| !taken.contains(i) && (0.3..0.7).contains(&part)) {
        return Gap { place: BookmarkPlace { inside: Some(all[*over].id), before: None }, line: None };
    }
    let gap = (at + (part >= 0.5) as usize).min(shown.len());
    let stays = |i: &&usize| !taken.contains(i);
    let next = shown[gap..].iter().find(stays).copied();
    // After the last one inside another, it can also go further out.
    let least = next.map_or(0, |i| all[i].depth);
    let most = shown[..gap].iter().rev().find(stays).map_or(0, |i| all[*i].depth).max(least);
    let depth = (all[own].depth as i32 + deeper).clamp(least as i32, most as i32) as usize;
    let before = next.filter(|i| all[*i].depth == depth).map(|i| all[i].id);
    let above = all[..next.unwrap_or(all.len())].iter().enumerate().rev().filter(|(i, _)| !taken.contains(i));
    let inside = depth.checked_sub(1).and_then(|outer| above.map(|(_, b)| b).find(|b| b.depth == outer)).map(|b| b.id);
    Gap { place: BookmarkPlace { inside, before }, line: Some((gap, depth)) }
}

impl Viewer {
    fn bookmark_at(&self, id: u32) -> Option<usize> {
        self.bookmarks.iter().position(|b| b.id == id)
    }

    /// What is in view, as a page and how far down it that starts. Following it leads here again.
    fn view_place(&self) -> (usize, f32) {
        let page = self.current_page();
        let top = self.top(page);
        (page, if top >= self.scroll.1 { 0.0 } else { (self.scroll.1 + GAP - top) / self.zoom })
    }

    /// The selected text, if it is on one page.
    pub(super) fn selected_line(&self) -> Option<String> {
        let (a, b) = self.selected().filter(|(a, b)| a.0 == b.0)?;
        let text = self.texts.get(&a.0)?;
        let line = on_one_line(text.slice(a.1.min(text.len())..b.1.min(text.len())));
        Some(line.chars().take(LONGEST).collect::<String>()).filter(|l| !l.is_empty())
    }

    /// Unfolds everything around a bookmark, and scrolls to it.
    fn reveal_bookmark(&mut self, id: u32) {
        let Some(at) = self.bookmark_at(id) else { return };
        let mut depth = self.bookmarks[at].depth;
        for b in self.bookmarks[..at].iter().rev() {
            if b.depth < depth {
                self.unfolded.insert(b.id);
                depth = b.depth;
            }
        }
        if let Some(row) = self.shown_bookmarks().iter().position(|i| *i == at) {
            self.bookmark_scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        }
    }

    /// Shows a change of the bookmarks, or says why there is none.
    fn change_bookmarks(&mut self, new: Result<Document, pdfrond_pdf::Error>, what: &'static str, cx: &mut Context<Self>) {
        match new {
            Ok(new) => self.edit(new, what, cx),
            Err(e) => self.say(format!("Could not change the bookmarks: {}", e.0), cx),
        }
    }

    /// Adds one for what is in view, after another one or else in the order of the document, and lets its title be typed.
    pub(super) fn new_bookmark(&mut self, after: Option<u32>, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.selected_line();
        self.finish_markup(cx);
        let Some(document) = self.document.clone() else { return };
        let (page, height) = self.view_place();
        let all = &self.bookmarks;
        let place = match after.and_then(|id| self.bookmark_at(id)) {
            Some(at) => place_of(all, at),
            None => {
                let is_so = |p: usize, h: Option<f32>| (p, h.unwrap_or(0.0)) <= (page, height + 0.5);
                let is_above = |b: &Bookmark| matches!(b.target, Some(Target::Page(p, h)) if is_so(p, h));
                let next = all.iter().rposition(is_above).map_or(0, |i| i + 1);
                match (next.checked_sub(1).map(|i| &all[i]), all.get(next)) {
                    // Between one and the first inside it.
                    (Some(above), Some(next)) if next.depth > above.depth => {
                        BookmarkPlace { inside: Some(above.id), before: Some(next.id) }
                    }
                    (Some(_), _) => place_of(all, next - 1),
                    (None, next) => BookmarkPlace { inside: None, before: next.map(|b| b.id) },
                }
            }
        };
        let title = selected.unwrap_or_else(|| format!("Page {}", page + 1));
        match document.add_bookmark(NewBookmark { title, depth: 0, page, height }, place) {
            Ok((new, id)) => {
                // Its title belongs to the same step to undo.
                self.preview_sizes(new, "add bookmark", cx);
                self.start_typing_title(id, window, cx);
            }
            Err(e) => self.say(format!("Could not add the bookmark: {}", e.0), cx),
        }
    }

    pub(super) fn retarget_bookmark(&mut self, id: u32, cx: &mut Context<Self>) {
        self.finish_markup(cx);
        let Some(document) = self.document.clone() else { return };
        let (page, height) = self.view_place();
        self.change_bookmarks(document.retarget_bookmark(id, page, height), "change bookmark", cx);
    }

    pub(super) fn delete_bookmark(&mut self, id: u32, cx: &mut Context<Self>) {
        self.finish_markup(cx);
        let Some(document) = self.document.clone() else { return };
        self.change_bookmarks(document.remove_bookmark(id), "delete bookmark", cx);
    }

    /// Makes bookmarks of the headings, which are found by reading the whole document.
    fn bookmarks_from_headings(&mut self, cx: &mut Context<Self>) {
        self.finish_markup(cx);
        let Some(document) = self.document.clone().filter(|_| !self.marking.finding) else { return };
        self.marking.finding = true;
        cx.notify();
        let (old, executor) = (document.clone(), cx.background_executor().clone());
        let work = cx.background_executor().spawn(async move {
            let mut reader = Reader::new(&document);
            while reader.next_page() {
                // On the web this runs between frames, so it has to make room for them.
                if cfg!(target_family = "wasm") {
                    executor.timer(std::time::Duration::from_millis(1)).await;
                }
            }
            let found = reader.finish().bookmarks();
            let new = (!found.is_empty()).then(|| document.add_bookmarks(&found, BookmarkPlace::default()));
            (found.len(), new)
        });
        let file = self.versions.file();
        cx.spawn(async move |this, cx| {
            let (count, new) = work.await;
            let _ = this.update(cx, |this, cx| {
                // Another file is open now.
                if !Arc::ptr_eq(&this.versions.file(), &file) {
                    return;
                }
                this.marking.finding = false;
                // Something else happened to the document in between.
                if !this.document.as_ref().is_some_and(|d| Arc::ptr_eq(d, &old)) {
                    return this.say("The document has changed. Create the bookmarks again.", cx);
                }
                match new {
                    Some(Ok((new, _))) => {
                        this.finish_markup(cx);
                        this.edit(new, "create bookmarks", cx);
                        this.unfolded = this.bookmarks.iter().filter(|b| b.open).map(|b| b.id).collect();
                        this.say(if count == 1 { "Created 1 bookmark.".into() } else { format!("Created {count} bookmarks.") }, cx);
                    }
                    Some(Err(e)) => this.say(format!("Could not create bookmarks: {}", e.0), cx),
                    None => this.say("No headings found.", cx),
                }
            });
        })
        .detach();
    }

    // Typing a title

    pub(super) fn start_naming(&mut self, id: u32, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_markup(cx);
        self.start_typing_title(id, window, cx);
    }

    fn start_typing_title(&mut self, id: u32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.bookmark_at(id) else { return };
        self.reveal_bookmark(id);
        self.marking.naming = Some(id);
        let title = self.bookmarks[at].title.clone();
        self.marking.field.update(cx, |f, cx| {
            f.set_text(title, cx);
            f.take_focus(window, cx);
        });
        cx.notify();
    }

    /// The title that is being typed, if it is another one than before.
    fn typed_name(&self, cx: &App) -> Option<(u32, String)> {
        let id = self.marking.naming?;
        let title = on_one_line(self.marking.field.read(cx).text());
        let before = &self.bookmarks.get(self.bookmark_at(id)?)?.title;
        (!title.is_empty() && title != *before).then_some((id, title))
    }

    /// Whether something about a bookmark is still being typed that is not in the document.
    pub(super) fn is_naming(&self, cx: &App) -> bool {
        self.marking.naming.is_some() && self.is_changing() || self.typed_name(cx).is_some()
    }

    /// Keeps the title that is being typed. The version with a new bookmark is still to be settled.
    pub(super) fn finish_naming(&mut self, cx: &mut Context<Self>) {
        if let (Some((id, title)), Some(document)) = (self.typed_name(cx), self.document.clone()) {
            self.change_bookmarks(document.rename_bookmark(id, &title), "rename bookmark", cx);
        }
        self.marking.naming = None;
    }

    pub(super) fn bookmark_event(&mut self, _: &Entity<Field>, event: &FieldEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            FieldEvent::Enter { .. } => {}
            // A new one stays, with the title that it had at first.
            FieldEvent::Escape => self.marking.naming = None,
            _ => return,
        }
        self.finish_markup(cx);
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// A press elsewhere is as good as Enter.
    pub(super) fn leave_naming(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typing = self.marking.field.read(cx).is_focused(window);
        if self.marking.naming.is_some() && !(typing && self.shows_sidebar() && self.side == Side::Bookmarks) {
            self.finish_markup(cx);
        }
        if typing && self.marking.naming.is_none() {
            self.focus.focus(window, cx);
        }
    }

    // The mouse

    fn bookmark_down(&mut self, id: u32, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.prevent_default();
        self.focus.focus(window, cx);
        self.finish_markup(cx);
        self.picked.active = false;
        self.mouse = e.position;
        if e.click_count == 2 {
            self.start_naming(id, window, cx);
        } else {
            self.drag = Some(Drag::Bookmark(id, e.position));
        }
        cx.notify();
    }

    pub(super) fn drag_bookmark(&mut self, id: u32, start: Point<Pixels>) {
        // A slight movement still counts as a click.
        if !self.marking.held && (self.mouse - start).magnitude() <= 5.0 {
            return;
        }
        self.marking.held = true;
        let list = self.bookmark_scroll.0.borrow().base_handle.clone();
        let own = self.bookmark_at(id).filter(|_| list.bounds().contains(&self.mouse));
        self.marking.gap = own.map(|own| {
            let row = f32::from(self.mouse.y - list.bounds().top() - list.offset().y) / ROW;
            let deeper = (f32::from(self.mouse.x - start.x) / INDENT).round() as i32;
            gap_at(&self.bookmarks, &self.shown_bookmarks(), own, row, deeper)
        });
    }

    /// The Escape key. Whether one was being dragged.
    pub(super) fn put_bookmark_back(&mut self) -> bool {
        self.marking.gap = None;
        let held = std::mem::take(&mut self.marking.held);
        if held {
            self.drag = None;
        }
        held
    }

    pub(super) fn drop_bookmark(&mut self, id: u32, cx: &mut Context<Self>) {
        let gap = self.marking.gap.take();
        let Some(at) = self.bookmark_at(id) else { return };
        if !std::mem::take(&mut self.marking.held) {
            // It was only a click.
            if let Some(target) = self.bookmarks[at].target.clone() {
                self.done_with_sidebar();
                self.follow(&target, cx);
            }
            return;
        }
        let Some(place) = gap.map(|g| g.place).filter(|p| *p != place_of(&self.bookmarks, at)) else { return };
        self.finish_markup(cx);
        let Some(document) = self.document.clone() else { return };
        self.change_bookmarks(document.move_bookmark(id, place), "move bookmark", cx);
        self.unfolded.extend(place.inside);
    }

    /// Scrolls the list while one is dragged to its top or bottom.
    pub(super) fn scroll_bookmarks(&mut self, seconds: f32) -> bool {
        const EDGE: f32 = 24.0;
        let list = self.bookmark_scroll.0.borrow().base_handle.clone();
        let (area, offset, most) = (list.bounds(), list.offset(), list.max_offset().y);
        let (top, bottom) = (f32::from(self.mouse.y - area.top()), f32::from(area.bottom() - self.mouse.y));
        let speed = if top < EDGE { top - EDGE } else if bottom < EDGE { EDGE - bottom } else { return false };
        let new = (offset.y - px(speed.clamp(-60.0, 60.0) * 10.0 * seconds)).clamp(-most, px(0.0));
        list.set_offset(point(offset.x, new));
        self.update_drag();
        self.marking.held && (new != offset.y || seconds == 0.0)
    }

    // What is shown

    /// The places of the bookmarks that are not hidden inside a folded one.
    fn shown_bookmarks(&self) -> Vec<usize> {
        let mut shown = vec![];
        let mut hidden_below = usize::MAX;
        for (i, b) in self.bookmarks.iter().enumerate() {
            if b.depth > hidden_below {
                continue;
            }
            hidden_below = if self.unfolded.contains(&b.id) { usize::MAX } else { b.depth };
            shown.push(i);
        }
        shown
    }

    pub(super) fn draw_bookmarks(&mut self, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        if !self.bookmarks.is_empty() {
            let rows = uniform_list("bookmarks", self.shown_bookmarks().len(), cx.processor(Self::draw_bookmark_rows));
            let list = rows.size_full().track_scroll(&self.bookmark_scroll);
            return div().size_full().relative().overflow_hidden().child(list).children(self.draw_gap_line(t)).into_any_element();
        }
        let text = if self.marking.finding { "Looking for headings..." } else { "No bookmarks" };
        let button = text_button("headings", "Create from headings", false, t).px_2().max_w_full().truncate();
        let button = button
            .tooltip(tip("Create bookmarks from headings".into()))
            .on_click(cx.listener(|this, _, _, cx| this.bookmarks_from_headings(cx)));
        let column = div().p(px(14.0)).flex().flex_col().items_start().gap_3().child(div().text_color(t.faint).child(text));
        column.when(!self.marking.finding, |d| d.child(button)).into_any_element()
    }

    /// Where the one that is dragged would go.
    fn draw_gap_line(&self, t: Theme) -> Option<Div> {
        let (row, depth) = self.marking.gap?.line?;
        let top = f32::from(self.bookmark_scroll.0.borrow().base_handle.offset().y) + row as f32 * ROW;
        let left = LEFT + INDENT * depth.min(8) as f32 + 8.0;
        Some(div().absolute().top(px((top - 1.0).max(0.0))).left(px(left)).right(px(SCROLLBAR)).h(px(2.0)).rounded(px(1.0)).bg(t.accent))
    }

    fn draw_bookmark_rows(&mut self, range: Range<usize>, window: &mut Window, cx: &mut Context<Self>) -> Vec<Stateful<Div>> {
        let t = Theme::of(window, cx);
        let shown = self.shown_bookmarks();
        let held = if let Some(Drag::Bookmark(id, _)) = self.drag.filter(|_| self.marking.held) { Some(id) } else { None };
        let into = self.marking.gap.filter(|g| g.line.is_none()).and_then(|g| g.place.inside);
        let menu = self.popup.as_ref().map(|p| p.subject);
        let row = |i: &usize| {
            let b = &self.bookmarks[*i];
            let id = b.id;
            let has_more = self.bookmarks.get(i + 1).is_some_and(|next| next.depth > b.depth);
            let unfolded = self.unfolded.contains(&id);
            let fold = div()
                .id(("fold", id))
                .flex_none()
                .size(px(20.0))
                .rounded(px(4.0))
                .flex()
                .items_center()
                .justify_center()
                .when(has_more, |d| {
                    d.hover(|s| s.bg(t.pressed))
                        .child(svg().path(if unfolded { "down" } else { "right" }).size(px(14.0)).text_color(t.faint))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            if !this.unfolded.remove(&id) {
                                this.unfolded.insert(id);
                            }
                            cx.notify();
                        }))
                });
            let title = if self.marking.naming == Some(id) {
                let field = boxed(&self.marking.field, t).px_1().py(px(1.0)).cursor(CursorStyle::IBeam);
                field.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            } else {
                div().truncate().child(b.title.clone())
            };
            div()
                .id(("bookmark", id))
                .w_full()
                .h(px(ROW))
                .pl(px(LEFT + INDENT * b.depth.min(8) as f32))
                .pr(px(SCROLLBAR + 2.0))
                .flex()
                .items_center()
                .gap_1()
                .when(b.target.is_none(), |d| d.text_color(t.faint))
                .when(held == Some(id), |d| d.opacity(0.5))
                .map(|d| match () {
                    _ if into == Some(id) || menu == Some(Subject::Bookmark(id)) => d.bg(t.pressed),
                    _ if held.is_some() => d,
                    _ => d.hover(|s| s.bg(t.hover)),
                })
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, e, window, cx| this.bookmark_down(id, e, window, cx)))
                .on_mouse_down(MouseButton::Right, cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    this.focus.focus(window, cx);
                    this.finish_markup(cx);
                    this.open_popup(e.position, Subject::Bookmark(id), cx);
                }))
                .child(fold)
                .child(title.flex_1().min_w_0())
        };
        shown.get(range).unwrap_or_default().iter().map(row).collect()
    }

    /// Below the list, as high as what is below the thumbnails.
    pub(super) fn draw_bookmark_bar(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        let count = self.bookmarks.len();
        let text = if count == 1 { "1 bookmark".into() } else { format!("{count} bookmarks") };
        let add = small("new-bookmark", "plus", "New bookmark", false, t)
            .on_click(cx.listener(|this, _, window, cx| this.new_bookmark(None, window, cx)));
        let row = div().flex_none().h(px(30.0)).pl(px(14.0)).pr(px(6.0)).flex().items_center().border_t_1().border_color(t.line);
        row.text_size(px(12.0)).child(div().flex_1().min_w_0().truncate().text_color(t.faint).child(text)).child(add)
    }
}

#[cfg(test)]
mod tests {
    use super::{gap_at, place_of};
    use pdfrond_pdf::{Bookmark, BookmarkPlace};

    #[test]
    fn dragging_changes_order_and_nesting() {
        // 0: A, 1: A1, 2: A2, 3: B, 4: C
        let mark = |(i, depth)| Bookmark { id: i as u32, title: String::new(), depth, open: true, target: None };
        let all: Vec<Bookmark> = [0, 1, 1, 0, 0].into_iter().enumerate().map(mark).collect();
        let shown = [0, 1, 2, 3, 4];
        let at = |own, row, deeper| {
            let place = gap_at(&all, &shown, own, row, deeper).place;
            (place.inside, place.before)
        };
        assert_eq!(at(4, 0.1, 0), (None, Some(0)));
        assert_eq!(at(4, 1.1, 0), (Some(0), Some(1)), "right below one that is open");
        assert_eq!(at(4, 3.5, 0), (Some(3), None), "on one");
        // Below the last one inside another there is a choice.
        assert_eq!(at(4, 2.9, 0), (None, Some(3)));
        assert_eq!(at(4, 2.9, 1), (Some(0), None));
        assert_eq!(at(2, 2.4, -1), (None, Some(3)), "further out in its own row");
        assert_eq!(at(0, 5.5, 0), (None, None), "below all");
        assert_eq!(at(0, 1.5, 0), (None, Some(3)), "on one inside itself");
        assert_eq!(gap_at(&all, &[0, 3, 4], 4, 0.9, 1).place, BookmarkPlace { inside: None, before: Some(3) }, "below a folded one");
        assert_eq!([0, 2, 4].map(|i| place_of(&all, i)).map(|p| (p.inside, p.before)), [(None, Some(3)), (Some(0), None), (None, None)]);
    }
}
