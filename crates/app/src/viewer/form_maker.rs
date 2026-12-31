//! Making forms: with the tool for that, fields are added, moved, changed and deleted. Without it they are filled in, see `forms.rs`.
use super::markup::{Measure, Spot, Tool, bar, line_box};
use super::*;
use pdfrond::{Annotation, Error, FieldChange, FieldKind, FieldSetup, Kind, Shape};

/// Over every field while the tool is in use, and the line around it.
const TINT: f32 = 0.10;
const EDGE: f32 = 0.45;
/// The frame around a small field is at least this large, in window pixels, so that the field can still be held in the middle.
const LEAST_FRAME: f32 = 30.0;
/// The shortest side of a field in points.
const LEAST: f32 = 6.0;
const RED: u32 = 0xd3302f;

const KINDS: [(FieldKind, &str, &str); 5] = [
    (FieldKind::Text, "field-text", "Text field"),
    (FieldKind::Tick, "field-tick", "Checkbox"),
    (FieldKind::List, "field-list", "Dropdown"),
    (FieldKind::Radio, "field-radio", "Radio button"),
    (FieldKind::Signature, "sign", "Signature field"),
];

/// How large a field is that is made with a click.
fn usual_size(kind: FieldKind) -> (f32, f32) {
    match kind {
        FieldKind::Tick | FieldKind::Radio => (14.0, 14.0),
        FieldKind::Signature => (180.0, 44.0),
        _ => (160.0, 20.0),
    }
}

fn is_square(kind: FieldKind) -> bool {
    matches!(kind, FieldKind::Tick | FieldKind::Radio)
}

/// A field, by its page and id, and its rectangle before it is dragged.
type Held = (usize, usize, [f32; 4]);

#[derive(Clone, Copy)]
enum Action {
    /// A new one from this point on a page.
    New(usize, Spot),
    Move(Spot, Held),
    /// Which corner is held.
    Resize(Spot, Spot, Held),
}

/// What is being typed in the bar.
#[derive(Clone, Copy, PartialEq)]
enum Typed {
    Name,
    Longest,
    Options,
}

/// The field that was copied last, for all windows.
struct CopiedField {
    /// What the clipboard has as long as nothing else was copied.
    text: String,
    setup: FieldSetup,
}

impl Global for CopiedField {}

pub(super) struct FormMaker {
    /// What is made next, and whether it gets a line around it.
    kind: FieldKind,
    outline: bool,
    /// The group that the next radio button joins.
    group: String,
    /// Page and id.
    chosen: Option<(usize, usize)>,
    action: Option<Action>,
    name: Entity<Field>,
    longest: Entity<Field>,
    options: Entity<Field>,
    /// Whose change is going on.
    typed: Option<Typed>,
    /// Why what is typed can not be used.
    refused: Option<String>,
    /// Whether places for fields are being looked for.
    finding: bool,
    /// The fields of pages, and the version they are of.
    known: (Option<Arc<Document>>, HashMap<usize, Arc<Vec<FieldSetup>>>),
    _subscriptions: [Subscription; 3],
}

impl FormMaker {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Viewer>) -> FormMaker {
        let name = cx.new(|cx| Field::new("Name", cx));
        let longest = cx.new(|cx| Field::new("Any", cx));
        let options = cx.new(|cx| {
            let mut field = Field::new("One option per line", cx);
            field.multiline = true;
            field
        });
        let subscriptions = [&name, &longest, &options].map(|f| cx.subscribe_in(f, window, Viewer::maker_event));
        FormMaker {
            kind: FieldKind::Text,
            outline: true,
            group: String::new(),
            chosen: None,
            action: None,
            name,
            longest,
            options,
            typed: None,
            refused: None,
            finding: false,
            known: Default::default(),
            _subscriptions: subscriptions,
        }
    }

    /// Lets go of everything, but keeps what is made next.
    pub(super) fn leave(&mut self) {
        (self.chosen, self.action, self.typed, self.refused) = (None, None, None, None);
        self.known = Default::default();
    }
}

fn holds(r: [f32; 4], (x, y): Spot) -> bool {
    (r[0]..=r[2]).contains(&x) && (r[1]..=r[3]).contains(&y)
}

fn touches(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[2] && a[2] > b[0] && a[1] < b[3] && a[3] > b[1]
}

/// A rectangle moved by some distance, but not past the edges of a page.
fn moved(r: [f32; 4], by: Spot, page: (f32, f32)) -> [f32; 4] {
    let side = |from: f32, to: f32, by: f32, whole: f32| (from + by).clamp(0.0, (whole - (to - from)).max(0.0));
    let (x, y) = (side(r[0], r[2], by.0, page.0), side(r[1], r[3], by.1, page.1));
    [x, y, x + r[2] - r[0], y + r[3] - r[1]]
}

/// A rectangle with one corner moved by some distance. The opposite one stays.
fn resized(r: [f32; 4], (sx, sy): Spot, by: Spot, square: bool, page: (f32, f32)) -> [f32; 4] {
    // How far the held side can go.
    let most = (if sx < 0.0 { r[2] } else { page.0 - r[0] }, if sy < 0.0 { r[3] } else { page.1 - r[1] });
    let fit = |v: f32, most: f32| v.min(most).max(LEAST);
    let (mut w, mut h) = (fit(r[2] - r[0] + sx * by.0, most.0), fit(r[3] - r[1] + sy * by.1, most.1));
    if square {
        w = fit(w.max(h), most.0.min(most.1));
        h = w;
    }
    let (x, y) = (if sx < 0.0 { r[2] - w } else { r[0] }, if sy < 0.0 { r[3] - h } else { r[1] });
    [x, y, x + w, y + h]
}

/// Where a copy goes: below the original and what is there already, or else on top of it, a little aside.
fn beside(r: [f32; 4], others: &[[f32; 4]], page: (f32, f32)) -> [f32; 4] {
    let r = moved(r, (0.0, 0.0), page);
    let step = r[3] - r[1] + 6.0;
    let below = (1..).map(|i| [r[0], r[1] + i as f32 * step, r[2], r[3] + i as f32 * step]).take_while(|b| b[3] <= page.1);
    let free = below.into_iter().find(|b| !others.iter().any(|o| touches(*o, *b)));
    free.unwrap_or_else(|| moved(r, (10.0, 10.0), page))
}

/// With the frame and handles that annotations have.
pub(super) fn as_annotation(id: usize, rect: [f32; 4], signed: bool) -> Annotation {
    Annotation {
        id,
        // This has handles at its corners, and does not turn.
        kind: Kind::Drawing,
        rect,
        parts: vec![],
        quads: vec![],
        shape: Shape::new(rect),
        text: String::new(),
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
        locked: signed,
        tints: false,
        fixed_text: true,
        strokes: Default::default(),
    }
}

impl Viewer {
    pub(super) fn is_making_forms(&self) -> bool {
        self.markup.tool() == Some(Tool::Field)
    }

    /// Whether the bar with the settings of a field shows.
    pub(super) fn has_field_bar(&self) -> bool {
        self.is_making_forms() && self.maker.chosen.is_some()
    }

    /// Whether something typed in the bar is not a step to undo yet.
    pub(super) fn is_typing_setting(&self) -> bool {
        self.maker.typed.is_some() && self.is_changing()
    }

    fn setups(&mut self, page: usize) -> Arc<Vec<FieldSetup>> {
        let Some(document) = self.document.clone() else { return Default::default() };
        let known = &mut self.maker.known;
        if !known.0.as_ref().is_some_and(|d| Arc::ptr_eq(d, &document)) {
            *known = (Some(document.clone()), HashMap::new());
        }
        known.1.entry(page).or_insert_with(|| document.field_setups(page).into()).clone()
    }

    fn chosen_setup(&mut self) -> Option<(usize, FieldSetup)> {
        let (page, id) = self.maker.chosen.filter(|_| self.is_making_forms())?;
        Some((page, self.setups(page).iter().find(|s| s.id == id)?.clone()))
    }

    pub(super) fn has_field(&mut self, page: usize, id: usize) -> bool {
        self.is_making_forms() && self.setups(page).iter().any(|s| s.id == id)
    }

    /// The chosen one follows the mouse like anything else that is chosen, see `float.rs`.
    pub(super) fn field_to_float(&mut self) -> Option<(usize, Option<usize>, Annotation, Arc<Document>)> {
        let (page, setup) = self.chosen_setup().filter(|c| !c.1.signed)?;
        Some((page, Some(setup.id), as_annotation(setup.id, setup.rect, false), self.document.clone()?))
    }

    /// The chosen field with its frame, which is larger than a small field.
    fn field_frame(&self, setup: &FieldSetup) -> Annotation {
        let [l, t, r, b] = setup.rect;
        let more = ((LEAST_FRAME / self.zoom - (r - l).min(b - t)) / 2.0).max(0.0);
        as_annotation(setup.id, [l - more, t - more, r + more, b + more], setup.signed)
    }

    fn choose_field(&mut self, one: Option<(usize, usize)>, cx: &mut Context<Self>) {
        self.maker.chosen = one;
        if let Some((_, setup)) = self.chosen_setup() {
            if setup.kind == FieldKind::Radio {
                self.maker.group = setup.name.clone();
            }
            self.maker.name.update(cx, |f, cx| f.set_text(setup.name, cx));
            self.maker.longest.update(cx, |f, cx| f.set_text(setup.longest.map(|l| l.to_string()).unwrap_or_default(), cx));
            self.maker.options.update(cx, |f, cx| f.set_text(setup.options.join("\n"), cx));
        }
        cx.notify();
    }

    fn field_failed(&mut self, e: Error, cx: &mut Context<Self>) {
        self.say(format!("Could not change the form: {}", e.0), cx);
    }

    // Typing in the bar

    /// Keeps what was typed in the bar, as one step to undo.
    pub(super) fn keep_typed(&mut self, cx: &mut Context<Self>) {
        if self.maker.typed.take().is_none() {
            return;
        }
        self.settle(cx);
        let refused = self.maker.refused.take();
        let Some((_, setup)) = self.chosen_setup() else { return };
        if setup.kind == FieldKind::Radio {
            self.maker.group = setup.name.clone();
        }
        if let Some(why) = refused {
            self.say(format!("Still called \"{}\", as {why}", setup.name), cx);
        }
        // Without what a name can not have.
        self.maker.name.update(cx, |f, cx| f.set_text(setup.name, cx));
    }

    fn maker_event(&mut self, from: &Entity<Field>, event: &FieldEvent, window: &mut Window, cx: &mut Context<Self>) {
        let which = match from {
            f if *f == self.maker.name => Typed::Name,
            f if *f == self.maker.longest => Typed::Longest,
            _ => Typed::Options,
        };
        match event {
            FieldEvent::Changed => self.try_typed(which, cx),
            FieldEvent::Enter { .. } => {
                self.keep_typed(cx);
                self.focus.focus(window, cx);
            }
            FieldEvent::Escape => {
                self.maker.refused = None;
                if self.maker.typed.take().is_some() {
                    self.abandon(cx);
                }
                self.choose_field(self.maker.chosen, cx);
                self.focus.focus(window, cx);
            }
            FieldEvent::Tab { .. } => {
                self.keep_typed(cx);
                let next = match (which, self.chosen_setup().map(|c| c.1.kind)) {
                    (Typed::Name, Some(FieldKind::Text)) => &self.maker.longest,
                    (Typed::Name, Some(FieldKind::List)) => &self.maker.options,
                    _ => &self.maker.name,
                };
                next.clone().update(cx, |f, cx| f.take_focus(window, cx));
            }
        }
        cx.notify();
    }

    /// Shows the field with what is typed in the bar so far.
    fn try_typed(&mut self, which: Typed, cx: &mut Context<Self>) {
        if self.maker.typed.is_some_and(|t| t != which) {
            self.keep_typed(cx);
        }
        let (Some((page, setup)), Some(base)) = (self.chosen_setup(), self.base()) else { return };
        self.maker.typed = Some(which);
        self.maker.refused = None;
        let new = match which {
            Typed::Name => {
                let name = self.maker.name.read(cx).text();
                // The name of another group takes the button there. Any other one is for the whole group.
                let joins = setup.kind == FieldKind::Radio && base.has_radio_group(name);
                base.change_field(page, setup.id, &if joins { FieldChange::Group(name) } else { FieldChange::Name(name) })
            }
            Typed::Longest => {
                let digits: String = self.maker.longest.read(cx).text().chars().filter(char::is_ascii_digit).take(6).collect();
                base.change_field(page, setup.id, &FieldChange::Longest(digits.parse().ok().filter(|n| *n > 0)))
            }
            Typed::Options => {
                let text = self.maker.options.read(cx).text();
                let options: Vec<String> = text.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect();
                base.change_field(page, setup.id, &FieldChange::Options(&options))
            }
        };
        match new {
            // Back to how it was is no step to undo.
            Ok(new) if new.field_setups(page) == base.field_setups(page) => self.abandon(cx),
            Ok(new) => self.preview(new, "change field", cx),
            Err(e) => {
                self.abandon(cx);
                self.maker.refused = Some(e.0);
            }
        }
    }

    // The mouse

    /// Which corner of the chosen field is held.
    fn held_corner(&mut self) -> Option<(usize, FieldSetup, Spot)> {
        let (page, setup) = self.chosen_setup()?;
        let side = self.held_part(page, &self.field_frame(&setup))??;
        Some((page, setup, side))
    }

    pub(super) fn maker_down(&mut self, e: &MouseDownEvent, cx: &mut Context<Self>) {
        let was_typing = self.maker.typed.is_some();
        self.message = None;
        self.keep_typed(cx);
        let (page, x, y) = self.point_on_page(e.position);
        self.drag = Some(Drag::Markup);
        if let Some((page, setup, side)) = self.held_corner() {
            self.maker.action = Some(Action::Resize(side, self.mouse_on(page), (page, setup.id, setup.rect)));
            return;
        }
        // Around a small field, its frame is for it too.
        let framed = self.chosen_setup().filter(|(on, s)| *on == page && holds(self.field_frame(s).rect, (x, y))).map(|c| c.1);
        let under = self.setups(page).iter().rev().find(|s| holds(s.rect, (x, y))).cloned();
        if let Some(setup) = under.or(framed) {
            self.choose_field(Some((page, setup.id)), cx);
            self.maker.action = (!setup.signed).then_some(Action::Move((x, y), (page, setup.id, setup.rect)));
            return;
        }
        self.choose_field(None, cx);
        let (w, h) = self.sizes[page];
        // A press that ends the typing does nothing else.
        if !was_typing && holds([0.0, 0.0, w, h], (x, y)) {
            self.maker.action = Some(Action::New(page, (x, y)));
        }
    }

    pub(super) fn maker_move(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let (Some(action), Some(base)) = (self.maker.action, self.base()) else { return };
        let (to, new) = match action {
            Action::New(..) => return,
            Action::Resize(side, from, (page, id, rect)) => {
                let p = self.mouse_on(page);
                let square = self.chosen_setup().is_some_and(|c| is_square(c.1.kind));
                let rect = resized(rect, side, (p.0 - from.0, p.1 - from.1), square, self.sizes[page]);
                (page, base.move_field(page, id, page, rect))
            }
            Action::Move(from, (page, id, rect)) => {
                let now_on = self.maker.chosen.map_or(page, |c| c.0);
                let (on, x, y) = self.point_on_page(self.mouse);
                let (w, h) = self.sizes[on];
                // Between two pages it stays where it is.
                let to = if holds([0.0, 0.0, w, h], (x, y)) { on } else { now_on };
                let p = self.mouse_on(to);
                let by = (p.0 - from.0, p.1 - from.1);
                if to == page && !self.is_changing() && by.0.hypot(by.1) * self.zoom < 3.0 {
                    return;
                }
                if to != now_on {
                    self.drop_float();
                }
                (to, base.move_field(page, id, to, moved(rect, by, self.sizes[to])))
            }
        };
        match new {
            Ok((new, id)) => {
                self.preview(new, "move field", cx);
                self.maker.chosen = Some((to, id));
            }
            Err(e) => self.field_failed(e, cx),
        }
    }

    pub(super) fn maker_up(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        match self.maker.action.take() {
            Some(Action::New(page, from)) => {
                let kind = self.maker.kind;
                let mut rect = self.dragged_rect(page, from, is_square(kind));
                if (rect[2] - rect[0]).max(rect[3] - rect[1]) * self.zoom < 5.0 {
                    // A click makes one of the usual size: a box around the mouse, and others from there.
                    let (w, h) = usual_size(kind);
                    let left = if is_square(kind) { from.0 - w / 2.0 } else { from.0 };
                    rect = [left, from.1 - h / 2.0, left + w, from.1 + h / 2.0];
                }
                rect = [rect[0], rect[1], rect[2].max(rect[0] + LEAST), rect[3].max(rect[1] + LEAST)];
                let rect = moved(rect, (0.0, 0.0), self.sizes[page]);
                let name = if kind == FieldKind::Radio { self.maker.group.clone() } else { String::new() };
                self.make_field(page, &FieldSetup { name, outline: self.maker.outline, ..FieldSetup::new(kind, rect) }, cx);
            }
            Some(_) if self.is_changing() => {
                // The Tab key goes by where fields are.
                if let (Some((page, id)), Some(document)) = (self.maker.chosen, self.document.clone())
                    && let Ok((Some(new), id)) = document.field_in_order(page, id)
                {
                    self.preview(new, "move field", cx);
                    self.maker.chosen = Some((page, id));
                    self.float_has_id(id);
                }
                self.settle(cx);
            }
            _ => {}
        }
    }

    pub(super) fn maker_cursor(&mut self) -> CursorStyle {
        if let Some((_, _, side)) = self.held_corner() {
            return crate::style::corner_cursor(side.0 * side.1 > 0.0);
        }
        let (page, x, y) = self.point_on_page(self.mouse);
        match self.setups(page).iter().rev().find(|s| holds(s.rect, (x, y))) {
            Some(setup) if setup.signed => CursorStyle::PointingHand,
            Some(_) => CursorStyle::OpenHand,
            None => CursorStyle::Crosshair,
        }
    }

    /// The Escape key. Whether there was something to leave.
    pub(super) fn maker_release(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.is_making_forms() {
            return false;
        }
        if let Some(action) = self.maker.action.take() {
            // What is dragged goes back.
            self.drag = None;
            if let Action::Move(_, (page, id, _)) | Action::Resize(_, _, (page, id, _)) = action {
                if self.maker.chosen.is_some_and(|c| c.0 != page) {
                    self.drop_float();
                }
                self.abandon(cx);
                self.maker.chosen = Some((page, id));
            }
            cx.notify();
            return true;
        }
        let was_chosen = self.maker.chosen.is_some();
        self.keep_typed(cx);
        self.choose_field(None, cx);
        was_chosen
    }

    // Changes

    fn make_field(&mut self, page: usize, setup: &FieldSetup, cx: &mut Context<Self>) {
        let Some(document) = self.document.clone() else { return };
        match document.add_field(page, setup) {
            Ok((new, id)) => {
                self.edit(new, "add field", cx);
                self.choose_field(Some((page, id)), cx);
            }
            Err(e) => self.field_failed(e, cx),
        }
    }

    fn change_field(&mut self, change: FieldChange, cx: &mut Context<Self>) {
        self.keep_typed(cx);
        let (Some((page, setup)), Some(document)) = (self.chosen_setup(), self.document.clone()) else { return };
        match document.change_field(page, setup.id, &change) {
            Ok(new) => {
                self.edit(new, "change field", cx);
                self.choose_field(Some((page, setup.id)), cx);
            }
            Err(e) => self.field_failed(e, cx),
        }
    }

    /// The Delete key. Whether it was meant for this.
    pub(super) fn remove_field(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.is_making_forms() {
            return false;
        }
        self.keep_typed(cx);
        let (Some((page, setup)), Some(document)) = (self.chosen_setup(), self.document.clone()) else { return true };
        self.abandon(cx);
        match document.remove_field(page, setup.id) {
            Ok(new) => {
                self.maker.leave();
                // Its page does not have it any more.
                self.drop_float();
                self.edit(new, "delete field", cx);
            }
            Err(e) => self.field_failed(e, cx),
        }
        true
    }

    /// Whether a field was chosen, which is copied then.
    pub(super) fn copy_field(&mut self, cx: &mut Context<Self>) -> bool {
        self.keep_typed(cx);
        let Some((_, setup)) = self.chosen_setup().filter(|c| c.1.kind != FieldKind::Button) else { return false };
        let text = setup.name.clone();
        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
        cx.set_global(CopiedField { text, setup });
        true
    }

    /// Adds the field that was copied, if the clipboard still says so. Whether it did.
    pub(super) fn paste_field(&mut self, text: Option<String>, cx: &mut Context<Self>) -> bool {
        let copied = cx.try_global::<CopiedField>().filter(|c| Some(&c.text) == text.as_ref()).map(|c| c.setup.clone());
        let Some(setup) = copied else { return false };
        if !self.is_making_forms() {
            self.pick(Some(Tool::Field), cx);
        }
        self.keep_typed(cx);
        self.copy_of(self.current_page(), setup, cx);
        true
    }

    /// Adds a field like another one. A radio button gets one more in its group, and others get another name.
    fn copy_of(&mut self, page: usize, setup: FieldSetup, cx: &mut Context<Self>) {
        let others: Vec<[f32; 4]> = self.setups(page).iter().map(|s| s.rect).collect();
        // On a page without anything there, it goes to the same place.
        let rect = moved(setup.rect, (0.0, 0.0), self.sizes[page]);
        let rect = if others.iter().any(|o| touches(*o, rect)) { beside(rect, &others, self.sizes[page]) } else { rect };
        self.make_field(page, &FieldSetup { rect, ..setup }, cx);
    }

    fn new_group(&mut self, cx: &mut Context<Self>) {
        self.keep_typed(cx);
        let Some(document) = self.document.clone() else { return };
        let name = (1..).map(|i| format!("Choice {i}")).find(|n| !document.has_radio_group(n)).unwrap_or_default();
        self.change_field(FieldChange::Group(&name), cx);
    }

    /// Looks through all pages for places where something should be filled in, and adds fields there.
    fn find_fields(&mut self, cx: &mut Context<Self>) {
        self.keep_typed(cx);
        self.choose_field(None, cx);
        let Some(document) = self.document.clone().filter(|_| !self.maker.finding) else { return };
        self.maker.finding = true;
        self.message = None;
        let before = document.clone();
        let found = cx.background_executor().spawn(async move { document.with_found_fields() });
        cx.spawn(async move |this, cx| {
            let found = found.await;
            let _ = this.update(cx, |this, cx| {
                this.maker.finding = false;
                cx.notify();
                match found {
                    _ if !this.document.as_ref().is_some_and(|d| Arc::ptr_eq(d, &before)) => {}
                    Ok((new, count)) => {
                        this.edit(new, "find fields", cx);
                        let (fields, them) = if count == 1 { ("field", "it") } else { ("fields", "them") };
                        this.say(format!("Added {count} {fields}. Undo removes {them}."), cx);
                    }
                    Err(_) => this.say("No more fields detected", cx),
                }
            });
        })
        .detach();
    }

    // What is shown

    /// The fields of a page, and what is being dragged out.
    pub(super) fn draw_making(&mut self, page: usize, t: Theme) -> Vec<AnyElement> {
        if !self.is_making_forms() {
            return vec![];
        }
        let zoom = self.zoom;
        let mut out = vec![];
        // Pages are white in dark mode too.
        let ink = Hsla::from(rgb(0x1f5fbf));
        // Names would be on top of what fields say, or of the choices that a list shows.
        let shows = |f: &pdfrond::FormField| {
            !f.text.is_empty() || matches!(&f.input, pdfrond::Input::Choice { list: true, options, .. } if !options.is_empty())
        };
        let filled: HashSet<usize> = self.form_fields(page).iter().filter(|f| shows(f)).map(|f| f.id).collect();
        for setup in self.setups(page).iter() {
            let [l, top, r, b] = setup.rect.map(|v| v * zoom);
            let place = div().absolute().left(px(l)).top(px(top)).w(px(r - l)).h(px(b - top));
            let round = setup.kind == FieldKind::Radio;
            let place = place.bg(ink.opacity(TINT)).border_1().border_color(ink.opacity(EDGE)).when(round, |d| d.rounded_full());
            // Boxes to tick have no room for their name.
            let size = ((b - top) * 0.55).clamp(8.0, 12.0);
            let has_room = !filled.contains(&setup.id) && !is_square(setup.kind) && b - top >= 11.0 && r - l >= 24.0;
            let name = has_room.then(|| {
                let name = div().min_w_0().truncate().text_size(px(size)).line_height(px(size * 1.25)).text_color(ink.opacity(0.8));
                name.child(setup.name.clone())
            });
            // Where the text of the field starts.
            let place = place.px(px(3.0)).flex().map(|d| if setup.multiline { d.items_start() } else { d.items_center() });
            out.push(place.overflow_hidden().children(name).into_any_element());
        }
        if let Some(Action::New(on, from)) = self.maker.action
            && on == page
        {
            let rect = self.dragged_rect(page, from, is_square(self.maker.kind));
            out.push(line_box(rect.map(|v| v * zoom), t.accent));
        }
        if let Some((_, setup)) = self.chosen_setup().filter(|c| c.0 == page) {
            out.extend(self.draw_frame(&self.field_frame(&setup), t));
        }
        out
    }

    /// The kinds of fields to choose from, which stay there as long as the tool is in use.
    pub(super) fn field_kinds(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        let one = |(kind, icon, tip): (FieldKind, &'static str, &'static str)| {
            let look = if self.maker.kind == kind { Look::On } else { Look::Normal };
            icon_button(icon, tip, look, t).on_click(cx.listener(move |this, _, _, cx| {
                this.keep_typed(cx);
                this.choose_field(None, cx);
                this.maker.kind = kind;
            }))
        };
        let line = div().w(px(1.0)).h(px(20.0)).mx_1().bg(t.line);
        let find = word_button("find-fields", "Find fields", false, t)
            .when(self.maker.finding, |d| d.opacity(0.4))
            .tooltip(crate::style::tip("Add fields on empty lines and boxes".into()))
            .on_click(cx.listener(|this, _, _, cx| this.find_fields(cx)));
        bar(t).children(KINDS.map(one)).child(line).child(find)
    }

    /// The settings of the chosen field.
    pub(super) fn field_bar(&mut self, room: f32, t: Theme, cx: &mut Context<Self>) -> Option<Div> {
        let (_, setup) = self.chosen_setup()?;
        let label = |text: &'static str| div().flex_none().text_color(t.faint).child(text);
        let row = || div().flex().flex_wrap().items_center().gap(px(2.0));
        let bar = bar(t).flex_col().items_start().gap(px(4.0)).max_w(px(self.view.0 - 16.0));
        if setup.signed {
            return Some(bar.child(row().px_2().py_1().child(label("This field is signed, and stays as it is"))));
        }
        let line = || div().w(px(1.0)).h(px(18.0)).mx(px(3.0)).bg(t.line);
        let typed = |field: &Entity<Field>, wide: f32| boxed(field, t).flex_none().w(px(wide)).cursor(CursorStyle::IBeam);

        let refused = self.maker.refused.clone();
        // Narrower where the row would not fit otherwise.
        let name = typed(&self.maker.name, if self.view.0 < 540.0 { 130.0 } else { 170.0 }).id("field-name").when_some(refused, |d, why| {
            // It is a sentence of its own here.
            let why = why[..1].to_uppercase() + &why[1..];
            d.border_color(rgb(RED)).tooltip(crate::style::tip(why))
        });
        let called = label(if setup.kind == FieldKind::Radio { "Group" } else { "Name" });
        let name = div().flex().items_center().gap_2().pl(px(6.0)).pr(px(4.0)).child(called).child(name);
        let toggle = |id: &'static str, text: &'static str, on: bool, change: fn(bool) -> FieldChange<'static>, cx: &mut Context<Self>| {
            word_button(id, text, on, t).on_click(cx.listener(move |this, _, _, cx| this.change_field(change(!on), cx)))
        };
        let can_copy = setup.kind != FieldKind::Button;
        let copy = icon_button("copy", "Duplicate", if can_copy { Look::Normal } else { Look::Disabled }, t);
        let copy = copy.on_click(cx.listener(|this, _, _, cx| {
            this.keep_typed(cx);
            if let Some((page, setup)) = this.chosen_setup().filter(|c| c.1.kind != FieldKind::Button) {
                this.copy_of(page, setup, cx);
            }
        }));
        let delete = icon_button("delete", "Delete (Del)", Look::Normal, t).on_click(cx.listener(|this, _, window, cx| {
            this.focus.focus(window, cx);
            this.remove_field(cx);
        }));
        let outlined = setup.outline;
        let outline = word_button("field-outline", "Outline", outlined, t).on_click(cx.listener(move |this, _, _, cx| {
            // The next one gets it too.
            this.maker.outline = !outlined;
            this.change_field(FieldChange::Outline(!outlined), cx);
        }));
        let first = row()
            .child(name)
            .child(toggle("field-required", "Required", setup.required, FieldChange::Required, cx))
            .child(toggle("field-read-only", "Read-only", setup.read_only, FieldChange::ReadOnly, cx))
            .children((setup.kind != FieldKind::Button).then_some(outline))
            .child(line())
            .child(copy)
            .child(delete);

        let size = matches!(setup.kind, FieldKind::Text | FieldKind::List).then(|| {
            let size = self.size_control(Measure::Field, true, (super::markup::Opens::Up, room), t, cx);
            div().flex().items_center().gap(px(3.0)).pl(px(6.0)).child(label("Text size")).child(size)
        });
        let second = match setup.kind {
            FieldKind::Text => {
                let longest = div().flex().items_center().gap_2().pl(px(6.0)).child(label("Max length")).child(typed(&self.maker.longest, 52.0));
                let lines = toggle("field-lines", "Multi-line", setup.multiline, FieldChange::Multiline, cx);
                Some(row().children(size).child(line()).child(longest).child(line()).child(lines))
            }
            FieldKind::List => {
                let options = typed(&self.maker.options, 230.0).id("field-options").h(px(68.0)).overflow_y_scroll();
                // The whole box takes a click, also below its text.
                let options = options.on_click(cx.listener(|this, _, window, cx| {
                    if !this.maker.options.read(cx).is_focused(window) {
                        this.maker.options.focus_handle(cx).focus(window, cx);
                    }
                }));
                let options = div().flex().gap_2().pl(px(6.0)).child(label("Options").pt(px(4.0))).child(options);
                Some(row().items_start().child(options).children(size))
            }
            FieldKind::Radio => {
                let apart = word_button("field-group", "Move to new group", false, t);
                Some(row().child(apart.on_click(cx.listener(|this, _, _, cx| this.new_group(cx)))))
            }
            _ => None,
        };
        Some(bar.child(first).children(second))
    }

    /// The size of the text in the chosen field, or 0 if it is as large as fits.
    pub(super) fn field_text_size(&mut self) -> f32 {
        self.chosen_setup().map_or(0.0, |c| c.1.text_size)
    }

    pub(super) fn use_field_text_size(&mut self, size: f32, cx: &mut Context<Self>) {
        self.change_field(FieldChange::TextSize(size), cx);
    }
}

/// A button with a word instead of an icon, which can be on.
fn word_button(id: &'static str, label: &'static str, on: bool, t: Theme) -> Stateful<Div> {
    let button = div().id(id).flex_none().h(px(30.0)).px(px(8.0)).flex().items_center().rounded(px(6.0)).child(label);
    button.map(|d| if on { d.bg(t.pressed) } else { d.hover(|s| s.bg(t.hover)).active(|s| s.bg(t.pressed)) })
}

#[cfg(test)]
mod tests {
    use super::{beside, moved, resized};

    const PAGE: (f32, f32) = (200.0, 100.0);

    #[test]
    fn fields_stay_on_the_page() {
        assert_eq!(moved([10.0, 10.0, 60.0, 30.0], (-20.0, 200.0), PAGE), [0.0, 80.0, 50.0, 100.0]);
        assert_eq!(resized([10.0, 10.0, 60.0, 30.0], (1.0, 1.0), (500.0, 5.0), false, PAGE), [10.0, 10.0, 200.0, 35.0]);
        assert_eq!(resized([10.0, 10.0, 60.0, 30.0], (-1.0, -1.0), (100.0, 100.0), false, PAGE), [54.0, 24.0, 60.0, 30.0]);
        // Boxes to tick stay square.
        assert_eq!(resized([10.0, 10.0, 24.0, 24.0], (1.0, 1.0), (6.0, 0.0), true, PAGE), [10.0, 10.0, 30.0, 30.0]);
        assert_eq!(resized([10.0, 10.0, 24.0, 24.0], (-1.0, 1.0), (-50.0, 0.0), true, PAGE), [0.0, 10.0, 24.0, 34.0]);
    }

    #[test]
    fn copies_go_to_free_places() {
        let one = [10.0, 10.0, 60.0, 30.0];
        assert_eq!(beside(one, &[one], PAGE), [10.0, 36.0, 60.0, 56.0]);
        assert_eq!(beside(one, &[one, [10.0, 40.0, 60.0, 50.0]], PAGE), [10.0, 62.0, 60.0, 82.0]);
        assert_eq!(beside([10.0, 80.0, 60.0, 100.0], &[], PAGE), [20.0, 80.0, 70.0, 100.0]);
    }
}
