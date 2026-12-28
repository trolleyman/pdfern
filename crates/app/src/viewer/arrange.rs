//! Moving the text and pictures that are part of a page.
use super::markup::{Spot, Tool, resize};
use super::*;
use pdfrond_pdf::{Annotation, ItemKind, Items, Kind, Rework, Shape};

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

enum Action {
    /// From this point.
    Move(Spot),
    Resize(Spot),
    Turn,
}

#[derive(Default)]
pub(super) struct Arrange {
    /// What is on pages, for the version of the document that changes start from.
    items: HashMap<usize, Option<Arc<Items>>>,
    chosen: Option<Chosen>,
    action: Option<Action>,
    /// Where it is while it is being dragged.
    now: Option<Shape>,
}

impl Arrange {
    /// The pages changed, so everything is looked up again.
    pub(super) fn forget(&mut self) {
        self.items.clear();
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

/// With the frame and handles that annotations have.
fn as_annotation(c: &Chosen, shape: Shape) -> Annotation {
    let corners = shape.corners();
    let edge = |f: fn(f32, f32) -> f32, get: fn(&Spot) -> f32| corners.iter().map(get).reduce(f).unwrap_or(0.0);
    Annotation {
        id: 0,
        kind: if c.kind == ItemKind::Picture { Kind::Picture } else { Kind::Other },
        rect: [edge(f32::min, |p| p.0), edge(f32::min, |p| p.1), edge(f32::max, |p| p.0), edge(f32::max, |p| p.1)],
        parts: vec![],
        shape,
        text: String::new(),
        author: String::new(),
        color: [0; 3],
        text_size: 0.0,
        faces: vec![],
        width: 0.0,
        opacity: 1.0,
        locked: c.kind == ItemKind::Text,
        fixed_text: true,
    }
}

impl Viewer {
    pub(super) fn is_arranging(&self) -> bool {
        self.markup.tool() == Some(Tool::Arrange)
    }

    fn items(&mut self, page: usize) -> Option<Arc<Items>> {
        let document = self.base()?;
        self.arrange.items.entry(page).or_insert_with(|| document.items(page).ok().map(Arc::new)).clone()
    }

    /// What is under a point: the smallest thing, as pictures are often behind text. A line of text, or all of its paragraph.
    fn item_at(&mut self, page: usize, at: Spot, line: bool) -> Option<Chosen> {
        let items = self.items(page)?;
        let area = |r: [f32; 4]| (r[2] - r[0]) * (r[3] - r[1]);
        let under = items.list.iter().filter(|i| holds(i.rect, at) && (i.kind == ItemKind::Text || i.shape.contains(at)));
        let item = under.min_by(|a, b| area(a.rect).total_cmp(&area(b.rect)))?;
        if line
            && item.kind == ItemKind::Text
            && let Some((rect, steps)) = item.lines.iter().find(|l| holds(l.0, at))
        {
            return Some(Chosen { page, kind: item.kind, rect: *rect, shape: Shape::new(*rect), steps: steps.clone() });
        }
        let steps = item.lines.iter().flat_map(|l| l.1.iter().copied()).collect();
        Some(Chosen { page, kind: item.kind, rect: item.rect, shape: item.shape, steps })
    }

    pub(super) fn arrange_down(&mut self, page: usize, at: Spot, clicks: usize, cx: &mut Context<Self>) {
        self.arrange.now = None;
        if let Some(chosen) = self.arrange.chosen.clone().filter(|c| clicks == 1 && c.kind == ItemKind::Picture) {
            let a = as_annotation(&chosen, chosen.shape);
            let held = self.held_part(chosen.page, &a);
            if let Some(part) = held {
                self.arrange.action = Some(part.map_or(Action::Turn, Action::Resize));
                self.drag = Some(Drag::Markup);
                return;
            }
        }
        self.arrange.chosen = self.item_at(page, at, clicks == 2);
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
                // Its middle stays on the page.
                let (w, h) = self.sizes[chosen.page];
                Shape { center: ((old.center.0 + dx).clamp(0.0, w), (old.center.1 + dy).clamp(0.0, h)), ..old }
            }
            Some(Action::Resize(side)) => resize(&old, *side, p, true, 8.0 / self.zoom),
            Some(Action::Turn) => Shape { angle: markup::turned_to(&old, p), ..old },
            None => return,
        };
        self.arrange.now = Some(new);
        let (Some(base), Some(items)) = (self.base(), self.items(chosen.page)) else { return };
        let change = match self.arrange.action {
            Some(Action::Move(_)) => Rework::Move(new.center.0 - old.center.0, new.center.1 - old.center.1),
            _ => Rework::Shape(old, new),
        };
        match base.rework(chosen.page, &items, &chosen.steps, &change) {
            Ok(new) => self.preview(new, cx),
            Err(e) => self.say(format!("Could not move this: {}", e.0), cx),
        }
    }

    pub(super) fn arrange_up(&mut self, cx: &mut Context<Self>) {
        self.arrange.action = None;
        let Some(now) = self.arrange.now.take() else { return };
        let before = self.arrange.chosen.take().and_then(|c| Some((self.items(c.page)?, c)));
        self.settle(cx);
        self.arrange.forget();
        // It has other operators now.
        let Some((items, old)) = before else { return };
        self.arrange.chosen = self.items(old.page).and_then(|new| {
            let (steps, rect) = items.follow(&old.steps, &new)?;
            let shape = if old.kind == ItemKind::Picture { now } else { Shape::new(rect) };
            Some(Chosen { steps, rect, shape, ..old })
        });
        cx.notify();
    }

    /// The Delete key. Whether it was meant for this.
    pub(super) fn arrange_remove(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.is_arranging() {
            return false;
        }
        let Some(chosen) = self.arrange.chosen.take() else { return false };
        let (Some(base), Some(items)) = (self.base(), self.items(chosen.page)) else { return true };
        match base.rework(chosen.page, &items, &chosen.steps, &Rework::Remove) {
            Ok(new) => self.edit(new, cx),
            Err(e) => self.say(format!("Could not remove this: {}", e.0), cx),
        }
        true
    }

    /// Lets go of what is chosen. Whether there was something.
    pub(super) fn arrange_release(&mut self) -> bool {
        self.arrange.action = None;
        self.arrange.now = None;
        self.arrange.chosen.take().is_some()
    }

    pub(super) fn arrange_cursor(&mut self) -> CursorStyle {
        let (page, x, y) = self.point_on_page(self.mouse);
        if self.item_at(page, (x, y), false).is_some() { CursorStyle::OpenHand } else { CursorStyle::Arrow }
    }

    pub(super) fn draw_arranging(&mut self, page: usize, t: Theme) -> Vec<AnyElement> {
        if !self.is_arranging() {
            return vec![];
        }
        let mut out = vec![];
        if self.arrange.action.is_none() {
            let (on, x, y) = self.point_on_page(self.mouse);
            let hover = if on == page { self.item_at(page, (x, y), false) } else { None };
            if let Some(hover) = hover.filter(|h| self.arrange.chosen.as_ref().is_none_or(|c| middle(c.rect) != middle(h.rect))) {
                let zoom = self.zoom;
                let corners = hover.shape.corners().map(|p| (p.0 * zoom, p.1 * zoom));
                let around = [corners[0], corners[1], corners[2], corners[3], corners[0]];
                out.push(markup::lines(move |at| vec![around.map(at).to_vec()], 1.0, t.accent.opacity(0.6)));
            }
        }
        if let Some(chosen) = self.arrange.chosen.clone().filter(|c| c.page == page) {
            let a = as_annotation(&chosen, self.arrange.now.unwrap_or(chosen.shape));
            out.extend(self.draw_frame(&a, t));
        }
        out
    }
}
