//! Changing the pages themselves from the sidebar: choosing, moving, turning, deleting and adding them.
use super::*;
use std::collections::BTreeSet;

/// What is chosen in the sidebar, and what is happening to it.
#[derive(Default)]
pub(super) struct Picked {
    pub(super) pages: BTreeSet<usize>,
    /// Where a range starts that is chosen with Shift.
    anchor: usize,
    /// Pages are being dragged to before this one.
    pub(super) gap: Option<usize>,
    /// They come from another tab.
    pub(super) awaited: bool,
    /// The menu is open, at this window position.
    menu: Option<Point<Pixels>>,
    /// The last press was in the sidebar, so the Delete key is meant for pages.
    pub(super) active: bool,
    hold: Option<Hold>,
    flight: Option<Flight>,
}

/// Pages that were copied, for all windows.
pub(super) struct Copied {
    /// What the clipboard has as long as nothing else was copied.
    pub(super) text: String,
    pub(super) document: Arc<Document>,
}

impl Global for Copied {}

/// Pages that are being dragged. They are out of the list, which closes up and makes room where they would go.
struct Hold {
    /// How high the held pages before each page are together. One more than there are pages.
    before: Vec<f32>,
    /// How many they are.
    count: Vec<usize>,
    room: f32,
    /// Keeps the list from moving away under the mouse at the start.
    lift: f32,
    /// The place where the dragging started.
    start: usize,
    /// How far the list was scrolled then.
    scroll: Pixels,
}

/// Pages on their way from the list to the stack at the mouse, or out of it.
struct Flight {
    pages: Vec<usize>,
    since: Instant,
    /// Where the stack was let go, in the window. Before that it follows the mouse.
    from: Option<Point<Pixels>>,
}

/// Deletes pages, together with the bookmarks that led to them.
fn without_pages(document: &Document, pages: &[usize]) -> Result<Document, pdfrond::Error> {
    let left_over = bookmarks::left_over(&document.bookmarks(), |page| pages.contains(&page));
    let new = document.delete_pages(pages)?;
    // A damaged list of bookmarks is no reason to keep the pages.
    Ok(if left_over.is_empty() { new } else { new.remove_bookmarks(&left_over).unwrap_or(new) })
}

/// How long pages fly, in seconds.
const FLIGHT: f32 = 0.18;
/// How large pages are in the stack, and how far apart.
const STACK: f32 = 0.55;
const STEP: f32 = 5.0;

/// How far thumbnails still are from their places, so that they glide there.
#[derive(Default)]
pub(super) struct Glide {
    away: HashMap<usize, (f32, f32)>,
    last: Option<Instant>,
}

/// How far pages part where others would go, in window pixels.
const PART: f32 = 18.0;
/// How fast they glide.
const SPEED: f32 = GLIDING;

/// The room for the button below the last page.
pub(super) const ADD: f32 = 52.0;

/// Moves what is known about pages to their new places, and returns what belonged to pages that are gone.
fn renumber<T>(map: &mut HashMap<usize, T>, to: &HashMap<usize, usize>) -> Vec<T> {
    let mut gone = vec![];
    for (page, value) in std::mem::take(map) {
        match to.get(&page) {
            Some(new) => drop(map.insert(*new, value)),
            None => gone.push(value),
        }
    }
    gone
}

/// Files whose pages are being added.
pub(super) struct Adding {
    done: Vec<Document>,
    problems: Vec<String>,
    rest: std::collections::VecDeque<Chosen>,
    at: usize,
    /// The file that was open, and how it was.
    shown: Arc<()>,
    from: Option<Arc<Document>>,
}

impl Adding {
    /// The next one.
    pub(super) fn name(&self) -> Option<&str> {
        self.rest.front().map(|f| f.name.as_str())
    }

    /// Leaves the next one out.
    pub(super) fn skip(&mut self) {
        self.rest.pop_front();
    }
}

impl Viewer {
    /// Follows pages to their new places. `came` says where each one was before.
    pub(super) fn renumber(&mut self, came: &[Option<usize>]) {
        let to: HashMap<usize, usize> = came.iter().enumerate().filter_map(|(new, old)| Some(((*old)?, new))).collect();
        let replaced = renumber(&mut self.replaced, &to).into_iter().map(|r| r.0);
        let gone: Vec<Bitmap> = [&mut self.pages, &mut self.details, &mut self.thumbs]
            .into_iter()
            .flat_map(|map| renumber(map, &to))
            .chain(replaced)
            .collect();
        self.retired.extend(gone.into_iter().map(|b| b.image));
        renumber(&mut self.texts, &to);
        renumber(&mut self.edited, &to);
        renumber(&mut self.fields, &to);
        self.markup.renumber(&to);
        self.comments.renumber(&to);
        self.redaction.renumber(&to);
        // Links say which page they lead to.
        self.links.clear();
        self.stale_texts = self.texts.keys().copied().collect();
        self.search.hits = std::mem::take(&mut self.search.hits).into_iter().filter_map(|(p, h)| Some((*to.get(&p)?, h))).collect();
        self.search.places = std::mem::take(&mut self.search.places).into_iter().filter_map(|(p, y)| Some((*to.get(&p)?, y))).collect();
        self.search.current = self.search.current.and_then(|(p, i)| Some((*to.get(&p)?, i)));
        for places in [&mut self.history, &mut self.future] {
            *places = places.iter().filter_map(|s| Some(Stop { page: *to.get(&s.page)?, ..*s })).collect();
        }
        self.picked.pages = self.picked.pages.iter().filter_map(|p| to.get(p).copied()).collect();
    }

    /// Lets thumbnails glide from where they were. `tops` are the old places, and `came` says where each page was before.
    pub(super) fn glide_from(&mut self, tops: &[(f32, f32)], came: &[Option<usize>]) {
        // From further away than this, they would only flash by.
        let most = self.content.1.max(1.0);
        let old = std::mem::take(&mut self.glide.away);
        // The last one is what comes below the pages.
        let last = [Some(tops.len() - 1)];
        for (page, was) in came.iter().chain(&last).enumerate() {
            let Some(was) = was else { continue };
            let (from, to, more) = (tops[*was], self.thumb_place(page), old.get(was).copied().unwrap_or_default());
            let away = (from.0 - to.0 + more.0, from.1 - to.1 + more.1);
            if away.0.abs() > 0.5 || away.1.abs() > 0.5 {
                self.glide.away.insert(page, (away.0, away.1.clamp(-most, most)));
            }
        }
    }

    /// How far from its usual place a page belongs while something is dragged.
    fn place_of(&self, page: usize) -> (f32, f32) {
        let Some(gap) = self.picked.gap else { return (0.0, 0.0) };
        let columns = self.thumbs_in_row();
        if columns > 1 {
            return match &self.picked.hold {
                Some(hold) => {
                    let before = hold.count.get(page).or(hold.count.last()).copied().unwrap_or(0);
                    let place = page - before.min(page) + (page >= gap) as usize;
                    let (now, usual) = (self.thumb_slot(place), self.thumb_slot(page));
                    if page >= self.sizes.len() {
                        // What comes below the pages. The place where they would go counts as one.
                        return (0.0, self.thumb_row_top(place.div_ceil(columns)) - self.thumb_row_top(page.div_ceil(columns)));
                    }
                    (now.0 - usual.0, now.1 - usual.1)
                }
                // Those of the row part a little.
                None if page < self.sizes.len() && page >= gap && page / columns == gap / columns => (PART / 3.0, 0.0),
                None if page < gap && page / columns == gap / columns => (-PART / 3.0, 0.0),
                None => (0.0, 0.0),
            };
        }
        (0.0, match &self.picked.hold {
            Some(hold) => {
                let before = hold.before.get(page).or(hold.before.last()).copied().unwrap_or(0.0);
                hold.lift - before + if page >= gap { hold.room } else { 0.0 }
            }
            // A file from elsewhere.
            None if page >= gap => PART / 2.0,
            None => -PART / 2.0,
        })
    }

    /// The left and top of a place in the list with several in a row, whether or not there is a page for it.
    fn thumb_slot(&self, slot: usize) -> (f32, f32) {
        let columns = self.thumbs_in_row();
        (3.0 + (slot % columns) as f32 * self.thumb_cell(), self.thumb_row_top(slot / columns))
    }

    /// The pages that show in the list.
    pub(super) fn thumbs_in_view(&self) -> Range<usize> {
        let above = -f32::from(self.thumb_scroll.offset().y);
        let count = self.sizes.len();
        if self.picked.hold.is_none() {
            let first = self.thumb_at(above);
            return first - first % self.thumbs_in_row()..(self.thumb_at(above + self.content.1) + 1).min(count);
        }
        let shown = |page: usize| self.thumb_top(page) + self.place_of(page).1;
        let mut start = self.thumb_at(above);
        while start > 0 && shown(start) > above {
            start -= 1;
        }
        let mut end = start;
        while end < count && shown(end) <= above + self.content.1 {
            end += 1;
        }
        // Others of its row come before it.
        start.saturating_sub(self.thumbs_in_row() - 1)..end
    }

    /// Moves thumbnails a little closer to their places. Whether there is still some way to go.
    pub(super) fn glide(&mut self) -> bool {
        let now = Instant::now();
        let seconds = self.glide.last.replace(now).map_or(1.0 / 60.0, |last| (now - last).as_secs_f32().min(0.05));
        let keep = (-SPEED * seconds).exp();
        if !matches!(self.drag, Some(Drag::Pages(..))) {
            self.picked.hold = None;
        }
        let mut moving = false;
        let holding = self.picked.hold.is_some();
        let pages: BTreeSet<usize> =
            self.glide.away.keys().copied().chain(self.thumb_range.clone()).chain([self.sizes.len()]).collect();
        for page in pages {
            let place = self.place_of(page);
            // What comes into view while dragging is where it belongs already.
            let away = self.glide.away.entry(page).or_insert(if holding { place } else { (0.0, 0.0) });
            *away = (place.0 + (away.0 - place.0) * keep, place.1 + (away.1 - place.1) * keep);
            if (away.0 - place.0).abs().max((away.1 - place.1).abs()) < 0.3 {
                *away = place;
            } else {
                moving = true;
            }
        }
        if let Some(flight) = &self.picked.flight {
            moving = true;
            if flight.since.elapsed().as_secs_f32() > FLIGHT {
                self.picked.flight = None;
            }
        }
        self.glide.away.retain(|_, away| holding || *away != (0.0, 0.0));
        if !moving {
            self.glide.last = None;
        }
        moving
    }

    pub(super) fn glide_of(&self, page: usize) -> (f32, f32) {
        self.glide.away.get(&page).copied().unwrap_or_default()
    }

    /// Whether a page is out of the list, or on its way back.
    pub(super) fn is_held(&self, page: usize) -> bool {
        self.picked.hold.is_some() && self.picked.pages.contains(&page)
            || self.picked.flight.as_ref().is_some_and(|f| f.pages.contains(&page))
    }

    /// Takes the chosen pages out of the list.
    fn hold_pages(&mut self, page: usize) {
        let pages = self.picked_pages();
        let mut before = Vec::with_capacity(self.sizes.len() + 1);
        let (mut total, mut held, mut count) = (0.0, 0, vec![]);
        for p in 0..self.sizes.len() {
            before.push(total);
            count.push(held);
            if self.picked.pages.contains(&p) {
                total += self.thumb_high(p);
                held += 1;
            }
        }
        before.push(total);
        count.push(held);
        if self.thumbs_in_row() > 1 {
            // These only move by whole places, for which the list stays where it is.
            before.fill(0.0);
        }
        // The room for them stays below the mouse, by scrolling as far as that goes.
        let scroll = self.thumb_scroll.offset().y;
        let most = f32::from(self.thumb_scroll.max_offset().y);
        let above = -f32::from(scroll);
        let new = (above - before[page]).clamp(0.0, most);
        self.thumb_scroll.set_offset(point(px(0.0), px(-new)));
        let moved = above - new;
        // Until they have moved, they show where they were.
        for p in self.thumb_range.clone().chain([self.sizes.len()]) {
            self.glide.away.entry(p).or_default().1 -= moved;
        }
        let start = (page..self.sizes.len()).find(|p| !self.picked.pages.contains(p)).unwrap_or(self.sizes.len());
        self.picked.gap = Some(start);
        let room = self.thumb_high(page);
        self.picked.hold = Some(Hold { lift: before[page] - moved, before, count, room, start, scroll });
        self.picked.flight = Some(Flight { pages, since: Instant::now(), from: None });
    }

    /// Before which page they go, by what is shown at the height of the mouse.
    fn gap_for_held(&self) -> usize {
        let y = f32::from(self.mouse.y - self.thumb_scroll.bounds().top()) - f32::from(self.thumb_scroll.offset().y);
        let columns = self.thumbs_in_row();
        if columns > 1 {
            // The place that the mouse is on, among those of the pages that stayed.
            let x = f32::from(self.mouse.x - self.thumb_scroll.bounds().left()) - 3.0;
            let column = ((x / self.thumb_cell()).max(0.0) as usize).min(columns - 1);
            let slot = self.thumb_row_at(y) * columns + column;
            return (0..self.sizes.len()).filter(|p| !self.picked.pages.contains(p)).nth(slot).unwrap_or(self.sizes.len());
        }
        let middle = |p: usize| self.thumb_top(p) + self.thumb_high(p) / 2.0 + self.place_of(p).1;
        let view = self.thumbs_in_view();
        let after = view.clone().filter(|p| !self.picked.pages.contains(p)).find(|p| middle(*p) > y);
        // Nothing in view is below the mouse: whatever comes next.
        after.unwrap_or_else(|| (view.end..self.sizes.len()).find(|p| !self.picked.pages.contains(p)).unwrap_or(self.sizes.len()))
    }

    /// Puts dragged pages back where they came from.
    pub(super) fn put_pages_back(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(hold) = self.picked.hold.take() else { return false };
        self.drag = None;
        self.picked.gap = None;
        let moved = f32::from(hold.scroll - self.thumb_scroll.offset().y);
        self.thumb_scroll.set_offset(point(px(0.0), hold.scroll));
        self.glide.away.values_mut().for_each(|away| away.1 -= moved);
        self.let_fly();
        cx.notify();
        true
    }

    /// Sends the pages from the mouse to their places.
    fn let_fly(&mut self) {
        let pages = self.picked_pages();
        for page in &pages {
            self.glide.away.remove(page);
        }
        self.picked.flight = Some(Flight { pages, since: Instant::now(), from: Some(self.mouse) });
    }

    /// The stack of dragged pages at the mouse, and pages on their way to it or from it.
    pub(super) fn draw_held(&self, t: Theme) -> Vec<AnyElement> {
        let corner = point(px(self.corner.0), px(self.corner.1));
        let area = self.thumb_scroll.bounds();
        // Left, top, width and height in the window: in the list, and in the stack.
        let listed = |page: usize| {
            let scale = self.thumb_scale(page) / self.pixels;
            let (w, h) = (self.sizes[page].0 * scale, self.sizes[page].1 * scale);
            let top = area.top() + self.thumb_scroll.offset().y - corner.y;
            let (place, glide) = (self.thumb_place(page), self.glide_of(page));
            let left = f32::from(area.left() - corner.x) + place.0 + glide.0 + (self.thumb_cell() - w) / 2.0;
            [left, f32::from(top) + place.1 + glide.1 + 12.0, w, h]
        };
        let stacked = |page: usize, at: Point<Pixels>, nth: usize| {
            let [_, _, w, h] = listed(page);
            let step = nth as f32 * STEP;
            [f32::from(at.x - corner.x) - w * STACK / 3.0 + step, f32::from(at.y - corner.y) - h * STACK / 4.0 + step, w * STACK, h * STACK]
        };
        let sheet = |page: usize, [x, y, w, h]: [f32; 4], badge: Option<usize>| {
            let picture = self.thumbs.get(&page).map(|b| img(b.image.clone()).size_full().object_fit(ObjectFit::Fill));
            let badge = badge.map(|count| {
                div()
                    .absolute()
                    .top(px(-9.0))
                    .right(px(-9.0))
                    .min_w(px(22.0))
                    .h(px(22.0))
                    .px_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(11.0))
                    .bg(t.accent)
                    .text_color(white())
                    .text_size(px(12.0))
                    .child(count.to_string())
            });
            let sheet = div().absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h)).bg(white()).border_1().border_color(t.line);
            sheet.shadow_md().children(picture).children(badge).into_any_element()
        };
        let mut out = vec![];
        let flown = self.picked.flight.as_ref().map(|f| (f, (f.since.elapsed().as_secs_f32() / FLIGHT).min(1.0)));
        if let Some(Drag::Pages(page, _)) = self.drag.filter(|_| self.picked.hold.is_some()) {
            // The one that was pressed is on top.
            let pages = self.picked_pages();
            let below = pages.iter().copied().filter(|p| *p != page).take(2);
            let stack: Vec<usize> = std::iter::once(page).chain(below).collect();
            for (nth, p) in stack.iter().enumerate().rev() {
                // What still flies is not there yet.
                if nth == 0 || flown.as_ref().is_none_or(|f| f.1 >= 1.0) {
                    out.push(sheet(*p, stacked(*p, self.mouse, nth), (nth == 0 && pages.len() > 1).then_some(pages.len())));
                }
            }
        }
        if let Some((flight, part)) = flown {
            let at = flight.from.unwrap_or(self.mouse);
            // Fast at first, then slower.
            let part = 1.0 - (1.0 - part).powi(3);
            let part = if flight.from.is_some() { 1.0 - part } else { part };
            let seen = -f32::from(area.size.height)..self.content.1 + f32::from(area.size.height);
            // They go below what is above and under the list.
            let top = f32::from(area.top() - corner.y);
            let mut flying = vec![];
            for page in flight.pages.iter().copied().filter(|p| *p < self.sizes.len()) {
                let (a, b) = (listed(page), stacked(page, at, 0));
                if seen.contains(&a[1]) {
                    let [x, y, w, h] = std::array::from_fn(|i| a[i] + (b[i] - a[i]) * part);
                    flying.push(sheet(page, [x, y - top, w, h], None));
                }
            }
            let window = div().absolute().left_0().w_full().top(px(top)).h(area.size.height).overflow_hidden();
            out.push(window.children(flying).into_any_element());
        }
        out
    }

    pub(super) fn picked_pages(&self) -> Vec<usize> {
        self.picked.pages.iter().copied().filter(|p| *p < self.sizes.len()).collect()
    }

    fn change_pages(&mut self, new: Result<Document, pdfrond::Error>, what: &'static str, cx: &mut Context<Self>) -> bool {
        match new {
            Ok(new) => {
                self.edit(new, what, cx);
                true
            }
            Err(e) => {
                self.say(format!("Could not change the pages: {}", e.0), cx);
                false
            }
        }
    }

    /// Whether the Delete key is meant for the chosen pages, which the sidebar then shows.
    pub(super) fn has_picked(&self) -> bool {
        self.picked.active && self.shows_sidebar() && self.side == Side::Pages && !self.picked.pages.is_empty()
    }

    /// Chooses pages that came back, or lets go of all.
    pub(super) fn pick_returned(&mut self, pages: BTreeSet<usize>) {
        self.picked.anchor = pages.first().copied().unwrap_or(0);
        self.picked.active = self.picked.active && !pages.is_empty();
        self.picked.pages = pages;
    }

    /// Copies the chosen pages, if the last press was in the sidebar. They can go into the document of another window too.
    pub(super) fn copy_pages(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.has_picked() {
            return false;
        }
        self.finish_markup(cx);
        let pages = self.picked_pages();
        let Some(document) = self.document.clone() else { return false };
        let others: Vec<usize> = (0..document.page_count()).filter(|p| !pages.contains(p)).collect();
        let copied = if others.is_empty() { Ok(document) } else { document.delete_pages(&others).map(Arc::new) };
        match copied {
            Ok(document) => {
                // The clipboard says that they were copied last. Other programs get this text.
                let text = format!("{} of {}", if pages.len() == 1 { "1 page".into() } else { format!("{} pages", pages.len()) }, self.name);
                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                cx.set_global(Copied { text, document });
            }
            Err(e) => self.say(format!("Could not copy the pages: {}", e.0), cx),
        }
        true
    }

    /// Puts copied pages after the chosen ones, or else after the one in view.
    pub(super) fn paste_pages(&mut self, other: &Document, cx: &mut Context<Self>) {
        self.finish_markup(cx);
        self.place_pages(other, self.after_picked(), cx);
    }

    /// The place after the chosen pages, or else after the one in view.
    pub(super) fn after_picked(&self) -> usize {
        self.picked_pages().last().copied().filter(|_| self.has_picked()).unwrap_or(self.current_page()) + 1
    }

    /// Puts all pages of another document before the page `at`, and chooses them.
    pub(super) fn place_pages(&mut self, other: &Document, at: usize, cx: &mut Context<Self>) {
        self.finish_markup(cx);
        let Some(document) = self.document.clone() else { return };
        let at = at.min(document.page_count());
        if self.change_pages(document.insert_pages(other, at), "add pages", cx) {
            self.picked.pages = (at..at + other.page_count()).collect();
            self.picked.anchor = at;
            self.go_to(at, cx);
        }
    }

    /// Chooses every page, if the last press was in the sidebar.
    pub(super) fn pick_all_pages(&mut self) -> bool {
        if !self.has_picked() {
            return false;
        }
        self.picked.pages = (0..self.sizes.len()).collect();
        true
    }

    pub(super) fn delete_picked(&mut self, cx: &mut Context<Self>) {
        self.delete_these(self.picked_pages(), cx);
    }

    fn delete_these(&mut self, pages: Vec<usize>, cx: &mut Context<Self>) {
        self.finish_markup(cx);
        let Some(document) = self.document.clone().filter(|_| !pages.is_empty()) else { return };
        if pages.len() >= document.page_count() {
            // An empty one takes their place, as there has to be a page.
            let ((w, h), count) = (document.page_size(0), document.page_count());
            let empty = Document::blank(w, h).and_then(|blank| without_pages(&document.insert_pages(&blank, count)?, &pages));
            if self.change_pages(empty, "delete pages", cx) {
                self.picked.pages = BTreeSet::from([0]);
                self.picked.anchor = 0;
            }
            return;
        }
        if self.change_pages(without_pages(&document, &pages), if pages.len() == 1 { "delete page" } else { "delete pages" }, cx) {
            // The next page is chosen, so that several can be deleted one by one.
            let next = pages[0].min(self.sizes.len() - 1);
            self.picked.pages = BTreeSet::from([next]);
            self.picked.anchor = next;
        }
    }

    fn rotate_picked(&mut self, turns: i32, cx: &mut Context<Self>) {
        self.finish_markup(cx);
        let pages = self.picked_pages();
        let Some(document) = self.document.clone() else { return };
        if !pages.is_empty() {
            self.change_pages(document.rotate_pages(&pages, turns), if pages.len() == 1 { "rotate page" } else { "rotate pages" }, cx);
        }
    }

    // The mouse

    pub(super) fn thumb_down(&mut self, page: usize, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        window.prevent_default();
        // Keys are for the pages now, not for what was chosen on one.
        self.finish_markup(cx);
        self.arrange_release();
        self.mouse = e.position;
        let picked = &mut self.picked;
        picked.active = true;
        picked.gap = None;
        if e.modifiers.secondary(cx) {
            if !picked.pages.remove(&page) {
                picked.pages.insert(page);
            }
            picked.anchor = page;
        } else if e.modifiers.shift {
            picked.pages = (picked.anchor.min(page)..=picked.anchor.max(page)).collect();
        } else {
            if !picked.pages.contains(&page) {
                picked.pages = BTreeSet::from([page]);
            }
            picked.anchor = page;
            self.drag = Some(Drag::Pages(page, e.position));
        }
        cx.notify();
    }

    /// Before which page something goes that is let go at the mouse.
    fn gap_at_mouse(&self) -> usize {
        let y = f32::from(self.mouse.y - self.thumb_scroll.bounds().top()) - f32::from(self.thumb_scroll.offset().y);
        let columns = self.thumbs_in_row();
        if columns > 1 {
            let x = f32::from(self.mouse.x - self.thumb_scroll.bounds().left()) - 3.0;
            let column = ((x / self.thumb_cell()).round().max(0.0) as usize).min(columns);
            return (self.thumb_row_at(y) * columns + column).min(self.sizes.len());
        }
        let page = self.thumb_at(y);
        let middle = self.thumb_top(page) + self.thumb_high(page) / 2.0;
        if y > middle { page + 1 } else { page }
    }

    /// Whether pages are being dragged.
    pub(super) fn holds_pages(&self) -> bool {
        self.picked.hold.is_some()
    }

    pub(super) fn over_thumbs(&self) -> bool {
        self.shows_sidebar() && self.side == Side::Pages && self.thumb_scroll.bounds().contains(&self.mouse)
    }

    /// Where a file would go that is being dragged over the sidebar.
    pub(super) fn aim(&mut self) {
        self.picked.gap = self.over_thumbs().then(|| self.gap_at_mouse());
    }

    pub(super) fn drag_pages(&mut self, start: Point<Pixels>) {
        // A slight movement still counts as a click.
        let Some(Drag::Pages(page, _)) = self.drag else { return };
        if self.picked.hold.is_none() {
            if (self.mouse - start).magnitude() <= 5.0 || self.picked_pages().is_empty() {
                return;
            }
            return self.hold_pages(page);
        }
        self.aim_held();
    }

    fn aim_held(&mut self) {
        let gap = self.gap_for_held();
        self.picked.gap = Some(gap);
        if let Some(hold) = &mut self.picked.hold
            && gap != hold.start
        {
            hold.lift = 0.0;
        }
    }

    pub(super) fn drop_pages(&mut self, page: usize, cx: &mut Context<Self>) {
        let Some(gap) = self.picked.gap.take() else {
            // It was only a click.
            self.picked.pages = BTreeSet::from([page]);
            self.done_with_sidebar();
            return self.jump(|this| this.go_to(page, cx));
        };
        if !self.over_thumbs() {
            self.put_pages_back(cx);
            return;
        }
        self.finish_markup(cx);
        let pages = self.picked_pages();
        let Some(document) = self.document.clone() else { return };
        // Where they are already.
        let first = pages.first().copied().unwrap_or(gap);
        let together = pages.iter().enumerate().all(|(i, p)| *p == first + i);
        if pages.is_empty() || together && (first..=first + pages.len()).contains(&gap) {
            self.put_pages_back(cx);
            return;
        }
        if self.change_pages(document.move_pages(&pages, gap), if pages.len() == 1 { "move page" } else { "move pages" }, cx) {
            self.picked.hold = None;
            self.let_fly();
        } else {
            self.put_pages_back(cx);
        }
    }

    /// Scrolls the list while something is dragged to its top or bottom.
    pub(super) fn scroll_thumbs(&mut self, seconds: f32) -> bool {
        if self.picked.gap.is_none() {
            return false;
        }
        const EDGE: f32 = 40.0;
        let area = self.thumb_scroll.bounds();
        let (top, bottom) = (f32::from(self.mouse.y - area.top()), f32::from(area.bottom() - self.mouse.y));
        let speed = if top < EDGE { top - EDGE } else if bottom < EDGE { EDGE - bottom } else { return false };
        let most = f32::from(self.thumb_scroll.max_offset().y);
        let now = -f32::from(self.thumb_scroll.offset().y);
        let new = (now + speed.clamp(-80.0, 80.0) * 12.0 * seconds).clamp(0.0, most);
        self.thumb_scroll.set_offset(point(px(0.0), px(-new)));
        if self.picked.hold.is_some() {
            self.aim_held();
        } else {
            self.picked.gap = Some(self.gap_at_mouse());
        }
        new != now || seconds == 0.0
    }

    // Adding pages

    /// Puts an empty page before the page `at`, as large as the one next to it.
    fn add_blank(&mut self, at: usize, cx: &mut Context<Self>) {
        self.finish_markup(cx);
        let Some(document) = self.document.clone() else { return };
        let at = at.min(document.page_count());
        let (w, h) = document.page_size(at.saturating_sub(1));
        if self.change_pages(Document::blank(w, h).and_then(|blank| document.insert_pages(&blank, at)), "add blank page", cx) {
            self.picked.pages = BTreeSet::from([at]);
            self.picked.anchor = at;
            self.go_to(at, cx);
        }
    }

    /// Asks for files, whose pages go before the page `at`.
    fn add_pages(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = platform::choose_some(platform::Files::Documents, true, window, cx);
        cx.spawn(async move |this, cx| {
            let chosen = chosen.await;
            let _ = this.update(cx, |this, cx| match chosen {
                Ok(files) => this.insert_all(files, at, cx),
                Err(e) => this.say(e, cx),
            });
        })
        .detach();
    }

    /// Adds the pages of files, one after the other, as one step to undo.
    pub(super) fn insert_all(&mut self, files: Vec<Chosen>, at: usize, cx: &mut Context<Self>) {
        if files.is_empty() {
            return;
        }
        // Pages can move while the files are read.
        let adding = Adding { done: vec![], problems: vec![], rest: files.into(), at, shown: self.versions.file(), from: self.document.clone() };
        self.add_files(adding, Key::default(), cx);
    }

    /// Opens the files one after the other, the first one with a password, and adds them at the end. Stops to ask for a password.
    pub(super) fn add_files(&mut self, mut adding: Adding, key: Key, cx: &mut Context<Self>) {
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let mut key = key;
            let mut asks = None;
            while let Some(file) = adding.rest.pop_front() {
                let origin = crate::open::Origin::of(&file);
                crate::open::prepare(&file.data, &origin).await;
                let with = std::mem::take(&mut key);
                let tried = with.clone();
                let work = executor.spawn(async move {
                    let opened = crate::open::document(file.data.clone(), &origin, &with, markup::read_picture).map(|o| o.0);
                    (opened, file)
                });
                let (opened, file) = work.await;
                match opened {
                    Ok(other) => adding.done.push(other),
                    Err(e) => {
                        asks = tried.missing(&e);
                        if asks.is_some() {
                            adding.rest.push_front(file);
                            break;
                        }
                        adding.problems.push(format!("Could not open {}: {}", file.name, e.0));
                    }
                }
            }
            let _ = this.update(cx, |this, cx| {
                if !Arc::ptr_eq(&adding.shown, &this.versions.file()) {
                    this.password.take_if(|p| p.file.is_none());
                    return cx.notify();
                }
                if let Some((asks, wrong)) = asks {
                    this.password = Some(Password { file: None, adding: Some(adding), begins: true, asks, wrong });
                    return cx.notify();
                }
                this.password = None;
                cx.notify();
                let Adding { done: others, problems, at, from, .. } = adding;
                if !problems.is_empty() {
                    this.say(problems.join(". "), cx);
                }
                if others.is_empty() {
                    return;
                }
                this.finish_markup(cx);
                let Some(document) = this.document.clone() else { return };
                let came = from.map(|from| document.pages_from(&from)).unwrap_or_default();
                let place = |was: usize| came.iter().position(|c| *c == Some(was));
                let at = place(at).or_else(|| Some(place(at.checked_sub(1)?)? + 1)).unwrap_or(at).min(document.page_count());
                let count: usize = others.iter().map(Document::page_count).sum();
                // Each goes before those that were added already, so the last one is first.
                let mut others = others.iter().rev();
                let first = others.next().map(|other| document.insert_pages(other, at));
                let Some(new) = first.map(|new| others.try_fold(new?, |new, other| new.insert_pages(other, at))) else { return };
                if this.change_pages(new, "add pages", cx) {
                    this.picked.pages = (at..at + count).collect();
                    this.picked.anchor = at;
                    this.go_to(at, cx);
                }
            });
        })
        .detach();
    }

    // What is shown

    /// The button below the last page.
    pub(super) fn draw_add(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        let glide = self.glide_of(self.sizes.len()).1;
        div().absolute().top(px(self.thumb_top(self.sizes.len()) + 10.0 + glide)).left_0().w_full().flex().justify_center().child(
            icon_button("plus", "Add file", Look::Normal, t).on_click(cx.listener(|this, _, window, cx| {
                this.add_pages(usize::MAX, window, cx);
            })),
        ).child(
            icon_button("page-add", "Add blank page", Look::Normal, t).on_click(cx.listener(|this, _, _, cx| this.add_blank(usize::MAX, cx))),
        )
    }

    /// The line where pages would go.
    pub(super) fn draw_gap(&self, t: Theme) -> Option<Div> {
        // Dragged pages have room instead.
        let gap = self.picked.gap.filter(|_| self.picked.hold.is_none())?;
        if self.thumbs_in_row() > 1 {
            // Between two of a row, or before its first.
            let (x, y) = self.thumb_slot(gap);
            let bar = div().absolute().left(px((x - 1.5).max(1.0))).top(px(y + 8.0)).w(px(3.0)).h(px(self.thumb_high(gap.min(self.sizes.len() - 1)) - 20.0));
            return Some(bar.rounded(px(1.5)).bg(t.accent));
        }
        Some(div().absolute().top(px(self.thumb_top(gap) + 4.0)).left(px(14.0)).right(px(14.0)).h(px(3.0)).rounded(px(1.5)).bg(t.accent))
    }

    pub(super) fn open_page_menu(&mut self, page: usize, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        window.prevent_default();
        self.finish_markup(cx);
        self.arrange_release();
        self.picked.active = true;
        if !self.picked.pages.contains(&page) {
            self.picked.pages = BTreeSet::from([page]);
            self.picked.anchor = page;
        }
        self.picked.menu = Some(e.position);
        cx.notify();
    }

    pub(super) fn close_page_menu(&mut self) -> bool {
        self.picked.menu.take().is_some()
    }

    pub(super) fn draw_page_menu(&self, t: Theme, cx: &mut Context<Self>) -> Option<Div> {
        let at = self.picked.menu?;
        let pages = self.picked_pages();
        let (first, last) = (*pages.first()?, *pages.last()?);
        let many = pages.len() > 1;
        let (before, after) = (first > 0, last + 1 < self.sizes.len());
        type Action = Box<dyn Fn(&mut Viewer, &mut Window, &mut Context<Viewer>)>;
        // Entries of 28 pixels, and lines of 9 with their margins.
        let high = Cell::new(12.0_f32);
        let row = |id: &'static str, icon: &'static str, name: &str, can: bool, action: Action| {
            high.set(high.get() + 28.0);
            div()
                .id(id)
                .h(px(28.0))
                .px_2()
                .flex()
                .flex_none()
                .items_center()
                .gap_3()
                .rounded(px(5.0))
                .map(|d| if can { d.hover(|s| s.bg(t.hover)) } else { d.opacity(0.4) })
                .child(svg().path(icon).size(px(18.0)).flex_none().text_color(t.text))
                .child(name.to_string())
                .on_click(cx.listener(move |this, _, window, cx| {
                    if can {
                        this.close_page_menu();
                        action(this, window, cx);
                        cx.notify();
                    }
                }))
                .into_any_element()
        };
        let line = || {
            high.set(high.get() + 9.0);
            div().h(px(1.0)).mx_2().my(px(4.0)).flex_none().bg(t.line).into_any_element()
        };
        let delete = if many { format!("Delete {} pages", pages.len()) } else { "Delete page".into() };
        let export = match (cfg!(target_family = "wasm"), many) {
            (false, true) => "Save as images...",
            (false, false) => "Save as image...",
            (true, true) => "Download as images...",
            (true, false) => "Download as image...",
        };
        let rows = vec![
            row("copy-pages", "copy", "Copy", true, Box::new(|this, _, cx| {
                this.copy_pages(cx);
            })),
            row("paste-pages", "paste", "Paste", true, Box::new(|this, _, cx| {
                // Into the sidebar, whatever was pressed before.
                this.picked.active = true;
                this.paste(cx);
            })),
            line(),
            row("turn-right", "rotate", "Rotate right", true, Box::new(|this, _, cx| this.rotate_picked(1, cx))),
            row("turn-left", "rotate-left", "Rotate left", true, Box::new(|this, _, cx| this.rotate_picked(-1, cx))),
            row("page-size", "fit-page", "Page size...", true, Box::new(|this, w, cx| this.open_page_size(w, cx))),
            row("crop-pages", "crop", "Crop pages...", true, Box::new(|this, w, cx| this.open_crop(this.picked_pages(), w, cx))),
            line(),
            row("blank-before", "page-add", "Add blank page before", true, Box::new(move |this, _, cx| this.add_blank(first, cx))),
            row("blank-after", "page-add", "Add blank page after", true, Box::new(move |this, _, cx| this.add_blank(last + 1, cx))),
            row("add-before", "page-before", "Add file before...", true, Box::new(move |this, w, cx| this.add_pages(first, w, cx))),
            row("add-after", "page-after", "Add file after...", true, Box::new(move |this, w, cx| this.add_pages(last + 1, w, cx))),
            line(),
            row("export-images", "picture", export, true, Box::new(|this, w, cx| this.open_imaging(this.picked_pages(), w, cx))),
            line(),
            row("delete-pages", "delete", &delete, true, Box::new(|this, _, cx| this.delete_picked(cx))),
            row("delete-before", "delete", "Delete pages before", before, Box::new(move |this, _, cx| this.delete_these((0..first).collect(), cx))),
            row("delete-after", "delete", "Delete pages after", after, Box::new(move |this, _, cx| {
                this.delete_these((last + 1..this.sizes.len()).collect(), cx)
            })),
        ];
        const WIDE: f32 = 220.0;
        // In a low window it scrolls.
        let high = high.get().min(self.content.1 - 8.0);
        let x = (f32::from(at.x) - self.corner.0).min(self.content.0 - WIDE - 8.0).max(4.0);
        let y = (f32::from(at.y) - self.corner.1).min(self.content.1 - high - 4.0).max(4.0);
        Some(
            div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(WIDE))
                .h(px(high))
                .rounded(px(8.0))
                .bg(t.panel)
                .border_1()
                .border_color(t.line)
                .shadow_lg()
                .occlude()
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.close_page_menu();
                    cx.notify();
                }))
                .child(div().id("page-menu").size_full().overflow_y_scroll().p(px(5.0)).flex().flex_col().children(rows)),
        )
    }
}
