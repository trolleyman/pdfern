//! What is the same on many pages and changed with a tool: the header and footer. The pages show it as it will be while the tool is in use.
//! Leaving the tool keeps it as a single step to undo, and until then there are steps for each change.
use super::beside::{WHICH, Which, labelled, read_pages, written_pages};
use super::markup::{List as Opened, Opens, Tool, across, bar, between};
use super::running::Lines;
use super::steps::{Did, Steps};
use super::*;

/// How much of the view the bars at the bottom cover.
const BARS: f32 = 150.0;

pub(super) struct Repeated {
    pub(super) lines: Lines,
    pub(super) which: Which,
    pub(super) range: Entity<Field>,
    /// What is wrong with what was entered last. What was there before counts until then.
    pub(super) problem: Option<&'static str>,
    /// The pages that show it already.
    shown: HashSet<usize>,
    steps: Steps<State>,
    /// How it was before the change that is noted next.
    known: State,
    /// Whether a list was open when the mouse was pressed, as that press only closes it.
    had_list: bool,
    /// Room below the last page, so that it can be scrolled out from under the bars.
    pub(super) below: f32,
    _subscriptions: Vec<Subscription>,
}

/// Everything about it that can be undone.
#[derive(Clone)]
struct State {
    lines: running::State,
    which: Which,
}

impl Repeated {
    fn state(&self, cx: &App) -> State {
        State { lines: self.lines.state(cx), which: self.which }
    }

    /// Whether it is another than when the tool was chosen.
    fn differs(&self) -> bool {
        self.lines.differs()
    }

    /// The fields of the list for the pages, in the order of the Tab key.
    fn entries(&self) -> Vec<Entity<Field>> {
        let range = (self.which == Which::Range).then(|| self.range.clone());
        range.into_iter().chain(self.lines.entries()).collect()
    }
}

/// A field with a text.
pub(super) fn entry(hint: &'static str, text: String, cx: &mut Context<Viewer>) -> Entity<Field> {
    cx.new(|cx| {
        let mut field = Field::new(hint, cx);
        field.set_text(text, cx);
        field
    })
}

impl Viewer {
    /// Starts with what is there. The tool for it is in use from then on.
    pub(super) fn repeat(&mut self, lines: Lines, window: &mut Window, cx: &mut Context<Self>) {
        let pages = lines.now.pages.clone();
        let range = entry("2-10", written_pages(pages.as_deref().unwrap_or_default()), cx);
        let which = if pages.is_some() { Which::Range } else { Which::All };
        let fields = lines.fields.iter().cloned().chain(lines.entries()).chain([range.clone()]);
        let subscriptions = fields.map(|f| cx.subscribe_in(&f, window, Self::repeated_event)).collect();
        let below = if Settings::of(cx).tools_side == ToolsSide::Bottom { BARS } else { 0.0 };
        let known = State { lines: lines.state(cx), which };
        self.repeated = Some(Repeated { lines, which, range, problem: None, shown: HashSet::new(), steps: Steps::default(), known, had_list: false, below, _subscriptions: subscriptions });
        // The Delete key is not for the pages while this is open.
        self.picked.active = false;
        (self.selection, self.message) = (None, None);
        (self.cursor, self.over_text, self.over_link) = (None, false, None);
        self.markup.open = true;
        self.markup.set_tool(Tool::Lines);
        self.show_again(cx);
    }

    /// Lets go of it without keeping anything, when another document comes.
    pub(super) fn drop_repeated(&mut self, cx: &App) {
        if let Some(repeated) = self.repeated.take() {
            self.markup.tool = None;
            self.left_fields = repeated.lines.fields.iter().chain(&repeated.lines.entries()).chain([&repeated.range]).map(|f| f.focus_handle(cx)).collect();
        }
    }

    /// Gives the focus back to the pages when a field is gone. Called before each frame.
    pub(super) fn leave_line(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.left_fields).iter().any(|f| f.is_focused(window)) {
            self.focus.focus(window, cx);
        }
    }

    /// Keeps it as one step to undo, if something was changed, and leaves its tool. Whether that was in use.
    pub(super) fn keep_repeated(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(repeated) = &self.repeated else { return false };
        let is_gone = repeated.lines.now.is_empty();
        let new = repeated.differs().then(|| self.repeated_base().map(|b| self.with_lines(&b, None))).flatten();
        let typed = self.typed_picture();
        self.drop_repeated(cx);
        self.cursor = None;
        match new {
            Some(Ok(new)) => self.edit(new, if is_gone { "remove header and footer" } else { "change header and footer" }, cx),
            Some(Err(problem)) => {
                self.abandon(cx);
                self.say(problem, cx);
            }
            None => self.abandon(cx),
        }
        // The page shows it a moment later.
        typed.into_iter().for_each(|(page, what)| self.keep_until_drawn(page, what));
        // Without the room for the bars.
        self.scroll_by(0.0, 0.0);
        cx.notify();
        true
    }

    /// The Escape key. Whether it was for this.
    pub(super) fn leave_repeated(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.release_extra(cx) {
            self.refocus(window, cx);
            return true;
        }
        let was_there = self.keep_repeated(cx);
        if was_there {
            self.focus.focus(window, cx);
        }
        was_there
    }

    /// The version that has what is changed as it was.
    pub(super) fn repeated_base(&self) -> Option<Arc<Document>> {
        self.repeated.as_ref().and_then(|r| r.lines.base.clone()).or_else(|| self.base())
    }

    pub(super) fn repeated_differs(&self) -> bool {
        self.repeated.as_ref().is_some_and(Repeated::differs)
    }

    /// Something was changed, which the pages show, and which can be undone.
    pub(super) fn repeated_changed(&mut self, did: Did, cx: &mut Context<Self>) {
        let Some(repeated) = &mut self.repeated else { return };
        let now = repeated.state(cx);
        let before = std::mem::replace(&mut repeated.known, now);
        repeated.steps.note(before, did, Instant::now());
        self.show_again(cx);
    }

    /// Undoing what is typed next comes back to where that is now.
    pub(super) fn note_place(&mut self, cx: &App) {
        if let Some(repeated) = &mut self.repeated {
            repeated.known = repeated.state(cx);
        }
    }

    pub(super) fn show_again(&mut self, cx: &mut Context<Self>) {
        if let Some(repeated) = &mut self.repeated {
            repeated.shown.clear();
        }
        self.show_repeated(cx);
        cx.notify();
    }

    /// Shows it on the pages in view. Others get it when they come into view, as there can be many.
    pub(super) fn show_repeated(&mut self, cx: &mut Context<Self>) {
        let visible = self.visible();
        let Some(repeated) = &mut self.repeated else { return };
        let pages: Vec<usize> = visible.filter(|p| !repeated.shown.contains(p)).collect();
        if pages.is_empty() {
            return;
        }
        let anew = repeated.shown.is_empty();
        repeated.shown.extend(&pages);
        let Some(document) = (if anew { self.repeated_base() } else { self.document.clone() }) else { return };
        match self.with_lines(&document, Some(&pages)) {
            Ok(new) => self.preview(new, "change header and footer", cx),
            Err(problem) => self.say(problem, cx),
        }
    }

    pub(super) fn can_step_repeated(&self, redo: bool) -> bool {
        self.repeated.as_ref().is_some_and(|r| r.steps.has(redo))
    }

    /// Goes back one change, or forward again. Whether there was one.
    pub(super) fn step_repeated(&mut self, redo: bool, cx: &mut Context<Self>) -> bool {
        let Some(repeated) = &mut self.repeated else { return false };
        let now = repeated.state(cx);
        let Some(state) = repeated.steps.go(redo, now) else { return false };
        (repeated.which, repeated.problem) = (state.which, None);
        let range = written_pages(state.lines.now.pages.as_deref().unwrap_or_default());
        repeated.range.update(cx, |f, cx| f.set_text(range, cx));
        repeated.lines.go_to(state.lines.clone(), cx);
        repeated.known = state;
        self.show_again(cx);
        true
    }

    fn repeated_event(&mut self, from: &Entity<Field>, event: &FieldEvent, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.sizes.len();
        let Some(repeated) = &mut self.repeated else { return };
        let slot = repeated.lines.fields.iter().position(|f| f == from);
        match event {
            FieldEvent::Changed if slot.is_some() => {
                let did = repeated.lines.typed(slot.unwrap_or(0), cx);
                self.repeated_changed(did, cx);
            }
            FieldEvent::Changed => {
                let text = from.read(cx).text().to_string();
                repeated.problem = if *from != repeated.range {
                    repeated.lines.entered(from, &text)
                } else if let Some(pages) = read_pages(&text, count) {
                    repeated.lines.now.pages = Some(pages);
                    None
                } else {
                    Some("Enter pages such as 2-10")
                };
                if repeated.problem.is_some() {
                    return cx.notify();
                }
                self.repeated_changed(Did::Look { held: true }, cx);
            }
            FieldEvent::Enter { .. } if slot.is_some() => {
                self.leave_repeated(window, cx);
            }
            FieldEvent::Escape if slot.is_some() => {
                self.leave_markup(window, cx);
            }
            FieldEvent::Enter { .. } | FieldEvent::Escape => {
                self.markup.list = None;
                self.refocus(window, cx);
                cx.notify();
            }
            FieldEvent::Tab { back } => {
                let step = |at: usize, count: usize| (at + if *back { count - 1 } else { 1 }) % count;
                if let Some(slot) = slot {
                    let (page, next) = (repeated.lines.page, step(slot, repeated.lines.fields.len()));
                    return self.type_line(page, next, window, cx);
                }
                let entries = repeated.entries();
                let at = entries.iter().position(|f| f == from).unwrap_or(0);
                entries[step(at, entries.len())].update(cx, |f, cx| f.take_focus(window, cx));
            }
        }
    }

    /// Before each press of the mouse, wherever it is.
    pub(super) fn note_lists(&mut self) {
        let open = self.markup.has_open_list();
        if let Some(repeated) = &mut self.repeated {
            repeated.had_list = open;
        }
    }

    /// A press on the pages while the tool is in use.
    pub(super) fn repeated_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.close_picker(cx);
        if self.repeated.as_ref().is_some_and(|r| r.had_list) {
            window.prevent_default();
            return self.refocus(window, cx);
        }
        if !self.lines_down(e, window, cx) {
            self.keep_repeated(cx);
        }
    }

    // The bar

    fn choose_pages(&mut self, which: Which, window: &mut Window, cx: &mut Context<Self>) {
        let (current, count) = (self.current_page(), self.sizes.len());
        let Some(repeated) = &mut self.repeated else { return };
        (repeated.which, repeated.problem) = (which, None);
        repeated.lines.now.pages = match which {
            Which::All => None,
            Which::Current => Some(vec![current]),
            Which::Range => {
                repeated.range.update(cx, |f, cx| f.take_focus(window, cx));
                // Until something is entered, it stays on the pages that it is on.
                let pages = read_pages(repeated.range.read(cx).text(), count);
                if pages.is_none() {
                    repeated.known.which = which;
                    return cx.notify();
                }
                pages
            }
        };
        self.repeated_changed(Did::Look { held: false }, cx);
    }

    /// Which pages it is on, for the list of the bar.
    fn pages_rows(&self, repeated: &Repeated, t: Theme, cx: &mut Context<Self>) -> Div {
        let this = cx.weak_entity();
        let choose = move |which: Which, window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| this.choose_pages(which, window, cx));
        };
        let choice = labelled("Pages", t).child(div().id("repeated-pages").flex_1().child(options(&WHICH, repeated.which, t, choose)));
        let range = (repeated.which == Which::Range).then(|| labelled("", t).child(boxed(&repeated.range, t).flex_1().min_w_0()));
        div().flex().flex_col().gap_2().child(choice).children(range)
    }

    /// A button for what is changed less often, and the list that it opens.
    fn pages_list(&self, opens: Opens, t: Theme, cx: &mut Context<Self>) -> Div {
        let open = self.markup.list == Some(Opened::Pages);
        let hint = if open { String::new() } else { "Pages, margin and numbers".into() };
        let button = icon_button_for("settings", "repeated-more", hint, if open { Look::On } else { Look::Normal }, t);
        let button = button.on_hover(cx.listener(|this, over: &bool, _, _| this.markup.over_list = *over)).on_click(cx.listener(|this, _, window, cx| {
            this.close_picker(cx);
            this.markup.list = (this.markup.list != Some(Opened::Pages)).then_some(Opened::Pages);
            if this.markup.list.is_none() {
                this.refocus(window, cx);
            }
            cx.notify();
        }));
        let list = self.repeated.as_ref().filter(|_| open).map(|repeated| {
            let panel = self.list_panel_of(t, cx).w(px(290.0)).p(px(12.0)).gap(px(10.0));
            let remove = text_button("repeated-remove", "Remove header and footer", false, t);
            let remove = remove.text_center().on_click(cx.listener(|this, _, window, cx| this.remove_lines(window, cx)));
            let panel = panel
                .child(self.pages_rows(repeated, t, cx))
                .children(self.line_rows(&repeated.lines, t, cx))
                .children(repeated.problem.map(|p| div().text_color(t.faint).child(p)))
                .child(remove);
            if opens.is_upright() {
                return opens.beside(150.0, panel);
            }
            div().absolute().right_0().bottom(px(34.0)).child(deferred(anchored().anchor(Anchor::BottomRight).snap_to_window_with_margin(px(8.0)).child(panel)))
        });
        div().relative().flex_none().child(button).children(list)
    }

    /// What the bar has, in groups, from left to right or from top to bottom. The first ones are on a row of their own at the bottom.
    fn repeated_groups(&mut self, opens: Opens, room: f32, t: Theme, cx: &mut Context<Self>) -> [Vec<AnyElement>; 2] {
        let first = self.line_groups(opens, t, cx);
        let now = self.color_now(false);
        let colors = self.colors(markup::STRONG, now, false, opens, t, cx);
        let size = self.size_control(markup::Measure::Header, false, (opens, room), t, cx);
        [first, vec![colors.into_any_element(), size.into_any_element(), self.pages_list(opens, t, cx).into_any_element()]]
    }

    pub(super) fn repeated_bar(&mut self, room: f32, t: Theme, cx: &mut Context<Self>) -> Option<Div> {
        self.repeated.as_ref()?;
        let rows = self.repeated_groups(Opens::Up, room, t, cx).map(|groups| {
            let parts = groups.into_iter().enumerate().flat_map(|(i, part)| [(i > 0).then(|| between(t).into_any_element()), Some(part)]).flatten();
            div().flex().flex_wrap().items_center().gap(px(2.0)).children(parts)
        });
        Some(bar(t).flex_col().items_start().max_w(px(self.view.0 - 16.0)).children(rows))
    }

    /// The same from top to bottom.
    pub(super) fn repeated_column(&mut self, opens: Opens, room: f32, t: Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let groups = self.repeated_groups(opens, room, t, cx).into_iter().flatten().enumerate();
        groups.flat_map(|(i, part)| [(i > 0).then(|| across(t).into_any_element()), Some(part)]).flatten().collect()
    }
}
