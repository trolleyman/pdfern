//! What is the same on many pages and changed with a tool: the header and footer, and the watermark. The pages show it as it will be while the tool is in use.
//! Leaving the tool keeps it as a single step to undo, and until then there are steps for each change.
use super::beside::{WHICH, Which, labelled, read_pages, written_pages};
use super::markup::{List as Opened, Measure, Opens, Tool, across, bar, between};
use super::running::Lines;
use super::steps::{Did, Steps};
use super::watermark::Mark;
use super::*;
use pdfrond::Running;

/// How much of the view the bars at the bottom cover.
const BARS: f32 = 150.0;

pub(super) struct Repeated {
    pub(super) form: Form,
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

pub(super) enum Form {
    Lines(Lines),
    Mark(Mark),
}

/// Everything about it that can be undone.
#[derive(Clone)]
struct State {
    form: Values,
    which: Which,
}

#[derive(Clone)]
enum Values {
    Lines(running::State),
    Mark(watermark::State),
}

/// How to go on after saving, which keeps what was changed.
pub(super) enum Paused {
    /// The page, the text and what is selected in it.
    Lines(usize, usize, Range<usize>),
    /// With the list that was open.
    Mark(Option<Opened>),
}

impl Form {
    fn values(&self, cx: &App) -> Values {
        match self {
            Form::Lines(lines) => Values::Lines(lines.state(cx)),
            Form::Mark(mark) => Values::Mark(mark.state(cx)),
        }
    }

    fn go_to(&mut self, values: Values, cx: &mut App) {
        match (self, values) {
            (Form::Lines(lines), Values::Lines(state)) => lines.go_to(state, cx),
            (Form::Mark(mark), Values::Mark(state)) => mark.go_to(state, cx),
            _ => {}
        }
    }

    /// Whether it is another than when the tool was chosen.
    fn differs(&self) -> bool {
        match self {
            Form::Lines(lines) => lines.differs(),
            Form::Mark(mark) => mark.differs(),
        }
    }

    fn is_empty(&self) -> bool {
        match self {
            Form::Lines(lines) => lines.now.is_empty(),
            Form::Mark(mark) => mark.is_empty(),
        }
    }

    fn pages(&self) -> &Option<Vec<usize>> {
        match self {
            Form::Lines(lines) => &lines.now.pages,
            Form::Mark(mark) => &mark.now.pages,
        }
    }

    fn pages_mut(&mut self) -> &mut Option<Vec<usize>> {
        match self {
            Form::Lines(lines) => &mut lines.now.pages,
            Form::Mark(mark) => &mut mark.now.pages,
        }
    }

    fn color_mut(&mut self) -> &mut pdfrond::Rgb {
        match self {
            Form::Lines(lines) => &mut lines.now.color,
            Form::Mark(mark) => &mut mark.now.color,
        }
    }

    /// The fields of the list for the pages, apart from that for the pages.
    fn entries(&self) -> Vec<Entity<Field>> {
        match self {
            Form::Lines(lines) => lines.entries().into(),
            Form::Mark(_) => vec![],
        }
    }

    fn fields(&self) -> Vec<Entity<Field>> {
        match self {
            Form::Lines(lines) => lines.fields.iter().cloned().chain(lines.entries()).collect(),
            Form::Mark(mark) => vec![mark.text.clone()],
        }
    }

    /// The names of steps to undo.
    fn step(&self, removes: bool) -> &'static str {
        match (self, removes) {
            (Form::Lines(_), false) => "change header and footer",
            (Form::Lines(_), true) => "remove header and footer",
            (Form::Mark(_), false) => "change watermark",
            (Form::Mark(_), true) => "remove watermark",
        }
    }
}

impl Repeated {
    fn state(&self, cx: &App) -> State {
        State { form: self.form.values(cx), which: self.which }
    }

    /// The fields of the list for the pages, in the order of the Tab key.
    fn entries(&self) -> Vec<Entity<Field>> {
        let range = (self.which == Which::Range).then(|| self.range.clone());
        range.into_iter().chain(self.form.entries()).collect()
    }

    /// The name of a change of it.
    pub(super) fn step(&self) -> &'static str {
        self.form.step(false)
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
    pub(super) fn repeat(&mut self, form: Form, tool: Tool, window: &mut Window, cx: &mut Context<Self>) {
        let pages = form.pages().clone();
        let range = entry("2-10", written_pages(pages.as_deref().unwrap_or_default()), cx);
        let which = if pages.is_some() { Which::Range } else { Which::All };
        let fields = form.fields().into_iter().chain([range.clone()]);
        let subscriptions = fields.map(|f| cx.subscribe_in(&f, window, Self::repeated_event)).collect();
        // What is at the end of the page has to be in sight.
        let below = if tool == Tool::Lines && Settings::of(cx).tools_side == ToolsSide::Bottom { BARS } else { 0.0 };
        let known = State { form: form.values(cx), which };
        self.repeated = Some(Repeated { form, which, range, problem: None, shown: HashSet::new(), steps: Steps::default(), known, had_list: false, below, _subscriptions: subscriptions });
        // The Delete key is not for the pages while this is open.
        self.picked.active = false;
        (self.selection, self.message) = (None, None);
        (self.cursor, self.over_text, self.over_link) = (None, false, None);
        self.markup.open = true;
        self.markup.set_tool(tool);
        self.show_again(cx);
    }

    /// Lets go of it without keeping anything, when another document comes.
    pub(super) fn drop_repeated(&mut self, cx: &App) {
        if let Some(repeated) = self.repeated.take() {
            self.markup.tool = None;
            self.left_fields = repeated.form.fields().iter().chain([&repeated.range]).map(|f| f.focus_handle(cx)).collect();
            if let Form::Lines(lines) = repeated.form {
                self.retired.extend(lines.into_image());
            }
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
        let what = repeated.form.step(repeated.form.is_empty());
        let new = repeated.form.differs().then(|| self.repeated_base().map(|b| self.with_repeated(&b, None))).flatten();
        let typed = self.typed_picture();
        self.drop_repeated(cx);
        self.cursor = None;
        match new {
            Some(Ok(new)) => self.edit(new, what, cx),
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
        self.lines_now().and_then(|l| l.base.clone()).or_else(|| self.base())
    }

    /// A version with it as it is now, on all pages or just some of them.
    fn with_repeated(&self, document: &Document, only: Option<&[usize]>) -> Result<Document, SharedString> {
        match self.repeated.as_ref().map(|r| &r.form) {
            Some(Form::Mark(mark)) => self.with_mark(mark, document, only),
            _ => self.with_lines(document, only),
        }
    }

    /// Takes off what is there, also from other programs.
    fn remove_repeated(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(repeated), Some(document)) = (&self.repeated, self.base()) else { return };
        let what = repeated.form.step(true);
        let (there, new) = match repeated.form {
            Form::Lines(_) => (document.has_running(Running::HeaderFooter), self.with_facts(|facts| document.with_header_footer(None, facts, None))),
            Form::Mark(_) => (document.has_running(Running::Watermark), self.with_facts(|facts| document.with_watermark(None, facts, None))),
        };
        self.drop_repeated(cx);
        self.markup.list = None;
        self.focus.focus(window, cx);
        match new {
            Ok(new) if there => self.edit(new, what, cx),
            Ok(_) => self.abandon(cx),
            Err(e) => {
                self.abandon(cx);
                self.say(format!("Could not change the pages: {}", e.0), cx);
            }
        }
        self.scroll_by(0.0, 0.0);
        cx.notify();
    }

    /// Before saving, which keeps what was changed.
    pub(super) fn pause_repeated(&self, cx: &App) -> Option<Paused> {
        Some(match &self.repeated.as_ref()?.form {
            Form::Lines(lines) => {
                let (page, slot, selection) = lines.place(cx);
                Paused::Lines(page, slot, selection)
            }
            Form::Mark(_) => Paused::Mark(self.markup.list),
        })
    }

    pub(super) fn resume_repeated(&mut self, paused: Option<Paused>, window: &mut Window, cx: &mut Context<Self>) {
        match paused {
            Some(Paused::Lines(page, slot, selection)) => self.resume_lines(page, slot, selection, window, cx),
            Some(Paused::Mark(list)) => {
                self.open_watermark(window, cx);
                self.markup.list = list;
                self.refocus(window, cx);
            }
            None => {}
        }
    }

    /// The field that keys go to, if it can be seen.
    pub(super) fn repeated_field(&self, cx: &App) -> Option<&Entity<Field>> {
        match &self.repeated.as_ref()?.form {
            Form::Lines(lines) => lines.field(),
            Form::Mark(mark) => {
                let shown = !self.has_options_beside(cx) || self.markup.list == Some(Opened::Words);
                Some(&mark.text).filter(|_| shown && !mark.by_picture())
            }
        }
    }

    pub(super) fn repeated_color(&self) -> Option<pdfrond::Rgb> {
        self.repeated.as_ref().map(|r| match &r.form {
            Form::Lines(lines) => lines.now.color,
            Form::Mark(mark) => mark.now.color,
        })
    }

    /// `held` while it is still being picked.
    pub(super) fn use_repeated_color(&mut self, color: pdfrond::Rgb, held: bool, cx: &mut Context<Self>) {
        if self.repeated_color() == Some(color) {
            return;
        }
        if let Some(repeated) = &mut self.repeated {
            *repeated.form.color_mut() = color;
            self.repeated_changed(Did::Look { held }, cx);
        }
    }

    /// The size of the text of headers and footers, or a number of a watermark.
    pub(super) fn repeated_measure(&self, what: Measure) -> f32 {
        if what != Measure::Header {
            return self.mark_measure(what);
        }
        self.lines_now().map_or(self.markup.options.header, |l| l.now.size)
    }

    pub(super) fn use_repeated_measure(&mut self, what: Measure, to: f32, cx: &mut Context<Self>) {
        if what != Measure::Header {
            return self.use_mark_measure(what, to, cx);
        }
        self.markup.options.header = to;
        if let Some(lines) = self.lines_mut() {
            lines.now.size = to;
        }
        self.repeated_changed(Did::Look { held: false }, cx);
    }

    pub(super) fn repeated_differs(&self) -> bool {
        self.repeated.as_ref().is_some_and(|r| r.form.differs())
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
        if matches!(repeated.form, Form::Mark(_)) && !repeated.form.differs() {
            // What another program put there is shown until there is something else.
            return self.abandon(cx);
        }
        let pages: Vec<usize> = visible.filter(|p| !repeated.shown.contains(p)).collect();
        if pages.is_empty() {
            return;
        }
        let anew = repeated.shown.is_empty();
        repeated.shown.extend(&pages);
        let Some(document) = (if anew { self.repeated_base() } else { self.document.clone() }) else { return };
        match self.with_repeated(&document, Some(&pages)) {
            Ok(new) => self.preview(new, "", cx),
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
        repeated.form.go_to(state.form.clone(), cx);
        let range = written_pages(repeated.form.pages().as_deref().unwrap_or_default());
        repeated.range.update(cx, |f, cx| f.set_text(range, cx));
        repeated.known = state;
        self.show_again(cx);
        true
    }

    fn repeated_event(&mut self, from: &Entity<Field>, event: &FieldEvent, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.sizes.len();
        let Some(repeated) = &mut self.repeated else { return };
        let on_page = matches!(repeated.form, Form::Lines(_));
        let slot = match &repeated.form {
            Form::Lines(lines) => lines.fields.iter().position(|f| f == from),
            Form::Mark(mark) => (mark.text == *from).then_some(0),
        };
        match event {
            FieldEvent::Changed => {
                let text = from.read(cx).text().to_string();
                let did = match (slot, &mut repeated.form) {
                    (Some(slot), Form::Lines(lines)) => lines.typed(slot, cx),
                    (Some(_), Form::Mark(mark)) => mark.typed(cx),
                    (None, form) => {
                        repeated.problem = match form {
                            _ if *from == repeated.range => read_pages(&text, count).map_or(Some("Enter pages such as 2-10"), |pages| {
                                *form.pages_mut() = Some(pages);
                                None
                            }),
                            Form::Lines(lines) => lines.entered(from, &text),
                            Form::Mark(_) => None,
                        };
                        Did::Look { held: true }
                    }
                };
                if slot.is_none() && repeated.problem.is_some() {
                    return cx.notify();
                }
                self.repeated_changed(did, cx);
            }
            FieldEvent::Enter { .. } if slot.is_some() && (on_page || self.markup.list.is_none()) => {
                self.leave_repeated(window, cx);
            }
            FieldEvent::Escape if slot.is_some() => {
                self.leave_markup(window, cx);
                self.refocus(window, cx);
            }
            FieldEvent::Enter { .. } | FieldEvent::Escape => {
                self.markup.list = None;
                self.refocus(window, cx);
                cx.notify();
            }
            FieldEvent::Tab { back } => {
                let step = |at: usize, count: usize| (at + if *back { count - 1 } else { 1 }) % count;
                match (slot, &repeated.form) {
                    (Some(slot), Form::Lines(lines)) => {
                        let (page, next) = (lines.page, step(slot, lines.fields.len()));
                        self.type_line(page, next, window, cx);
                    }
                    (Some(_), Form::Mark(_)) => {}
                    (None, _) => {
                        let entries = repeated.entries();
                        let at = entries.iter().position(|f| f == from).unwrap_or(0);
                        entries[step(at, entries.len())].update(cx, |f, cx| f.take_focus(window, cx));
                    }
                }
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
        *repeated.form.pages_mut() = match which {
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
        let on_page = self.lines_now().is_some();
        let hint = if open { "" } else if on_page { "Pages, margin and numbers" } else { "Pages" };
        let button = icon_button_for("settings", "repeated-more", hint.into(), if open { Look::On } else { Look::Normal }, t);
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
            let remove = text_button("repeated-remove", if on_page { "Remove header and footer" } else { "Remove watermark" }, false, t);
            let remove = remove.text_center().on_click(cx.listener(|this, _, window, cx| this.remove_repeated(window, cx)));
            let panel = panel
                .child(self.pages_rows(repeated, t, cx))
                .children(self.lines_now().map(|l| self.line_rows(l, t, cx)).into_iter().flatten())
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
        let mark = self.mark_now().map(Mark::by_picture);
        let first = if mark.is_some() { self.mark_groups(opens, t, cx) } else { self.line_groups(opens, t, cx) };
        // A picture has colours of its own.
        let colors = (mark != Some(true)).then(|| {
            let now = self.color_now(false);
            self.colors(markup::STRONG, now, false, opens, t, cx).into_any_element()
        });
        let sizes = if mark.is_some() { self.mark_sizes(opens, room, t, cx) } else { self.size_control(Measure::Header, false, (opens, room), t, cx) };
        let second = colors.into_iter().chain([sizes.into_any_element(), self.pages_list(opens, t, cx).into_any_element()]);
        [first, second.collect()]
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
