//! Changing the document: versions to go back to, saving, and asking before changes would be lost.
use super::*;

/// The versions of the document. The one shown is `Viewer::document`.
#[derive(Default)]
pub(super) struct Versions {
    undo: Vec<Arc<Document>>,
    redo: Vec<Arc<Document>>,
    /// The version before a change that is still going on, such as moving something.
    before: Option<Arc<Document>>,
    /// The folder, if known, of a picture that was opened as a document.
    pub(super) picture: Option<Option<PathBuf>>,
    /// The version that is in the file.
    saved: Option<Arc<Document>>,
    /// What the file looked like when it was last read or written here.
    stamp: Option<platform::Stamp>,
    saving: bool,
    /// What waits for the end of saving.
    waiting: Option<After>,
    /// Tells documents apart, as another can be opened while one is saved.
    file: Arc<()>,
    /// What waits for an answer about unsaved changes.
    pub(super) asking: Option<After>,
}

/// What to do once changes are saved or given up.
pub(super) enum After {
    Close,
    Open(Chosen),
    /// Shows a file that is already open.
    Show(Box<Opened>),
}

pub(super) struct Opened {
    pub(super) file: Chosen,
    pub(super) document: Document,
    pub(super) bookmarks: Vec<Bookmark>,
    /// Whether the file is a picture.
    pub(super) picture: bool,
    pub(super) signed: Vec<certificate::Signed>,
}

/// A file being opened.
pub(super) struct Opening {
    pub(super) file: Chosen,
    /// The version shown when its changes, if any, were given up for this file.
    pub(super) instead_of: Option<Arc<Document>>,
}

impl Versions {
    #[cfg(not(target_family = "wasm"))]
    pub(super) fn stamp(&self) -> Option<&platform::Stamp> {
        self.stamp.as_ref()
    }

    /// The document has changes that are not in its file, from before it was opened.
    #[cfg(not(target_family = "wasm"))]
    pub(super) fn mark_unsaved(&mut self) {
        self.saved = Document::blank(1.0, 1.0).ok().map(Arc::new);
    }

    /// Tells documents apart.
    pub(super) fn file(&self) -> Arc<()> {
        self.file.clone()
    }
}

/// Which pages look different from how they did in another version, or were not in it.
fn changed_pages(new: &Document, old: &Document) -> Vec<usize> {
    let came = new.pages_from(old);
    (0..came.len()).filter(|p| !came[*p].is_some_and(|was| new.same_page_at(*p, old, was))).collect()
}

impl Viewer {
    pub(super) fn is_modified(&self, cx: &App) -> bool {
        // What is still being typed or drawn would be lost as well.
        self.has_unfinished(cx) || match (self.versions.before.as_ref().or(self.document.as_ref()), &self.versions.saved) {
            (Some(shown), Some(saved)) => !Arc::ptr_eq(shown, saved),
            _ => false,
        }
    }

    /// Whether there is something to save: changes, or a picture that is not a PDF yet.
    pub(super) fn can_save(&self, cx: &App) -> bool {
        self.is_modified(cx) || self.versions.picture.is_some()
    }

    pub(super) fn can_undo(&self) -> bool {
        !self.versions.undo.is_empty()
    }

    pub(super) fn can_redo(&self) -> bool {
        !self.versions.redo.is_empty()
    }

    /// Starts over with a document that was just opened.
    pub(super) fn reset_versions(&mut self, stamp: Option<platform::Stamp>) {
        self.scans = None;
        self.versions = Versions { saved: self.document.clone(), stamp, ..Default::default() };
    }

    pub(super) fn edit(&mut self, new: Document, cx: &mut Context<Self>) {
        let before = self.versions.before.take();
        let old = self.show_version(new.into(), false, cx);
        self.versions.undo.extend(before.or(old));
        self.versions.redo.clear();
    }

    /// Shows a change that is still going on.
    pub(super) fn preview(&mut self, new: Document, cx: &mut Context<Self>) {
        let old = self.show_version(new.into(), true, cx);
        if self.versions.before.is_none() {
            self.versions.before = old;
        }
    }

    /// The same for one that changes the size of pages.
    pub(super) fn preview_sizes(&mut self, new: Document, cx: &mut Context<Self>) {
        let old = self.show_version(new.into(), false, cx);
        if self.versions.before.is_none() {
            self.versions.before = old;
        }
    }

    /// The version that a change still going on starts from.
    pub(super) fn base(&self) -> Option<Arc<Document>> {
        self.versions.before.clone().or_else(|| self.document.clone())
    }

    pub(super) fn is_changing(&self) -> bool {
        self.versions.before.is_some()
    }

    /// Keeps the change that was going on, as one step to undo.
    pub(super) fn settle(&mut self, cx: &mut Context<Self>) {
        // What a panel beside the pages shows only counts once it is applied.
        if self.leave_beside(cx) {
            return;
        }
        let (Some(before), Some(document)) = (self.versions.before.take(), self.document.clone()) else { return };
        let changed: Vec<usize> = (0..document.page_count()).filter(|p| !document.same_page(&before, *p)).collect();
        for page in changed.iter().copied() {
            self.stale_texts.insert(page);
            self.redraw_page(page);
        }
        if self.search.open {
            self.search_again(&changed, &document.clone(), cx);
        }
        self.comments_changed(&changed, cx);
        self.versions.undo.push(before);
        self.versions.redo.clear();
        cx.notify();
    }

    /// Looks once more for what is searched on pages that changed.
    fn search_again(&mut self, changed: &[usize], document: &Document, cx: &App) {
        let query = self.search_field.read(cx).text().to_string();
        for page in changed.iter().copied() {
            self.search.hits.remove(&page);
            self.search.places.remove(&page);
            let (hits, places) = find_on(&document.page_text(page), &query);
            if !hits.is_empty() {
                self.search.hits.insert(page, hits);
                self.search.places.insert(page, places);
            }
        }
        let hits = &self.search.hits;
        self.search.current = self.search.current.filter(|(p, i)| hits.get(p).is_some_and(|h| *i < h.len()));
    }

    /// Goes back to before the change that was going on.
    pub(super) fn abandon(&mut self, cx: &mut Context<Self>) {
        if let Some(before) = self.versions.before.take() {
            self.show_version(before, false, cx);
        }
    }

    pub(super) fn undo(&mut self, cx: &mut Context<Self>) {
        if self.signing.is_some() {
            return self.undo_stroke(cx);
        }
        if self.leave_beside(cx) {
            return;
        }
        self.finish_markup(cx);
        if let Some(version) = self.versions.undo.pop() {
            let old = self.go_to_version(version, cx);
            self.versions.redo.extend(old);
        }
    }

    pub(super) fn redo(&mut self, cx: &mut Context<Self>) {
        if self.signing.is_some() {
            return;
        }
        self.finish_markup(cx);
        if let Some(version) = self.versions.redo.pop() {
            let old = self.go_to_version(version, cx);
            self.versions.undo.extend(old);
        }
    }

    pub(super) fn rotate(&mut self, turns: i32, cx: &mut Context<Self>) {
        self.finish_markup(cx);
        let Some(document) = &self.document else { return };
        match document.rotate_page(self.current_page(), turns) {
            Ok(new) => self.edit(new, cx),
            Err(e) => self.say(format!("Could not rotate the page: {}", e.0), cx),
        }
    }

    /// Shows an older or newer version, and what is different in it.
    fn go_to_version(&mut self, new: Arc<Document>, cx: &mut Context<Self>) -> Option<Arc<Document>> {
        self.arrange_release();
        self.group.clear();
        self.forget_kept();
        let old = self.show_version(new.clone(), false, cx)?;
        let came = new.pages_from(&old);
        self.pick_returned((0..came.len()).filter(|p| came[*p].is_none()).collect());
        let mut changed = changed_pages(&new, &old).into_iter();
        let seen = self.visible();
        if let Some(first) = changed.next()
            && !seen.contains(&first)
            && !changed.any(|p| seen.contains(&p))
        {
            self.go_to(first, cx);
        }
        self.say_password(&new, &old, cx);
        Some(old)
    }

    /// Takes back the last change without a way to redo it, if it led to this version.
    pub(super) fn retract(&mut self, version: &Arc<Document>, cx: &mut Context<Self>) {
        if self.document.as_ref().is_some_and(|d| Arc::ptr_eq(d, version))
            && let Some(before) = self.versions.undo.pop()
        {
            self.show_version(before, false, cx);
        }
    }

    /// Shows another version of the same document, and returns the one shown before. `going_on` if more are to follow soon.
    fn show_version(&mut self, new: Arc<Document>, going_on: bool, cx: &mut Context<Self>) -> Option<Arc<Document>> {
        let old = self.document.replace(new.clone())?;
        // Until the next frame, which knows better, in case the app is quit before that.
        #[cfg(target_os = "macos")]
        crate::macos::set_unsaved(cx.entity_id().as_u64(), true);
        let changed = changed_pages(&new, &old);
        let mut page = self.page_at(self.scroll.1);
        let mut above = (self.scroll.1 - self.top(page)) / self.zoom;
        let came = new.pages_from(&old);
        let mut tops: Vec<(f32, f32)> = vec![];
        if came.len() != old.page_count() || came.iter().enumerate().any(|(i, was)| *was != Some(i)) {
            self.drop_float();
            self.group.clear();
            tops = (0..=old.page_count()).map(|p| self.thumb_place(p)).collect();
            self.renumber(&came);
            self.forget_kept();
            // The page in view stays there, or if it is gone, the next one comes.
            let now = |was: usize| came.iter().position(|c| *c == Some(was));
            let stays = now(page).or_else(|| {
                above = 0.0;
                (page + 1..old.page_count()).find_map(now).or_else(|| (0..page).rev().find_map(now))
            });
            page = stays.unwrap_or(0);
        }

        if changed.iter().any(|p| {
            let turned = came[*p].is_none_or(|was| new.page_size(*p) != old.page_size(was) || new.page_turn(*p) != old.page_turn(was));
            turned && self.floats_on(*p)
        }) {
            self.drop_float();
        }
        self.failed.clear();
        self.edits += 1;
        for page in &changed {
            // What is changing is not on the page while it floats.
            if !going_on || !self.floats_on(*page) && !self.draws_typing_on(*page) {
                self.edited.insert(*page, self.edits);
            }
            self.markup.forget(*page);
            self.fields.remove(page);
        }
        if !going_on {
            // What was chosen may be elsewhere now, or gone.
            self.arrange_release();
            self.drop_text();
            self.arrange.forget();
        }
        if going_on {
            cx.notify();
            return Some(old);
        }

        self.comments_changed(&changed, cx);
        self.scans = None;
        if self.about == Some(about::About::Document) {
            self.count_scans(cx);
        }
        // Results of work on the old version no longer count.
        self.generation += 1;
        self.pending.clear();
        for page in &changed {
            // Otherwise the old picture stays until there is a new one.
            if came[*page].is_none_or(|was| new.page_size(*page) != old.page_size(was)) {
                let bitmaps = [self.pages.remove(page), self.details.remove(page), self.thumbs.remove(page)];
                let replaced = self.replaced.remove(page).map(|r| r.0);
                self.retired.extend(bitmaps.into_iter().flatten().chain(replaced).map(|b| b.image));
                self.texts.remove(page);
                self.links.remove(page);
            }
            self.stale_texts.insert(*page);
        }
        // Links on other pages can lead to a place on a changed one, which may have moved.
        let leads = |l: &Link| matches!(l.target, Target::Page(page, ..) if changed.contains(&page));
        let stale: Vec<usize> = self.links.iter().filter(|(_, links)| links.iter().any(leads)).map(|(p, _)| *p).collect();
        for page in stale {
            self.stale_texts.insert(page);
        }
        self.selection = None;
        self.drag = None;
        self.over_link = None;
        self.pressed_link = None;
        if !self.bookmarks.is_empty() {
            self.bookmarks = new.bookmarks();
        }

        self.lay_out(&new);
        if !tops.is_empty() {
            self.glide_from(&tops, &came);
        }
        let page = page.min(self.sizes.len() - 1);
        if let Some(fit) = self.fit {
            self.zoom = self.fit_zoom(fit, page);
        }
        self.scroll_to(self.scroll.0, self.top(page) + above.min(self.sizes[page].1) * self.zoom);

        // Finding text in many pages takes too long to wait for.
        if self.search.running.is_some() || self.search.open && changed.len() > 20 {
            self.start_search(cx);
        } else if self.search.open {
            self.search_again(&changed, &new, cx);
        }
        cx.notify();
        Some(old)
    }

    // Saving

    /// Asks where to save a copy without annotations. The open document and its file stay as they are.
    pub(super) fn save_clean(&mut self, cx: &mut Context<Self>) {
        if self.has_open_redactions(cx) {
            return;
        }
        self.finish_markup(cx);
        let Some(document) = self.document.clone() else { return };
        let made = cx.background_executor().spawn(async move { document.without_annotations() });
        let folder = self.path.as_deref().and_then(platform::folder).or_else(|| self.versions.picture.clone().flatten());
        let name = std::path::Path::new(&*self.name).with_extension("").to_string_lossy().into_owned();
        let name = format!("{name} without annotations.pdf");
        cx.spawn(async move |this, cx| {
            let made = made.await;
            let written = this.update(cx, |_, cx| match made {
                Ok(copy) => platform::save(name, folder, None, copy.into(), cx),
                Err(e) => Task::ready(Err(format!("Could not make the copy: {}", e.0).into())),
            });
            let Ok(written) = written else { return };
            let written = written.await;
            let _ = this.update(cx, |this, cx| match written {
                Ok(Some(place)) => this.say(format!("Saved {}", place.name), cx),
                Ok(None) => {}
                Err(e) => this.say(e, cx),
            });
        })
        .detach();
    }

    pub(super) fn save(&mut self, elsewhere: bool, after: Option<After>, window: &mut Window, cx: &mut Context<Self>) {
        if self.has_open_redactions(cx) {
            return;
        }
        // As if the mouse was let go. What is dragged would go on from its old place otherwise.
        if let Some(Drag::Markup) = self.drag {
            self.drag = None;
            self.markup_up(window, cx);
        }
        self.keep_title(cx);
        let typing = self.pause_typing(cx);
        let document = self.document.clone().filter(|_| !self.versions.saving);
        let needed = elsewhere || self.can_save(cx);
        if after.is_none() {
            // Whoever saves while typing wants to go on typing.
            self.resume_typing(typing, window, cx);
        }
        let Some(document) = document.filter(|_| needed) else { return };
        let mut path = self.path.clone().filter(|_| !elsewhere);
        if let Some(now) = path.as_deref().and_then(platform::stamp)
            && Some(&now) != self.versions.stamp.as_ref()
        {
            self.say(format!("{} was changed by another program. Choose where to save.", self.name), cx);
            path = None;
        }
        self.versions.saving = true;
        self.versions.waiting = after;
        let file = self.versions.file.clone();
        let folder = self.path.as_deref().and_then(platform::folder).or_else(|| self.versions.picture.clone().flatten());
        let mut name = self.name.to_string();
        if self.versions.picture.is_some() {
            name = std::path::Path::new(&name).with_extension("pdf").to_string_lossy().into_owned();
        }
        let written = platform::save(name, folder, path, document.clone(), cx);
        cx.spawn_in(window, async move |this, cx| {
            let written = written.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if !Arc::ptr_eq(&this.versions.file, &file) {
                    // Another file is open now.
                    if let Err(e) = written {
                        this.say(e, cx);
                    }
                    return;
                }
                this.versions.saving = false;
                let waiting = this.versions.waiting.take();
                match written {
                    Ok(Some(place)) => {
                        this.name = place.name.into();
                        this.path = place.path;
                        this.remember_file(cx);
                        this.versions.stamp = place.stamp;
                        this.versions.saved = Some(document.clone());
                        this.check_again(document, cx);
                        this.versions.picture = None;
                        this.message = None;
                        this.retitle(window);
                        if let Some(after) = waiting.or_else(|| this.versions.asking.take()) {
                            this.unless_modified(after, window, cx);
                        }
                    }
                    Ok(None) => this.stay_open(waiting.is_some()),
                    Err(e) => {
                        this.stay_open(waiting.is_some());
                        this.say(e, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The document was not saved, so whatever waited for that does not happen, such as quitting.
    fn stay_open(&self, _waited: bool) {
        #[cfg(target_os = "macos")]
        if _waited {
            crate::macos::set_quitting(false);
        }
    }

    pub(super) fn retitle(&self, window: &mut Window) {
        window.set_window_title(&format!("{} - PDFrond", self.name));
    }

    // Not losing changes

    /// Does something that gives up the document, or first asks what to do with its changes.
    pub(super) fn unless_modified(&mut self, after: After, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_markup(cx);
        if self.versions.saving && self.versions.waiting.is_none() {
            // Asking for the same again does not wait.
            self.versions.waiting = Some(after);
        } else if self.is_modified(cx) {
            self.versions.asking = Some(after);
            self.focus.focus(window, cx);
            cx.notify();
        } else {
            self.go_on(after, window, cx);
        }
    }

    pub(super) fn go_on(&mut self, after: After, window: &mut Window, cx: &mut Context<Self>) {
        match after {
            After::Close => {
                // Whatever was not saved is given up by now.
                #[cfg(target_os = "macos")]
                crate::macos::set_unsaved(cx.entity_id().as_u64(), false);
                #[cfg(not(target_family = "wasm"))]
                self.keeper.forget();
                window.remove_window()
            }
            After::Open(file) => {
                let instead_of = self.document.clone();
                self.try_open(Opening { file, instead_of }, String::new(), window, cx)
            }
            After::Show(opened) => self.show(*opened, window, cx),
        }
    }

    /// For quitting: asks what to do with changes, and leaves a window without any alone.
    #[cfg(target_os = "macos")]
    pub fn close_if_unsaved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_modified(cx) {
            window.activate_window();
            self.unless_modified(After::Close, window, cx);
        }
    }

    /// Closes the window, or first asks what to do with changes.
    #[cfg(not(target_os = "macos"))]
    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.unless_modified(After::Close, window, cx);
    }

    /// Whether the window can close at once. If not, this asks.
    pub(super) fn may_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.finish_markup(cx);
        let wait = self.is_modified(cx) || (self.versions.saving && self.versions.waiting.is_none());
        if wait {
            self.unless_modified(After::Close, window, cx);
        }
        !wait
    }

    pub(super) fn answer_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(after) = self.versions.asking.take() {
            if self.is_modified(cx) && !self.versions.saving {
                self.save(false, Some(after), window, cx);
            } else {
                self.unless_modified(after, window, cx);
            }
            cx.notify();
        }
    }

    fn answer_discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(after) = self.versions.asking.take() {
            self.go_on(after, window, cx);
        }
        cx.notify();
    }

    pub(super) fn answer_cancel(&mut self, cx: &mut Context<Self>) {
        self.versions.asking = None;
        // Nor does the app quit any more, if it was to.
        #[cfg(target_os = "macos")]
        crate::macos::set_quitting(false);
        cx.notify();
    }

    pub(super) fn save_panel(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        let panel = Self::panel(t)
            .child(Self::panel_title("Save changes?"))
            .child(div().text_color(t.faint).child(format!("{} has unsaved changes.", self.name)))
            .child(
                div()
                    .pt_1()
                    .flex()
                    .gap_2()
                    .child(
                        text_button("discard", "Don't save", false, t)
                            .on_click(cx.listener(|this, _, window, cx| this.answer_discard(window, cx))),
                    )
                    .child(div().flex_1())
                    .child(text_button("keep-editing", "Cancel", false, t).on_click(cx.listener(|this, _, _, cx| this.answer_cancel(cx))))
                    .child(text_button("save", "Save", true, t).on_click(cx.listener(|this, _, window, cx| this.answer_save(window, cx)))),
            );
        Self::over_pages().child(panel)
    }
}
