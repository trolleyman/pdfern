//! What people wrote about the document: the list in the sidebar, answers, and whether comments are done.
use super::certificate::{MONTHS, calendar, now};
use super::*;
use crate::author;
use pdfrond::{Annotation, Byline, Comment, Figure, Kind, Mark, Status};
use std::collections::BTreeSet;
use std::time::Duration;

/// With less room, three names do not fit there.
/// The most characters shown of the text that something marks.
const QUOTE: usize = 300;
/// How high a comment in the list is, about, until it was drawn once.
const USUAL: f32 = 84.0;
/// Up to so many changed pages are read at once.
const FEW: usize = 20;

/// What the sidebar shows.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Side {
    Pages,
    Bookmarks,
    Comments,
    Attachments,
    Layers,
}

/// A comment, and the text on the page that it is about.
#[derive(PartialEq)]
pub(super) struct Entry {
    comment: Comment,
    quote: String,
}

#[derive(Clone, PartialEq)]
enum Row {
    Page(usize),
    Comment(usize, Arc<Entry>),
}

pub(super) struct Comments {
    /// Those of each page that has any.
    known: BTreeMap<usize, Vec<Arc<Entry>>>,
    /// The pages that are still to be read.
    todo: BTreeSet<usize>,
    running: Option<Task<()>>,
    /// Some were seen, but not read yet.
    expected: bool,
    rows: Vec<Row>,
    list: ListState,
    /// How wide the list was when it was last told how high its rows are, about.
    guessed: Pixels,
    /// The width of the sidebar in the last frame, if it showed the list.
    wide: Option<f32>,
    open_only: bool,
    /// What was chosen in the last frame.
    chosen: Option<(usize, usize)>,
    /// For an answer.
    field: Entity<Field>,
    /// Whether the field had the focus in the last frame.
    focused: bool,
    /// While a comment is open: the answer that is being changed, or an inner `None` for a new one.
    answering: Option<Option<usize>>,
    /// For the name in the settings.
    name: Entity<Field>,
}

/// An answer that was being typed when the document was saved.
pub(super) struct Paused {
    id: Option<usize>,
    text: String,
    selection: Range<usize>,
}

fn shorter(words: String) -> String {
    match words.char_indices().nth(QUOTE) {
        Some((end, _)) => format!("{}...", words[..end].trim_end()),
        None => words,
    }
}

/// Reads the comments of a page. What is known of it already saves reading its text again.
fn read(document: &Document, page: usize, old: &[Arc<Entry>]) -> Vec<Arc<Entry>> {
    let mut text: Option<PageText> = None;
    let entry = |comment: Comment| {
        let same = old.iter().find(|e| !comment.parts.is_empty() && e.comment.parts == comment.parts);
        let quote = match same {
            // What a text box says is on the page too.
            _ if comment.kind == Kind::Text => shorter(comment.text.split_whitespace().collect::<Vec<_>>().join(" ")),
            _ if comment.parts.is_empty() => String::new(),
            Some(old) => old.quote.clone(),
            None => shorter(text.get_or_insert_with(|| document.page_text(page)).under(&comment.parts)),
        };
        Arc::new(Entry { comment, quote })
    };
    document.comments(page).into_iter().map(entry).collect()
}

/// A time as people say it, seen from another one. Both are in seconds, as the clocks here show them.
fn friendly(time: i64, now: i64) -> String {
    let (Ok(at), Ok(today)) = (u64::try_from(time), u64::try_from(now)) else { return String::new() };
    let ([year, month, day, hour, minute, _], [this_year, ..]) = (calendar(at), calendar(today));
    let month = MONTHS.get(month as usize - 1).copied().unwrap_or_default();
    match (today / 86400).checked_sub(at / 86400) {
        Some(0) => format!("{hour:02}:{minute:02}"),
        Some(1) => "Yesterday".into(),
        _ if year == this_year => format!("{day} {}", &month[..3]),
        _ => format!("{day} {} {year}", &month[..3]),
    }
}

fn when(time: i64) -> String {
    let today = now() as i64;
    friendly(time + author::ahead(time), today + author::ahead(today))
}

/// The time as a file has it.
fn stamp(time: i64, ahead: i64) -> String {
    let [y, m, d, hour, minute, second] = calendar((time + ahead).max(0) as u64);
    let zone = ahead.abs() / 60;
    let sign = if ahead < 0 { '-' } else { '+' };
    format!("D:{y:04}{m:02}{d:02}{hour:02}{minute:02}{second:02}{sign}{:02}'{:02}'", zone / 60, zone % 60)
}

/// Today as people write it, and the time now as a file has it.
pub(super) fn today() -> (String, String) {
    let time = now() as i64;
    let ahead = author::ahead(time);
    let [year, month, day, ..] = calendar((time + ahead).max(0) as u64);
    let month = MONTHS.get(month as usize - 1).copied().unwrap_or_default();
    (format!("{day} {month} {year}"), stamp(time, ahead))
}

/// The date and the time now, as people write them.
pub(super) fn date_and_time() -> (String, String) {
    let time = now() as i64;
    let [_, _, _, hour, minute, _] = calendar((time + author::ahead(time)).max(0) as u64);
    (today().0, format!("{hour:02}:{minute:02}"))
}

/// The name that goes with what the user writes.
pub(super) fn own_name(cx: &App) -> String {
    let chosen = Settings::of(cx).author.trim();
    if chosen.is_empty() { author::system_name() } else { chosen.to_string() }
}

/// Signs what is written now.
fn signed<T>(cx: &App, write: impl FnOnce(Byline) -> T) -> T {
    let time = now() as i64;
    write(Byline { author: &own_name(cx), date: &stamp(time, author::ahead(time)) })
}

fn icon_of(kind: Kind) -> &'static str {
    match kind {
        Kind::Mark(Mark::Highlight) => "highlight",
        Kind::Mark(Mark::Underline) => "underline",
        Kind::Mark(Mark::StrikeOut) => "strike",
        Kind::Text => "text",
        Kind::Drawing => "pen",
        Kind::Picture => "picture",
        Kind::Figure(Figure::Box) => "box",
        Kind::Figure(Figure::Oval) => "oval",
        Kind::Figure(Figure::Triangle) => "triangle",
        Kind::Figure(Figure::Line) => "line",
        Kind::Figure(Figure::Arrow) => "arrow",
        Kind::Comment | Kind::Other => "comment",
    }
}

/// Whether there is something to answer to, or to be done with.
fn has_words(c: &Comment) -> bool {
    !c.text.trim().is_empty() || !c.answers.is_empty()
}

/// Who wrote something, and when.
fn who(author: &str, date: Option<i64>, t: Theme) -> Div {
    let date = date.map(when).filter(|d| !d.is_empty());
    let named = !author.trim().is_empty();
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .items_baseline()
        .gap(px(6.0))
        .text_size(px(12.0))
        .when(named, |d| d.child(div().min_w_0().truncate().font_weight(FontWeight::MEDIUM).child(author.trim().replace('\n', " "))))
        .children(date.map(|date| div().flex_none().text_color(t.faint).child(date)))
}

fn outcome_word(c: &Comment) -> Option<&'static str> {
    match c.state.as_ref()?.status {
        Status::Accepted => Some("Accepted"),
        Status::Rejected => Some("Rejected"),
        Status::Cancelled => Some("Cancelled"),
        Status::Completed | Status::Marked => Some("Done"),
        Status::Open | Status::Unmarked => None,
    }
}

/// What became of a comment, if anybody said so.
fn outcome(c: &Comment, t: Theme) -> Option<Div> {
    let (state, word) = (c.state.as_ref()?, outcome_word(c)?);
    let date = state.date.map(when).filter(|d| !d.is_empty());
    let by = (!state.author.trim().is_empty()).then(|| format!(" by {}", state.author.trim()));
    let text = format!("{word}{}{}", by.unwrap_or_default(), date.map(|d| format!(", {d}")).unwrap_or_default());
    Some(div().text_size(px(12.0)).text_color(t.faint).truncate().child(text))
}

/// A small button with an icon.
pub(super) fn small(id: impl Into<ElementId>, icon: &'static str, name: &'static str, on: bool, t: Theme) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .size(px(22.0))
        .rounded(px(5.0))
        .flex()
        .items_center()
        .justify_center()
        .hover(|s| s.bg(t.hover))
        .active(|s| s.bg(t.pressed))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .when(!name.is_empty(), |d| d.tooltip(tip(name.into())))
        .child(svg().path(icon).size(px(16.0)).text_color(if on { t.accent } else { t.faint }))
}

impl Comments {
    pub(super) fn new(cx: &mut Context<Viewer>) -> Comments {
        let field = cx.new(|cx| {
            let mut field = Field::new("Reply", cx);
            field.multiline = true;
            field
        });
        let name = cx.new(|cx| {
            let mut field = Field::new("Shown on your comments", cx);
            let system = author::system_name();
            if !system.is_empty() {
                field.set_placeholder(system);
            }
            field
        });
        Comments {
            known: BTreeMap::new(),
            todo: BTreeSet::new(),
            running: None,
            expected: false,
            rows: vec![],
            list: ListState::new(0, ListAlignment::Top, px(200.0)),
            guessed: px(0.0),
            wide: None,
            open_only: false,
            chosen: None,
            field,
            focused: false,
            answering: None,
            name,
        }
    }

    pub(super) fn fields(&self) -> [&Entity<Field>; 2] {
        [&self.field, &self.name]
    }

    pub(super) fn name_field(&self) -> &Entity<Field> {
        &self.name
    }

    pub(super) fn scrolled(&self) -> Scrolled {
        Scrolled::List(self.list.clone())
    }

    /// Follows pages to their new places.
    pub(super) fn renumber(&mut self, to: &HashMap<usize, usize>) {
        self.known = std::mem::take(&mut self.known).into_iter().filter_map(|(p, c)| Some((*to.get(&p)?, c))).collect();
        self.todo = self.todo.iter().filter_map(|p| to.get(p).copied()).collect();
        self.arrange();
    }

    fn store(&mut self, page: usize, found: Vec<Arc<Entry>>) {
        self.todo.remove(&page);
        if found.is_empty() { self.known.remove(&page) } else { self.known.insert(page, found) };
    }

    /// Works out the rows of the list, and tells it which are new.
    fn arrange(&mut self) {
        let mut rows = vec![];
        for (page, entries) in &self.known {
            // What only marks something says nothing.
            let shown = entries.iter().filter(|e| has_words(&e.comment) && (!self.open_only || !e.comment.is_done()));
            let shown: Vec<Row> = shown.map(|e| Row::Comment(*page, e.clone())).collect();
            if !shown.is_empty() {
                rows.push(Row::Page(*page));
                rows.extend(shown);
            }
        }
        let start = self.rows.iter().zip(&rows).take_while(|(a, b)| a == b).count();
        let most = self.rows.len().min(rows.len()) - start;
        let end = self.rows.iter().rev().zip(rows.iter().rev()).take(most).take_while(|(a, b)| a == b).count();
        let (old, new) = (start..self.rows.len() - end, rows.len() - end - start);
        if !old.is_empty() || new > 0 {
            self.list.splice(old, new);
            self.guess();
        }
        self.rows = rows;
    }

    /// The scroll bar needs to know how much there is before all of it was drawn.
    fn guess(&self) {
        let _ = self.list.clone().with_uniform_item_height(px(USUAL));
    }

    fn counts(&self) -> (usize, usize) {
        let all = self.known.values().flatten().filter(|e| has_words(&e.comment));
        (all.clone().count(), all.filter(|e| !e.comment.is_done()).count())
    }
}

/// How far a list of the sidebar is scrolled, whichever kind it is.
pub(super) enum Scrolled {
    Handle(ScrollHandle),
    List(ListState),
}

impl Scrolled {
    pub(super) fn bounds(&self) -> Bounds<Pixels> {
        match self {
            Scrolled::Handle(h) => h.bounds(),
            Scrolled::List(l) => l.viewport_bounds(),
        }
    }

    pub(super) fn max_offset(&self) -> Point<Pixels> {
        match self {
            Scrolled::Handle(h) => h.max_offset(),
            Scrolled::List(l) => l.max_offset_for_scrollbar(),
        }
    }

    pub(super) fn offset(&self) -> Point<Pixels> {
        match self {
            Scrolled::Handle(h) => h.offset(),
            Scrolled::List(l) => l.scroll_px_offset_for_scrollbar(),
        }
    }

    pub(super) fn set_offset(&self, to: Point<Pixels>) {
        match self {
            Scrolled::Handle(h) => h.set_offset(to),
            Scrolled::List(l) => l.set_offset_from_scrollbar(to),
        }
    }
}

/// The tabs of the sidebar in their order: the icon, about how wide the name is, and the name.
const SIDES: [(Side, &str, f32, &str); 5] = [
    (Side::Pages, "page", 37.0, "Pages"),
    (Side::Bookmarks, "bookmark", 66.0, "Bookmarks"),
    (Side::Comments, "comment", 66.0, "Comments"),
    (Side::Attachments, "attachment", 75.0, "Attachments"),
    (Side::Layers, "layers", 42.0, "Layers"),
];

/// Which tabs a sidebar has room for, and whether the open one has its name too. First the name goes, and then the last ones that are not open.
fn tabs_in(width: f32, open: usize) -> (Vec<usize>, bool) {
    /// A tab with only an icon and the gap after it, what a name needs beside that, and the button for the others.
    const TAB: f32 = 33.0;
    const NAME: f32 = 9.0;
    const MORE: f32 = 27.0;
    let room = width - 12.0;
    let all = TAB * SIDES.len() as f32;
    if all <= room {
        return ((0..SIDES.len()).collect(), all + NAME + SIDES[open].2 <= room);
    }
    let count = (((room - MORE) / TAB) as usize).max(1);
    let shown = if open < count { (0..count).collect() } else { (0..count - 1).chain([open]).collect() };
    (shown, false)
}

impl Viewer {
    // Reading them

    /// Starts over with a document that was just opened.
    pub(super) fn reset_comments(&mut self, cx: &mut Context<Self>) {
        let c = &mut self.comments;
        (c.known, c.running, c.answering, c.open_only) = (BTreeMap::new(), None, None, false);
        c.todo = (0..self.sizes.len()).collect();
        c.arrange();
        // Whether there are any is known at once unless the document is long, so that nothing moves once it shows.
        let since = Instant::now();
        let document = self.document.clone();
        let mut pages = (0..self.sizes.len()).take_while(|_| since.elapsed() < Duration::from_millis(8));
        c.expected = document.is_some_and(|d| pages.any(|p| !d.comments(p).is_empty()));
        if self.side == Side::Comments && !c.expected {
            self.side = Side::Pages;
        }
        self.read_comments(cx);
    }

    /// Reads those of all pages that are left, a few at a time so that the window goes on working.
    fn read_comments(&mut self, cx: &mut Context<Self>) {
        if self.comments.running.is_some() || self.comments.todo.is_empty() {
            return;
        }
        let most = Duration::from_millis(if cfg!(target_family = "wasm") { 6 } else { 40 });
        self.comments.running = Some(cx.spawn(async move |this, cx| {
            loop {
                let next = this.update(cx, |this, _| {
                    let c = &this.comments;
                    let pages: Vec<(usize, Vec<Arc<Entry>>)> = c.todo.iter().take(500).map(|p| (*p, c.known.get(p).cloned().unwrap_or_default())).collect();
                    Some((this.document.clone()?, pages)).filter(|n| !n.1.is_empty())
                });
                let Ok(Some((document, pages))) = next else { break };
                let shown = document.clone();
                let work = async move {
                    let since = Instant::now();
                    let mut found = vec![];
                    for (page, old) in pages {
                        found.push((page, read(&document, page, &old)));
                        if since.elapsed() > most {
                            break;
                        }
                    }
                    found
                };
                let found = cx.background_executor().spawn(work).await;
                let updated = this.update(cx, |this, cx| {
                    // Otherwise they are read again, as they are now.
                    if this.document.as_ref().is_some_and(|d| Arc::ptr_eq(d, &shown)) {
                        let new = found.iter().any(|(page, found)| !found.is_empty() || this.comments.known.contains_key(page));
                        found.into_iter().for_each(|(page, found)| this.comments.store(page, found));
                        if new {
                            this.comments.arrange();
                            cx.notify();
                        }
                    }
                });
                if updated.is_err() {
                    return;
                }
                if cfg!(target_family = "wasm") {
                    // Lets the browser draw.
                    cx.background_executor().timer(Duration::from_millis(1)).await;
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.comments.running = None;
                this.comments.expected = false;
                cx.notify();
            });
        }));
    }

    /// Reads those of pages that changed.
    pub(super) fn comments_changed(&mut self, pages: &[usize], cx: &mut Context<Self>) {
        let Some(document) = self.document.clone() else { return };
        if pages.len() > FEW {
            self.comments.todo.extend(pages);
            return self.read_comments(cx);
        }
        for page in pages.iter().copied() {
            let old = self.comments.known.get(&page).cloned().unwrap_or_default();
            self.comments.store(page, read(&document, page, &old));
        }
        self.comments.arrange();
    }

    fn comment_of(&mut self, page: usize, id: usize) -> Option<Arc<Entry>> {
        if self.comments.todo.contains(&page) {
            let found = read(self.document.as_ref()?, page, &[]);
            self.comments.store(page, found);
            self.comments.arrange();
        }
        self.comments.known.get(&page)?.iter().find(|e| e.comment.id == id).cloned()
    }

    // Writing

    /// Puts a name and the time on what was just added, or on words that changed.
    pub(super) fn sign_comment(&self, new: Document, page: usize, id: usize, is_new: bool, cx: &App) -> Result<Document, pdfrond::Error> {
        signed(cx, |by| new.sign_annotation(page, id, by, is_new))
    }

    /// Gets ready for an answer to the comment that was just opened.
    pub(super) fn open_answer(&mut self, cx: &mut Context<Self>) {
        self.comments.answering = Some(None);
        self.comments.field.update(cx, |f, cx| f.set_text("", cx));
    }

    pub(super) fn drop_answer(&mut self) {
        self.comments.answering = None;
    }

    pub(super) fn is_answering(&self, cx: &App) -> bool {
        let text = self.comments.field.read(cx).text().trim();
        match self.comments.answering {
            None => false,
            Some(None) => !text.is_empty(),
            Some(Some(id)) => {
                let entries = self.markup.chosen_place().and_then(|(page, _)| self.comments.known.get(&page));
                let mut answers = entries.into_iter().flatten().flat_map(|e| &e.comment.answers);
                !text.is_empty() && answers.any(|a| a.id == id && a.text.trim() != text)
            }
        }
    }

    /// Writes the answer that is being typed, and returns its number.
    pub(super) fn finish_answer(&mut self, cx: &mut Context<Self>) -> Option<usize> {
        let id = self.comments.answering.take()?;
        let text = self.comments.field.read(cx).text().trim().to_string();
        let (page, comment) = self.markup.chosen_place()?;
        self.comments.field.update(cx, |f, cx| f.set_text("", cx));
        let entry = self.comment_of(page, comment)?;
        let old = id.and_then(|id| entry.comment.answers.iter().find(|a| a.id == id));
        if text.is_empty() || old.is_some_and(|a| a.text.trim() == text) {
            return old.map(|a| a.id);
        }
        let document = self.document.clone()?;
        let new = signed(cx, |by| match old {
            Some(old) => document.change_answer(page, old.id, &text, by).map(|d| (d, old.id)),
            None => document.answer(page, comment, &text, by),
        });
        match new {
            Ok((new, id)) => {
                self.edit(new, if old.is_some() { "edit reply" } else { "add reply" }, cx);
                Some(id)
            }
            Err(e) => {
                self.say(format!("Could not write the answer: {}", e.0), cx);
                None
            }
        }
    }

    /// Writes it, and remembers how to go on.
    pub(super) fn pause_answer(&mut self, cx: &mut Context<Self>) -> Option<Paused> {
        let field = self.comments.field.read(cx);
        let (text, selection) = (field.text().to_string(), field.selection());
        self.comments.answering?;
        let used = self.comments.focused || !text.trim().is_empty();
        let id = self.finish_answer(cx);
        used.then_some(Paused { id, text, selection })
    }

    pub(super) fn resume_answer(&mut self, paused: Option<Paused>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Paused { id, text, selection }) = paused else { return };
        self.comments.answering = Some(id);
        self.comments.field.update(cx, |f, cx| {
            f.take_focus(window, cx);
            f.set_text(text, cx);
            f.select(selection, cx);
        });
    }

    pub(super) fn answer_event(&mut self, _: &Entity<Field>, event: &FieldEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            FieldEvent::Changed => cx.notify(),
            FieldEvent::Tab { .. } => {}
            FieldEvent::Enter { .. } => self.send_answer(window, cx),
            FieldEvent::Escape => {
                self.finish_editing(cx);
                self.markup.take_chosen();
                self.focus.focus(window, cx);
                cx.notify();
            }
        }
    }

    /// Writes the answer and goes on with an empty field.
    fn send_answer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_answer(cx);
        self.open_answer(cx);
        self.comments.field.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn change_own_answer(&mut self, id: usize, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_answer(cx);
        self.comments.answering = Some(Some(id));
        self.comments.field.update(cx, |f, cx| {
            f.take_focus(window, cx);
            f.set_text(text, cx);
        });
        cx.notify();
    }

    fn delete_answer(&mut self, page: usize, id: usize, window: &mut Window, cx: &mut Context<Self>) {
        // What is typed for another one is written first, which changes no numbers.
        self.finish_answer(cx);
        self.open_answer(cx);
        self.focus.focus(window, cx);
        let (Some(document), Some((_, comment))) = (self.document.clone(), self.markup.chosen_place()) else { return };
        match document.remove_answer(page, id, comment) {
            Ok((new, now)) => {
                self.edit(new, "delete reply", cx);
                self.markup.follow_comment(page, now);
            }
            Err(e) => self.say(format!("Could not delete the answer: {}", e.0), cx),
        }
    }

    /// Says that a comment is done, or takes that back.
    fn toggle_done(&mut self, page: usize, entry: &Entry, cx: &mut Context<Self>) {
        let Some(document) = self.document.clone() else { return };
        let (id, done) = (entry.comment.id, !entry.comment.is_done());
        match signed(cx, |by| document.set_done(page, id, done, by)) {
            Ok(new) => self.edit(new, if done { "resolve comment" } else { "reopen comment" }, cx),
            Err(e) => self.say(format!("Could not change the comment: {}", e.0), cx),
        }
    }

    pub(super) fn name_event(&mut self, field: &Entity<Field>, event: &FieldEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            FieldEvent::Changed => {
                let name = field.read(cx).text().trim().to_string();
                if let Err(e) = Settings::change(cx, |s| s.author = name) {
                    self.say(e, cx);
                }
            }
            FieldEvent::Tab { .. } => {}
            FieldEvent::Enter { .. } | FieldEvent::Escape => self.toggle_settings(window, cx),
        }
    }

    // The list

    /// Before each frame. Scrolls to what was chosen on the page.
    pub(super) fn follow_comments(&mut self, window: &Window, cx: &App) {
        self.comments.focused = self.comments.field.read(cx).is_focused(window);
        // The list forgets all heights when it is drawn with another width.
        let wide = self.comments.list.viewport_bounds().size.width;
        if wide != std::mem::replace(&mut self.comments.guessed, wide) {
            self.comments.guess();
        }
        let shown = (self.side == Side::Comments && self.shows_sidebar()).then(|| self.sidebar_shown_width());
        if shown != std::mem::replace(&mut self.comments.wide, shown) {
            window.request_animation_frame();
        }
        let now = self.markup.chosen_place();
        if now != std::mem::replace(&mut self.comments.chosen, now)
            && let Some((page, id)) = now
            && let Some(row) = self.comments.rows.iter().position(|r| matches!(r, Row::Comment(p, e) if (*p, e.comment.id) == (page, id)))
        {
            let list = &self.comments.list;
            let (view, at) = (list.viewport_bounds(), list.bounds_for_item(row));
            // The start of one that is higher than the list is enough.
            if !at.is_some_and(|b| b.top() >= view.top() && b.bottom().min(b.top() + view.size.height * 0.5) <= view.bottom()) {
                // Below the number of its page, if that is there.
                let first = if matches!(self.comments.rows[row.saturating_sub(1)], Row::Page(_)) { row - 1 } else { row };
                list.scroll_to(ListOffset { item_ix: first, offset_in_item: px(0.0) });
            }
        }
    }

    /// Goes to a comment and chooses it.
    fn go_to_comment(&mut self, page: usize, id: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        self.finish_markup(cx);
        self.markup.tool = None;
        self.arrange.leave();
        self.selection = None;
        self.picked.active = false;
        let Some(a) = self.annotations(page).iter().find(|a| a.id == id).cloned() else { return };
        self.done_with_sidebar();
        let (from, to) = (self.on_view(page, (a.rect[0], a.rect[1])), self.on_view(page, (a.rect[2], a.rect[3])));
        let (dx, dy) = (
            if from.0 < 0.0 || to.0 > self.view.0 - SCROLLBAR { (from.0 + to.0 - self.view.0) / 2.0 } else { 0.0 },
            if from.1 < GAP || to.1 > self.view.1 - 80.0 { from.1 - self.view.1 / 3.0 } else { 0.0 },
        );
        if (dx, dy) != (0.0, 0.0) {
            self.jump(|this| this.scroll_by(dx, dy));
        }
        self.markup.choose((page, id));
        if a.kind != Kind::Text {
            self.start_comment(page, &a, window, cx);
            // To read it. A click is for typing.
            self.focus.focus(window, cx);
        }
        // It is in view already.
        self.comments.chosen = Some((page, id));
        cx.notify();
    }

    fn draw_comment(&self, page: usize, entry: &Arc<Entry>, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        let c = &entry.comment;
        let id = c.id;
        let chosen = self.markup.chosen_place() == Some((page, id));
        let done = c.is_done();
        let own = entry.clone();
        let toggle = has_words(c).then(|| {
            div().when(!done && !chosen, |d| d.invisible().group_hover("comment", |s| s.visible())).child(
                small("done", "check", if done { "Reopen" } else { "Resolve" }, done, t).on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.finish_answer(cx);
                    this.open_answer(cx);
                    this.toggle_done(page, &own, cx);
                })),
            )
        });
        let head = div()
            .h(px(22.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .when(self.sidebar_shown_width() >= 170.0, |d| d.child(svg().path(icon_of(c.kind)).size(px(16.0)).flex_none().text_color(t.faint)))
            .child(who(&c.author, c.date, t))
            .children(toggle);
        let words = |text: &str| div().text_ellipsis().line_clamp(8).child(text.trim().to_string());
        let quote = (!entry.quote.is_empty()).then(|| {
            div().pl(px(8.0)).border_l_2().border_color(markup::color(c.color)).text_color(t.faint).text_ellipsis().line_clamp(3).child(entry.quote.clone())
        });
        let answers = c.answers.iter().map(|a| {
            div().pl(px(10.0)).border_l_1().border_color(t.line).child(who(&a.author, a.date, t)).child(words(&a.text))
        });
        let row = div()
            .id("comment-row")
            .group("comment")
            .mx(px(6.0))
            .mb(px(2.0))
            .px(px(8.0))
            .pt(px(4.0))
            .pb(px(7.0))
            .rounded(px(6.0))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .map(|d| if chosen { d.bg(t.pressed) } else { d.hover(|s| s.bg(t.hover)) })
            .on_click(cx.listener(move |this, _, window, cx| this.go_to_comment(page, id, window, cx)))
            .child(head)
            .children(quote)
            .when(!c.text.trim().is_empty() && c.kind != Kind::Text, |d| d.child(words(&c.text)))
            .children(answers)
            .children(outcome(c, t));
        // With an id of its own, as all of them have the same buttons.
        div().id(ElementId::NamedInteger("comment-on".into(), (page as u64) << 32 | id as u64)).w_full().pr(px(SCROLLBAR - 6.0)).child(row).into_any_element()
    }

    fn draw_row(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = Theme::of(window, cx);
        match self.comments.rows.get(i).cloned() {
            Some(Row::Page(page)) => {
                let name = format!("Page {}", page + 1);
                div().px(px(14.0)).pt(px(if i == 0 { 8.0 } else { 12.0 })).pb(px(4.0)).text_size(px(12.0)).text_color(t.faint).child(name).into_any_element()
            }
            Some(Row::Comment(page, entry)) => self.draw_comment(page, &entry, t, cx),
            None => div().into_any_element(),
        }
    }

    pub(super) fn draw_comments(&mut self, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        if self.comments.rows.is_empty() {
            let text = if self.comments.counts().0 == 0 { "No comments" } else { "All resolved" };
            let text = if self.comments.running.is_some() { "" } else { text };
            return div().p(px(14.0)).text_color(t.faint).child(text).into_any_element();
        }
        let draw = cx.processor(|this: &mut Self, i: usize, window, cx| this.draw_row(i, window, cx));
        list(self.comments.list.clone(), draw).size_full().into_any_element()
    }

    /// Below the list, as high as what is below the thumbnails: how many there are, and which show.
    pub(super) fn draw_comment_filter(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        let (all, open) = self.comments.counts();
        let only = self.comments.open_only;
        let choice = |id: &'static str, text: String, on: bool| {
            div()
                .id(id)
                .px(px(8.0))
                .rounded(px(5.0))
                .map(|d| if on { d.bg(t.pressed) } else { d.text_color(t.faint).hover(|s| s.bg(t.hover)) })
                .child(text)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.comments.open_only = id == "open-comments";
                    this.comments.arrange();
                    cx.notify();
                }))
        };
        let row = div().flex_none().h(px(30.0)).px(px(8.0)).gap(px(4.0)).flex().items_center().border_t_1().border_color(t.line).text_size(px(12.0));
        if open == all && !only {
            let name = if all == 1 { "comment" } else { "comments" };
            return row.px(px(14.0)).text_color(t.faint).child(format!("{all} {name}"));
        }
        row.child(choice("all-comments", format!("All {all}"), !only)).child(choice("open-comments", format!("Open {open}"), only))
    }

    /// What the sidebar can show, as tabs that belong to what is below them. What there is no room for is in a list.
    pub(super) fn draw_tabs(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        let side = self.side;
        let (shown, with_name) = tabs_in(self.sidebar_shown_width(), SIDES.iter().position(|s| s.0 == side).unwrap_or(0));
        let (tabs, rest): (Vec<_>, Vec<_>) = SIDES.into_iter().enumerate().partition(|(i, _)| shown.contains(i));
        let tab = |to: Side, icon: &'static str, name: &'static str| {
            let on = side == to;
            div()
                .id(name)
                .h(px(29.0))
                // The icon is as far from the left with and without the name, so that it stays where it is.
                .pl(px(6.0))
                .pr(px(9.0))
                .flex()
                .items_center()
                .rounded_t(px(7.0))
                .border_t_1()
                .border_l_1()
                .border_r_1()
                .map(|d| if on { d.bg(t.panel).border_color(t.line) } else { d.bg(t.panel.opacity(0.35)).border_color(t.line.opacity(0.6)).text_color(t.faint).hover(|s| s.bg(t.hover)) })
                .flex_none()
                .gap(px(5.0))
                .map(|d| {
                    d.child(svg().path(icon).size(px(17.0)).flex_none().text_color(if on { t.text } else { t.faint }))
                        .map(|d| if on && with_name { d.child(div().whitespace_nowrap().child(name)) } else { d.pr(px(6.0)).tooltip(tip(name.into())) })
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.side = to;
                    cx.notify();
                }))
        };
        let button = (!rest.is_empty()).then(|| {
            let button = small("more-sides", "more", if self.side_list { "" } else { "More" }, false, t)
                .size(px(25.0))
                .when(self.side_list, |d| d.bg(t.pressed))
                .on_hover(cx.listener(|this, over: &bool, _, _| this.over_side_list = *over))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.side_list = !this.side_list;
                    cx.notify();
                }));
            let list = self.side_list.then(|| {
                let rows = rest.into_iter().map(|(_, (to, icon, _, name))| {
                    let row = div().id(("side", to as usize)).h(px(28.0)).px_2().flex().items_center().gap_3().rounded(px(5.0)).hover(|s| s.bg(t.hover));
                    row.child(svg().path(icon).size(px(18.0)).flex_none().text_color(t.text)).child(div().whitespace_nowrap().child(name)).on_click(cx.listener(
                        move |this, _, _, cx| {
                            (this.side, this.side_list) = (to, false);
                            cx.notify();
                        },
                    ))
                });
                let panel = div().p(px(5.0)).min_w(px(150.0)).flex().flex_col().rounded(px(8.0)).bg(t.panel).border_1().border_color(t.line).shadow_lg().occlude();
                let panel = panel.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    // A click on the button closes it too, by itself.
                    if !this.over_side_list {
                        this.side_list = false;
                        cx.notify();
                    }
                }));
                let place = anchored().anchor(Anchor::TopLeft).snap_to_window_with_margin(px(8.0)).child(panel.children(rows));
                div().absolute().left_0().top(px(28.0)).child(deferred(place))
            });
            div().relative().flex_none().mb(px(2.0)).child(button).children(list)
        });
        div()
            .flex_none()
            .relative()
            .h(px(36.0))
            .px(px(6.0))
            .flex()
            .items_end()
            .gap(px(2.0))
            .bg(t.desk)
            // The one that is open covers it.
            .child(div().absolute().left_0().right_0().bottom_0().h(px(1.0)).bg(t.line))
            .children(tabs.into_iter().map(|(_, (to, icon, _, name))| tab(to, icon, name)))
            .child(div().flex_1())
            .children(button)
    }

    // Beside what is chosen

    /// Above a comment: who wrote it, and whether it is done.
    pub(super) fn comment_head(&mut self, page: usize, a: &Annotation, t: Theme, cx: &mut Context<Self>) -> Option<Div> {
        let entry = self.comment_of(page, a.id)?;
        let c = &entry.comment;
        if c.author.trim().is_empty() && c.date.is_none() && !has_words(c) {
            return None;
        }
        let done = c.is_done();
        let own = entry.clone();
        let toggle = has_words(c).then(|| {
            small("card-done", "check", if done { "Reopen" } else { "Resolve" }, done, t)
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_done(page, &own, cx)))
        });
        Some(div().h(px(22.0)).pl(px(2.0)).flex().items_center().gap(px(6.0)).child(who(&c.author, c.date, t)).children(toggle))
    }

    /// How much higher the panel of a comment is than one that says little, about.
    pub(super) fn more_height(&mut self, page: usize, id: usize) -> f32 {
        let Some(entry) = self.comment_of(page, id).filter(|e| has_words(&e.comment)) else { return 0.0 };
        let lines = |text: &str| text.lines().map(|l| 1 + l.chars().count() / 34).sum::<usize>() as f32;
        let text = (20.0 * lines(&entry.comment.text) + 10.0).clamp(68.0, 220.0) - 68.0;
        let answers = entry.comment.answers.iter().map(|a| 28.0 + 20.0 * lines(&a.text)).sum::<f32>();
        text + answers.min(self.most_answers()) + 64.0 + if outcome_word(&entry.comment).is_some() { 26.0 } else { 0.0 }
    }

    /// How high the answers can be before they scroll.
    fn most_answers(&self) -> f32 {
        (self.view.1 - 420.0).clamp(80.0, 240.0)
    }

    /// Below a comment: the answers, and a field for another one.
    pub(super) fn draw_answers(&mut self, page: usize, a: &Annotation, t: Theme, cx: &mut Context<Self>) -> Option<Div> {
        let entry = self.comment_of(page, a.id).filter(|e| has_words(&e.comment))?;
        let c = &entry.comment;
        let me = own_name(cx);
        let changing = self.comments.answering.flatten().filter(|id| c.answers.iter().any(|a| a.id == *id));
        let field = self.comments.field.clone();
        let boxed = |field: Entity<Field>| {
            let focus = field.focus_handle(cx);
            div()
                .id("answer-field")
                .flex_1()
                .min_w_0()
                .max_h(px(120.0))
                .overflow_y_scroll()
                .px_2()
                .py(px(3.0))
                .rounded(px(5.0))
                .bg(t.field)
                .border_1()
                .border_color(t.line)
                .cursor(CursorStyle::IBeam)
                .on_click(move |_, window, cx| {
                    if !focus.is_focused(window) {
                        focus.focus(window, cx);
                    }
                })
                .child(field)
        };
        let send = || {
            small("send-answer", "send", "Reply (Ctrl+Enter)", self.is_answering(cx), t)
                .size(px(28.0))
                .on_click(cx.listener(|this, _, window, cx| this.send_answer(window, cx)))
        };
        let answers: Vec<AnyElement> = c
            .answers
            .iter()
            .map(|a| {
                let (id, text) = (a.id, a.text.clone());
                let own = !a.fixed && a.author == me;
                let head = div().h(px(22.0)).flex().items_center().child(who(&a.author, a.date, t)).when(own && changing != Some(id), |d| {
                    d.child(small(("change-answer", id), "edit", "Edit", false, t).on_click(cx.listener(move |this, _, window, cx| {
                        this.change_own_answer(id, text.clone(), window, cx);
                    })))
                    .child(small(("delete-answer", id), "delete", "Delete", false, t).on_click(cx.listener(move |this, _, window, cx| {
                        this.delete_answer(page, id, window, cx);
                    })))
                });
                let body = if changing == Some(id) {
                    div().flex().items_end().gap(px(4.0)).child(boxed(field.clone())).child(send())
                } else {
                    div().child(a.text.trim().to_string())
                };
                div().pl(px(8.0)).border_l_1().border_color(t.line).child(head).child(body).into_any_element()
            })
            .collect();
        let list = (!answers.is_empty()).then(|| {
            div().id("answers").max_h(px(self.most_answers())).overflow_y_scroll().flex().flex_col().gap(px(6.0)).pt(px(2.0)).children(answers)
        });
        let new = changing.is_none().then(|| div().flex().items_end().gap(px(4.0)).child(boxed(field)).child(send()));
        Some(div().flex().flex_col().gap(px(6.0)).children(list).children(outcome(c, t)).children(new))
    }

    /// Whether the bar beside something has a button for its comment, and whether there is one.
    pub(super) fn comment_button(&mut self, page: usize, a: &Annotation) -> Option<bool> {
        let entry = self.comment_of(page, a.id);
        match a.kind {
            Kind::Drawing | Kind::Picture | Kind::Figure(_) => Some(entry.is_some()).filter(|has| *has || !a.fixed_text),
            // Its words are on the page, but there can be answers to them.
            Kind::Text => entry.map(|_| true),
            _ => None,
        }
    }

    /// The first line of a comment, below the bar.
    pub(super) fn comment_line(&mut self, page: usize, a: &Annotation, t: Theme, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let entry = self.comment_of(page, a.id)?;
        let c = &entry.comment;
        let (text, author) = match c.answers.last() {
            Some(last) if c.kind == Kind::Text || c.text.trim().is_empty() => (&last.text, &last.author),
            _ => (&c.text, &c.author),
        };
        let text = text.trim().lines().next().unwrap_or_default();
        let text = if author.trim().is_empty() { text.to_string() } else { format!("{}: {text}", author.trim()) };
        let own = a.clone();
        // It takes the width of the bar rather than making it wider.
        Some(
            div()
                .id("comment-line")
                .relative()
                .w_full()
                .h(px(24.0))
                .rounded(px(5.0))
                .hover(|s| s.bg(t.hover))
                .child(div().absolute().inset_0().px(px(6.0)).py(px(2.0)).truncate().child(text))
                .on_click(cx.listener(move |this, _, window, cx| this.open_comment(page, &own, window, cx))),
        )
    }

    /// Opens the comment of something that has a bar of its own.
    pub(super) fn open_comment(&mut self, page: usize, a: &Annotation, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_editing(cx);
        self.start_comment(page, a, window, cx);
        if a.kind != Kind::Text && !a.fixed_text && a.text.trim().is_empty() {
            self.markup.field().focus_handle(cx).focus(window, cx);
        }
    }

    /// In the settings.
    pub(super) fn show_name(&mut self, cx: &mut Context<Self>) {
        let name = Settings::of(cx).author.clone();
        self.comments.name.update(cx, |f, cx| f.set_text(name, cx));
    }
}

#[cfg(test)]
mod tests {
    use super::{friendly, stamp, tabs_in};

    #[test]
    fn tabs_go_with_the_room() {
        let all: Vec<usize> = (0..5).collect();
        // By default there is room for the longest name.
        assert!((0..5).all(|open| tabs_in(crate::settings::SIDEBAR_WIDTH, open) == (all.clone(), true)));
        assert_eq!(tabs_in(250.0, 0), (all.clone(), true));
        assert_eq!(tabs_in(250.0, 3), (all.clone(), false));
        assert_eq!(tabs_in(180.0, 0), (all, false));
        // The one that is open stays.
        assert_eq!(tabs_in(140.0, 0), (vec![0, 1, 2], false));
        assert_eq!(tabs_in(140.0, 4), (vec![0, 1, 4], false));
        assert_eq!(tabs_in(0.0, 4), (vec![4], false));
    }

    #[test]
    fn dates_as_people_say_them() {
        const DAY: i64 = 86400;
        // 29 December 2026, 14:05.
        let now = 1_798_545_600 + 2 * 3600 + 5 * 60;
        assert_eq!(friendly(now, now), "14:05");
        assert_eq!(friendly(now - 14 * 3600, now), "00:05");
        assert_eq!(friendly(now - 15 * 3600, now), "Yesterday");
        assert_eq!(friendly(now - 2 * DAY, now), "27 Dec");
        assert_eq!(friendly(now - 365 * DAY, now), "29 Dec 2025");
        // A clock that is ahead.
        assert_eq!(friendly(now + 3 * DAY, now), "1 Jan 2027");
        assert_eq!(friendly(-5, now), "");
    }

    #[test]
    fn writes_the_time_with_its_zone() {
        assert_eq!(stamp(1_798_545_600, 3600), "D:20261229130000+01'00'");
        assert_eq!(stamp(1_798_545_600, -(5 * 3600 + 1800)), "D:20261229063000-05'30'");
        for ahead in [0, 3600, -12600] {
            assert_eq!(pdfrond::read_date(&stamp(1_798_545_600, ahead)), Some(1_798_545_600));
        }
    }
}
