//! Changing the document: versions to go back to, saving, and asking before changes would be lost.
use super::*;

/// The versions of the document. The one shown is `Viewer::document`.
#[derive(Default)]
pub(super) struct Versions {
    undo: Vec<Arc<Document>>,
    redo: Vec<Arc<Document>>,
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
    Show(Box<(Chosen, Document, Vec<Bookmark>)>),
}

/// A file being opened.
pub(super) struct Opening {
    pub(super) file: Chosen,
    /// The version shown when its changes, if any, were given up for this file.
    pub(super) instead_of: Option<Arc<Document>>,
}

impl Viewer {
    pub(super) fn is_modified(&self) -> bool {
        match (&self.document, &self.versions.saved) {
            (Some(shown), Some(saved)) => !Arc::ptr_eq(shown, saved),
            _ => false,
        }
    }

    pub(super) fn can_undo(&self) -> bool {
        !self.versions.undo.is_empty()
    }

    pub(super) fn can_redo(&self) -> bool {
        !self.versions.redo.is_empty()
    }

    /// Starts over with a document that was just opened.
    pub(super) fn reset_versions(&mut self, stamp: Option<platform::Stamp>) {
        self.versions = Versions { saved: self.document.clone(), stamp, ..Default::default() };
    }

    fn edit(&mut self, new: Document, cx: &mut Context<Self>) {
        let old = self.show_version(new.into(), cx);
        self.versions.undo.extend(old);
        self.versions.redo.clear();
    }

    pub(super) fn undo(&mut self, cx: &mut Context<Self>) {
        if let Some(version) = self.versions.undo.pop() {
            let old = self.show_version(version, cx);
            self.versions.redo.extend(old);
        }
    }

    pub(super) fn redo(&mut self, cx: &mut Context<Self>) {
        if let Some(version) = self.versions.redo.pop() {
            let old = self.show_version(version, cx);
            self.versions.undo.extend(old);
        }
    }

    pub(super) fn rotate(&mut self, turns: i32, cx: &mut Context<Self>) {
        let Some(document) = &self.document else { return };
        match document.rotate_page(self.current_page(), turns) {
            Ok(new) => self.edit(new, cx),
            Err(e) => self.say(format!("Could not rotate the page: {}", e.0), cx),
        }
    }

    /// Shows another version of the same document, and returns the one shown before.
    fn show_version(&mut self, new: Arc<Document>, cx: &mut Context<Self>) -> Option<Arc<Document>> {
        let old = self.document.replace(new.clone())?;
        let changed: Vec<usize> = (0..new.page_count()).filter(|p| !new.same_page(&old, *p)).collect();
        let page = self.page_at(self.scroll.1);
        let above = (self.scroll.1 - self.top(page)) / self.zoom;
        let seen = self.visible();

        // Results of work on the old version no longer count.
        self.generation += 1;
        self.pending.clear();
        self.failed.clear();
        for page in &changed {
            let bitmaps = [self.pages.remove(page), self.details.remove(page), self.thumbs.remove(page)];
            self.retired.extend(bitmaps.into_iter().flatten().map(|b| b.image));
            self.texts.remove(page);
            self.links.remove(page);
        }
        // Links on other pages can lead to a place on a changed one, which may have moved.
        let leads = |l: &Link| matches!(l.target, Target::Page(page, ..) if changed.contains(&page));
        let stale: Vec<usize> = self.links.iter().filter(|(_, links)| links.iter().any(leads)).map(|(p, _)| *p).collect();
        for page in stale {
            self.links.remove(&page);
            self.texts.remove(&page);
        }
        self.selection = None;
        self.drag = None;
        self.over_link = None;
        self.pressed_link = None;
        if !self.bookmarks.is_empty() {
            self.bookmarks = new.bookmarks();
        }

        self.lay_out(&new);
        if self.fit_width {
            self.zoom = self.width_zoom();
        }
        let page = page.min(self.sizes.len() - 1);
        self.scroll_to(self.scroll.0, self.top(page) + above.min(self.sizes[page].1) * self.zoom);
        if let Some(first) = changed.first()
            && !changed.iter().any(|p| seen.contains(p))
        {
            self.go_to(*first, cx);
        }

        if self.search.running.is_some() {
            self.start_search(cx);
        } else if self.search.open {
            let query = self.search_field.read(cx).text().to_string();
            for page in changed {
                self.search.hits.remove(&page);
                let hits = new.page_text(page).find(&query);
                if !hits.is_empty() {
                    self.search.hits.insert(page, hits);
                }
            }
            let hits = &self.search.hits;
            self.search.current = self.search.current.filter(|(p, i)| hits.get(p).is_some_and(|h| *i < h.len()));
        }
        cx.notify();
        Some(old)
    }

    // Saving

    pub(super) fn save(&mut self, elsewhere: bool, after: Option<After>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(document) = self.document.clone().filter(|_| !self.versions.saving) else { return };
        if !elsewhere && !self.is_modified() {
            return;
        }
        let mut path = self.path.clone().filter(|_| !elsewhere);
        if let Some(now) = path.as_deref().and_then(platform::stamp)
            && Some(&now) != self.versions.stamp.as_ref()
        {
            self.say(format!("Another program changed {}. Choose where to save your version.", self.name), cx);
            path = None;
        }
        self.versions.saving = true;
        self.versions.waiting = after;
        let file = self.versions.file.clone();
        let folder = self.path.as_deref().and_then(platform::folder);
        let written = platform::save(self.name.to_string(), folder, path, document.clone(), cx);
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
                        this.versions.stamp = place.stamp;
                        this.versions.saved = Some(document);
                        this.message = None;
                        this.retitle(window);
                        if let Some(after) = waiting.or_else(|| this.versions.asking.take()) {
                            this.unless_modified(after, window, cx);
                        }
                    }
                    Ok(None) => {}
                    Err(e) => this.say(e, cx),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn retitle(&self, window: &mut Window) {
        window.set_window_title(&format!("{} - PDFern", self.name));
    }

    // Not losing changes

    /// Does something that gives up the document, or first asks what to do with its changes.
    pub(super) fn unless_modified(&mut self, after: After, window: &mut Window, cx: &mut Context<Self>) {
        if self.versions.saving && self.versions.waiting.is_none() {
            // Asking for the same again does not wait.
            self.versions.waiting = Some(after);
        } else if self.is_modified() {
            self.versions.asking = Some(after);
            self.focus.focus(window, cx);
            cx.notify();
        } else {
            self.go_on(after, window, cx);
        }
    }

    pub(super) fn go_on(&mut self, after: After, window: &mut Window, cx: &mut Context<Self>) {
        match after {
            After::Close => window.remove_window(),
            After::Open(file) => {
                let instead_of = self.document.clone();
                self.try_open(Opening { file, instead_of }, String::new(), window, cx)
            }
            After::Show(ready) => {
                let (file, document, bookmarks) = *ready;
                self.show(file, document, bookmarks, window, cx);
            }
        }
    }

    /// Whether the window can close at once. If not, this asks.
    pub(super) fn may_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let wait = self.is_modified() || (self.versions.saving && self.versions.waiting.is_none());
        if wait {
            self.unless_modified(After::Close, window, cx);
        }
        !wait
    }

    pub(super) fn answer_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(after) = self.versions.asking.take() {
            if self.is_modified() && !self.versions.saving {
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
        cx.notify();
    }

    pub(super) fn save_panel(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        let panel = Self::panel(t)
            .child(Self::panel_title("Save your changes?"))
            .child(div().text_color(t.faint).child(format!("{} has changes that are not saved yet.", self.name)))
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
