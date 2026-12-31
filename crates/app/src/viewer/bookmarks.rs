//! Bookmarks in the sidebar: the list, and adding, renaming, moving and deleting them.
use super::comments::small;
use super::popup::Subject;
use super::*;
use pdfrond::layout::Reader;
use pdfrond::{BookmarkPlace, NewBookmark};

const ROW: f32 = 28.0;
/// How far each level is indented, and the first one.
const INDENT: f32 = 14.0;
const LEFT: f32 = 6.0;
/// The most characters of selected text that become a title.
const LONGEST: usize = 200;

/// The bookmarks that only led to pages that are gone, the outermost of each. One stays if another inside it still leads somewhere.
pub(super) fn left_over(all: &[Bookmark], gone: impl Fn(usize) -> bool) -> Vec<u32> {
    let led = |b: &Bookmark| matches!(b.target, Some(Target::Page(page, _)) if gone(page));
    let leads = |b: &Bookmark| b.target.is_some() && !led(b);
    let mut out = vec![];
    let mut at = 0;
    while at < all.len() {
        let end = end_of(all, at);
        if led(&all[at]) && !all[at + 1..end].iter().any(leads) {
            out.push(all[at].id);
            at = end;
        } else {
            at += 1;
        }
    }
    out
}

/// Those of the chosen bookmarks that are not inside another chosen one, as they go together with it.
fn outermost(all: &[Bookmark], chosen: &HashSet<u32>) -> Vec<u32> {
    let mut out = vec![];
    let mut at = 0;
    while at < all.len() {
        if chosen.contains(&all[at].id) {
            out.push(all[at].id);
            at = end_of(all, at);
        } else {
            at += 1;
        }
    }
    out
}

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
    /// Those that are chosen, and the one from which Shift chooses others.
    chosen: HashSet<u32>,
    anchor: Option<u32>,
    /// One is being dragged, rather than only pressed.
    pub(super) held: bool,
    gap: Option<Gap>,
    /// The row in the list without the one that is dragged before which there is room for it.
    room: usize,
    /// How far below the top of its row that was pressed.
    grab: f32,
    /// How far rows still are from their places, so that they glide there, and when they last moved.
    away: HashMap<u32, f32>,
    moved: Option<Instant>,
    /// Headings are being looked for.
    finding: bool,
    /// The one that was followed last, and how far the pages were scrolled then.
    followed: Option<(u32, (f32, f32))>,
    /// The one that the reader was at in the last frame.
    reader: Option<u32>,
}

/// The line that a bookmark has to be above for the reader to be at it, as a part of the view.
const READING: f32 = 1.0 / 3.0;

/// The bookmark that somebody is at who reads at a height of a page: the last one up to there by its place, as the list can have any order.
/// Of several in the same place it is the innermost.
fn reader_at(all: &[Bookmark], place: (usize, f32)) -> Option<usize> {
    let mut found: Option<(usize, (usize, f32, usize))> = None;
    for (i, b) in all.iter().enumerate() {
        let Some(Target::Page(page, height)) = b.target else { continue };
        let own = (page, height.filter(|h| h.is_finite()).unwrap_or(0.0).max(0.0), b.depth);
        let is_above = (own.0, own.1) <= place;
        if is_above && found.is_none_or(|(_, last)| own >= last) {
            found = Some((i, own));
        }
    }
    found.map(|f| f.0)
}

impl Marking {
    pub(super) fn new(cx: &mut Context<Viewer>) -> Marking {
        Marking { field: cx.new(|cx| Field::new("Title", cx)), naming: None, chosen: HashSet::new(), anchor: None, held: false, gap: None, room: 0, grab: 0.0, away: HashMap::new(), moved: None, finding: false, followed: None, reader: None }
    }

    pub(super) fn field(&self) -> &Entity<Field> {
        &self.field
    }

    /// Chooses only this one, or none.
    pub(super) fn choose(&mut self, id: Option<u32>) {
        self.chosen = id.into_iter().collect();
        self.anchor = id;
    }

    /// For another document.
    pub(super) fn reset(&mut self) {
        (self.naming, self.held, self.gap, self.finding) = (None, false, None, false);
        self.away.clear();
        self.choose(None);
        (self.followed, self.reader) = (None, None);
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
        (page, if top >= self.scroll.1 { 0.0 } else { (self.scroll.1 + self.gap() - top) / self.zoom })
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
    fn change_bookmarks(&mut self, new: Result<Document, pdfrond::Error>, what: &'static str, cx: &mut Context<Self>) {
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
                self.marking.choose(None);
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

    /// The chosen ones that are not hidden inside a folded one.
    pub(super) fn chosen_bookmarks(&self) -> HashSet<u32> {
        self.shown_bookmarks().into_iter().map(|i| self.bookmarks[i].id).filter(|id| self.marking.chosen.contains(id)).collect()
    }

    /// Deletes the chosen ones, with what is inside them.
    pub(super) fn delete_bookmarks(&mut self, cx: &mut Context<Self>) {
        self.finish_markup(cx);
        let chosen = self.chosen_bookmarks();
        let ids = outermost(&self.bookmarks, &chosen);
        let Some(document) = self.document.clone().filter(|_| !ids.is_empty()) else { return };
        let what = if chosen.len() == 1 { "delete bookmark" } else { "delete bookmarks" };
        let (first, count) = (self.bookmark_at(ids[0]).unwrap_or(0), self.bookmarks.len());
        self.change_bookmarks(document.remove_bookmarks(&ids), what, cx);
        if self.bookmarks.len() < count {
            // The next one is chosen, so that several can be deleted one by one.
            let shown = self.shown_bookmarks();
            let next = shown.iter().find(|i| **i >= first).or(shown.last()).map(|i| self.bookmarks[*i].id);
            self.marking.choose(next);
        }
    }

    /// Chooses every one that shows, if the last press was on one.
    pub(super) fn choose_all_bookmarks(&mut self) -> bool {
        if !self.has_bookmarks_chosen() {
            return false;
        }
        self.marking.chosen = self.shown_bookmarks().into_iter().map(|i| self.bookmarks[i].id).collect();
        true
    }

    /// Whether keys are for the chosen bookmarks, which the sidebar then shows. They are not if something on a page was chosen since.
    pub(super) fn has_bookmarks_chosen(&self) -> bool {
        let shows = self.shows_sidebar() && self.side == Side::Bookmarks && self.marking.naming.is_none();
        shows && self.beside.is_none() && self.markup.chosen_place().is_none() && !self.markup.is_typing_text() && !self.markup.is_typing_form() && !self.chosen_bookmarks().is_empty()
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
        self.arrange_release();
        self.picked.active = false;
        self.mouse = e.position;
        if e.modifiers.secondary(cx) {
            if !self.marking.chosen.remove(&id) {
                self.marking.chosen.insert(id);
            }
            self.marking.anchor = Some(id);
        } else if e.modifiers.shift {
            let shown: Vec<u32> = self.shown_bookmarks().into_iter().map(|i| self.bookmarks[i].id).collect();
            let place = |id: u32| shown.iter().position(|i| *i == id);
            let Some(to) = place(id) else { return };
            let from = self.marking.anchor.and_then(place).unwrap_or(to);
            self.marking.anchor = Some(shown[from]);
            self.marking.chosen = shown[from.min(to)..=from.max(to)].iter().copied().collect();
        } else if e.click_count == 2 {
            self.start_naming(id, window, cx);
        } else {
            self.marking.choose(Some(id));
            self.drag = Some(Drag::Bookmark(id, e.position));
        }
        cx.notify();
    }

    pub(super) fn drag_bookmark(&mut self, id: u32, start: Point<Pixels>) {
        // A slight movement still counts as a click.
        if !self.marking.held && (self.mouse - start).magnitude() <= 5.0 {
            return;
        }
        let list = self.bookmark_scroll.0.borrow().base_handle.clone();
        let Some(own) = self.bookmark_at(id) else { return };
        let shown = self.shown_bookmarks();
        let top = f32::from(list.bounds().top() + list.offset().y);
        let first = shown.iter().position(|i| *i == own).unwrap_or(0);
        if !std::mem::replace(&mut self.marking.held, true) {
            self.marking.grab = (f32::from(start.y) - top - first as f32 * ROW).clamp(0.0, ROW);
            self.marking.room = first;
        }
        // It is out of the list, together with what is inside.
        let end = end_of(&self.bookmarks, own);
        let rest: Vec<usize> = shown.iter().copied().filter(|i| !(own..end).contains(i)).collect();
        let taken = (shown.len() - rest.len()) as f32;
        if !list.bounds().contains(&self.mouse) {
            (self.marking.gap, self.marking.room) = (None, first);
            return;
        }
        let row = (f32::from(self.mouse.y) - top) / ROW;
        let room = self.marking.room as f32;
        // Over the room for it, nothing changes. Rows below that are further down than they would be.
        let row = if row < room { row } else if row < room + taken { room } else { row - taken };
        let deeper = (f32::from(self.mouse.x - start.x) / INDENT).round() as i32;
        let gap = gap_at(&self.bookmarks, &rest, own, row, deeper);
        if let Some((before, _)) = gap.line {
            self.marking.room = before;
        }
        self.marking.gap = Some(gap);
    }

    /// Where the dragged one is, from the top of the list as it is scrolled.
    fn carried_top(&self) -> f32 {
        let list = self.bookmark_scroll.0.borrow().base_handle.clone();
        f32::from(self.mouse.y - list.bounds().top() - list.offset().y) - self.marking.grab
    }

    /// The dragged one and those inside it that show, by their places in the list.
    fn carried(&self) -> Vec<usize> {
        let Some(Drag::Bookmark(id, _)) = self.drag.filter(|_| self.marking.held) else { return vec![] };
        let Some(own) = self.bookmark_at(id) else { return vec![] };
        let end = end_of(&self.bookmarks, own);
        self.shown_bookmarks().into_iter().filter(|i| (own..end).contains(i)).collect()
    }

    /// Where each row shows now, by its bookmark.
    fn bookmark_tops(&self) -> HashMap<u32, f32> {
        let carried = self.carried();
        let top = self.carried_top();
        let row = |(at, i): (usize, usize)| {
            let id = self.bookmarks[i].id;
            let away = self.marking.away.get(&id).copied().unwrap_or(0.0);
            let place = carried.iter().position(|c| *c == i).map_or(at as f32 * ROW + away, |n| top + n as f32 * ROW);
            (id, place)
        };
        self.shown_bookmarks().into_iter().enumerate().map(row).collect()
    }

    /// Lets all rows start from where they were.
    fn glide_bookmarks_from(&mut self, tops: &HashMap<u32, f32>) {
        let shown = self.shown_bookmarks();
        let away = shown.into_iter().enumerate().filter_map(|(at, i)| {
            let id = self.bookmarks[i].id;
            Some((id, tops.get(&id)? - at as f32 * ROW))
        });
        self.marking.away = away.collect();
    }

    /// Moves rows a little closer to where they belong. Whether there is still some way to go.
    pub(super) fn glide_bookmarks(&mut self) -> bool {
        let carried = self.carried();
        if carried.is_empty() && self.marking.away.is_empty() {
            self.marking.moved = None;
            return false;
        }
        let now = Instant::now();
        let seconds = self.marking.moved.replace(now).map_or(1.0 / 60.0, |last| (now - last).as_secs_f32().min(0.05));
        let left = (-GLIDING * seconds).exp();
        let mut moving = false;
        // How many of the rows that stay came before.
        let mut rest = 0;
        for (at, i) in self.shown_bookmarks().into_iter().enumerate() {
            let id = self.bookmarks[i].id;
            if carried.contains(&i) {
                continue;
            }
            let goal = if carried.is_empty() { 0.0 } else { (rest as f32 + if rest >= self.marking.room { carried.len() as f32 } else { 0.0 } - at as f32) * ROW };
            rest += 1;
            let away = self.marking.away.entry(id).or_insert(0.0);
            *away = goal + (*away - goal) * left;
            if (*away - goal).abs() < 0.3 { *away = goal } else { moving = true }
        }
        if carried.is_empty() {
            self.marking.away.retain(|_, away| *away != 0.0);
        }
        moving
    }

    /// The Escape key. Whether one was being dragged.
    pub(super) fn put_bookmark_back(&mut self) -> bool {
        self.marking.gap = None;
        let tops = self.bookmark_tops();
        let held = std::mem::take(&mut self.marking.held);
        if held {
            self.drag = None;
            self.glide_bookmarks_from(&tops);
        }
        held
    }

    pub(super) fn drop_bookmark(&mut self, id: u32, cx: &mut Context<Self>) {
        let gap = self.marking.gap.take();
        let Some(at) = self.bookmark_at(id) else { return };
        let tops = if self.marking.held { self.tops_when_dropped(id) } else { HashMap::new() };
        if !std::mem::take(&mut self.marking.held) {
            // It was only a click.
            return self.follow_bookmark(id, cx);
        }
        let place = gap.map(|g| g.place).filter(|p| *p != place_of(&self.bookmarks, at));
        if let Some((place, document)) = place.zip(self.document.clone()) {
            self.finish_markup(cx);
            self.change_bookmarks(document.move_bookmark(id, place), "move bookmark", cx);
            self.unfolded.extend(place.inside);
        }
        self.glide_bookmarks_from(&tops);
        cx.notify();
    }

    /// The same as `bookmark_tops`, although the mouse was let go of it already.
    fn tops_when_dropped(&mut self, id: u32) -> HashMap<u32, f32> {
        let drag = self.drag.replace(Drag::Bookmark(id, self.mouse));
        let tops = self.bookmark_tops();
        self.drag = drag;
        tops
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

    /// Goes to where a bookmark leads.
    pub(super) fn follow_bookmark(&mut self, id: u32, cx: &mut Context<Self>) {
        let Some(target) = self.bookmark_at(id).and_then(|at| self.bookmarks[at].target.clone()) else { return };
        self.done_with_sidebar();
        self.follow(&target, cx);
        // The last ones of a document can not get up to where one reads, so this counts until the pages move again.
        self.marking.followed = matches!(target, Target::Page(..)).then_some((id, self.scroll));
    }

    // What is shown

    /// The row in the list of the bookmark that the reader is at, or of the closest around it that is not folded away.
    fn reader_row(&self, shown: &[usize]) -> Option<usize> {
        if self.sizes.is_empty() {
            return None;
        }
        let followed = self.marking.followed.filter(|f| f.1 == self.scroll).and_then(|f| self.bookmark_at(f.0));
        let at = followed.or_else(|| {
            let line = self.scroll.1 + self.view.1 * READING;
            let page = self.page_at(line);
            reader_at(&self.bookmarks, (page, (line - self.top(page)) / self.zoom))
        })?;
        // Everything between that one and this is hidden inside it.
        shown.partition_point(|i| *i <= at).checked_sub(1)
    }

    /// Scrolls the list to the row that the reader came to, unless the mouse is over it, as somebody may be looking for something there.
    fn follow_reader(&mut self) {
        let shown = self.shown_bookmarks();
        let row = self.reader_row(&shown);
        let id = row.map(|row| self.bookmarks[shown[row]].id);
        if id == self.marking.reader {
            return;
        }
        let list = self.bookmark_scroll.0.borrow().base_handle.clone();
        let (area, offset) = (list.bounds(), list.offset());
        let view = f32::from(area.size.height);
        if view <= 0.0 {
            // It was not drawn yet.
            return;
        }
        self.marking.reader = id;
        let Some(row) = row.filter(|_| self.drag.is_none() && !area.contains(&self.mouse)) else { return };
        let (top, above) = (row as f32 * ROW, -f32::from(offset.y));
        if top < above || top + ROW > above + view {
            let most = (shown.len() as f32 * ROW - view).max(0.0);
            list.set_offset(point(offset.x, px(-(top - (view - ROW) / 2.0).clamp(0.0, most))));
        }
    }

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
            self.follow_reader();
            let rows = uniform_list("bookmarks", self.shown_bookmarks().len(), cx.processor(Self::draw_bookmark_rows));
            let list = rows.size_full().track_scroll(&self.bookmark_scroll);
            return div().size_full().relative().overflow_hidden().children(self.draw_room(t)).child(list).children(self.draw_carried(t)).into_any_element();
        }
        let text = if self.marking.finding { "Looking for headings..." } else { "No bookmarks" };
        let button = text_button("headings", "Create from headings", false, t).px_2().max_w_full().truncate();
        let button = button
            .tooltip(tip("Create bookmarks from headings".into()))
            .on_click(cx.listener(|this, _, _, cx| this.bookmarks_from_headings(cx)));
        let column = div().p(px(14.0)).flex().flex_col().items_start().gap_3().child(div().text_color(t.faint).child(text));
        column.when(!self.marking.finding, |d| d.child(button)).into_any_element()
    }

    /// The room for the one that is dragged, as far in as it would be. Not if it goes inside another one.
    fn draw_room(&self, t: Theme) -> Option<Div> {
        let (row, depth) = self.marking.gap?.line?;
        let top = f32::from(self.bookmark_scroll.0.borrow().base_handle.offset().y) + row as f32 * ROW;
        let left = LEFT + INDENT * depth.min(8) as f32;
        let high = self.carried().len() as f32 * ROW;
        Some(div().absolute().top(px(top + 2.0)).left(px(left)).right(px(SCROLLBAR)).h(px(high - 4.0)).rounded(px(5.0)).bg(t.accent.opacity(0.18)))
    }

    /// What is dragged, at the mouse.
    fn draw_carried(&self, t: Theme) -> Option<Div> {
        const MOST: usize = 5;
        let carried = self.carried();
        let first = &self.bookmarks[*carried.first()?];
        // As far in as it would be there.
        let depth = self.marking.gap.and_then(|g| g.line).map_or(first.depth, |l| l.1);
        let top = self.carried_top() + f32::from(self.bookmark_scroll.0.borrow().base_handle.offset().y);
        let rows = carried.iter().take(MOST).map(|i| {
            let b = &self.bookmarks[*i];
            let row = div().h(px(ROW)).pl(px(24.0 + INDENT * (b.depth - first.depth).min(8) as f32)).pr_2().flex().items_center();
            row.child(div().truncate().child(b.title.clone()))
        });
        let place = div().absolute().top(px(top)).left(px(LEFT + INDENT * depth.min(8) as f32)).right(px(SCROLLBAR));
        Some(place.rounded(px(6.0)).bg(t.panel).border_1().border_color(t.line).shadow_lg().children(rows))
    }

    fn draw_bookmark_rows(&mut self, range: Range<usize>, window: &mut Window, cx: &mut Context<Self>) -> Vec<Stateful<Div>> {
        let t = Theme::of(window, cx);
        let shown = self.shown_bookmarks();
        let carried = self.carried();
        let held = !carried.is_empty();
        let into = self.marking.gap.filter(|g| g.line.is_none()).and_then(|g| g.place.inside);
        let menu = self.popup.as_ref().map(|p| p.subject);
        let reader = self.reader_row(&shown).map(|row| shown[row]);
        let chosen = if self.has_bookmarks_chosen() { self.chosen_bookmarks() } else { HashSet::new() };
        let row = |i: &usize| {
            let b = &self.bookmarks[*i];
            let id = b.id;
            let is_reader = reader == Some(*i);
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
                .relative()
                .top(px(self.marking.away.get(&id).copied().unwrap_or(0.0)))
                .when(b.target.is_none(), |d| d.text_color(t.faint))
                .when(is_reader, |d| d.text_color(t.accent).font_weight(FontWeight::MEDIUM))
                // It is at the mouse instead.
                .when(carried.contains(i), |d| d.invisible())
                .when(!held, |d| match &b.target {
                    None => d.tooltip(tip("Leads nowhere. Its page may have been deleted.".into())),
                    Some(Target::Address(address)) => d.tooltip(tip(address.clone())),
                    _ => d,
                })
                .map(|d| match () {
                    _ if into == Some(id) => d.bg(t.pressed),
                    _ if held => d,
                    _ if chosen.contains(&id) => d.bg(t.accent.opacity(0.28)),
                    _ if menu == Some(Subject::Bookmark(id)) => d.bg(t.pressed),
                    _ if is_reader => d.bg(t.accent.opacity(0.14)),
                    _ => d.hover(|s| s.bg(t.hover)),
                })
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, e, window, cx| this.bookmark_down(id, e, window, cx)))
                .on_mouse_down(MouseButton::Right, cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    this.focus.focus(window, cx);
                    this.finish_markup(cx);
                    this.arrange_release();
                    this.picked.active = false;
                    if !this.chosen_bookmarks().contains(&id) {
                        this.marking.choose(Some(id));
                    }
                    this.open_popup(e.position, Subject::Bookmark(id), cx);
                }))
                .child(fold)
                .child(title.flex_1().min_w_0())
                .when(matches!(b.target, Some(Target::Address(_))), |d| d.child(svg().path("link").size(px(14.0)).flex_none().text_color(t.faint)))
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
    use super::{gap_at, left_over, outermost, place_of, reader_at};
    use pdfrond::{Bookmark, BookmarkPlace, Target};

    #[test]
    fn bookmarks_go_with_their_pages() {
        let mark = |(i, (depth, page)): (usize, (usize, Option<usize>))| {
            Bookmark { id: i as u32, title: String::new(), depth, open: true, target: page.map(|p| Target::Page(p, None)) }
        };
        // 0 has 1 and 2 inside, 3 has 4, and 5 never led anywhere.
        let all = [(0, Some(1)), (1, Some(1)), (1, Some(2)), (0, Some(3)), (1, Some(3)), (0, None)];
        let all: Vec<Bookmark> = all.into_iter().enumerate().map(mark).collect();
        assert_eq!(left_over(&all, |p| p == 3), [3], "with what is inside");
        assert_eq!(left_over(&all, |p| p == 1), [1], "one with others that still lead somewhere stays");
        assert_eq!(left_over(&all, |p| p < 3), [0]);
        assert!(left_over(&all, |_| false).is_empty());
    }

    #[test]
    fn chosen_bookmarks_go_with_what_is_inside() {
        let mark = |(i, depth)| Bookmark { id: i as u32, title: String::new(), depth, open: true, target: None };
        // 0 has 1 and 3 inside, and 1 has 2.
        let all: Vec<Bookmark> = [0, 1, 2, 1, 0].into_iter().enumerate().map(mark).collect();
        let of = |ids: &[u32]| outermost(&all, &ids.iter().copied().collect());
        assert_eq!(of(&[2, 0, 3]), [0]);
        assert_eq!(of(&[4, 2, 1]), [1, 4]);
        assert_eq!(of(&[2, 3]), [2, 3]);
        assert!(of(&[]).is_empty());
    }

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

    #[test]
    fn the_reader_is_at_the_last_place_above() {
        let one = |id: u32, depth: usize, target: Option<Target>| Bookmark { id, title: String::new(), depth, open: false, target };
        let page = |page: usize, height: Option<f32>| Some(Target::Page(page, height));
        // Not in the order of the pages, with one that leads nowhere and one to a website.
        let all = [
            one(1, 0, page(5, None)),
            one(2, 0, page(2, Some(100.0))),
            one(3, 1, page(2, Some(100.0))),
            one(4, 1, page(2, Some(400.0))),
            one(5, 0, None),
            one(6, 0, Some(Target::Address("https://example.org".into()))),
            one(7, 0, page(0, Some(300.0))),
        ];
        let at = |page: usize, height: f32| reader_at(&all, (page, height)).map(|i| all[i].id);
        assert_eq!(at(0, 200.0), None);
        assert_eq!([at(0, 300.0), at(1, 700.0), at(2, 99.0)], [Some(7); 3]);
        // The innermost of two in the same place.
        assert_eq!([at(2, 100.0), at(2, 399.0)], [Some(3); 2]);
        assert_eq!([at(2, 400.0), at(4, 0.0)], [Some(4); 2]);
        assert_eq!([at(5, 0.0), at(90, 0.0)], [Some(1); 2]);
        assert_eq!(reader_at(&[], (0, 0.0)), None);
    }
}
