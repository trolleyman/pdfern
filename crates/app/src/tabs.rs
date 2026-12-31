//! A window: its tabs in the title bar, and the document in front below them.
use crate::frame;
use crate::platform::Chosen;
use crate::style::{Look, Theme, icon_button, text_button, tip};
#[cfg(not(target_family = "wasm"))]
use crate::viewer::Moved;
use crate::settings::Settings;
use crate::viewer::{CloseWindow, NewTab, NextTab, PreviousTab, ReopenTab, TabEvent, Viewer};
use gpui::{prelude::FluentBuilder, *};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;
#[cfg(not(target_family = "wasm"))]
use std::time::Instant;
#[cfg(target_family = "wasm")]
use web_time::Instant;

/// The height of the bar.
pub const BAR: f32 = 38.0;
/// How far below the top of the bar tabs start.
const TAB_TOP: f32 = 5.0;
const WIDEST: f32 = 220.0;
const NARROWEST: f32 = 120.0;
/// Without this much room, there is only the name of the file and a list.
const SMALL: f32 = 640.0;
/// The room for the buttons of the window on macOS, and for those that the app draws on Windows.
const MAC_BUTTONS: f32 = 78.0;
const CAPTION_BUTTON: f32 = 46.0;
/// How far a tab has to be dragged up or down to leave the bar.
const PULL: f32 = 30.0;
/// How long a tab that is not in front keeps the pictures of its pages.
const REST: Duration = Duration::from_secs(60);
/// How long pages are held over a tab before it comes to the front.
const HOVER: Duration = Duration::from_millis(400);
/// How often closed files can be opened again.
const CLOSED: usize = 20;

/// A tab that is held with the mouse.
struct Held {
    tab: EntityId,
    /// Where it was grabbed, from its left edge, and where the mouse was then.
    grab: f32,
    from: Point<Pixels>,
    at: Point<Pixels>,
    /// Whether it moved enough to be more than a click.
    moves: bool,
    /// For the only tab: where the mouse began on the screen, and whether it was far from there.
    #[cfg_attr(target_family = "wasm", allow(dead_code))]
    began: Option<Point<Pixels>>,
    #[cfg_attr(target_family = "wasm", allow(dead_code))]
    far: bool,
}

/// Pages on their way to another tab.
struct Carried {
    pages: std::sync::Arc<pdfrond::Document>,
    at: Point<Pixels>,
}

/// What shows where a tab is that was dragged out.
#[cfg(not(target_family = "wasm"))]
#[derive(Default)]
struct Pulled {
    /// Counts them, as the picture for one can be ready after it ended.
    number: usize,
    ghost: Option<WindowHandle<crate::ghost::Ghost>>,
    /// The window whose bar it is over.
    over: Option<WindowHandle<Tabs>>,
    /// Whether the others closed up, as it would leave them.
    left: bool,
}

/// What is left of a tab that was closed, until the others have taken its room.
struct Leaving {
    name: String,
    at: usize,
    /// How much of its width it still has.
    there: f32,
}

struct Tab {
    view: Entity<Viewer>,
    _subscriptions: [Subscription; 2],
}

pub struct Tabs {
    all: Vec<Tab>,
    front: usize,
    /// The window closes with the last tab that has something to ask.
    closing: bool,
    /// And all of them are saved without asking for each.
    save_all: bool,
    /// Whether it is being asked what to do with several files that have changes.
    asking: bool,
    /// For that question, so that no keys go to the document meanwhile.
    focus: FocusHandle,
    /// The files of tabs that went while the window closes. They are opened again together.
    going: Vec<PathBuf>,
    held: Option<Held>,
    /// How far tabs still are from their places, so that they glide there, and when they last moved.
    away: HashMap<EntityId, f32>,
    moved: Option<Instant>,
    /// How much of its width a tab has that was just opened.
    coming: HashMap<EntityId, f32>,
    leaving: Vec<Leaving>,
    /// The tab that was let go and is on its way to its place, on top of the others.
    landing: Option<EntityId>,
    carried: Option<Carried>,
    /// A tab of this window that is outside of it now, with the mouse.
    #[cfg(not(target_family = "wasm"))]
    pulled: Option<Pulled>,
    /// How often a tab was dragged out.
    #[cfg(not(target_family = "wasm"))]
    pulls: usize,
    /// Where a tab of another window would go, which is held over the bar.
    gap: Option<usize>,
    /// Where the tabs start, and how wide each is.
    slots: (f32, f32),
    /// The tab that pages are held over, and a number for each time that this changes.
    hovered: (Option<EntityId>, usize),
    /// The bar is held, and moving the mouse moves the window.
    bar_held: bool,
    /// Whether the list of all tabs is open.
    listed: bool,
    /// The tab whose menu is open, and where.
    menu: Option<(EntityId, Point<Pixels>)>,
    scroll: ScrollHandle,
    /// What the window was last told.
    title: String,
    edited: bool,
}

/// Whether there is a bar with tabs. A browser has its own, and only shows ours to try them.
pub fn are_shown() -> bool {
    #[cfg(target_family = "wasm")]
    return web_sys::window().and_then(|w| w.location().search().ok()).is_some_and(|s| s.contains("tabs"));
    #[cfg(not(target_family = "wasm"))]
    true
}

/// A name with its middle left out, so that both its start and its end can be read.
fn shortened(name: &str, most: usize) -> String {
    let count = name.chars().count();
    if count <= most {
        return name.into();
    }
    let kept = most.saturating_sub(3).max(2);
    let end = kept / 2;
    let start: String = name.chars().take(kept - end).collect();
    let end: String = name.chars().skip(count - end).collect();
    format!("{}...{}", start.trim_end(), end.trim_start())
}

/// The names for tabs, with their folder where two are the same.
fn told_apart(files: &[(String, Option<PathBuf>)]) -> Vec<String> {
    let same = |name: &str| files.iter().filter(|f| f.0 == name).count() > 1;
    let folder = |path: &Option<PathBuf>| Some(path.as_ref()?.parent()?.file_name()?.to_string_lossy().into_owned());
    let named = |(name, path): &(String, Option<PathBuf>)| match folder(path).filter(|_| same(name)) {
        Some(folder) => format!("{name} - {folder}"),
        None => name.clone(),
    };
    files.iter().map(named).collect()
}

fn is_same_file(a: &Path, b: &Path) -> bool {
    let whole = |p: &Path| p.canonicalize().unwrap_or(p.into());
    a == b || whole(a) == whole(b)
}

impl Tabs {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Tabs {
        let this = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            this.update(cx, |this, cx| {
                this.close_window(window, cx);
                // The window goes by itself once nothing is left to ask.
                false
            })
            .unwrap_or(true)
        });
        let mut tabs = Tabs {
            all: vec![],
            front: 0,
            closing: false,
            save_all: false,
            asking: false,
            focus: cx.focus_handle(),
            going: vec![],
            held: None,
            away: HashMap::new(),
            moved: None,
            coming: HashMap::new(),
            leaving: vec![],
            landing: None,
            carried: None,
            #[cfg(not(target_family = "wasm"))]
            pulled: None,
            #[cfg(not(target_family = "wasm"))]
            pulls: 0,
            gap: None,
            slots: (0.0, WIDEST),
            hovered: (None, 0),
            bar_held: false,
            listed: false,
            menu: None,
            scroll: ScrollHandle::new(),
            title: String::new(),
            edited: false,
        };
        tabs.add(0, window, cx);
        tabs
    }

    pub fn viewer(&self) -> &Entity<Viewer> {
        &self.all[self.front].view
    }

    /// An empty tab at a place, which comes to the front.
    fn add(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) -> Entity<Viewer> {
        let view = cx.new(|cx| {
            let mut viewer = Viewer::new(window, cx);
            viewer.tab_bar = are_shown().then_some(BAR);
            viewer
        });
        let subscriptions = [cx.subscribe_in(&view, window, Self::asked), cx.observe(&view, |_, _, cx| cx.notify())];
        self.all.insert(at, Tab { view: view.clone(), _subscriptions: subscriptions });
        if self.all.len() > 1 {
            if at <= self.front {
                self.front += 1;
            }
            self.leaving.iter_mut().filter(|l| l.at >= at).for_each(|l| l.at += 1);
            self.coming.insert(view.entity_id(), 0.0);
            self.activate(at, window, cx);
        }
        view
    }

    /// An empty tab after the one in front, or that one if it is empty.
    fn empty_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<Viewer> {
        if self.viewer().read(cx).is_empty() {
            return self.viewer().clone();
        }
        self.add(self.front + 1, window, cx)
    }

    pub fn new_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.add(self.front + 1, window, cx);
    }

    fn activate(&mut self, tab: usize, window: &mut Window, cx: &mut Context<Self>) {
        (self.listed, self.menu) = (false, None);
        cx.notify();
        if tab == self.front || tab >= self.all.len() {
            return;
        }
        let old = self.viewer().clone();
        old.update(cx, |v, cx| v.leave_front(window, cx));
        self.front = tab;
        self.scroll.scroll_to_item(tab);
        self.viewer().clone().update(cx, |v, cx| v.focus_pages(window, cx));
        // Its pictures go if it does not come back soon.
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(REST).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if *this.viewer() != old && this.all.iter().any(|t| t.view == old) {
                    old.update(cx, |v, _| v.rest(window));
                }
            });
        })
        .detach();
    }

    fn step(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let to = (self.front as isize + by).rem_euclid(self.all.len() as isize);
        self.activate(to as usize, window, cx);
    }

    fn place(&self, tab: EntityId) -> Option<usize> {
        self.all.iter().position(|t| t.view.entity_id() == tab)
    }

    /// Brings a file to the front if it is open here. Whether it is.
    fn show_file(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let is_it = |t: &Tab| t.view.read(cx).path().is_some_and(|p| is_same_file(p, path));
        let Some(tab) = self.all.iter().position(is_it) else { return false };
        self.activate(tab, window, cx);
        true
    }

    /// Opens a file in a tab, or goes to it if it is open already, in whatever window.
    pub fn open(&mut self, file: Chosen, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = file.path.clone() {
            if self.show_file(&path, window, cx) {
                return;
            }
            let others = cx.windows().into_iter().filter_map(|w| w.downcast::<Tabs>());
            for other in others.filter(|w| w.window_id() != window.window_handle().window_id()).collect::<Vec<_>>() {
                let found = other.update(cx, |tabs, window, cx| {
                    let found = tabs.show_file(&path, window, cx);
                    if found {
                        window.activate_window();
                    }
                    found
                });
                if found.unwrap_or(false) {
                    return;
                }
            }
        }
        self.empty_tab(window, cx).update(cx, |v, cx| v.load(file, window, cx));
    }

    #[cfg(not(target_family = "wasm"))]
    pub fn say(&mut self, message: SharedString, cx: &mut Context<Self>) {
        self.viewer().clone().update(cx, |v, cx| v.say(message, cx));
    }

    fn asked(&mut self, tab: &Entity<Viewer>, event: &TabEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            TabEvent::Close => self.remove(tab.entity_id(), window, cx),
            TabEvent::Stay => {
                (self.closing, self.save_all) = (false, false);
                // The window stays, so these went one by one.
                for path in std::mem::take(&mut self.going) {
                    Self::remember_closed(vec![path], cx);
                }
            }
            TabEvent::Open(file) => {
                if let Some(file) = file.take() {
                    self.open(file, window, cx);
                }
            }
            TabEvent::Show(opened) => {
                if let Some(opened) = opened.take() {
                    self.empty_tab(window, cx).update(cx, |v, cx| v.open_new(opened, window, cx));
                }
            }
            #[cfg(not(target_family = "wasm"))]
            TabEvent::Recover(left) => {
                let left = left.clone();
                self.empty_tab(window, cx).update(cx, |v, cx| v.recover(left, window, cx));
            }
        }
        cx.notify();
    }

    /// Takes a tab away. The window goes with the last one.
    fn remove(&mut self, tab: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.place(tab) else { return };
        if let Some(path) = self.all[at].view.read(cx).path() {
            let path = path.to_path_buf();
            if self.closing { self.going.push(path) } else { Self::remember_closed(vec![path], cx) }
        }
        if self.all.len() == 1 {
            // The window goes with it.
            Self::remember_closed(std::mem::take(&mut self.going), cx);
        }
        let name = self.all[at].view.read(cx).name().to_string();
        let there = self.coming.remove(&tab).unwrap_or(1.0);
        self.take(at, window, cx);
        self.leaving.iter_mut().filter(|l| l.at > at).for_each(|l| l.at -= 1);
        self.leaving.push(Leaving { name, at, there });
        if self.closing && !self.all.is_empty() {
            self.close_next(window, cx);
        }
    }

    fn take(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let gone = self.all.remove(at);
        gone.view.update(cx, |v, _| v.rest(window));
        if self.all.is_empty() {
            return window.remove_window();
        }
        // The next one comes to the front, or the last.
        let was_front = at == self.front;
        if at < self.front {
            self.front -= 1;
        }
        self.front = self.front.min(self.all.len() - 1);
        if was_front {
            self.viewer().clone().update(cx, |v, cx| v.focus_pages(window, cx));
        }
        (self.listed, self.menu) = (false, None);
        cx.notify();
    }

    fn close_tab(&mut self, tab: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.place(tab) else { return };
        let view = self.all[at].view.clone();
        if view.read(cx).has_changes(cx) {
            // It has something to ask.
            self.activate(at, window, cx);
        }
        view.update(cx, |v, cx| v.close_tab(window, cx));
    }

    fn close_all(&mut self, tabs: Vec<EntityId>, window: &mut Window, cx: &mut Context<Self>) {
        // Those without changes first, as the others stay until there is an answer.
        for tab in tabs {
            let changed = self.place(tab).is_some_and(|at| self.all[at].view.read(cx).has_changes(cx));
            self.close_tab(tab, window, cx);
            if changed {
                break;
            }
        }
    }

    /// Files have no path on the web, so none is there to open again.
    #[cfg(target_family = "wasm")]
    fn reopen(&mut self, _: &mut Window, _: &mut Context<Self>) {}

    #[cfg(not(target_family = "wasm"))]
    fn reopen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut last = None;
        let _ = Settings::change(cx, |s| last = s.closed.pop());
        let Some(files) = last else { return };
        // Those of a window get one again, unless this one is still empty.
        if files.len() > 1 && !(self.all.len() == 1 && self.viewer().read(cx).is_empty()) {
            let opened = crate::open_window(None, false, cx);
            cx.spawn(async move |_, cx| {
                if let Ok(other) = opened.await {
                    let _ = other.update(cx, |tabs, window, cx| tabs.open_files(files, window, cx));
                }
            })
            .detach();
            return;
        }
        self.open_files(files, window, cx);
    }

    /// Opens files in tabs, in their order. What can not be read is said at the end.
    #[cfg(not(target_family = "wasm"))]
    fn open_files(&mut self, files: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let mut problem = None;
            for path in files {
                let read = cx.background_executor().spawn(async move { crate::platform::read(&path) }).await;
                let _ = this.update_in(cx, |this, window, cx| match read {
                    Ok(file) => this.open(file, window, cx),
                    Err(e) => problem = Some(e),
                });
            }
            if let Some(e) = problem {
                let _ = this.update(cx, |this, cx| this.say(e, cx));
            }
        })
        .detach();
    }

    // Closing the window

    fn changed(&self, cx: &App) -> Vec<Entity<Viewer>> {
        self.all.iter().map(|t| &t.view).filter(|v| v.read(cx).has_changes(cx)).cloned().collect()
    }

    /// Closes the window, or first asks what to do with changes: once, however many files have some.
    pub fn close_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.viewer().clone().update(cx, |v, cx| v.leave_front(window, cx));
        cx.notify();
        if self.changed(cx).len() > 1 {
            self.asking = true;
            return self.focus.focus(window, cx);
        }
        self.closing = true;
        self.close_next(window, cx);
    }

    /// Asks about the next tab with changes. Without any left, the window closes.
    fn close_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(next) = self.changed(cx).first().cloned() else { return self.leave_window(window, cx) };
        if let Some(at) = self.place(next.entity_id()) {
            self.activate(at, window, cx);
        }
        let save = self.save_all;
        next.update(cx, |v, cx| if save { v.save_and_close(window, cx) } else { v.close_tab(window, cx) });
    }

    fn answer(&mut self, save: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.asking = false;
        if save {
            (self.closing, self.save_all) = (true, true);
            return self.close_next(window, cx);
        }
        for view in self.changed(cx) {
            #[cfg(target_os = "macos")]
            crate::macos::set_unsaved(view.entity_id().as_u64(), false);
            view.update(cx, |v, _| v.discard());
        }
        self.leave_window(window, cx);
    }

    /// Closes the window with all that is left in it.
    fn leave_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut files = std::mem::take(&mut self.going);
        files.extend(self.all.iter().filter_map(|t| t.view.read(cx).path().map(PathBuf::from)));
        Self::remember_closed(files, cx);
        window.remove_window();
    }

    /// Keeps files that were closed together, to open them again. That also works after a restart.
    fn remember_closed(files: Vec<PathBuf>, cx: &mut Context<Self>) {
        let files: Vec<PathBuf> = files.into_iter().map(|f| std::path::absolute(&f).unwrap_or(f)).collect();
        if files.is_empty() || cfg!(target_family = "wasm") {
            return;
        }
        // Not worth a message if it can not be stored.
        let _ = Settings::change(cx, |s| {
            s.closed.push(files);
            let more = s.closed.len().saturating_sub(CLOSED);
            s.closed.drain(..more);
        });
    }

    /// For quitting: asks what to do with changes, and leaves a window without any alone.
    #[cfg(target_os = "macos")]
    pub fn close_if_unsaved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.changed(cx).is_empty() {
            window.activate_window();
            self.close_window(window, cx);
        }
    }

    // Dragging tabs

    /// Whether a point is far enough from the bar to take a tab out of it.
    fn is_out(at: Point<Pixels>, window: &Window) -> bool {
        let (x, y) = (f32::from(at.x), f32::from(at.y));
        let top = f32::from(frame::content(window).origin.y);
        !cfg!(target_family = "wasm") && (y < top - PULL || y > top + BAR + PULL || x < -PULL || x > f32::from(window.viewport_size().width) + PULL)
    }

    /// Whether places of windows are known. Wayland tells nobody.
    #[cfg(not(target_family = "wasm"))]
    fn knows_places() -> bool {
        !cfg!(target_os = "linux") || std::env::var_os("WAYLAND_DISPLAY").is_none()
    }

    /// The other window whose bar is at a point in this one.
    #[cfg(not(target_family = "wasm"))]
    fn bar_at(at: Point<Pixels>, window: &Window, cx: &mut App) -> Option<WindowHandle<Tabs>> {
        let there = window.bounds().origin + at;
        let own = window.window_handle().window_id();
        let others: Vec<_> = cx.windows().into_iter().filter_map(|w| w.downcast::<Tabs>()).filter(|w| Self::knows_places() && w.window_id() != own).collect();
        others.into_iter().rfind(|other| {
            let hit = other.update(cx, |_, window, _| {
                let bounds = window.bounds();
                bounds.contains(&there) && f32::from(there.y - bounds.origin.y) < BAR + PULL
            });
            hit.unwrap_or(false)
        })
    }

    /// The only tab of a window takes the window along, where that can be moved. It is a small picture over the bar of another one.
    #[cfg(not(target_family = "wasm"))]
    fn follow_alone(&mut self, at: Point<Pixels>, wide: f32, window: &mut Window, cx: &mut Context<Self>) {
        let over = self.target_alone(at, window, cx).is_some();
        if let Some(held) = self.held.as_ref().filter(|_| !window.is_fullscreen()) {
            crate::ghost::carry(window, held.from, over, cx);
        }
        if over {
            self.pull(0, at, wide, window, cx);
        } else {
            self.end_pull(None, cx);
        }
    }

    #[cfg(target_family = "wasm")]
    fn follow_alone(&mut self, _: Point<Pixels>, _: f32, _: &mut Window, _: &mut Context<Self>) {}

    /// Where the only tab would go. Windows often lie on top of each other, so it has to have moved some way first.
    #[cfg(not(target_family = "wasm"))]
    fn target_alone(&mut self, at: Point<Pixels>, window: &Window, cx: &mut App) -> Option<WindowHandle<Tabs>> {
        let there = window.bounds().origin + at;
        let held = self.held.as_mut()?;
        let from = *held.began.get_or_insert(there);
        held.far |= f32::from(there.x - from.x).hypot(f32::from(there.y - from.y)) > PULL;
        if held.far && !self.all[0].view.read(cx).is_busy() { Self::bar_at(at, window, cx) } else { None }
    }

    /// Shows where the tab that is held would go: a small picture of it at the mouse, and room for it in the bar that it is over.
    #[cfg(not(target_family = "wasm"))]
    fn pull(&mut self, tab: usize, at: Point<Pixels>, wide: f32, window: &mut Window, cx: &mut Context<Self>) {
        let view = self.all[tab].view.read(cx);
        if view.is_busy() {
            return;
        }
        let there = window.bounds().origin + at;
        let over = Self::bar_at(at, window, cx);
        if self.pulled.is_none() {
            self.pulls += 1;
            let number = self.pulls;
            self.pulled = Some(Pulled { number, ..Default::default() });
            let view = self.all[tab].view.read(cx);
            let (name, page) = (view.name().to_string(), view.picture());
            if crate::ghost::WORKS {
                let opening = cx.spawn(async move |this, cx| {
                    let Ok(ghost) = cx.update(|cx| crate::ghost::open(name, page, there, cx)).await else { return };
                    let kept = this.update(cx, |this, _| this.pulled.as_mut().filter(|p| p.number == number).map(|p| p.ghost = Some(ghost)).is_some());
                    // It was let go meanwhile.
                    if !kept.unwrap_or(false) {
                        let _ = ghost.update(cx, |_, window, _| window.remove_window());
                    }
                });
                opening.detach();
            }
        }
        // The only tab stays in its window unless there is another one to go to.
        let left = self.all.len() > 1;
        let Some(pulled) = &mut self.pulled else { return };
        if left && !pulled.left {
            pulled.left = true;
            for later in &self.all[tab + 1..] {
                *self.away.entry(later.view.entity_id()).or_default() += wide;
            }
        }
        if pulled.over != over
            && let Some(old) = std::mem::replace(&mut pulled.over, over)
        {
            let _ = old.update(cx, |tabs, _, cx| tabs.make_room(None, cx));
        }
        if let Some(over) = over {
            let _ = over.update(cx, |tabs, window, cx| tabs.make_room(Some(f32::from(there.x - window.bounds().origin.x)), cx));
        }
        if let Some(ghost) = pulled.ghost {
            crate::ghost::follow(ghost, cx);
        }
        cx.notify();
    }

    /// Ends showing that. The others make room again if the tab is `back` in its bar.
    #[cfg(not(target_family = "wasm"))]
    fn end_pull(&mut self, back: Option<(usize, f32)>, cx: &mut Context<Self>) {
        let Some(pulled) = self.pulled.take() else { return };
        cx.defer(crate::ghost::close_all);
        if let Some(over) = pulled.over {
            let _ = over.update(cx, |tabs, _, cx| tabs.make_room(None, cx));
        }
        if let Some((tab, wide)) = back.filter(|_| pulled.left) {
            for later in &self.all[tab + 1..] {
                *self.away.entry(later.view.entity_id()).or_default() -= wide;
            }
        }
        cx.notify();
    }

    /// Makes room for a tab that is held over the bar here, or closes up again.
    #[cfg(not(target_family = "wasm"))]
    fn make_room(&mut self, x: Option<f32>, cx: &mut Context<Self>) {
        let (left, wide) = self.slots;
        let gap = x.map(|x| (((x - left) / wide).max(0.0) as usize).min(self.all.len()));
        if gap == self.gap {
            return;
        }
        let shift = |gap: Option<usize>, i: usize| if gap.is_some_and(|g| i >= g) { wide } else { 0.0 };
        for (i, tab) in self.all.iter().enumerate() {
            *self.away.entry(tab.view.entity_id()).or_default() += shift(self.gap, i) - shift(gap, i);
        }
        self.gap = gap;
        cx.notify();
    }

    fn follow(&mut self, at: Point<Pixels>, slots: (f32, f32), window: &mut Window, cx: &mut Context<Self>) {
        let (left, wide) = slots;
        let Some(held) = &mut self.held else { return };
        held.at = at;
        held.moves |= f32::from(at.x - held.from.x).abs() > 4.0 || f32::from(at.y - held.from.y).abs() > 8.0;
        if !held.moves {
            return;
        }
        let (tab, start) = (held.tab, f32::from(at.x) - held.grab - left);
        // Places are only clear once all have their width.
        self.coming.clear();
        self.leaving.clear();
        if self.all.len() == 1 {
            return self.follow_alone(at, wide, window, cx);
        }
        let Some(now) = self.place(tab) else { return };
        #[cfg(not(target_family = "wasm"))]
        {
            if Self::is_out(at, window) {
                return self.pull(now, at, wide, window, cx);
            }
            self.end_pull(Some((now, wide)), cx);
        }
        #[cfg(target_family = "wasm")]
        let _ = window;
        // To the place that its middle is over.
        let to = (((start + wide / 2.0) / wide).max(0.0) as usize).min(self.all.len() - 1);
        if to != now {
            // The others start from where they were.
            let passed = if to > now { now + 1..to + 1 } else { to..now };
            let by = if to > now { wide } else { -wide };
            for tab in &self.all[passed] {
                *self.away.entry(tab.view.entity_id()).or_default() += by;
            }
            let moved = self.all.remove(now);
            self.all.insert(to, moved);
            // The one that is held is in front.
            self.front = to;
        }
        cx.notify();
    }

    fn let_go(&mut self, slots: (f32, f32), window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        #[cfg(not(target_family = "wasm"))]
        if self.all.len() == 1 && self.held.as_ref().is_some_and(|h| h.moves) {
            let Some((at, grab)) = self.held.as_ref().map(|h| (h.at, h.grab)) else { return };
            let target = self.target_alone(at, window, cx);
            if let Some(held) = self.held.take().filter(|_| target.is_none() && !window.is_fullscreen()) {
                crate::ghost::carry(window, held.from, false, cx);
            }
            return if target.is_some() { self.move_tab(0, at, grab, window, cx) } else { self.end_pull(None, cx) };
        }
        let Some(held) = self.held.take().filter(|h| h.moves && self.all.len() > 1) else { return };
        let Some(at) = self.place(held.tab) else { return };
        if !Self::is_out(held.at, window) {
            #[cfg(not(target_family = "wasm"))]
            self.end_pull(Some((at, slots.1)), cx);
            self.away.insert(held.tab, f32::from(held.at.x) - held.grab - slots.0 - slots.1 * at as f32);
            self.landing = Some(held.tab);
            return;
        }
        #[cfg(not(target_family = "wasm"))]
        self.move_tab(at, held.at, held.grab, window, cx);
        #[cfg(target_family = "wasm")]
        let _ = at;
    }

    /// Moves tabs a little closer to their places. Whether there is still some way to go.
    fn glide(&mut self) -> bool {
        let now = Instant::now();
        let seconds = self.moved.replace(now).map_or(1.0 / 60.0, |last| (now - last).as_secs_f32().min(0.05));
        let left = (-crate::viewer::GLIDING * seconds).exp();
        self.away.retain(|_, away| {
            *away *= left;
            away.abs() > 0.3
        });
        self.coming.retain(|_, there| {
            *there = 1.0 - (1.0 - *there) * left;
            *there < 0.997
        });
        self.leaving.retain_mut(|tab| {
            tab.there *= left;
            tab.there > 0.003
        });
        self.landing = self.landing.filter(|tab| self.away.contains_key(tab));
        let goes_on = !(self.away.is_empty() && self.coming.is_empty() && self.leaving.is_empty());
        if !goes_on {
            self.moved = None;
        }
        goes_on
    }

    /// Moves a tab to the window whose bar is at a point, or else to a new one there.
    #[cfg(not(target_family = "wasm"))]
    fn move_tab(&mut self, tab: usize, at: Point<Pixels>, grab: f32, window: &mut Window, cx: &mut Context<Self>) {
        let view = self.all[tab].view.clone();
        let target = Self::bar_at(at, window, cx);
        let gap = target.and_then(|t| t.update(cx, |tabs, _, _| tabs.gap).ok()).flatten();
        let stays = view.read(cx).is_busy() || target.is_none() && self.all.len() == 1;
        self.end_pull(stays.then_some((tab, self.slots.1)), cx);
        // The only tab in a new window would be the same as before.
        if stays {
            return;
        }
        let known = Self::knows_places();
        let there = window.bounds().origin + at;
        let moved = view.update(cx, |v, cx| v.move_out(window, cx));
        self.take(tab, window, cx);
        cx.defer(move |cx| match target {
            Some(target) => {
                let _ = target.update(cx, |tabs, window, cx| {
                    tabs.take_in(moved, gap, window, cx);
                    window.activate_window();
                });
            }
            None => {
                let corner = known.then(|| there - point(px(grab + MAC_BUTTONS), px(BAR / 2.0)));
                crate::open_moved(moved, corner, cx);
            }
        });
    }

    /// Goes on with a document from another window.
    #[cfg(not(target_family = "wasm"))]
    pub fn take_in(&mut self, moved: Moved, at: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let tab = match at {
            Some(at) if !self.viewer().read(cx).is_empty() => {
                // The room for it was there already.
                self.away.clear();
                let tab = self.add(at.min(self.all.len()), window, cx);
                self.coming.clear();
                tab
            }
            _ => self.empty_tab(window, cx),
        };
        tab.update(cx, |v, cx| v.move_in(moved, cx));
    }

    // Dragging pages to another tab

    fn carry(&mut self, at: Point<Pixels>, slots: (f32, f32), window: &mut Window, cx: &mut Context<Self>) {
        let (left, wide) = slots;
        let in_bar = f32::from(at.y - frame::content(window).origin.y) < BAR;
        let tab = ((f32::from(at.x) - left) / wide).floor();
        let over = (in_bar && tab >= 0.0).then(|| self.all.get(tab as usize)).flatten().map(|t| t.view.entity_id());
        let over = over.filter(|id| *id != self.viewer().entity_id());
        if over != self.hovered.0 {
            self.hovered = (over, self.hovered.1 + 1);
            let number = self.hovered.1;
            if over.is_some() {
                cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(HOVER).await;
                    let _ = this.update_in(cx, |this, window, cx| {
                        if this.hovered == (over, number) {
                            this.carry_to(at, window, cx);
                        }
                    });
                })
                .detach();
            }
        }
        if let Some(carried) = &mut self.carried {
            carried.at = at;
            self.viewer().clone().update(cx, |v, cx| v.await_pages(at, cx));
            cx.notify();
        }
    }

    /// Goes to the tab that pages are held over, and takes them along.
    fn carry_to(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.hovered.0.and_then(|id| self.place(id)) else { return };
        let front = self.viewer().clone();
        let pages = match self.carried.take() {
            Some(carried) => {
                front.update(cx, |v, cx| v.take_pages(None, cx));
                Some(carried.pages)
            }
            None if front.read(cx).is_dragging_pages() => front.update(cx, |v, cx| v.lend_pages(cx)),
            None => None,
        };
        let Some(pages) = pages else { return };
        self.activate(tab, window, cx);
        self.carried = Some(Carried { pages, at });
    }

    fn put_down(&mut self, cx: &mut Context<Self>) {
        self.hovered = (None, self.hovered.1 + 1);
        if let Some(carried) = self.carried.take() {
            self.viewer().clone().update(cx, |v, cx| v.take_pages(Some(carried.pages), cx));
            cx.notify();
        }
    }

    // What is shown

    fn draw_tab(&self, i: usize, name: &str, wide: f32, shift: f32, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        let view = &self.all[i].view;
        let (id, viewer) = (view.entity_id(), view.read(cx));
        let (front, changed) = (i == self.front, viewer.has_changes(cx));
        let full = viewer.path().map(|p| std::path::absolute(p).unwrap_or(p.into()).to_string_lossy().into_owned());
        let letters = ((wide - 50.0) / 6.6).max(4.0) as usize;
        let close = div()
            .id("close")
            .flex_none()
            .size(px(20.0))
            .rounded(px(5.0))
            .flex()
            .items_center()
            .justify_center()
            .hover(|s| s.bg(t.pressed))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, window, cx| this.close_tab(id, window, cx)));
        // A dot says that it has changes, and is a cross while the mouse is over the tab.
        let cross = |d: Div| d.child(svg().path("close").size(px(14.0)).text_color(t.faint));
        let close = if changed {
            close
                .child(div().size(px(8.0)).rounded_full().bg(t.faint).group_hover("tab", |s| s.invisible()))
                .child(cross(div().absolute().invisible().group_hover("tab", |s| s.visible())))
        } else {
            close.child(cross(div()))
        };
        div()
            .id(("tab", id))
            .group("tab")
            .relative()
            .left(px(shift))
            .flex_none()
            .w(px(wide))
            .h_full()
            .pt(px(TAB_TOP))
            .child(
                div()
                    .size_full()
                    .pl_3()
                    .pr(px(7.0))
                    .flex()
                    .items_center()
                    .gap_1()
                    .rounded_t(px(8.0))
                    // All have a border, as what is in them would move otherwise once they come to the front.
                    .border_t_1()
                    .border_l_1()
                    .border_r_1()
                    .when(front, |d| d.bg(t.panel).border_color(t.line))
                    .when(!front, |d| d.border_color(transparent_black()).text_color(t.faint).hover(|s| s.bg(t.hover)))
                    .child(div().flex_1().min_w_0().whitespace_nowrap().overflow_hidden().child(shortened(name, letters)))
                    .child(close),
            )
            .occlude()
            .when_some(full.filter(|_| self.menu.is_none()), |d, full| d.tooltip(tip(full)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    let left = f32::from(this.scroll.bounds().left() + this.scroll.offset().x) + wide * i as f32;
                    this.held = Some(Held { tab: id, grab: f32::from(e.position.x) - left, from: e.position, at: e.position, moves: false, began: None, far: false });
                    this.activate(i, window, cx);
                }),
            )
            .on_mouse_down(MouseButton::Middle, cx.listener(move |this, _, window, cx| this.close_tab(id, window, cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.menu = Some((id, e.position));
                    cx.notify();
                }),
            )
            .into_any_element()
    }

    fn draw_bar(&mut self, room: f32, window: &mut Window, t: Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let files: Vec<_> = self.all.iter().map(|tab| tab.view.read(cx)).map(|v| (v.name().to_string(), v.path().map(PathBuf::from))).collect();
        let names = told_apart(&files);
        let small = room < SMALL;
        let this = cx.weak_entity();
        let close = move |window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| this.close_window(window, cx));
        };
        let mac = cfg!(target_os = "macos") && !window.is_fullscreen();
        let buttons = if mac { MAC_BUTTONS } else if cfg!(windows) { 3.0 * CAPTION_BUTTON } else { 120.0 };
        // Besides the tabs there are a plus, the list and something to hold the window by.
        let free = (room - buttons - 130.0).max(NARROWEST);
        #[cfg(not(target_family = "wasm"))]
        let gone = self.held.as_ref().filter(|_| self.pulled.as_ref().is_some_and(|p| p.left)).and_then(|h| self.place(h.tab));
        #[cfg(target_family = "wasm")]
        let gone: Option<usize> = None;
        if self.glide() {
            window.request_animation_frame();
        }
        // Those that come and go only count for the width that they have.
        let whole = (self.all.len() - self.coming.len().min(self.all.len()) + self.gap.is_some() as usize) as f32;
        let count = whole + self.coming.values().sum::<f32>() + self.leaving.iter().map(|l| l.there).sum::<f32>();
        let wide = (free / count).clamp(NARROWEST, WIDEST);
        let is_long = wide * count > free + 1.0;
        let left = f32::from(self.scroll.bounds().left() + self.scroll.offset().x);
        self.slots = (left, wide);
        let mut tabs: Vec<AnyElement> = if small {
            vec![]
        } else {
            (0..self.all.len())
                .filter(|i| Some(*i) != gone)
                .map(|i| {
                    let held = self.held.as_ref().filter(|h| h.moves && self.all.len() > 1 && h.tab == self.all[i].view.entity_id());
                    let away = self.away.get(&self.all[i].view.entity_id()).copied().unwrap_or(0.0);
                    let shift = held.map_or(away, |h| f32::from(h.at.x) - h.grab - left - wide * i as f32);
                    let tab = self.draw_tab(i, &names[i], wide, shift, t, cx);
                    // The one that is held is on top of the others, also until it is back in its place. The row would cut it off.
                    let id = self.all[i].view.entity_id();
                    if held.is_some() || self.landing == Some(id) {
                        return deferred(tab).into_any_element();
                    }
                    match self.coming.get(&id) {
                        Some(there) => div().flex_none().w(px(wide * there)).h_full().overflow_hidden().child(tab).into_any_element(),
                        None => tab,
                    }
                })
                .collect()
        };
        let mut leaving: Vec<&Leaving> = self.leaving.iter().filter(|_| !small).collect();
        leaving.sort_by(|a, b| b.at.cmp(&a.at));
        for tab in leaving {
            let name = shortened(&tab.name, ((wide - 50.0) / 6.6).max(4.0) as usize);
            let name = div().w(px(wide)).h_full().pt(px(TAB_TOP)).pl_3().flex().items_center().whitespace_nowrap().text_color(t.faint).child(name);
            let rest = div().flex_none().w(px(wide * tab.there)).h_full().overflow_hidden().opacity(tab.there).child(name);
            tabs.insert(tab.at.min(tabs.len()), rest.into_any_element());
        }
        if let Some(gap) = self.gap.filter(|_| !small) {
            let room = div().flex_none().w(px(wide)).h_full().pt(px(TAB_TOP)).child(div().size_full().rounded_t(px(8.0)).bg(t.hover));
            tabs.insert(gap.min(tabs.len()), room.into_any_element());
        }
        let list = (small && self.all.len() > 1 || is_long).then(|| {
            icon_button("down", "All tabs", if self.listed { Look::On } else { Look::Normal }, t).on_click(cx.listener(|this, _, _, cx| {
                this.listed = !this.listed;
                cx.notify();
            }))
        });
        let plus = icon_button("plus", "New tab (Ctrl+T)", Look::Normal, t).on_click(cx.listener(|this, _, window, cx| this.new_tab(window, cx)));
        let row = div().id("tabs").h_full().flex().overflow_x_scroll().track_scroll(&self.scroll).max_w(px(free)).flex_none().children(tabs);
        let name = small.then(|| div().px_2().min_w_0().truncate().child(names[self.front].clone()));
        // Moving starts with the first movement rather than the click, so that double clicks still arrive.
        let grip = div()
            .id("grip")
            .flex_1()
            .min_w(px(30.0))
            .h_full()
            .window_control_area(WindowControlArea::Drag)
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, _| this.bar_held = true))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.bar_held = false))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, window, _| {
                if std::mem::take(&mut this.bar_held) && e.pressed_button == Some(MouseButton::Left) {
                    window.start_window_move();
                }
            }))
            .on_click(|e, window, _| {
                if e.click_count() == 2 {
                    if cfg!(target_os = "macos") { window.titlebar_double_click() } else { window.zoom_window() }
                }
            })
            .when(cfg!(target_os = "linux"), |d| d.on_mouse_down(MouseButton::Right, |e, window, _| window.show_window_menu(e.position)));
        let bar = div()
            .id("tab-bar")
            .flex_none()
            .h(px(BAR))
            .w_full()
            .pl(px(if mac { MAC_BUTTONS } else { 8.0 }))
            .pr(px(if cfg!(windows) { 0.0 } else { 7.0 }))
            .flex()
            .items_center()
            .gap_1()
            .bg(t.desk)
            .children(frame::buttons(true, window, t, cx, close.clone()))
            .children(name)
            .when(!small, |d| d.child(row))
            // In line with what is in the tabs, which start a little lower.
            .child(plus.mt(px(TAB_TOP)))
            .children(list.map(|l| l.mt(px(TAB_TOP))))
            .child(grip)
            .children(frame::buttons(false, window, t, cx, close))
            .children(frame::caption_buttons(CAPTION_BUTTON, window, t));
        // The whole bar follows a tab that is held, also outside of the window.
        let carries = self.carried.is_some() || self.viewer().read(cx).is_dragging_pages() && self.all.len() > 1;
        let bar = bar.when(carries, |d| {
            let this = cx.entity();
            let slots = (left, wide);
            let paint = move |_: Bounds<Pixels>, _: (), window: &mut Window, _: &mut App| {
                let moved = this.clone();
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture {
                        moved.update(cx, |this, cx| this.carry(e.position, slots, window, cx));
                    }
                });
                window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture && e.button == MouseButton::Left {
                        this.update(cx, |this, cx| this.put_down(cx));
                    }
                });
            };
            d.child(canvas(|_, _, _| (), paint).absolute())
        });
        bar.when(self.held.is_some(), |d| {
            let this = cx.entity();
            let slots = (left, wide);
            let paint = move |_: Bounds<Pixels>, _: (), window: &mut Window, _: &mut App| {
                let moved = this.clone();
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture {
                        moved.update(cx, |this, cx| this.follow(e.position, slots, window, cx));
                    }
                });
                window.on_mouse_event(move |e: &MouseUpEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture && e.button == MouseButton::Left {
                        this.update(cx, |this, cx| this.let_go(slots, window, cx));
                    }
                });
            };
            d.child(canvas(|_, _, _| (), paint).absolute())
        })
    }

    fn popup(at: Point<Pixels>, wide: f32, t: Theme) -> Stateful<Div> {
        let card = div().id("tab-popup").absolute().left(at.x).top(at.y).w(px(wide)).max_h(px(420.0)).overflow_y_scroll().p_1();
        card.rounded(px(8.0)).bg(t.panel).border_1().border_color(t.line).shadow_lg().occlude()
    }

    /// The list of all tabs, or the menu of one.
    fn draw_popup(&self, window: &Window, t: Theme, cx: &mut Context<Self>) -> Option<Div> {
        let content = frame::content(window);
        let row = |id: ElementId, text: String, able: bool| {
            let row = div().id(id).px_2().py(px(5.0)).rounded(px(5.0)).truncate().child(text);
            if able { row.hover(|s| s.bg(t.hover)) } else { row.text_color(t.faint) }
        };
        let card = if self.listed {
            let wide = 300.0;
            let right = f32::from(content.size.width) - wide - 8.0;
            let card = Self::popup(point(px(right.max(8.0)), px(BAR + 2.0)), wide, t);
            card.children(self.all.iter().enumerate().map(|(i, tab)| {
                let viewer = tab.view.read(cx);
                let text = shortened(&viewer.name(), 42);
                row(("listed", i).into(), text, true)
                    .when(i == self.front, |d| d.bg(t.pressed))
                    .on_click(cx.listener(move |this, _, window, cx| this.activate(i, window, cx)))
            }))
        } else {
            let (tab, at) = self.menu?;
            let place = self.place(tab)?;
            let ids: Vec<EntityId> = self.all.iter().map(|t| t.view.entity_id()).collect();
            let others: Vec<EntityId> = ids.iter().copied().filter(|i| *i != tab).collect();
            let right = ids[place + 1..].to_vec();
            let path = self.all[place].view.read(cx).path().map(|p| std::path::absolute(p).unwrap_or(p.into()));
            let (copied, shown) = (path.clone(), path.clone());
            let at = at - content.origin;
            let at = point(at.x.min(content.size.width - px(228.0)).max(px(4.0)), at.y);
            let line = || div().h(px(1.0)).my_1().mx_2().bg(t.line);
            let entry = |id: &'static str, text: &str, able: bool| row(id.into(), text.into(), able);
            let (has_others, has_right) = (!others.is_empty(), !right.is_empty());
            Self::popup(at, 220.0, t)
                .child(entry("tab-close", "Close", true).on_click(cx.listener(move |this, _, window, cx| {
                    this.menu = None;
                    this.close_tab(tab, window, cx);
                })))
                .child(entry("tab-others", "Close others", has_others).on_click(cx.listener(move |this, _, window, cx| {
                    this.menu = None;
                    this.close_all(others.clone(), window, cx);
                })))
                .child(entry("tab-right", "Close to the right", has_right).on_click(cx.listener(move |this, _, window, cx| {
                    this.menu = None;
                    this.close_all(right.clone(), window, cx);
                })))
                .child(line())
                .child(entry("tab-copy", "Copy path", path.is_some()).on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(path) = &copied {
                        cx.write_to_clipboard(ClipboardItem::new_string(path.to_string_lossy().into_owned()));
                    }
                    this.menu = None;
                    cx.notify();
                })))
                .child(entry("tab-show", crate::viewer::menu::SHOW, path.is_some()).on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(path) = &shown {
                        cx.reveal_path(path);
                    }
                    this.menu = None;
                    cx.notify();
                })))
                .when(cfg!(not(target_family = "wasm")), |d| {
                    d.child(line()).child(entry("tab-move", "Move to new window", has_others).on_click(cx.listener(move |this, _, _window, cx| {
                        this.menu = None;
                        #[cfg(not(target_family = "wasm"))]
                        if let Some(at) = this.place(tab).filter(|_| this.all.len() > 1) {
                            // Below the bar, where no other window's can be.
                            let below = point(px(120.0), px(BAR + 120.0));
                            this.move_tab(at, below, 0.0, _window, cx);
                        }
                        cx.notify();
                    })))
                })
        };
        let close = cx.listener(|this, _: &MouseDownEvent, _, cx| {
            cx.stop_propagation();
            (this.listed, this.menu) = (false, None);
            cx.notify();
        });
        Some(div().absolute().top_0().left_0().size_full().child(div().absolute().size_full().occlude().on_mouse_down(MouseButton::Left, close)).child(card))
    }

    fn draw_question(&self, t: Theme, cx: &mut Context<Self>) -> Option<Div> {
        let changed = self.changed(cx);
        if !self.asking || changed.is_empty() {
            return None;
        }
        let names = changed.iter().map(|v| div().truncate().child(v.read(cx).name()));
        let discard = text_button("discard-all", "Discard all", false, t).on_click(cx.listener(|this, _, window, cx| this.answer(false, window, cx)));
        let cancel = text_button("cancel-close", "Cancel", false, t).on_click(cx.listener(|this, _, window, cx| this.stay(window, cx)));
        let save = text_button("save-all", "Save all", true, t).on_click(cx.listener(|this, _, window, cx| this.answer(true, window, cx)));
        let panel = div()
            .w(px(380.0))
            .max_w_full()
            .p_5()
            .flex()
            .flex_col()
            .gap_3()
            .rounded(px(10.0))
            .bg(t.panel)
            .shadow_xl()
            .child(div().text_size(px(15.0)).font_weight(FontWeight::SEMIBOLD).child(format!("Save changes to {} files?", changed.len())))
            .child(div().id("changed").max_h(px(220.0)).overflow_y_scroll().flex().flex_col().gap_1().text_color(t.faint).children(names))
            .child(div().pt_1().flex().gap_2().child(discard).child(div().flex_1()).child(cancel).child(save));
        let behind = div().absolute().top_0().left_0().size_full().px_2().occlude().bg(rgba(0x00000060));
        let behind = behind.track_focus(&self.focus).on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| match e.keystroke.key.as_str() {
            "enter" => this.answer(true, window, cx),
            "escape" => this.stay(window, cx),
            _ => {}
        }));
        Some(behind.flex().items_center().justify_center().child(panel))
    }

    /// Nothing closes after all.
    fn stay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        (self.asking, self.closing, self.save_all) = (false, false, false);
        #[cfg(target_os = "macos")]
        crate::macos::set_quitting(false);
        self.viewer().clone().update(cx, |v, cx| v.focus_pages(window, cx));
        cx.notify();
    }
}

impl Render for Tabs {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::of(window, cx);
        for tab in &self.all {
            tab.view.clone().update(cx, |v, cx| v.keep_up(cx));
        }
        let front = self.viewer().clone();
        let name = front.read(cx).name();
        let title = if front.read(cx).is_empty() { "PDFrond".to_string() } else { format!("{name} - PDFrond") };
        if self.title != title {
            window.set_window_title(&title);
            self.title = title;
        }
        let edited = !self.changed(cx).is_empty();
        if self.edited != edited {
            self.edited = edited;
            window.set_window_edited(edited);
            crate::platform::set_unsaved(edited);
        }
        let room = f32::from(frame::content(window).size.width);
        let bar = are_shown().then(|| self.draw_bar(room, window, t, cx)).map(|b| frame::round_top(b, window));
        let content = div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .text_size(px(13.0))
            .line_height(px(20.0))
            .text_color(t.text)
            .when(are_shown() && !self.asking, |d| {
                d.on_action(cx.listener(|this, _: &NewTab, window, cx| this.new_tab(window, cx)))
                    .on_action(cx.listener(|this, _: &NextTab, window, cx| this.step(1, window, cx)))
                    .on_action(cx.listener(|this, _: &PreviousTab, window, cx| this.step(-1, window, cx)))
                    .on_action(cx.listener(|this, _: &ReopenTab, window, cx| this.reopen(window, cx)))
            })
            .on_action(cx.listener(|this, _: &CloseWindow, window, cx| this.close_window(window, cx)))
            .children(bar)
            .child(div().flex_1().min_h_0().w_full().child(front))
            .children(self.carried.as_ref().map(|c| {
                let count = c.pages.page_count();
                let at = c.at - frame::content(window).origin;
                let card = div().absolute().left(at.x + px(10.0)).top(at.y + px(12.0)).px_3().py_1().rounded(px(6.0)).bg(t.accent).text_color(white()).shadow_md();
                card.child(if count == 1 { "1 page".to_string() } else { format!("{count} pages") })
            }))
            .children(self.draw_popup(window, t, cx))
            .children(self.draw_question(t, cx));
        frame::around(content, window, t)
    }
}

#[cfg(test)]
mod tests {
    use super::{shortened, told_apart};
    use std::path::PathBuf;

    #[test]
    fn names_keep_both_ends() {
        assert_eq!(shortened("short.pdf", 12), "short.pdf");
        assert_eq!(shortened("A long report about ferns v2.pdf", 20), "A long re...s v2.pdf");
        assert_ne!(shortened("A long report about ferns v2.pdf", 20), shortened("A long report about ferns v3.pdf", 20));
        assert_eq!(shortened("\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}", 5), "\u{e9}...\u{e9}");
    }

    #[test]
    fn the_same_name_shows_its_folder() {
        let file = |name: &str, path: &str| (name.to_string(), Some(PathBuf::from(path)));
        let all = [file("a.pdf", "/x/one/a.pdf"), file("a.pdf", "/x/two/a.pdf"), file("b.pdf", "/b.pdf"), ("New.pdf".into(), None)];
        assert_eq!(told_apart(&all), ["a.pdf - one", "a.pdf - two", "b.pdf", "New.pdf"]);
    }
}
