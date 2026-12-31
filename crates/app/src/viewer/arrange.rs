//! Moving the text, pictures and shapes that are part of a page.
use super::markup::{Spot, Tool, resize};
use super::*;
use pdfrond::{Annotation, ItemKind, Items, Kind, Rework, Shape};

/// Something of the page that is chosen.
#[derive(Clone)]
struct Chosen {
    page: usize,
    kind: ItemKind,
    rect: [f32; 4],
    shape: Shape,
    /// The operators that draw it.
    steps: Vec<usize>,
}

/// The number of what is part of the page rather than added to it, where it is shown like that.
pub(super) const PART: usize = usize::MAX;

enum Action {
    /// From this point.
    Move(Spot),
    Resize(Spot),
    Turn,
}

fn noun(kind: ItemKind) -> &'static str {
    match kind {
        ItemKind::Text => "text",
        ItemKind::Picture => "picture",
        ItemKind::Shape => "shape",
    }
}

#[derive(Default)]
pub(super) struct Arrange {
    /// What is on pages, for the version of the document that changes start from.
    items: HashMap<usize, Option<Arc<Items>>>,
    /// The text inside of the forms of those pages.
    inner: HashMap<usize, Arc<Vec<pdfrond::Item>>>,
    chosen: Option<Chosen>,
    action: Option<Action>,
    /// Where it is while it is being dragged.
    now: Option<Shape>,
    /// The page that is on, if it is another one than before.
    away: Option<usize>,
}

impl Arrange {
    /// The pages changed, so everything is looked up again.
    pub(super) fn forget(&mut self) {
        self.items.clear();
        self.inner.clear();
    }

    /// What is chosen as the page has it.
    fn known(&self, chosen: &Chosen) -> Option<&pdfrond::Item> {
        let items = self.items.get(&chosen.page)?.as_ref()?;
        let first = chosen.steps.first()?;
        items.list.iter().find(|i| i.lines.iter().any(|l| l.1.contains(first)))
    }

    pub(super) fn leave(&mut self) {
        *self = Self::default();
    }
}

fn middle(r: [f32; 4]) -> Spot {
    ((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0)
}

fn holds(r: [f32; 4], (x, y): Spot) -> bool {
    x >= r[0] - 1.0 && x <= r[2] + 1.0 && y >= r[1] - 1.0 && y <= r[3] + 1.0
}

fn chosen_of(page: usize, item: &pdfrond::Item) -> Chosen {
    let steps = item.lines.iter().flat_map(|l| l.1.iter().copied()).collect();
    Chosen { page, kind: item.kind, rect: item.rect, shape: item.shape, steps }
}

/// With the frame and handles that annotations have.
fn as_annotation(c: &Chosen, shape: Shape) -> Annotation {
    let corners = shape.corners();
    // Handles would only be in the way on text and thin lines, which can still be turned.
    let bare = c.kind == ItemKind::Text || shape.size.0.min(shape.size.1) < 4.0;
    let edge = |f: fn(f32, f32) -> f32, get: fn(&Spot) -> f32| corners.iter().map(get).reduce(f).unwrap_or(0.0);
    Annotation {
        text: String::new(),
        id: PART,
        kind: if bare { Kind::Text } else { Kind::Picture },
        rect: [edge(f32::min, |p| p.0), edge(f32::min, |p| p.1), edge(f32::max, |p| p.0), edge(f32::max, |p| p.1)],
        parts: vec![],
        quads: vec![],
        shape,
        author: String::new(),
        color: [0; 3],
        text_size: 0.0,
        grows: false,
        faces: vec![],
        width: 0.0,
        opacity: 1.0,
        fill: None,
        fill_opacity: 1.0,
        round: 0.0,
        dash: Default::default(),
        ends: Default::default(),
        locked: false,
        tints: false,
        fixed_text: true,
        strokes: Default::default(),
    }
}

impl Viewer {
    pub(super) fn is_arranging(&self) -> bool {
        self.markup.tool() == Some(Tool::Arrange)
    }

    pub(super) fn items(&mut self, page: usize) -> Option<Arc<Items>> {
        let mut document = self.base()?;
        if !self.arrange.items.contains_key(&page) && !self.is_changing()
            && let Some(apart) = document.fill_sign_apart(page)
        {
            // It looks the same, so it is no change that somebody made.
            document = Arc::new(apart);
            self.take_same(document.clone());
        }
        self.arrange.items.entry(page).or_insert_with(|| document.items(page).ok().map(Arc::new)).clone()
    }

    /// What is under a point: the smallest thing, as pictures and areas are often behind text.
    fn item_at(&mut self, page: usize, at: Spot) -> Option<Chosen> {
        let items = self.items(page)?;
        let area = |r: [f32; 4]| (r[2] - r[0]) * (r[3] - r[1]);
        let near = 3.0 / self.zoom;
        let is_at = |i: &pdfrond::Item| if i.kind == ItemKind::Shape { i.is_at(at, near) } else { holds(i.rect, at) && i.is_at(at, 1.0) };
        let under = items.list.iter().filter(|i| is_at(i));
        under.min_by(|a, b| area(a.rect).total_cmp(&area(b.rect))).map(|i| chosen_of(page, i))
    }

    /// The operators and the area of what is under a point.
    pub(super) fn part_at(&mut self, page: usize, at: Spot) -> Option<(Vec<usize>, [f32; 4])> {
        self.item_at(page, at).map(|c| (c.steps, c.rect))
    }

    /// Chooses one thing that is part of the page.
    pub(super) fn arrange_take(&mut self, page: usize, item: &pdfrond::Item) {
        self.arrange.chosen = Some(chosen_of(page, item));
    }

    /// Whether a press at a point is for something of the page, or for a handle of what is chosen.
    pub(super) fn arrange_takes(&mut self, page: usize, at: Spot) -> bool {
        let handle = self.arrange.chosen.as_ref().is_some_and(|c| self.held_part(c.page, &as_annotation(c, c.shape)).is_some());
        handle || self.item_at(page, at).is_some()
    }

    pub(super) fn arrange_down(&mut self, page: usize, at: Spot, clicks: usize, window: &mut Window, cx: &mut Context<Self>) {
        (self.arrange.now, self.arrange.away) = (None, None);
        if clicks == 2 && self.type_over(page, at, window, cx) {
            return self.cursor_to_mouse(window, cx);
        }
        if let Some(chosen) = self.arrange.chosen.clone().filter(|_| clicks == 1) {
            let a = as_annotation(&chosen, chosen.shape);
            let held = self.held_part(chosen.page, &a);
            if let Some(part) = held {
                self.arrange.action = Some(part.map_or(Action::Turn, Action::Resize));
                self.drag = Some(Drag::Markup);
                return;
            }
        }
        self.arrange.chosen = self.item_at(page, at);
        if self.arrange.chosen.is_some() {
            self.arrange.action = Some(Action::Move(at));
            self.drag = Some(Drag::Markup);
        }
        cx.notify();
    }

    pub(super) fn arrange_move(&mut self, cx: &mut Context<Self>) {
        let Some(chosen) = self.arrange.chosen.clone() else { return };
        let p = self.mouse_on(chosen.page);
        let old = chosen.shape;
        let new = match &self.arrange.action {
            Some(Action::Move(from)) => {
                let (dx, dy) = (p.0 - from.0, p.1 - from.1);
                if self.arrange.now.is_none() && dx.hypot(dy) * self.zoom < 3.0 {
                    return;
                }
                if self.arrange_away(&chosen, *from, cx) {
                    return;
                }
                // Its middle stays on the page.
                let (w, h) = self.sizes[chosen.page];
                Shape { center: ((old.center.0 + dx).clamp(0.0, w), (old.center.1 + dy).clamp(0.0, h)), ..old }
            }
            Some(Action::Resize(side)) => resize(&old, *side, p, chosen.kind == ItemKind::Picture, 8.0 / self.zoom),
            Some(Action::Turn) => Shape { angle: self.turned_typing(markup::turned_to(&old, p)), ..old },
            None => return,
        };
        self.arrange.now = Some(new);
        let (Some(base), Some(items)) = (self.base(), self.items(chosen.page)) else { return };
        let change = match self.arrange.action {
            Some(Action::Move(_)) => Rework::Move(new.center.0 - old.center.0, new.center.1 - old.center.1),
            _ => Rework::Shape(old, new),
        };
        let verb = match self.arrange.action {
            Some(Action::Resize(_)) => "resize",
            Some(Action::Turn) => "rotate",
            _ => "move",
        };
        let what = format!("{verb} {}", noun(chosen.kind));
        // Its highlights and the like would mark the wrong words otherwise.
        let marks = self.marks_with(&base, &chosen);
        let moved = base.rework(chosen.page, &items, &chosen.steps, &change).and_then(|made| group::carry_marks(made, chosen.page, &marks, &old, &new));
        match moved {
            Ok(new) => self.preview(new, what, cx),
            Err(e) => self.say(format!("Could not move this: {}", e.0), cx),
        }
    }

    /// The marks on something of the page. What a form draws is one picture with it, and may well be text.
    fn marks_with(&mut self, base: &Document, chosen: &Chosen) -> Vec<usize> {
        if chosen.kind == ItemKind::Shape {
            return vec![];
        }
        let mut marks = group::marks_on(base, chosen.page, &[chosen.rect]);
        if chosen.kind == ItemKind::Picture && !marks.is_empty() {
            // Those on text that is only in front of it stay with that.
            let items = self.items(chosen.page);
            let texts: Vec<_> = items.iter().flat_map(|i| &i.list).filter(|i| i.kind == ItemKind::Text).map(|i| i.rect).collect();
            let others = group::marks_on(base, chosen.page, &texts);
            marks.retain(|m| !others.contains(m));
        }
        marks
    }

    /// Whether what is chosen is at a point.
    pub(super) fn arrange_holds(&self, page: usize, at: Spot) -> bool {
        self.arrange.chosen.as_ref().is_some_and(|c| c.page == page && holds(c.rect, at))
    }

    /// Chooses what is part of the page at a point.
    pub(super) fn arrange_choose(&mut self, page: usize, at: Spot) {
        self.arrange.chosen = self.item_at(page, at);
    }

    /// The text inside of the forms of a page.
    fn texts_in_forms(&mut self, page: usize) -> Arc<Vec<pdfrond::Item>> {
        if let Some(known) = self.arrange.inner.get(&page) {
            return known.clone();
        }
        let found = match (self.base(), self.items(page)) {
            (Some(document), Some(items)) => document.texts_in_forms(page, &items),
            _ => vec![],
        };
        self.arrange.inner.entry(page).or_insert(Arc::new(found)).clone()
    }

    /// Takes what is dragged to another page if the mouse is on one. Whether it is on another page now.
    fn arrange_away(&mut self, chosen: &Chosen, from: Spot, cx: &mut Context<Self>) -> bool {
        let (page, x, y) = self.point_on_page(self.mouse);
        let (w, h) = self.sizes[page];
        if !(0.0..=w).contains(&x) || !(0.0..=h).contains(&y) {
            // Between two pages it stays where it is.
            return self.arrange.away.is_some();
        }
        if page == chosen.page {
            self.arrange.away = None;
            return false;
        }
        let old = chosen.shape.center;
        let center = ((old.0 - from.0 + x).clamp(0.0, w), (old.1 - from.1 + y).clamp(0.0, h));
        let by = (center.0 - old.0, center.1 - old.1);
        let (Some(base), Some(items), Some(there)) = (self.base(), self.items(chosen.page), self.items(page)) else { return true };
        let what = format!("move {}", noun(chosen.kind));
        let mut marks = self.marks_with(&base, chosen);
        let moved = base.transfer_items(chosen.page, &items, &chosen.steps, page, &there, by).and_then(|new| {
            // From the last one, as those after one that goes get other numbers.
            marks.sort_by(|a, b| b.cmp(a));
            let all = base.annotations(chosen.page);
            marks.into_iter().filter_map(|id| all.iter().find(|a| a.id == id)).try_fold(new, |new, a| {
                let at = middle(a.rect);
                Ok(new.transfer(chosen.page, a.id, page, (at.0 + by.0, at.1 + by.1))?.0)
            })
        });
        match moved {
            Ok(new) => {
                self.arrange.away = Some(page);
                self.arrange.now = Some(Shape { center, ..chosen.shape });
                self.preview(new, what, cx);
            }
            Err(e) => self.say(format!("Could not move this: {}", e.0), cx),
        }
        true
    }

    pub(super) fn arrange_up(&mut self, cx: &mut Context<Self>) {
        self.arrange.action = None;
        let Some(now) = self.arrange.now.take() else { return };
        let away = self.arrange.away.take();
        let before = self.arrange.chosen.take().and_then(|c| Some((self.items(away.unwrap_or(c.page))?, c)));
        self.settle(cx);
        self.arrange.forget();
        // It has other operators now.
        let Some((items, old)) = before else { return };
        let page = away.unwrap_or(old.page);
        self.arrange.chosen = self.items(page).and_then(|new| {
            let (steps, rect) = if away.is_some() { new.added(&items)? } else { items.follow(&old.steps, &new)? };
            Some(Chosen { page, steps, rect, shape: now, ..old })
        });
        cx.notify();
    }

    /// What is chosen, for copying it: its page, its operators, the areas of its text and its own.
    pub(super) fn arrange_chosen(&self) -> Option<(usize, Vec<usize>, Vec<[f32; 4]>, [f32; 4])> {
        let chosen = self.arrange.chosen.as_ref().filter(|_| self.is_arranging())?;
        let text = if chosen.kind == ItemKind::Text { vec![chosen.rect] } else { vec![] };
        Some((chosen.page, chosen.steps.clone(), text, chosen.rect))
    }

    /// The Delete key. Whether it was meant for this.
    pub(super) fn arrange_remove(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.is_arranging() {
            return false;
        }
        let Some(chosen) = self.arrange.chosen.take() else { return false };
        let (Some(base), Some(items)) = (self.base(), self.items(chosen.page)) else { return true };
        let what = format!("delete {}", noun(chosen.kind));
        let marks = self.marks_with(&base, &chosen);
        let removed = base.rework(chosen.page, &items, &chosen.steps, &Rework::Remove).and_then(|new| {
            if marks.is_empty() { Ok(new) } else { new.remove_several(chosen.page, &marks) }
        });
        match removed {
            Ok(new) => self.edit(new, what, cx),
            Err(e) => self.say(format!("Could not remove this: {}", e.0), cx),
        }
        true
    }

    /// Makes each line of the chosen text something of its own, such as when it was moved to other text and became one with that.
    fn split_text(&mut self, cx: &mut Context<Self>) {
        let Some(chosen) = self.arrange.chosen.take() else { return };
        let (Some(base), Some(items)) = (self.base(), self.items(chosen.page)) else { return };
        match base.rework(chosen.page, &items, &chosen.steps, &Rework::Split) {
            Ok(new) => self.edit(new, "split text", cx),
            Err(e) => self.say(format!("Could not split this: {}", e.0), cx),
        }
    }

    /// Beside what is chosen: what can be done with it.
    pub(super) fn arrange_card(&self, t: Theme, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let chosen = self.arrange.chosen.as_ref().filter(|_| self.is_arranging() && self.arrange.now.is_none() && self.arrange.action.is_none())?;
        let (from, to) = (self.on_view(chosen.page, (chosen.rect[0], chosen.rect[1])), self.on_view(chosen.page, (chosen.rect[2], chosen.rect[3])));
        if to.1 < 0.0 || from.1 > self.view.1 {
            return None;
        }
        let a = as_annotation(chosen, chosen.shape);
        let lines = if chosen.kind == ItemKind::Text { self.arrange.known(chosen).map_or(1, |i| i.lines.len()) } else { 1 };
        let (left, top) = self.place_beside(chosen.page, &a, (from, to), (if lines > 1 { 72.0 } else { 40.0 }, 42.0));
        let split = (lines > 1).then(|| icon_button("split-lines", "Split into lines", Look::Normal, t).on_click(cx.listener(|this, _, _, cx| this.split_text(cx))));
        let delete = icon_button("delete", "Delete (Del)", Look::Normal, t).on_click(cx.listener(|this, _, _, cx| {
            this.arrange_remove(cx);
        }));
        let card = div().id("arrange-card").absolute().left(px(left)).top(px(top)).p(px(4.0)).flex().gap(px(2.0)).rounded(px(10.0));
        let card = card.bg(t.panel).border_1().border_color(t.line).shadow_lg().occlude();
        Some(card.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).children(split).child(delete))
    }

    /// Begins to turn the text at a point. Its angle on the page can be more than that of its frame, which goes by quarters. None if that
    /// is no text of the page itself.
    pub(super) fn arrange_turn_text(&mut self, page: usize, at: Spot) -> Option<f32> {
        // Not a line or a small area that happens to be there too.
        let items = self.items(page)?;
        let area = |i: &&pdfrond::Item| (i.rect[2] - i.rect[0]) * (i.rect[3] - i.rect[1]);
        let texts = items.list.iter().filter(|i| i.kind == ItemKind::Text && i.is_at(at, 1.0));
        let chosen = texts.min_by(|a, b| area(a).total_cmp(&area(b))).map(|i| chosen_of(page, i))?;
        let angle = chosen.shape.angle;
        (self.arrange.chosen, self.arrange.action) = (Some(chosen), Some(Action::Turn));
        (self.arrange.now, self.arrange.away) = (None, None);
        Some(angle)
    }

    /// How what is chosen lies on the page.
    pub(super) fn arrange_shape(&self) -> Option<Shape> {
        self.arrange.chosen.as_ref().map(|c| c.shape)
    }

    /// Lets go of what is chosen. Whether there was something.
    pub(super) fn arrange_release(&mut self) -> bool {
        self.arrange.action = None;
        (self.arrange.now, self.arrange.away) = (None, None);
        self.arrange.chosen.take().is_some()
    }

    /// Which way the text at a point of a page runs, if there is some.
    pub(super) fn text_angle_at(&mut self, page: usize, at: Spot) -> Option<f32> {
        let items = self.items(page)?;
        let own = items.list.iter().find(|i| i.kind == ItemKind::Text && i.is_at(at, 1.0)).map(|i| i.angle);
        own.or_else(|| self.texts_in_forms(page).iter().find(|i| i.is_at(at, 1.0)).map(|i| i.angle))
    }

    pub(super) fn arrange_cursor(&mut self) -> CursorStyle {
        let (page, x, y) = self.point_on_page(self.mouse);
        if self.is_typing_over() {
            return self.cursor_while_typing().unwrap_or(CursorStyle::Arrow);
        }
        if let Some(chosen) = self.arrange.chosen.clone()
            && self.held_part(chosen.page, &as_annotation(&chosen, chosen.shape)) == Some(None)
        {
            return CursorStyle::OpenHand;
        }
        if self.item_at(page, (x, y)).is_some() { CursorStyle::OpenHand } else { CursorStyle::Arrow }
    }

    pub(super) fn draw_arranging(&mut self, page: usize, t: Theme) -> Vec<AnyElement> {
        if !(self.is_arranging() || self.is_editing_text()) || self.is_typing_over() {
            return vec![];
        }
        let mut out = vec![];
        if self.arrange.action.is_none() {
            let (on, x, y) = self.point_on_page(self.mouse);
            // A press on a mark is for that.
            let marked = self.is_arranging() && self.mark_at(page, (x, y));
            let hover = if on == page && !marked { self.item_at(page, (x, y)) } else { None };
            let hover = hover.and_then(|h| {
                if self.is_arranging() || h.kind == ItemKind::Text {
                    return Some(h);
                }
                let inner = self.texts_in_forms(page);
                let text = inner.iter().find(|i| i.is_at((x, y), 1.0))?;
                Some(Chosen { page, kind: ItemKind::Text, rect: text.rect, shape: text.shape, steps: vec![] })
            });
            if let Some(hover) = hover.filter(|h| self.arrange.chosen.as_ref().is_none_or(|c| middle(c.rect) != middle(h.rect))) {
                let zoom = self.zoom;
                let corners = hover.shape.corners().map(|p| (p.0 * zoom, p.1 * zoom));
                let around = [corners[0], corners[1], corners[2], corners[3], corners[0]];
                out.push(markup::lines(move |at| vec![around.map(at).to_vec()], 1.0, t.accent.opacity(0.6)));
            }
        }
        if let Some(chosen) = self.arrange.chosen.clone().filter(|c| self.arrange.away.unwrap_or(c.page) == page) {
            let a = as_annotation(&chosen, self.arrange.now.unwrap_or(chosen.shape));
            out.extend(self.draw_frame(&a, t));
        }
        out
    }
}
