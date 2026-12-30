//! The panel that gives the file a password, changes it, or takes it off.
use super::*;

/// The panel while it is open. What was typed goes with it.
pub(super) struct Locking {
    first: Entity<Field>,
    second: Entity<Field>,
    /// Whether what is typed can be read.
    shown: bool,
    /// The file has a password already.
    has_one: bool,
    problem: Option<SharedString>,
    _subscriptions: [Subscription; 2],
}

/// What is wrong with a password typed twice, if anything.
fn problem(first: &str, second: &str) -> Option<&'static str> {
    match (first, second) {
        ("", _) => Some("Enter a password."),
        (_, "") => Some("Confirm the password."),
        (a, b) if a != b => Some("Passwords do not match."),
        _ => None,
    }
}

impl Viewer {
    pub(super) fn open_locking(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_markup(cx);
        let Some(document) = &self.document else { return };
        let has_one = document.has_password();
        let [first, second] = [if has_one { "New password" } else { "Password" }, "Confirm password"].map(|name| {
            cx.new(|cx| {
                let mut field = Field::new(name, cx);
                field.masked = true;
                field
            })
        });
        let subscriptions = [&first, &second].map(|f| cx.subscribe_in(f, window, Self::locking_event));
        first.update(cx, |f, cx| f.take_focus(window, cx));
        self.locking = Some(Locking { first, second, shown: false, has_one, problem: None, _subscriptions: subscriptions });
        cx.notify();
    }

    /// Whether the panel was open.
    pub(super) fn close_locking(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let was_open = self.locking.take().is_some();
        if was_open {
            self.focus.focus(window, cx);
            cx.notify();
        }
        was_open
    }

    fn locking_event(&mut self, from: &Entity<Field>, event: &FieldEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.locking else { return };
        match event {
            FieldEvent::Changed => {
                panel.problem = None;
                cx.notify();
            }
            // From the first field, Enter goes on to the second.
            FieldEvent::Enter { .. } if *from == panel.first && panel.second.read(cx).text().is_empty() => {
                panel.second.clone().update(cx, |f, cx| f.take_focus(window, cx));
            }
            FieldEvent::Enter { .. } => self.use_password(window, cx),
            FieldEvent::Escape => {
                self.close_locking(window, cx);
            }
            FieldEvent::Tab { .. } => {
                let other = if *from == panel.first { &panel.second } else { &panel.first };
                other.clone().update(cx, |f, cx| f.take_focus(window, cx));
            }
        }
    }

    fn use_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(panel), Some(document)) = (&mut self.locking, &self.document) else { return };
        let (first, second) = (panel.first.read(cx).text(), panel.second.read(cx).text());
        let locked = match problem(first, second) {
            Some(problem) => Err(problem.into()),
            None => document.with_password(first).map_err(|e| format!("Could not set the password: {}.", e.0).into()),
        };
        match locked {
            Ok(new) => {
                let text = if panel.has_one { "The new password will be applied when you save." } else { "The password will be applied when you save." };
                self.close_locking(window, cx);
                self.edit(new, "set password", cx);
                self.say(text, cx);
            }
            Err(problem) => {
                panel.problem = Some(problem);
                cx.notify();
            }
        }
    }

    fn remove_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_locking(window, cx);
        if let Some(document) = &self.document {
            let new = document.without_password();
            self.edit(new, "remove password", cx);
            self.say("The password will be removed when you save.", cx);
        }
    }

    /// Undoing a password changes nothing that can be seen, so this says it.
    pub(super) fn say_password(&mut self, new: &Document, old: &Document, cx: &mut Context<Self>) {
        if !new.same_password(old) {
            let text = match (new.changes_password(), new.has_password()) {
                (true, true) => "The new password will be applied when you save.",
                (true, false) => "The password will be removed when you save.",
                (false, true) => "The password will not be changed.",
                (false, false) => "No password will be set.",
            };
            self.say(text, cx);
        }
    }

    pub(super) fn locking_panel(&self, t: Theme, cx: &mut Context<Self>) -> Option<Div> {
        let panel = self.locking.as_ref()?;
        let faint = |text: &'static str| div().text_color(t.faint).child(text);
        let about = if panel.has_one { "This file is password protected." } else { "A password will be required to open this file." };
        let show = text_button("password-show", if panel.shown { "Hide" } else { "Show" }, false, t).w(px(72.0)).px_0().text_center();
        let show = show.on_click(cx.listener(|this, _, _, cx| {
            if let Some(panel) = &mut this.locking {
                panel.shown = !panel.shown;
                for field in [&panel.first, &panel.second] {
                    field.update(cx, |f, cx| {
                        f.masked = !panel.shown;
                        cx.notify();
                    });
                }
                cx.notify();
            }
        }));
        let row = || div().flex().items_center().gap_2();
        let signed = self.document.as_ref().is_some_and(|d| !d.changes_password()) && !self.signed.is_empty();
        let has_one = panel.has_one;
        // Preview on macOS refuses the right password if it has an accent, though the system below it does not.
        let unusual = !panel.first.read(cx).text().is_ascii();
        let panel = Self::panel(t)
            .w(px(420.0))
            .child(Self::panel_title("Password"))
            .child(faint(about))
            .child(row().child(boxed(&panel.first, t).flex_1().min_w_0()).child(show))
            // As wide as the one above.
            .child(row().child(boxed(&panel.second, t).flex_1().min_w_0()).child(div().w(px(72.0)).flex_none()))
            .when(unusual, |d| {
                d.child(faint("Some programs, such as Preview, only accept unaccented letters, digits and punctuation in passwords."))
            })
            .children(panel.problem.clone().map(|p| div().child(p)))
            .child(faint("A forgotten password can't be recovered, and the file can't be opened without it."))
            .when(signed, |d| d.child("This file is signed. Changing the password will invalidate the signature."))
            .child(
                div()
                    .pt_1()
                    .flex()
                    .gap_2()
                    .when(has_one, |d| {
                        d.child(text_button("password-remove", "Remove password", false, t).on_click(cx.listener(|this, _, window, cx| {
                            this.remove_password(window, cx);
                        })))
                    })
                    .child(div().flex_1())
                    .child(text_button("password-cancel", "Cancel", false, t).on_click(cx.listener(|this, _, window, cx| {
                        this.close_locking(window, cx);
                    })))
                    .child(
                        text_button("password-use", if has_one { "Change" } else { "Set password" }, true, t)
                            .on_click(cx.listener(|this, _, window, cx| this.use_password(window, cx))),
                    ),
            );
        Some(Self::over_pages().child(panel))
    }
}

#[cfg(test)]
mod tests {
    use super::problem;

    #[test]
    fn typed_twice() {
        assert!(problem("", "").is_some() && problem("a", "").is_some() && problem("a", "A").is_some() && problem("", "a").is_some());
        assert_eq!(problem("a b", "a b"), None);
    }
}
