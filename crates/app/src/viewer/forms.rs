//! Filling in forms: typing in fields, ticking boxes and choosing from lists.
use super::markup::Spot;
use super::*;
use pdfrond_pdf::{Fill, FormField, Input};

/// Marks what can be filled in.
const TINT: u32 = 0x3b82f620;

pub(super) fn holds(f: &FormField, (x, y): Spot) -> bool {
    x >= f.rect[0] && x <= f.rect[2] && y >= f.rect[1] && y <= f.rect[3]
}

/// Whether something can be typed in it.
fn takes_text(f: &FormField) -> bool {
    !f.read_only && matches!(f.input, Input::Text { .. } | Input::Choice { editable: true, .. })
}

impl Viewer {
    pub(super) fn form_fields(&mut self, page: usize) -> Arc<Vec<FormField>> {
        let Some(document) = &self.document else { return Default::default() };
        self.fields.entry(page).or_insert_with(|| document.form_fields(page).into()).clone()
    }

    pub(super) fn form_field(&mut self, page: usize, id: usize) -> Option<FormField> {
        self.form_fields(page).iter().find(|f| f.id == id).cloned()
    }

    pub(super) fn fill(&mut self, page: usize, id: usize, fill: Fill, cx: &mut Context<Self>) {
        let Some(document) = &self.document else { return };
        match document.fill(page, id, fill) {
            Ok(new) => self.edit(new, "fill in form", cx),
            Err(e) => self.say(format!("Could not fill this in: {}", e.0), cx),
        }
    }

    /// A press on a field. Whether there is one.
    pub(super) fn form_down(&mut self, page: usize, at: Spot, clicks: usize, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(field) = self.form_fields(page).iter().rev().find(|f| holds(f, at)).cloned() else { return false };
        // Boxes take each click, however fast.
        if field.read_only || clicks > 1 && !matches!(field.input, Input::Check { .. }) {
            return false;
        }
        match &field.input {
            // One that is on goes off by choosing another.
            Input::Check { radio: true, on: true } => {}
            Input::Check { on, .. } => self.fill(page, field.id, Fill::On(!on), cx),
            Input::Text { .. } => self.type_at_mouse(page, &field, clicks, window, cx),
            Input::Choice { editable, .. } => {
                if *editable {
                    self.type_at_mouse(page, &field, clicks, window, cx);
                }
                self.form_menu = Some((page, field.id));
                cx.notify();
            }
        }
        true
    }

    /// Goes to the next or previous field where something can be typed.
    pub(super) fn next_field(&mut self, page: usize, id: usize, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.sizes.len();
        for step in 0..=count {
            let on = if back { (page + 2 * count - step) % count } else { (page + step) % count };
            let fields = self.form_fields(on);
            // The first page comes again at the end, for the fields on the other side of this one.
            let right = |f: &&FormField| {
                takes_text(f) && match step {
                    0 => if back { f.id < id } else { f.id > id },
                    _ => true,
                }
            };
            let found = if back { fields.iter().rev().find(right) } else { fields.iter().find(right) };
            if let Some(field) = found.cloned() {
                self.show_field(on, &field);
                return self.type_in(on, &field, window, cx);
            }
        }
    }

    /// Scrolls only if it is out of sight.
    fn show_field(&mut self, page: usize, field: &FormField) {
        let (left, top) = self.on_view(page, (field.rect[0], field.rect[1]));
        let (right, bottom) = self.on_view(page, (field.rect[2], field.rect[3]));
        let y = if top < 0.0 || bottom > self.view.1 { (top + bottom) / 2.0 - self.view.1 / 2.0 } else { 0.0 };
        let width = self.view.0 - SCROLLBAR;
        // Of a long one, at least the start.
        let x = if left < 0.0 || right > width { ((left + right) / 2.0 - width / 2.0).min(left - 16.0) } else { 0.0 };
        if x != 0.0 || y != 0.0 {
            self.scroll_by(x, y);
        }
    }

    /// Tints what can be filled in, so that it can be found.
    pub(super) fn draw_fields(&mut self, page: usize) -> Vec<Div> {
        if self.is_making_forms() {
            // It shows them in its own way.
            return vec![];
        }
        let zoom = self.zoom;
        let fields = self.form_fields(page);
        let tint = |f: &FormField| {
            let [l, t, r, b] = f.rect.map(|v| px(v * zoom));
            div().absolute().left(l).top(t).w(r - l).h(b - t).bg(rgba(TINT))
        };
        fields.iter().filter(|f| !f.read_only).map(tint).collect()
    }

    /// What can be chosen, below its field.
    pub(super) fn draw_form_menu(&mut self, t: Theme, cx: &mut Context<Self>) -> Option<Div> {
        let (page, id) = self.form_menu?;
        let field = self.form_field(page, id)?;
        let Input::Choice { options, chosen, multiple, .. } = field.input else { return None };
        let (left, top) = self.on_view(page, (field.rect[0], field.rect[1]));
        let (right, bottom) = self.on_view(page, (field.rect[2], field.rect[3]));
        const TALLEST: f32 = 260.0;
        let tall = (options.len() as f32 * 28.0 + 12.0).min(TALLEST);
        // Above it if there is no room below.
        let y = if bottom + tall + 8.0 < self.view.1 { bottom + 2.0 } else { (top - tall - 2.0).max(4.0) };
        let width = (right - left).max(120.0);
        let rows = options.into_iter().enumerate().map(|(i, option)| {
            let on = chosen.contains(&i);
            let chosen = chosen.clone();
            div()
                .id(("option", i))
                .flex_none()
                .h(px(28.0))
                .px_2()
                .flex()
                .items_center()
                .rounded(px(5.0))
                .map(|d| if on { d.bg(t.pressed) } else { d.hover(|s| s.bg(t.hover)) })
                .child(div().min_w_0().truncate().child(if option.is_empty() { " ".to_string() } else { option }))
                .on_click(cx.listener(move |this, _, window, cx| {
                    let mut new = if multiple { chosen.clone() } else { vec![] };
                    match new.iter().position(|c| *c == i) {
                        Some(at) => drop(new.remove(at)),
                        None => new.push(i),
                    }
                    // What was typed in the same field gives way to it.
                    this.markup.stop_typing();
                    if new != chosen {
                        this.fill(page, id, Fill::Choose(&new), cx);
                    }
                    if !multiple {
                        this.form_menu = None;
                    }
                    this.focus.focus(window, cx);
                    cx.notify();
                }))
        });
        let list = div()
                .id("options")
                .w_full()
                .max_h(px(TALLEST))
                .overflow_y_scroll()
                .p(px(5.0))
                .flex()
                .flex_col()
                .rounded(px(8.0))
                .bg(t.panel)
                .border_1()
                .border_color(t.line)
                .shadow_lg()
                .children(rows);
        Some(
            div()
                .absolute()
                .left(px(left.min(self.view.0 - width - 8.0).max(4.0)))
                .top(px(y))
                .w(px(width))
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                // The page below stays where it is.
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .child(list),
        )
    }
}
