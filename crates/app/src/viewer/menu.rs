//! The menus: behind a button in the toolbar, and on macOS in the menu bar.
use super::*;
#[cfg(target_os = "macos")]
use std::sync::atomic::{AtomicBool, Ordering};

/// Moves through the open menus.
const KEYS: [&str; 5] = ["up", "down", "left", "right", "enter"];
/// How long Alt can be held to open the menus. Longer, it is part of something else.
const TAP: std::time::Duration = std::time::Duration::from_millis(500);

/// Showing a file where it is, by the name that people know from their system.
pub const SHOW: &str = if cfg!(windows) { "Show in Explorer" } else if cfg!(target_os = "macos") { "Show in Finder" } else { "Show in folder" };

/// What there has to be for something in a menu to be of use.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Needs {
    Nothing,
    Document,
    Undo,
    Redo,
    Changes,
    /// That it is a file already.
    File,
    /// That a tab was closed.
    Closed,
    /// That files were opened before. The entry has a list of them beside it.
    Recent,
    Place,
    Return,
    Scans,
}

pub(super) struct Entry {
    pub(super) icon: &'static str,
    pub(super) name: &'static str,
    pub(super) needs: Needs,
    pub(super) action: Box<dyn Action>,
}

/// The menus with what is in them. `None` is a line between groups.
pub(super) type Menus = Vec<(&'static str, Vec<Option<Entry>>)>;

/// What some names in the menus depend on.
#[derive(Clone, Copy, PartialEq, Default)]
pub(super) struct About {
    /// The document has only one page.
    pub(super) single: bool,
    /// It has a password.
    pub(super) locked: bool,
}

pub(super) fn menus(about: About) -> Menus {
    use Needs::*;
    fn e(icon: &'static str, name: &'static str, needs: Needs, action: impl Action) -> Option<Entry> {
        Some(Entry { icon, name, needs, action: Box::new(action) })
    }
    let mut file = vec![
        e("page", "New", Nothing, NewDocument),
        e("two-windows", if cfg!(target_family = "wasm") { "New tab" } else { "New window" }, Nothing, NewWindow),
        e("open", "Open...", Nothing, Open),
        None,
        e("save", "Save", Changes, Save),
        e("save-as", "Save as...", Document, SaveAs),
        None,
        e("save-clean", "Save without annotations...", Document, SaveClean),
        e("save-word", "Save as Word document...", Document, SaveWord),
        e("picture", if about.single { "Save as image..." } else { "Save as images..." }, Document, SaveImages),
        None,
        e("print", "Print...", Document, Print),
    ];
    if !cfg!(target_family = "wasm") {
        let at = file.len() - 2;
        file.splice(at..at, [None, e("copy", "Copy path", File, CopyPath), e("open", SHOW, File, ShowInFolder)]);
        file.insert(1, e("page-add", "New tab", Nothing, NewTab));
        file.insert(4, e("reopen-tab", "Reopen closed tab", Closed, ReopenTab));
        // The menu bar of macOS gets one of its own.
        if !cfg!(target_os = "macos") {
            file.insert(4, e("open-recent", "Open recent", Recent, ShowRecent));
        }
    }
    // A browser has no place to save to. All it can do is download.
    if cfg!(target_family = "wasm") {
        let images = if about.single { "Download as image..." } else { "Download as images..." };
        let downloads = [
            e("download", "Download", Document, Save),
            None,
            e("save-clean", "Download without annotations", Document, SaveClean),
            e("save-word", "Download as Word document", Document, SaveWord),
            e("picture", images, Document, SaveImages),
        ];
        file.splice(4..10, downloads);
    }
    let mut edit = vec![
        e("undo", "Undo", Undo, super::Undo),
        e("redo", "Redo", Redo, super::Redo),
        None,
        e("copy", "Copy", Document, CopyText),
        e("select-all", "Select all", Document, SelectAll),
        e("search", "Find...", Document, Find),
        e("replace", "Find and replace...", Document, FindReplace),
    ];
    if cfg!(target_os = "macos") {
        // The text fields of the system's dialogs only know these keys if the menu does.
        edit.insert(3, e("copy", "Cut", Document, crate::field::Cut));
        edit.insert(5, e("copy", "Paste", Document, PastePicture));
    } else {
        edit.extend([None, e("settings", "Settings", Nothing, ShowSettings)]);
        if !cfg!(target_family = "wasm") {
            file.extend([None, e("close", "Quit", Nothing, Quit)]);
        }
    }
    let view = vec![
        e("plus", "Zoom in", Document, ZoomIn),
        e("minus", "Zoom out", Document, ZoomOut),
        e("page", "Actual size", Document, ActualSize),
        e("fit-page", "Fit to page", Document, FitPage),
        e("width", "Fit to width", Document, FitWidth),
        None,
        e("columns-1", "One column", Document, OneColumn),
        e("columns-2", "Two columns", Document, TwoColumns),
        e("columns-3", "Three columns", Document, ThreeColumns),
        e("columns-4", "Four columns", Document, FourColumns),
        None,
        e("sidebar", "Sidebar", Document, ToggleSidebar),
        e("markup", "Tools", Document, Markup),
    ];
    let go = vec![
        e("up", "First page", Document, FirstPage),
        e("down", "Last page", Document, LastPage),
        None,
        e("left", "Back", Place, Back),
        e("right", "Forward", Return, Forward),
        None,
        e("page", "To page...", Document, ToPage),
    ];
    let document = vec![
        e("info", "Document details...", Document, ShowDocument),
        None,
        e("attachment", "Add attachment...", Document, super::AddAttachment),
        e("lock", if about.locked { "Change password..." } else { "Set password..." }, Document, SetPassword),
        e("eye-off", "Remove personal information", Document, RemovePersonal),
        None,
        e("split", "Split into files...", Document, SplitFile),
        e("compress", "Compress...", Document, super::Compress),
        e("scan", "Recognise text", Scans, Recognize),
    ];
    let tools = vec![
        e("highlight", "Highlight", Document, Highlight),
        e("underline", "Underline", Document, Underline),
        // On macOS, a key without Cmd in the menu bar would be taken from whoever types it.
        if cfg!(target_os = "macos") { e("text", "Text box", Document, AddTextBox) } else { e("text", "Text box", Document, TextBox) },
        e("edit-text", "Edit text", Document, super::EditText),
        e("link", "Links", Document, AddLink),
        e("sign", "Signature...", Document, AddSignature),
        e("stamp", "Stamp...", Document, AddStamp),
        e("certificate", "Sign with certificate...", Document, SignWithCertificate),
        None,
        e("rotate", "Rotate page right", Document, RotateRight),
        e("rotate-left", "Rotate page left", Document, RotateLeft),
        e("crop", "Crop pages...", Document, CropPages),
        None,
        e("page-number", "Page numbers...", Document, AddPageNumbers),
        e("header-footer", "Header and footer...", Document, EditHeaderFooter),
        e("watermark", "Watermark...", Document, EditWatermark),
        None,
        e("redact", "Redact", Document, super::Redact),
        None,
        e("layers", "Flatten", Document, super::Flatten),
        e("delete", "Delete annotations", Document, DeleteAnnotations),
    ];
    let mut help = vec![e("search", "Search actions...", Nothing, FindAction), None, e("licence", "Licences", Nothing, ShowLicences), e("lock", "Privacy", Nothing, ShowPrivacy), e("source", "Source code", Nothing, ShowSource)];
    if !cfg!(target_os = "macos") {
        help.insert(2, e("info", "About PDFrond", Nothing, ShowAbout));
    }
    vec![("File", file), ("Edit", edit), ("View", view), ("Go", go), ("Document", document), ("Tools", tools), ("Help", help)]
}

/// Whether the menu bar of macOS is for a document with only one page, and for one with a password.
#[cfg(target_os = "macos")]
static SINGLE: AtomicBool = AtomicBool::new(false);
#[cfg(target_os = "macos")]
static LOCKED: AtomicBool = AtomicBool::new(false);

/// What the steps are that it can undo and redo.
#[cfg(target_os = "macos")]
static STEPS: std::sync::Mutex<[SharedString; 2]> = std::sync::Mutex::new([SharedString::new_static(""), SharedString::new_static("")]);

/// Undo or Redo, with what that is about.
pub(super) fn step_name(name: &str, what: &str) -> String {
    if what.is_empty() { name.into() } else { format!("{name} {what}") }
}

/// Keeps the menu bar of macOS right for the document in front.
#[cfg(target_os = "macos")]
pub(super) fn follow(about: About, steps: [SharedString; 2], cx: &mut App) {
    let other = std::mem::replace(&mut *STEPS.lock().unwrap(), steps.clone()) != steps;
    let changed = SINGLE.swap(about.single, Ordering::Relaxed) != about.single;
    if LOCKED.swap(about.locked, Ordering::Relaxed) != about.locked || changed || other {
        cx.defer(|cx| {
            let settings = Settings::of(cx);
            let menus = menu_bar(settings.columns, &settings.recent);
            cx.set_menus(menus);
        });
    }
}

/// The same for the menu bar of macOS.
#[cfg(target_os = "macos")]
/// `columns` is how many pages are in a row now, and `recent` the files opened last.
pub fn menu_bar(columns: usize, recent: &[std::path::PathBuf]) -> Vec<Menu> {
    let [undone, redone] = STEPS.lock().unwrap().clone();
    let item = |entry: Option<Entry>| {
        let Some(entry) = entry else { return MenuItem::separator() };
        let os_action = match entry.name {
            "Undo" => Some(OsAction::Undo),
            "Redo" => Some(OsAction::Redo),
            "Cut" => Some(OsAction::Cut),
            "Copy" => Some(OsAction::Copy),
            "Paste" => Some(OsAction::Paste),
            "Select all" => Some(OsAction::SelectAll),
            _ => None,
        };
        let checked = columns_of(&*entry.action) == Some(columns);
        let name = match entry.name {
            "Undo" => step_name("Undo", &undone).into(),
            "Redo" => step_name("Redo", &redone).into(),
            other => other.into(),
        };
        MenuItem::Action { name, action: entry.action, os_action, checked, disabled: false }
    };
    let app = Menu::new("PDFrond").items([
        MenuItem::action("About PDFrond", ShowAbout),
        MenuItem::separator(),
        MenuItem::action("Settings...", ShowSettings),
        MenuItem::separator(),
        MenuItem::os_submenu("Services", SystemMenuType::Services),
        MenuItem::separator(),
        MenuItem::action("Hide PDFrond", Hide),
        MenuItem::action("Hide others", HideOthers),
        MenuItem::action("Show all", ShowAll),
        MenuItem::separator(),
        MenuItem::action("Quit PDFrond", Quit),
    ]);
    let window = Menu::new("Window").items([
        MenuItem::action("Minimise", Minimize),
        MenuItem::action("Zoom", ZoomWindow),
        MenuItem::action("Full screen", FullScreen),
        MenuItem::separator(),
        MenuItem::action("Next tab", NextTab),
        MenuItem::action("Previous tab", PreviousTab),
    ]);
    let others = menus(About { single: SINGLE.load(Ordering::Relaxed), locked: LOCKED.load(Ordering::Relaxed) }).into_iter().map(|(name, entries)| Menu::new(name).items(entries.into_iter().map(item)));
    let mut all: Vec<Menu> = std::iter::once(app).chain(others).collect();
    if !recent.is_empty() {
        let entry = |path: &std::path::PathBuf| MenuItem::action(recent::in_words(path).0, OpenRecent(path.clone()));
        let below = |i: &MenuItem| matches!(i, MenuItem::Action { name, .. } if *name == "Open...");
        let at = all[1].items.iter().position(below).map_or(0, |i| i + 1);
        all[1].items.insert(at, MenuItem::submenu(Menu::new("Open recent").items(recent.iter().map(entry))));
    }
    // Before the one for help, as in other apps.
    all.insert(all.len() - 1, window);
    all
}

/// How many pages an action puts in a row, if it is for that.
pub(super) fn columns_of(action: &dyn Action) -> Option<usize> {
    let all: [&dyn Action; 4] = [&OneColumn, &TwoColumns, &ThreeColumns, &FourColumns];
    all.iter().position(|a| a.partial_eq(action)).map(|i| i + 1)
}

/// The keys for an action, as they are written.
pub(super) fn shortcut(action: &dyn Action, cx: &App) -> Option<String> {
    let keys = cx.key_bindings();
    let keys = keys.borrow();
    // The first is the usual one, others are for other keyboards.
    let binding = keys.bindings_for_action(action).next()?;
    let stroke = binding.keystrokes().first()?;
    let (modifiers, key) = (stroke.inner().modifiers, stroke.inner().key.as_str());
    let names = [(modifiers.control, "Ctrl"), (modifiers.platform, "Cmd"), (modifiers.alt, "Alt"), (modifiers.shift, "Shift")];
    let mut capital = key.chars();
    let key = capital.next().map(|c| c.to_uppercase().chain(capital).collect::<String>())?;
    Some(names.into_iter().filter(|n| n.0).map(|n| n.1.to_string()).chain([key]).collect::<Vec<_>>().join("+"))
}

/// Which menus are open.
pub(super) struct OpenMenus {
    /// The one whose entries show.
    menu: Option<usize>,
    /// The entry that the keyboard is on.
    entry: Option<usize>,
    /// The files beside "Open recent", if they show, with the one that the keyboard is on.
    recent: Option<Option<usize>>,
    /// What had the focus before.
    before: Option<FocusHandle>,
}

impl Viewer {
    pub(super) fn toggle_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.is_some() {
            return self.close_menu(window, cx);
        }
        let before = window.focused(cx);
        self.menu = Some(OpenMenus { menu: None, entry: None, recent: None, before });
        self.menu_focus.focus(window, cx);
        self.count_scans(cx);
        cx.notify();
    }

    pub(super) fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(open) = self.menu.take() {
            open.before.unwrap_or(self.focus.clone()).focus(window, cx);
            cx.notify();
        }
    }

    pub(super) fn can_use(&self, needs: Needs, cx: &App) -> bool {
        let open = self.document.is_some();
        match needs {
            Needs::Nothing => true,
            Needs::Document => open,
            Needs::Undo => open && self.can_undo(),
            Needs::Redo => open && self.can_redo(),
            Needs::Closed => !Settings::of(cx).closed.is_empty(),
            Needs::Recent => !Settings::of(cx).recent.is_empty(),
            Needs::File => open && self.path().is_some(),
            Needs::Changes => open && self.can_save(cx),
            // Until they are counted, there may be some.
            Needs::Scans => open && self.recognition.is_none() && self.scan_count() != Some(0),
            Needs::Place => open && !self.history.is_empty(),
            Needs::Return => open && !self.future.is_empty(),
        }
    }

    pub(super) fn about_menus(&self) -> About {
        About { single: self.sizes.len() == 1, locked: self.has_password }
    }

    fn use_entry(&mut self, entry: &Entry, window: &mut Window, cx: &mut Context<Self>) {
        if self.can_use(entry.needs, cx) {
            if entry.needs == Needs::Recent {
                return self.show_recent(window, cx);
            }
            self.close_menu(window, cx);
            window.dispatch_action(entry.action.boxed_clone(), cx);
        }
    }

    /// Opens the menus where the files are that were opened last.
    pub(super) fn show_recent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let all = menus(self.about_menus());
        let is_recent = |e: &Option<Entry>| e.as_ref().is_some_and(|e| e.needs == Needs::Recent);
        let place = all.iter().enumerate().find_map(|(menu, (_, entries))| Some((menu, entries.iter().position(is_recent)?)));
        let Some((menu, entry)) = place.filter(|_| self.can_use(Needs::Recent, cx)) else { return };
        if self.menu.is_none() {
            self.toggle_menu(window, cx);
        }
        if let Some(open) = &mut self.menu {
            (open.menu, open.entry, open.recent) = (Some(menu), Some(entry), Some(Some(0)));
        }
        cx.notify();
    }

    fn use_recent(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = Settings::of(cx).recent.get(at).cloned() else { return };
        self.close_menu(window, cx);
        self.open_recent(path, window, cx);
    }

    fn menu_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = e.keystroke.key.as_str();
        if key == "escape" {
            cx.stop_propagation();
            return self.close_menu(window, cx);
        }
        let about = self.about_menus();
        let Some(open) = self.menu.as_mut().filter(|_| KEYS.contains(&key)) else { return };
        cx.stop_propagation();
        cx.notify();
        let all = menus(about);
        let files = Settings::of(cx).recent.len();
        let step = |at: Option<usize>, count: usize| match (at, key) {
            (None, "up") => count - 1,
            (None, _) => 0,
            (Some(at), "up") => (at + count - 1) % count,
            (Some(at), _) => (at + 1) % count,
        };
        match (open.recent, key) {
            (Some(Some(at)), "up" | "down") if files > 0 => return open.recent = Some(Some(step(Some(at), files))),
            (Some(Some(at)), "enter") => return self.use_recent(at, window, cx),
            (Some(Some(_)), "right") => return,
            (Some(_), "left") => return open.recent = None,
            // The mouse opened them, and the keyboard goes on in the menu.
            (Some(None), "up" | "down") => open.recent = None,
            _ => {}
        }
        match (open.menu, open.entry, key) {
            (at, None, "up" | "down") => open.menu = Some(step(at, all.len())),
            (Some(menu), None, "right" | "enter") => open.entry = all[menu].1.iter().position(|e| e.is_some()),
            (Some(menu), Some(entry), "up" | "down") => {
                let entries = &all[menu].1;
                let mut at = step(Some(entry), entries.len());
                while entries[at].is_none() {
                    at = step(Some(at), entries.len());
                }
                open.entry = Some(at);
            }
            (_, Some(_), "left") => open.entry = None,
            (_, None, "left") => self.close_menu(window, cx),
            (Some(menu), Some(entry), "enter" | "right") => {
                if let Some(entry) = all[menu].1[entry].as_ref().filter(|e| key == "enter" || e.needs == Needs::Recent) {
                    self.use_entry(entry, window, cx);
                }
            }
            _ => {}
        }
    }

    /// Alt by itself opens the menus.
    pub(super) fn alt_tapped(&mut self, e: &ModifiersChangedEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = e.modifiers;
        if m.alt && !(m.control || m.shift || m.platform) {
            self.alt_since = Some(Instant::now());
        } else if let Some(since) = self.alt_since.take()
            && m == Modifiers::default()
            && since.elapsed() < TAP
            && window.is_window_active()
        {
            self.toggle_menu(window, cx);
        }
    }

    pub(super) fn menu_button(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        let look = if self.menu.is_some() { Look::On } else { Look::Normal };
        let button = icon_button("menu", "Menu", look, t)
            .on_click(cx.listener(|this, _, window, cx| this.toggle_menu(window, cx)));
        div().relative().child(button).children(self.draw_menu(t, cx).map(deferred))
    }

    fn draw_menu(&self, t: Theme, cx: &mut Context<Self>) -> Option<Div> {
        let open = self.menu.as_ref()?;
        const ROW: f32 = 28.0;
        /// The height of a line between groups, with its margins.
        const LINE: f32 = 9.0;
        /// How wide the entries can get, and the files beside them.
        const ENTRIES: f32 = 320.0;
        const FILES: f32 = 320.0;
        let panel = || {
            div().p(px(5.0)).flex().flex_col().rounded(px(8.0)).bg(t.panel).border_1().border_color(t.line).shadow_lg().occlude()
        };
        let row = |id: (&'static str, usize), on: bool, can: bool| {
            div()
                .id(id)
                .h(px(ROW))
                .px_2()
                .flex()
                .items_center()
                .gap_3()
                .rounded(px(5.0))
                .when(on, |d| d.bg(t.pressed))
                .map(|d| if can { d.hover(|s| s.bg(t.hover)) } else { d.opacity(0.4) })
        };
        let all = menus(self.about_menus());
        let names = all.iter().enumerate().map(|(i, (name, _))| {
            row(("menu", i), open.menu == Some(i), true)
                .child(div().flex_1().child(*name))
                .child(svg().path("right").size(px(14.0)).text_color(t.faint))
                .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                    if let Some(open) = this.menu.as_mut().filter(|_| *over) {
                        (open.menu, open.entry, open.recent) = (Some(i), None, None);
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(open) = &mut this.menu {
                        (open.menu, open.entry, open.recent) = (Some(i), None, None);
                        cx.notify();
                    }
                }))
        });
        let names = panel().w(px(130.0)).children(names);
        let recent = open.recent.map(|at| {
            let files = Settings::of(cx).recent.iter().enumerate();
            let rows = files.map(|(i, path)| {
                row(("recent-file", i), at == Some(i), true)
                    .tooltip(tip(path.to_string_lossy().into_owned()))
                    .children(recent::name_and_folder(path, t))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.use_recent(i, window, cx);
                    }))
            });
            panel().children(rows.collect::<Vec<_>>())
        });
        // On a phone they go over the names, and there are no keys.
        let (left, small) = ((self.content.0 - 260.0).clamp(40.0, 134.0), self.is_small());
        let [undone, redone] = self.steps();
        let entries = open.menu.and_then(|m| Some((m, all.get(m)?))).map(|(menu, (_, entries))| {
            let rows = entries.iter().enumerate().map(|(i, entry)| {
                let Some(entry) = entry else {
                    return div().h(px(1.0)).mx_2().my(px(4.0)).flex_none().bg(t.line).into_any_element();
                };
                let can = self.can_use(entry.needs, cx);
                let has_files = can && entry.needs == Needs::Recent;
                row(("entry", i), open.entry == Some(i), can)
                    .child(svg().path(entry.icon).size(px(18.0)).flex_none().text_color(t.text))
                    .child(div().flex_1().whitespace_nowrap().child(match entry.needs {
                        Needs::Undo => step_name(entry.name, &undone),
                        Needs::Redo => step_name(entry.name, &redone),
                        _ => entry.name.into(),
                    }))
                    .when(columns_of(&*entry.action) == Some(self.columns), |d| {
                        d.child(svg().path("check").size(px(16.0)).flex_none().text_color(t.accent))
                    })
                    .children(shortcut(&*entry.action, cx).filter(|_| !small).map(|keys| crate::style::keys(&keys, t.faint.into(), cx).pl_4().flex_none()))
                    .when(entry.needs == Needs::Recent, |d| d.child(svg().path("right").size(px(14.0)).flex_none().text_color(t.faint)))
                    .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                        let Some(open) = this.menu.as_mut().filter(|_| *over) else { return };
                        if has_files {
                            (open.entry, open.recent) = (Some(i), open.recent.or(Some(None)));
                        } else if open.recent.take().is_some() {
                            open.entry = None;
                        }
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(Some(entry)) = menus(this.about_menus()).get(menu).and_then(|m| m.1.get(i)) {
                            this.use_entry(entry, window, cx);
                        }
                    }))
                    .into_any_element()
            });
            // How far down "Open recent" is, below what comes before it.
            let above = entries.iter().take(open.entry.unwrap_or(0)).map(|e| if e.is_some() { ROW } else { LINE }).sum::<f32>();
            let room = self.content.0 - left;
            // Beside the menu if they fit there, and otherwise over the entries below.
            let recent = recent.map(|files| match room > ENTRIES + FILES {
                true => files.absolute().left(relative(1.0)).top(px(above)).w(px(FILES)),
                false => files.absolute().left(px(20.0)).top(px(above + ROW + 5.0)).w(px(FILES.min(room - 40.0))),
            });
            panel().absolute().left(px(left)).top(px(ROW * menu as f32)).min_w(px(230.0)).children(rows).children(recent)
        });
        Some(
            div()
                .absolute()
                .top(px(36.0))
                .left_0()
                .track_focus(&self.menu_focus)
                .on_key_down(cx.listener(Self::menu_key))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(names)
                .children(entries),
        )
    }

    /// Below the menus. Any press on it closes them, also over the button.
    pub(super) fn menu_backdrop(&self, cx: &mut Context<Self>) -> Option<Div> {
        self.menu.as_ref()?;
        let close = cx.listener(|this, _: &MouseDownEvent, window, cx| {
            cx.stop_propagation();
            this.close_menu(window, cx);
        });
        Some(div().absolute().size_full().occlude().on_mouse_down(MouseButton::Left, close))
    }
}

#[cfg(test)]
mod tests {
    use super::{About, menus};

    #[test]
    #[cfg(not(target_os = "macos"))]
    fn recent_files_are_below_open() {
        let file = menus(About::default()).swap_remove(0).1;
        let names: Vec<_> = file.iter().map(|e| e.as_ref().map(|e| e.name)).collect();
        let at = names.iter().position(|n| *n == Some("Open...")).unwrap();
        assert_eq!(names[at + 1], Some("Open recent"));
    }

    #[test]
    fn where_the_file_is_stands_apart() {
        let file = menus(About::default()).swap_remove(0).1;
        let names: Vec<_> = file.iter().map(|e| e.as_ref().map(|e| e.name)).collect();
        let at = names.iter().position(|n| *n == Some("Save as images...")).unwrap();
        assert_eq!(names[at + 1..at + 6], [None, Some("Copy path"), Some(super::SHOW), None, Some("Print...")]);
    }

    #[test]
    fn menus_are_in_order() {
        for (name, entries) in [false, true].into_iter().flat_map(|yes| menus(About { single: yes, locked: yes })) {
            assert!(entries.first().is_some_and(|e| e.is_some()) && entries.last().is_some_and(|e| e.is_some()), "{name}");
            for entry in entries.into_iter().flatten() {
                assert!(crate::style::has_icon(entry.icon), "{}", entry.icon);
            }
        }
    }
}
