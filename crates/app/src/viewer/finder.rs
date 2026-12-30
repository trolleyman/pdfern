//! A search through everything in the menus.
use super::menu::{Entry, Needs, columns_of, menus, shortcut, step_name};
use super::*;
use crate::field;

/// The search while it is open.
pub(super) struct Finder {
    field: Entity<Field>,
    /// Which of the found ones the keyboard is on.
    at: usize,
    /// What had the focus before.
    before: Option<FocusHandle>,
    scroll: ScrollHandle,
    _subscription: Subscription,
}

struct Found {
    menu: &'static str,
    name: String,
    entry: Entry,
    can: bool,
}

const ROW: f32 = 32.0;
/// How many show without scrolling.
const SHOWN: f32 = 9.0;

/// How well a name fits what was typed, the lowest first, or None. Every word has to be in the name or be its menu.
fn rank(name: &str, menu: &str, typed: &str) -> Option<usize> {
    let (name, menu, typed) = (name.to_lowercase(), menu.to_lowercase(), typed.trim().to_lowercase());
    let starts = |word: &str| name.split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(word));
    if name.starts_with(&typed) {
        return Some(0);
    }
    let words: Vec<&str> = typed.split_whitespace().collect();
    if words.iter().all(|w| starts(w)) {
        Some(1)
    } else if words.iter().all(|w| name.contains(w)) {
        Some(2)
    } else {
        words.iter().all(|w| name.contains(w) || menu.starts_with(w)).then_some(3)
    }
}

impl Viewer {
    pub(super) fn open_finder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.close_finder(window, cx) || self.versions.asking.is_some() || self.password.is_some() {
            return;
        }
        self.close_menu(window, cx);
        let before = window.focused(cx);
        let field = cx.new(|cx| Field::new("Search actions", cx));
        let subscription = cx.subscribe_in(&field, window, |this, _, event, window, cx| match event {
            FieldEvent::Changed => {
                if let Some(finder) = &mut this.finder {
                    finder.at = 0;
                    finder.scroll.scroll_to_item(0);
                }
                cx.notify();
            }
            FieldEvent::Enter { .. } => {
                let at = this.finder.as_ref().map_or(0, |f| f.at);
                this.use_found(at, window, cx);
            }
            FieldEvent::Escape => {
                this.close_finder(window, cx);
            }
            FieldEvent::Tab { .. } => {}
        });
        field.update(cx, |f, cx| f.take_focus(window, cx));
        self.count_scans(cx);
        self.finder = Some(Finder { field, at: 0, before, scroll: ScrollHandle::new(), _subscription: subscription });
        cx.notify();
    }

    /// Whether it was open.
    pub(super) fn close_finder(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(finder) = self.finder.take() else { return false };
        finder.before.unwrap_or(self.focus.clone()).focus(window, cx);
        cx.notify();
        true
    }

    /// What fits best comes first, and what is of no use now last.
    fn found(&self, cx: &App) -> Vec<Found> {
        let Some(finder) = &self.finder else { return vec![] };
        let typed = finder.field.read(cx).text().to_string();
        let [undone, redone] = self.steps();
        let mut found = vec![];
        let mut all = menus(self.sizes.len() == 1);
        if cfg!(target_os = "macos") {
            // These are in the menu of the app itself there.
            let of_app = |icon, name, action: Box<dyn Action>| Some(Entry { icon, name, needs: Needs::Nothing, action });
            all.push(("PDFrond", vec![of_app("settings", "Settings...", Box::new(ShowSettings)), of_app("info", "About PDFrond", Box::new(ShowAbout))]));
        }
        for (menu, entries) in all {
            for entry in entries.into_iter().flatten().filter(|e| !e.action.partial_eq(&FindAction)) {
                let name = match entry.needs {
                    Needs::Undo => step_name(entry.name, &undone),
                    Needs::Redo => step_name(entry.name, &redone),
                    _ => entry.name.into(),
                };
                if let Some(rank) = rank(&name, menu, &typed) {
                    let can = self.can_use(entry.needs, cx);
                    found.push((!can, rank, Found { menu, name, entry, can }));
                }
            }
        }
        // Without anything typed, they are in the order of the menus.
        found.sort_by_key(|(cannot, rank, _)| (*cannot, *rank));
        found.into_iter().map(|f| f.2).collect()
    }

    fn use_found(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(found) = self.found(cx).into_iter().nth(at).filter(|f| f.can) else { return };
        self.close_finder(window, cx);
        // Not to what had the focus before, which may be a field that knows some of these actions itself.
        self.focus.focus(window, cx);
        window.dispatch_action(found.entry.action, cx);
    }

    fn step_found(&mut self, by: isize, cx: &mut Context<Self>) {
        let count = self.found(cx).len();
        if let Some(finder) = self.finder.as_mut().filter(|_| count > 0) {
            finder.at = (finder.at as isize + by).rem_euclid(count as isize) as usize;
            finder.scroll.scroll_to_item(finder.at);
            cx.notify();
        }
    }

    pub(super) fn draw_finder(&self, t: Theme, cx: &mut Context<Self>) -> Option<Div> {
        let finder = self.finder.as_ref()?;
        let (found, small) = (self.found(cx), self.is_small());
        let nothing = found.is_empty();
        let rows: Vec<_> = found.into_iter().enumerate().map(|(i, one)| {
            let keys = shortcut(&*one.entry.action, cx).filter(|_| !small);
            div()
                .id(("found", i))
                .h(px(ROW))
                .flex_none()
                .px_2()
                .flex()
                .items_center()
                .gap_3()
                .rounded(px(5.0))
                .when(i == finder.at, |d| d.bg(t.pressed))
                .map(|d| if one.can { d.hover(|s| s.bg(t.hover)) } else { d.opacity(0.4) })
                .child(svg().path(one.entry.icon).size(px(18.0)).flex_none().text_color(t.text))
                .child(div().whitespace_nowrap().child(one.name))
                .child(div().flex_1().text_color(t.faint).child(one.menu))
                .when(columns_of(&*one.entry.action) == Some(self.columns), |d| {
                    d.child(svg().path("check").size(px(16.0)).flex_none().text_color(t.accent))
                })
                .children(keys.map(|keys| crate::style::keys(&keys, t.faint.into(), cx).flex_none()))
                .on_click(cx.listener(move |this, _, window, cx| this.use_found(i, window, cx)))
        }).collect();
        let list = div().id("found").max_h(px(ROW * SHOWN)).overflow_y_scroll().track_scroll(&finder.scroll).flex().flex_col().children(rows);
        let panel = Self::panel(t)
            .w(px(480.0))
            .p_2()
            .gap_2()
            .border_1()
            .border_color(t.line)
            .occlude()
            .capture_action(cx.listener(|this, _: &field::Up, _, cx| {
                cx.stop_propagation();
                this.step_found(-1, cx);
            }))
            .capture_action(cx.listener(|this, _: &field::Down, _, cx| {
                cx.stop_propagation();
                this.step_found(1, cx);
            }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(boxed(&finder.field, t).py(px(5.0)))
            .when(nothing, |d| d.child(div().px_2().pb_1().text_color(t.faint).child("No actions found")))
            .when(!nothing, |d| d.child(list));
        Some(
            div()
                .absolute()
                .inset_0()
                .px_2()
                .pt(px(TOOLBAR + 24.0))
                .flex()
                .items_start()
                .justify_center()
                .occlude()
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                    this.close_finder(window, cx);
                }))
                .child(panel),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::rank;

    #[test]
    fn names_that_start_so_come_first() {
        assert_eq!(rank("Rotate page left", "Tools", "rot"), Some(0));
        assert_eq!(rank("Rotate page left", "Tools", "left rot"), Some(1));
        assert_eq!(rank("Add text box", "Tools", "ext"), Some(2));
        assert_eq!(rank("Zoom in", "View", "view zoom"), Some(3));
        assert_eq!(rank("Zoom in", "View", "print"), None);
        assert_eq!(rank("Zoom in", "View", ""), Some(0));
    }
}
