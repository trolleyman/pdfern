//! Several things that are chosen at once: with a rectangle, or one by one with Shift. The usual tool chooses what was added, and the one
//! for the content of the page also what is part of that.
use super::markup::{Spot, line_box};
use super::*;
use pdfrond::{Annotation, Change, Kind, Rework, Rgb, Shape};

#[derive(Default)]
pub(super) struct Group {
    /// What was added to pages: page and id.
    marks: Vec<(usize, usize)>,
    /// What is part of a page: the operators that draw it, and the area of each thing.
    items: Vec<Part>,
    /// Where the mouse was pressed on a page, for a rectangle.
    band: Option<(usize, Spot)>,
    /// Where it was pressed in the document, for moving, and how far it is from there.
    held: Option<(Point<Pixels>, (f32, f32))>,
    moved: Option<Spot>,
}

#[derive(Clone)]
struct Part {
    page: usize,
    steps: Vec<usize>,
    rects: Vec<[f32; 4]>,
}

fn touches(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[2] && a[2] > b[0] && a[1] < b[3] && a[3] > b[1]
}

fn inside(r: [f32; 4], (x, y): Spot) -> bool {
    (r[0]..=r[2]).contains(&x) && (r[1]..=r[3]).contains(&y)
}

impl Group {
    pub(super) fn is_empty(&self) -> bool {
        self.marks.is_empty() && self.items.is_empty()
    }

    fn count(&self) -> usize {
        self.marks.len() + self.items.iter().map(|i| i.rects.len()).sum::<usize>()
    }

    /// Ends whatever the mouse was doing.
    pub(super) fn let_go(&mut self) {
        (self.band, self.held, self.moved) = (None, None, None);
    }

    pub(super) fn clear(&mut self) -> bool {
        let was = !self.is_empty() || self.band.is_some();
        *self = Group::default();
        was
    }
}

/// Whether most of a mark is on something. The rest can be on what is beside it.
fn is_mostly(a: &Annotation, on: impl Fn(Spot) -> bool) -> bool {
    let parts = a.parts.iter().filter(|p| on(((p[0] + p[2]) / 2.0, (p[1] + p[3]) / 2.0))).count();
    matches!(a.kind, Kind::Mark(_)) && !a.locked && parts * 2 > a.parts.len()
}

/// The marks on a text box or picture that was added. They come after it, as it was there first.
pub(super) fn marks_over(all: &[Annotation], a: &Annotation) -> Vec<usize> {
    if !matches!(a.kind, Kind::Text | Kind::Picture | Kind::Other) {
        return vec![];
    }
    all.iter().filter(|m| m.id > a.id && is_mostly(m, |p| a.shape.contains(p))).map(|m| m.id).collect()
}

/// Takes marks along as what they are on goes from one shape to another.
pub(super) fn carry_marks(document: Document, page: usize, marks: &[usize], from: &Shape, to: &Shape) -> Result<Document, pdfrond::Error> {
    if marks.is_empty() || from == to {
        return Ok(document);
    }
    if (from.angle, from.size) == (to.angle, to.size) {
        return move_marks(document, page, marks, (to.center.0 - from.center.0, to.center.1 - from.center.1));
    }
    document.turn_marks(page, marks, from, to)
}

/// Where the text of a box was drawn, once that has another shape: its lines keep their size, and start at the top left.
pub(super) fn text_place(from: &Shape, to: &Shape) -> Shape {
    let center = to.to_page(((from.size.0 - to.size.0) / 2.0, (from.size.1 - to.size.1) / 2.0));
    Shape { center, size: from.size, ..*to }
}

/// The marks that belong to a text, most of whose parts are on it.
pub(super) fn marks_on(document: &Document, page: usize, rects: &[[f32; 4]]) -> Vec<usize> {
    let belongs = |a: &Annotation| is_mostly(a, |p| rects.iter().any(|r| inside(*r, p)));
    document.annotations(page).into_iter().filter(belongs).map(|a| a.id).collect()
}

/// Moves marks along with their text.
pub(super) fn move_marks(document: Document, page: usize, marks: &[usize], by: Spot) -> Result<Document, pdfrond::Error> {
    marks.iter().try_fold(document, |d, id| d.change_annotation(page, *id, Change::Move(by.0, by.1)))
}

impl Viewer {
    /// A press with the mouse, for choosing several things or for what is chosen. Whether it was for that.
    pub(super) fn group_down(&mut self, e: &MouseDownEvent, page: usize, at: Spot, cx: &mut Context<Self>) -> bool {
        // The other tools make something with a press.
        let deep = self.is_arranging();
        if !deep && self.markup.tool().is_some() {
            return false;
        }
        let (w, h) = self.sizes[page];
        if !inside([0.0, 0.0, w, h], at) {
            return self.group.clear();
        }
        let under = self.annotations(page).iter().rev().find(|a| a.contains(at) && !a.locked).cloned();
        if e.modifiers.shift || e.modifiers.secondary(cx) {
            // With Ctrl there can be something below the start of a rectangle, such as text or a picture as large as the page.
            let Some(a) = under else {
                return if deep && e.modifiers.shift { self.group_toggle_part(page, at, cx) } else { e.modifiers.secondary(cx) && self.link_at(e.position).is_none() && self.start_band(page, at, cx) };
            };
            self.group_chosen();
            let place = (page, a.id);
            if self.group.marks.contains(&place) {
                self.group.marks.retain(|m| *m != place);
            } else {
                self.group.marks.push(place);
            }
            self.group_of_one();
            cx.notify();
            return true;
        }
        let on_group = under.as_ref().is_some_and(|a| self.group.marks.contains(&(page, a.id)))
            || self.group.items.iter().any(|i| i.page == page && i.rects.iter().any(|r| inside(*r, at)));
        if on_group {
            self.group.held = Some((e.position, self.scroll));
            self.group.moved = None;
            self.drag = Some(Drag::Markup);
            cx.notify();
            return true;
        }
        self.group.clear();
        // What a click chooses by itself has its own bar and handles. Without the tool for the content of the page, text comes first.
        deep && e.click_count == 1 && under.is_none() && !self.arrange_takes(page, at) && self.start_band(page, at, cx)
    }

    /// What was chosen by itself becomes one of several.
    fn group_chosen(&mut self) {
        if self.group.is_empty() {
            self.group.marks.extend(self.markup.take_chosen());
            if let Some((page, steps, _, rect)) = self.arrange_chosen() {
                self.group.items.push(Part { page, steps, rects: vec![rect] });
            }
        }
        self.arrange_release();
    }

    /// Chooses one more thing that is part of the page, or lets go of it.
    fn group_toggle_part(&mut self, page: usize, at: Spot, cx: &mut Context<Self>) -> bool {
        let Some((steps, rect)) = self.part_at(page, at) else { return self.start_band(page, at, cx) };
        self.group_chosen();
        // All of a page is changed at once, as its operators get other numbers with each change.
        if !self.group.items.iter().any(|p| p.page == page) {
            self.group.items.push(Part { page, steps: vec![], rects: vec![] });
        }
        if let Some(part) = self.group.items.iter_mut().find(|p| p.page == page) {
            if part.rects.contains(&rect) {
                part.rects.retain(|r| *r != rect);
                part.steps.retain(|s| !steps.contains(s));
            } else {
                part.rects.push(rect);
                part.steps.extend(steps);
                part.steps.sort();
                part.steps.dedup();
            }
        }
        self.group.items.retain(|p| !p.rects.is_empty());
        self.group_of_one();
        cx.notify();
        true
    }

    pub(super) fn start_band(&mut self, page: usize, at: Spot, cx: &mut Context<Self>) -> bool {
        self.finish_markup(cx);
        self.arrange_release();
        self.selection = None;
        self.group.clear();
        self.group.band = Some((page, at));
        self.drag = Some(Drag::Markup);
        cx.notify();
        true
    }

    /// A single thing is chosen like any other, with its handles.
    fn group_of_one(&mut self) {
        if let ([one], true) = (&self.group.marks[..], self.group.items.is_empty()) {
            let one = *one;
            self.group.clear();
            self.markup.choose(one);
        }
    }

    /// Whether the mouse is moving things or dragging out a rectangle.
    pub(super) fn group_move(&mut self, cx: &mut Context<Self>) -> bool {
        if self.group.band.is_some() {
            cx.notify();
            return true;
        }
        let Some((from, scroll)) = self.group.held else { return false };
        let by = |to: Pixels, from: Pixels, now: f32, before: f32| (f32::from(to - from) + now - before) / self.zoom;
        let by = (by(self.mouse.x, from.x, self.scroll.0, scroll.0), by(self.mouse.y, from.y, self.scroll.1, scroll.1));
        if self.group.moved.is_none() && by.0.hypot(by.1) * self.zoom < 3.0 {
            return true;
        }
        self.group.moved = Some(by);
        let change = |this: &mut Self, base: &Document| this.moved_group(base, by);
        self.change_group(change, true, cx);
        true
    }

    /// A version with what is chosen elsewhere.
    fn moved_group(&mut self, base: &Document, by: Spot) -> Result<Document, pdfrond::Error> {
        let mut new: Option<Document> = None;
        let mut along = self.group.marks.clone();
        for (page, id) in self.group.marks.clone() {
            let all = base.annotations(page);
            let over = all.iter().find(|a| a.id == id).map(|a| marks_over(&all, a)).unwrap_or_default();
            along.extend(over.into_iter().map(|id| (page, id)));
        }
        for part in self.group.items.clone() {
            let Some(items) = self.items(part.page) else { continue };
            let marks = marks_on(base, part.page, &part.rects);
            along.extend(marks.into_iter().map(|id| (part.page, id)));
            new = Some(new.as_ref().unwrap_or(base).rework(part.page, &items, &part.steps, &Rework::Move(by.0, by.1))?);
        }
        along.sort();
        along.dedup();
        for (page, id) in along {
            new = Some(new.as_ref().unwrap_or(base).change_annotation(page, id, Change::Move(by.0, by.1))?);
        }
        new.ok_or(pdfrond::Error("nothing is chosen".into()))
    }

    fn change_group(
        &mut self,
        change: impl FnOnce(&mut Self, &Document) -> Result<Document, pdfrond::Error>,
        trying: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(base) = self.base() else { return };
        let new = change(self, &base);
        self.show_change(new, trying, cx);
    }

    pub(super) fn group_up(&mut self, cx: &mut Context<Self>) -> bool {
        if let Some((page, from)) = self.group.band.take() {
            let area = self.dragged_rect(page, from, false);
            // A click where nothing is only lets go of what was chosen.
            if (area[2] - area[0]).max(area[3] - area[1]) * self.zoom >= 3.0 {
                self.choose_area(page, area);
            }
            cx.notify();
            return true;
        }
        if self.group.held.take().is_none() {
            return false;
        }
        if let Some(by) = self.group.moved.take() {
            let before: Vec<_> = self.group.items.clone().into_iter().filter_map(|p| Some((self.items(p.page)?, p))).collect();
            self.settle(cx);
            self.arrange.forget();
            // They have other operators now.
            let follow = |(items, part): (Arc<pdfrond::Items>, Part)| {
                let steps = items.follow(&part.steps, &*self.items(part.page)?)?.0;
                let rects = part.rects.iter().map(|r| [r[0] + by.0, r[1] + by.1, r[2] + by.0, r[3] + by.1]).collect();
                Some(Part { steps, rects, ..part })
            };
            self.group.items = before.into_iter().filter_map(follow).collect();
        }
        cx.notify();
        true
    }

    /// Chooses what was added within an area, and with the tool for that also what is part of the page.
    fn choose_area(&mut self, page: usize, area: [f32; 4]) {
        self.group.marks = self.annotations(page).iter().filter(|a| !a.locked && touches(a.rect, area)).map(|a| (page, a.id)).collect();
        if self.is_arranging()
            && let Some(items) = self.items(page)
        {
            // A frame around what is wanted, or a line that goes past, is not meant.
            let within = |r: [f32; 4]| r[0] >= area[0] && r[1] >= area[1] && r[2] <= area[2] && r[3] <= area[3];
            let is_in = |i: &&pdfrond::Item| if i.kind == pdfrond::ItemKind::Shape { within(i.rect) } else { touches(i.rect, area) };
            let under: Vec<_> = items.list.iter().filter(is_in).collect();
            if let ([one], true) = (&under[..], self.group.marks.is_empty()) {
                return self.arrange_take(page, one);
            }
            let mut steps: Vec<usize> = under.iter().flat_map(|i| i.lines.iter().flat_map(|l| l.1.iter().copied())).collect();
            steps.sort();
            steps.dedup();
            if !steps.is_empty() {
                self.group.items = vec![Part { page, steps, rects: under.iter().map(|i| i.rect).collect() }];
            }
        }
        self.group_of_one();
    }

    /// Deletes what is chosen, as one step to undo. Whether there was something.
    pub(super) fn remove_group(&mut self, cx: &mut Context<Self>) -> bool {
        if self.group.is_empty() {
            return false;
        }
        let remove = |this: &mut Self, base: &Document| {
            let mut new: Option<Document> = None;
            let mut marks = this.group.marks.clone();
            for part in this.group.items.clone() {
                let Some(items) = this.items(part.page) else { continue };
                marks.extend(marks_on(base, part.page, &part.rects).into_iter().map(|id| (part.page, id)));
                new = Some(new.as_ref().unwrap_or(base).rework(part.page, &items, &part.steps, &Rework::Remove)?);
            }
            let pages: std::collections::BTreeSet<usize> = marks.iter().map(|m| m.0).collect();
            for page in pages {
                let ids: Vec<usize> = marks.iter().filter(|m| m.0 == page).map(|m| m.1).collect();
                new = Some(new.as_ref().unwrap_or(base).remove_several(page, &ids)?);
            }
            new.ok_or(pdfrond::Error("nothing is chosen".into()))
        };
        self.change_group(remove, false, cx);
        self.group.clear();
        cx.notify();
        true
    }

    fn group_marks(&mut self) -> Vec<Annotation> {
        self.group.marks.clone().into_iter().filter_map(|(page, id)| self.annotations(page).iter().find(|a| a.id == id).cloned()).collect()
    }

    /// The colour of the first thing that has one.
    pub(super) fn group_color(&mut self) -> Option<Rgb> {
        self.group_marks().into_iter().find(|a| a.kind != Kind::Picture).map(|a| a.color)
    }

    pub(super) fn group_opacity(&mut self) -> f32 {
        self.group_marks().first().map_or(1.0, |a| a.opacity)
    }

    /// Gives everything a colour or opacity that can have it.
    pub(super) fn change_group_look(&mut self, change: impl Fn() -> Vec<Change<'static>>, trying: bool, cx: &mut Context<Self>) {
        let apply = |this: &mut Self, base: &Document| {
            let mut new: Option<Document> = None;
            for (page, id) in this.group.marks.clone() {
                for change in change() {
                    // Pictures have no colour, for one.
                    if let Ok(changed) = new.as_ref().unwrap_or(base).change_annotation(page, id, change) {
                        new = Some(changed);
                    }
                }
            }
            new.ok_or(pdfrond::Error("none of these can change like this".into()))
        };
        self.change_group(apply, trying, cx);
    }

    /// Chooses everything on the page in view, with the tool for that.
    pub(super) fn group_all(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.is_arranging() || self.is_typing_over() || self.sizes.is_empty() {
            return false;
        }
        let page = self.current_page();
        self.finish_markup(cx);
        self.arrange_release();
        self.group.clear();
        self.choose_area(page, [0.0, 0.0, self.sizes[page].0, self.sizes[page].1]);
        cx.notify();
        true
    }

    pub(super) fn draw_group(&mut self, page: usize, t: Theme) -> Vec<AnyElement> {
        let zoom = self.zoom;
        let mut out = vec![];
        if let Some((on, from)) = self.group.band
            && on == page
        {
            let [l, top, r, b] = self.dragged_rect(page, from, false).map(|v| v * zoom);
            let area = div().absolute().left(px(l)).top(px(top)).w(px(r - l)).h(px(b - top));
            out.push(area.bg(t.accent.opacity(0.12)).border_1().border_color(t.accent).into_any_element());
        }
        let marks = self.group.marks.clone().into_iter().filter(|m| m.0 == page);
        let mut rects: Vec<[f32; 4]> = marks.filter_map(|(_, id)| self.annotations(page).iter().find(|a| a.id == id).map(|a| a.rect)).collect();
        let by = self.group.moved.unwrap_or_default();
        let items = self.group.items.iter().filter(|i| i.page == page).flat_map(|i| &i.rects);
        rects.extend(items.map(|r| [r[0] + by.0, r[1] + by.1, r[2] + by.0, r[3] + by.1]));
        out.extend(rects.into_iter().map(|r| line_box(r.map(|v| v * zoom), t.accent)));
        out
    }
}

/// Things of a page that were copied last, for all windows.
struct CopiedThings {
    /// What the clipboard has as long as nothing else was copied.
    text: String,
    /// They are on its only page.
    document: Arc<Document>,
    /// Where they are from, as they would hide what they are a copy of there.
    from: (gpui::EntityId, usize),
    /// How often they were pasted there.
    times: usize,
}

impl Global for CopiedThings {}

impl Viewer {
    /// Copies what is chosen on a page, whatever it is. Whether there was something.
    pub(super) fn copy_things(&mut self, cx: &mut Context<Self>) -> bool {
        let part = self.arrange_chosen().or_else(|| {
            let part = self.group.items.first().cloned()?;
            let area = part.rects.iter().copied().reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])?;
            Some((part.page, part.steps, part.rects, area))
        });
        let mut marks = self.group.marks.clone();
        if marks.is_empty() && part.is_none() {
            marks.extend(self.markup.chosen_place());
        }
        // They are all from one page, or from the first one.
        let Some(page) = part.as_ref().map(|p| p.0).or(marks.iter().map(|m| m.0).min()) else { return false };
        // A text box that is being changed is copied as it is now.
        self.complete_markup(cx);
        let Some(document) = self.document.clone() else { return false };
        let mut ids: Vec<usize> = marks.iter().filter(|m| m.0 == page).map(|m| m.1).collect();
        let mut text: Vec<String> = self.annotations(page).iter().filter(|a| ids.contains(&a.id) && !a.text.is_empty()).map(|a| a.text.clone()).collect();
        let items = part.as_ref().and_then(|p| self.items(p.0));
        let part = match (&part, &items) {
            (Some((_, steps, rects, area)), Some(items)) => {
                ids.extend(marks_on(&document, page, rects));
                let is_in = |i: &&pdfrond::Item| !i.text.is_empty() && i.lines.iter().any(|l| l.1.iter().any(|s| steps.contains(s)));
                let areas: Vec<[f32; 4]> = items.list.iter().filter(is_in).map(|i| i.rect).collect();
                let own = document.text_within(page, &areas);
                text.splice(0..0, (!own.is_empty()).then_some(own));
                Some(pdfrond::Part { items, steps, rect: *area })
            }
            _ => None,
        };
        ids.sort();
        ids.dedup();
        match document.copied(page, &ids, part) {
            Ok(copied) => {
                let count = copied.annotations(0).len();
                let text = if text.is_empty() { format!("{count} {} of {}", if count == 1 { "item" } else { "items" }, self.name) } else { text.join("\n") };
                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                cx.set_global(CopiedThings { text, document: copied.into(), from: (cx.entity_id(), page), times: 0 });
            }
            Err(e) => self.say(format!("Could not copy this: {}", e.0), cx),
        }
        true
    }

    /// Copies what is chosen and deletes it.
    pub(super) fn cut_things(&mut self, cx: &mut Context<Self>) {
        if self.copy_field(cx) || self.copy_things(cx) {
            self.remove_chosen(cx);
        }
    }

    /// Adds the things that were copied, if the clipboard still says so, and chooses them. Whether it did.
    pub(super) fn paste_things(&mut self, text: Option<&String>, cx: &mut Context<Self>) -> bool {
        let page = self.current_page();
        let here = (cx.entity_id(), page);
        if cx.try_global::<CopiedThings>().is_none_or(|c| Some(&c.text) != text) {
            return false;
        }
        let copied = cx.global_mut::<CopiedThings>();
        let shift = if copied.from == here { copied.times += 1; copied.times as f32 * 12.0 } else { 0.0 };
        let things = copied.document.clone();
        self.finish_markup(cx);
        let Some(document) = self.document.clone() else { return false };
        match document.paste(&things, page, (shift, shift)) {
            Ok((new, ids)) => {
                self.edit(new, "paste", cx);
                if !self.is_arranging() {
                    self.pick(None, cx);
                }
                self.group.clear();
                self.group.marks = ids.into_iter().map(|id| (page, id)).collect();
                self.group_of_one();
                cx.notify();
            }
            Err(e) => self.say(format!("Could not paste this: {}", e.0), cx),
        }
        true
    }

    /// Makes each stroke of a drawing one of its own, and chooses all of them.
    pub(super) fn split_drawing(&mut self, page: usize, id: usize, cx: &mut Context<Self>) {
        let Some(document) = self.document.clone() else { return };
        match document.split_drawing(page, id) {
            Ok((new, ids)) => {
                self.edit(new, "split drawing", cx);
                self.markup.take_chosen();
                self.group.clear();
                self.group.marks = ids.into_iter().map(|id| (page, id)).collect();
            }
            Err(e) => self.say(format!("Could not split this: {}", e.0), cx),
        }
        cx.notify();
    }

    fn join_drawings(&mut self, cx: &mut Context<Self>) {
        let Some(document) = self.document.clone() else { return };
        let Some(page) = self.group.marks.first().map(|m| m.0) else { return };
        let ids: Vec<usize> = self.group.marks.iter().map(|m| m.1).collect();
        match document.join_drawings(page, &ids) {
            Ok((new, id)) => {
                self.edit(new, "join drawings", cx);
                self.group.clear();
                self.markup.choose((page, id));
            }
            Err(e) => self.say(format!("Could not join these: {}", e.0), cx),
        }
        cx.notify();
    }

    /// The bar for several things: how many there are, their colour, and deleting them.
    pub(super) fn group_card(&mut self, t: Theme, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if self.group.is_empty() || self.group.moved.is_some() {
            return None;
        }
        let page = self.group.marks.first().map(|m| m.0).or(self.group.items.first().map(|i| i.page))?;
        let marks: Vec<_> = self.group_marks();
        let rects = marks.iter().map(|a| a.rect).chain(self.group.items.iter().flat_map(|i| i.rects.iter().copied()));
        let all = rects.reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])?;
        let (from, to) = (self.on_view(page, (all[0], all[1])), self.on_view(page, (all[2], all[3])));
        let count = div().px_2().text_color(t.faint).whitespace_nowrap().child(format!("{} selected", self.group.count()));
        let colors = self.group_color().map(|now| self.group_colors(now, to.1 + 54.0 > self.view.1 / 2.0, t, cx));
        let joins = self.group.items.is_empty() && self.group.marks.iter().all(|m| m.0 == page) && Document::can_join(&marks);
        let join = joins.then(|| icon_button("join", "Join into one drawing", Look::Normal, t).on_click(cx.listener(|this, _, _, cx| this.join_drawings(cx))));
        let wide = 120.0 + if joins { 32.0 } else { 0.0 } + if colors.is_some() { 230.0 } else { 0.0 };
        let left = ((from.0 + to.0 - wide) / 2.0).min(self.view.0 - SCROLLBAR - 8.0 - wide).max(8.0);
        let top = if to.1 + 54.0 < self.view.1 - 64.0 { to.1 + 12.0 } else { (from.1 - 54.0).max(8.0) };
        let delete = icon_button("delete", "Delete (Del)", Look::Normal, t).on_click(cx.listener(|this, _, _, cx| {
            this.remove_group(cx);
        }));
        let card = div().id("group-card").absolute().left(px(left)).top(px(top)).p(px(4.0)).flex().items_center().rounded(px(10.0));
        let card = card.bg(t.panel).border_1().border_color(t.line).shadow_lg().occlude();
        let card = card.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        Some(card.child(count).children(colors).children(join).child(delete))
    }
}
