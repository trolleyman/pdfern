//! What a document has to do with the tab that it is in: asking for other tabs, and moving to another window.
use super::*;

/// What a tab asks of its window.
pub enum TabEvent {
    /// Its changes are saved or given up, and it can go.
    Close,
    /// It stays after all, and with it whatever wanted to close it.
    Stay,
    Open(Cell<Option<Chosen>>),
    /// Something that is open already, such as a new document.
    Show(Cell<Option<Box<edit::Opened>>>),
    #[cfg(not(target_family = "wasm"))]
    Recover(crate::recovery::Left),
}

impl EventEmitter<TabEvent> for Viewer {}

#[cfg(not(target_family = "wasm"))]
/// A document on its way to another window. Its fields and the like listen to the old one, so it gets new ones there.
pub struct Moved {
    name: SharedString,
    path: Option<PathBuf>,
    source: Option<PathBuf>,
    document: Option<Arc<Document>>,
    versions: edit::Versions,
    bookmarks: Vec<Bookmark>,
    unfolded: HashSet<u32>,
    signed: Vec<certificate::Signed>,
    message: Option<SharedString>,
    zoom: f32,
    fit: Option<Fit>,
    columns: usize,
    scroll: (f32, f32),
    side: Side,
    sidebar: bool,
    sidebar_size: f32,
    keeper: recovery::Keeper,
}

impl Viewer {
    pub fn name(&self) -> SharedString {
        if self.document.is_some() { self.name.clone() } else { "New tab".into() }
    }

    /// Where the file is, or the one that the document was made from.
    pub fn path(&self) -> Option<&std::path::Path> {
        self.path.as_deref().or(self.source.as_deref())
    }

    /// Whether a file can be opened here without giving something up.
    pub fn is_empty(&self) -> bool {
        self.document.is_none() && self.password.is_none() && !self.is_opening
    }

    pub fn has_changes(&self, cx: &App) -> bool {
        self.is_modified(cx)
    }

    pub fn focus_pages(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.refocus(window, cx);
    }

    /// Opens a file here, or in a tab of its own if there is a document already. Without tabs, that one has to go.
    pub(super) fn show_opened(&mut self, opened: edit::Opened, window: &mut Window, cx: &mut Context<Self>) {
        if self.tab_bar.is_some() && !self.is_empty() {
            cx.emit(TabEvent::Show(Cell::new(Some(Box::new(opened)))));
        } else {
            self.unless_modified(edit::After::Show(Box::new(opened)), window, cx);
        }
    }

    pub fn open_new(&mut self, opened: Box<edit::Opened>, window: &mut Window, cx: &mut Context<Self>) {
        self.go_on(edit::After::Show(opened), window, cx);
    }

    /// Asks what to do with changes, and then asks for the tab to be closed.
    pub fn close_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.unless_modified(edit::After::Close, window, cx);
    }

    /// Saves, and then asks for the tab to be closed.
    pub fn save_and_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_markup(cx);
        if self.is_modified(cx) && !self.is_saving() {
            self.save(false, Some(edit::After::Close), window, cx);
        } else {
            self.unless_modified(edit::After::Close, window, cx);
        }
    }

    /// Gives up the changes, before the whole window closes.
    pub fn discard(&mut self) {
        #[cfg(not(target_family = "wasm"))]
        self.keeper.forget();
    }

    /// What has to go on in tabs that are not in front as well: copies of changes, and what the system knows about them.
    pub fn keep_up(&mut self, _cx: &mut Context<Self>) {
        #[cfg(target_os = "macos")]
        crate::macos::set_unsaved(_cx.entity_id().as_u64(), self.is_modified(_cx));
        #[cfg(not(target_family = "wasm"))]
        self.keep_copy(_cx);
    }

    /// Another tab comes to the front. What is being typed is kept, and what is dragged is let go.
    pub fn leave_front(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.drag.is_some() {
            self.end_drag(window, cx);
        }
        self.complete_markup(cx);
        self.menu = None;
        self.zoom_menu = false;
        self.popup = None;
    }

    /// Gives up the pictures of pages, which are drawn again once the tab is in front.
    pub fn rest(&mut self, window: &mut Window) {
        let replaced = self.replaced.drain().map(|(page, (bitmap, ..))| (page, bitmap));
        let bitmaps = self.pages.drain().chain(self.details.drain()).chain(self.thumbs.drain()).chain(replaced);
        self.retired.extend(bitmaps.map(|(_, b)| b.image));
        for image in self.retired.drain(..) {
            let _ = window.drop_image(image);
        }
    }

}

/// Moving to another window, of which a browser has none.
#[cfg(not(target_family = "wasm"))]
impl Viewer {
    /// Whether something still goes on that would be lost in another window.
    /// A picture of the page in view, if there is one.
    #[cfg(not(target_family = "wasm"))]
    pub fn picture(&self) -> Option<Arc<RenderImage>> {
        let page = self.current_page();
        self.thumbs.get(&page).or(self.pages.get(&page)).map(|b| b.image.clone())
    }

    pub fn is_busy(&self) -> bool {
        self.is_saving() || self.recognition.is_some() || self.exporting.is_some() || self.password.is_some() || self.document.is_none()
    }

    pub fn move_out(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Moved {
        self.finish_markup(cx);
        self.rest(window);
        #[cfg(target_os = "macos")]
        crate::macos::set_unsaved(cx.entity_id().as_u64(), false);
        Moved {
            name: self.name.clone(),
            path: self.path.take(),
            source: self.source.take(),
            document: self.document.take(),
            versions: std::mem::take(&mut self.versions),
            bookmarks: std::mem::take(&mut self.bookmarks),
            unfolded: std::mem::take(&mut self.unfolded),
            signed: std::mem::take(&mut self.signed),
            message: self.message.take(),
            zoom: self.zoom,
            fit: self.fit,
            columns: self.columns,
            scroll: self.scroll,
            side: self.side,
            sidebar: self.sidebar,
            sidebar_size: self.sidebar_size,
            keeper: std::mem::take(&mut self.keeper),
        }
    }

    /// Goes on with a document from another window, in a tab that was just made.
    pub fn move_in(&mut self, from: Moved, cx: &mut Context<Self>) {
        (self.name, self.path, self.source, self.versions) = (from.name, from.path, from.source, from.versions);
        (self.bookmarks, self.unfolded, self.signed, self.message) = (from.bookmarks, from.unfolded, from.signed, from.message);
        (self.zoom, self.fit, self.columns, self.scroll) = (from.zoom, from.fit, from.columns, from.scroll);
        (self.side, self.sidebar, self.sidebar_size) = (from.side, from.sidebar, from.sidebar_size);
        self.keeper = from.keeper;
        self.generation += 1;
        if let Some(document) = &from.document {
            self.lay_out(document);
        }
        self.document = from.document;
        self.reset_markup(cx);
        self.reset_comments(cx);
        if let Some(message) = self.message.take() {
            // So that it goes away here as well.
            self.say(message, cx);
        }
        cx.notify();
    }
}

/// Taking pages to another tab.
impl Viewer {
    pub fn is_dragging_pages(&self) -> bool {
        matches!(self.drag, Some(Drag::Pages(..))) && self.picked.gap.is_some()
    }

    /// The pages that are being dragged, as a document of their own. Here they go back to their places.
    pub fn lend_pages(&mut self, cx: &mut Context<Self>) -> Option<Arc<Document>> {
        let pages = self.picked_pages();
        let lent = self.document.as_ref()?.only_pages(&pages);
        self.put_pages_back(cx);
        match lent {
            Ok(lent) => Some(lent.into()),
            Err(e) => {
                self.say(format!("Could not take the pages along: {}", e.0), cx);
                None
            }
        }
    }

    /// Shows where pages of another tab would go.
    pub fn await_pages(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        if self.document.is_some() {
            self.mouse = at;
            self.picked.awaited = true;
            self.aim();
            cx.notify();
        }
    }

    /// The pages are let go. Without a sidebar to choose a place in, they go after the page in view.
    pub fn take_pages(&mut self, pages: Option<Arc<Document>>, cx: &mut Context<Self>) {
        self.picked.awaited = false;
        let gap = self.picked.gap.take().or_else(|| (!self.shows_sidebar()).then(|| self.current_page() + 1));
        if let (Some(pages), Some(at), true) = (pages, gap, self.document.is_some()) {
            self.place_pages(&pages, at, cx);
        }
        cx.notify();
    }
}
