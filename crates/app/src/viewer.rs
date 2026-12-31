//! The main window: page view, thumbnails, search, selection and the toolbar.
mod about;
mod arrange;
mod attachments;
mod beside;
mod bookmarks;
mod page_marks;
mod certificate;
mod color;
mod comments;
mod compress;
mod crop;
#[cfg(target_os = "macos")]
mod drag_out;
mod edit;
mod edit_text;
mod finder;
mod float;
mod form_maker;
mod forms;
mod group;
mod images;
mod hints;
mod layers;
mod links;
mod markup;
pub mod menu;
mod ocr;
mod page_size;
mod pages;
pub mod recent;
mod redact;
mod repeated;
#[cfg(not(target_family = "wasm"))]
mod recovery;
mod details;
mod password;
mod popup;
mod running;
mod shelf;
mod signature;
mod tab;
mod spelling;
mod steps;
mod split;
mod stamps;
mod watermark;
mod wheel_button;
mod word;

use crate::bench::Bench;
pub use recent::OpenRecent;
#[cfg(not(target_family = "wasm"))]
pub use tab::Moved;
pub use tab::TabEvent;
use comments::{Scrolled, Side};
use crate::field::{Cut, Field, FieldEvent, Placed};
use crate::frame;
use crate::open::{Asks, Key};
use crate::touch::{self, Hold};
use crate::platform::{self, Chosen};
use crate::settings::{Acceleration, Appearance, History, HomeEnd, PageMarks, SIDEBAR_WIDTH, SIDEBAR_WIDTHS, Settings, Sidebar, Smooth, Spelling, ToolsSide, WheelButton, Zoom};
use crate::style::{Look, Theme, bind, boxed, icon_button, icon_button_for, options, text_button, text_cursor, tip};
use gpui::{prelude::FluentBuilder, *};
use pdfrond::{Bookmark, Document, Link, PageText, Target};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;
#[cfg(not(target_family = "wasm"))]
use std::time::Instant;
#[cfg(target_family = "wasm")]
use web_time::Instant;

actions!(
    pdfrond,
    [
        Open, Print, Find, FindNext, FindPrevious, FindReplace, CopyText, SelectAll, ZoomIn, ZoomOut, ActualSize, FitWidth, FitPage, OneColumn, TwoColumns, ThreeColumns, FourColumns, NewDocument, NewWindow, Quit, ToggleSidebar,
        LineUp, LineDown, ScrollLeft, ScrollRight, PageUp, PageDown, FirstPage, LastPage, Dismiss, Close, Back, Forward, Home, End, ToPage, DeleteAnnotations, Flatten, FindAction, ShowSettings,
        Highlight, Underline, TextBox, Markup, PastePicture, Remove, Save, SaveAs, SaveClean, SaveWord, SaveImages, SplitFile, AddAttachment, SetPassword, Compress, Undo, Redo, UndoTyping, RedoTyping, RotateRight, RotateLeft, Confirm,
        ShowInFolder, CopyPath, ShowAbout, ShowLicences, ShowPrivacy, ShowSource, ShowDocument, RemovePersonal, Recognize, Redact, AddSignature, AddStamp, SignWithCertificate, AddPageNumbers, EditHeaderFooter, EditWatermark, CropPages, AddLink,
        Bold, Italic, EditText, Hide, HideOthers, ShowAll, Minimize, ZoomWindow, FullScreen, NewTab, NextTab, PreviousTab, ReopenTab, ShowRecent, CloseWindow, AddTextBox
    ]
);

pub fn keys(cx: &App) -> Vec<KeyBinding> {
    macro_rules! bind {
        ($context:expr, $($key:literal $action:ident),* $(,)?) => { vec![$(bind($key, Box::new($action), $context, cx)),*] };
    }
    let mut keys = bind![
        None, "secondary-o" Open, "secondary-p" Print, "secondary-f" Find, "secondary-alt-f" FindReplace, "secondary-g" FindNext,
        "secondary-shift-g" FindPrevious, "f3" FindNext, "shift-f3" FindPrevious, "secondary-=" ZoomIn,
        "secondary-+" ZoomIn, "secondary--" ZoomOut, "secondary-0" ActualSize, "secondary-1" ActualSize,
        "secondary-2" FitWidth, "secondary-3" FitPage, "secondary-b" ToggleSidebar, "f4" ToggleSidebar, "f6" Markup, "secondary-," ShowSettings,
        "secondary-s" Save, "secondary-shift-s" SaveAs, "secondary-]" RotateRight, "secondary-[" RotateLeft,
        "secondary-alt-g" ToPage, "secondary-k" FindAction, "secondary-b" Bold, "secondary-i" Italic,
    ];
    // Browsers have these keys for their own tabs and windows.
    if crate::tabs::are_shown() {
        keys.extend(bind![None, "secondary-q" Quit, "secondary-shift-n" NewWindow, "secondary-w" Close, "secondary-shift-w" CloseWindow, "secondary-n" NewDocument,
            "secondary-t" NewTab, "secondary-shift-t" ReopenTab, "ctrl-tab" NextTab, "ctrl-shift-tab" PreviousTab]);
    }
    #[cfg(target_os = "macos")]
    keys.extend(bind![None, "cmd-shift-]" NextTab, "cmd-shift-[" PreviousTab]);
    keys.extend(bind![
        Some("Pages"), "secondary-c" CopyText, "secondary-x" Cut, "secondary-a" SelectAll, "up" LineUp, "down" LineDown,
        "left" ScrollLeft, "right" ScrollRight, "pageup" PageUp, "pagedown" PageDown, "shift-space" PageUp,
        "space" PageDown, "home" Home, "end" End, "secondary-home" FirstPage, "secondary-end" LastPage,
        "escape" Dismiss, "alt-left" Back, "alt-right" Forward, "secondary-z" Undo, "secondary-shift-z" Redo, "secondary-y" Redo, "enter" Confirm,
        "secondary-u" Underline, "secondary-shift-k" AddLink, "t" TextBox, "delete" Remove, "backspace" Remove,
    ]);
    keys.extend(bind![Some("Field"), "secondary-z" UndoTyping, "secondary-shift-z" RedoTyping, "secondary-y" RedoTyping]);
    // A browser asks before it shows the clipboard, unless it does the pasting itself. See `platform::on_paste`.
    #[cfg(not(target_family = "wasm"))]
    keys.extend(bind![Some("Pages"), "secondary-v" PastePicture]);
    // On a Mac, Cmd+H hides the app, or the browser.
    let highlight = if Modifiers::secondary_key(cx).platform { "ctrl-cmd-h" } else { "ctrl-h" };
    keys.push(bind(highlight, Box::new(Highlight), Some("Pages"), cx));
    #[cfg(target_os = "macos")]
    keys.extend(bind![None, "cmd-h" Hide, "alt-cmd-h" HideOthers, "cmd-m" Minimize, "ctrl-cmd-f" FullScreen]);
    keys
}

/// How fast things glide to their places: after a tenth of a second, an eighth of the way is left.
pub const GLIDING: f32 = 21.0;
const TOOLBAR: f32 = 44.0;
/// About how wide the bar with the tools is.
const TOOLS: f32 = 558.0;
/// The size of the text of the app.
const TEXT: f32 = 13.0;
/// Where the view was, to go back to.
#[derive(Clone, Copy)]
struct Stop {
    page: usize,
    /// The points above the view on the page, and how far it was scrolled sideways.
    above: f32,
    across: f32,
    zoom: f32,
    fit: Option<Fit>,
}

/// What the zoom can follow.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Fit {
    Width,
    Page,
}

/// Below this width the toolbar leaves out what the menu has too.
const NARROW: f32 = 900.0;
/// Below this one it only has what is needed most, and the sidebar goes over the pages, as on a phone.
const SMALL: f32 = 640.0;
const GAP: f32 = 16.0;
/// The least that it gets, as it shrinks with pages that are smaller than usual.
const LEAST_GAP: f32 = 3.0;
const SCROLLBAR: f32 = 12.0;
/// How much of the sidebar's width is not for thumbnails, and of the height of each of its rows.
const THUMB_MARGIN: (f32, f32) = (56.0, 38.0);
/// The sidebar has one more thumbnail in a row for each time that it is this wide, up to a number.
const THUMB_ROOM: f32 = 150.0;
const MOST_IN_ROW: usize = 6;
/// Taller pages than this, for their width, get a narrower thumbnail.
const THUMB_TALLEST: f32 = 1.5;
/// How wide the edge of the sidebar is for the mouse.
const EDGE: f32 = 6.0;
/// Pixels per point at 100%.
const FULL: f32 = 96.0 / 72.0;
/// Bitmap memory to keep, for pages and for thumbnails.
const PAGE_CACHE: usize = 256 << 20;
const THUMB_CACHE: usize = 48 << 20;
/// Pages that would need more pixels than this get a sharper bitmap of just the visible part.
const MAX_PIXELS: f32 = 12e6;
/// Renders to run at once. On the web they run on the main thread, one between frames.
const JOBS: usize = if cfg!(target_family = "wasm") { 1 } else { 4 };

/// Three dots, for a page that takes long to draw.
fn waiting(id: impl Into<ElementId>, size: f32) -> Stateful<Div> {
    let dot = || div().size(px(size)).rounded_full().bg(rgb(0x9a9a9a));
    div().id(id).flex().gap(px(size)).children([dot(), dot(), dot()])
}

/// Most pages are there before this shows anything, so that nothing flashes up.
fn fade(sign: Stateful<Div>) -> impl IntoElement {
    let seconds = std::time::Duration::from_secs_f32;
    let steps = vec![Animation::new(seconds(0.6)), Animation::new(seconds(1.4)).repeat()];
    sign.with_animations("fade", steps, |sign, step, at| {
        sign.opacity(if step == 0 { 0.0 } else { 0.9 * (1.0 - (2.0 * at - 1.0).abs()) })
    })
}

/// How many pictures the graphics card had no room for so far.
fn refused() -> u64 {
    #[cfg(target_os = "linux")]
    return gpui_renderer_wgpu::missing::total();
    #[cfg(not(target_os = "linux"))]
    0
}

struct Bitmap {
    image: Arc<RenderImage>,
    /// Pixels per point.
    scale: f32,
    /// The part of the page shown, in pixels at `scale`: x, y, width, height.
    area: [u32; 4],
    used: u64,
    /// The number of the edit it shows. An older one is shown until the new one is drawn.
    edit: u64,
}

impl Bitmap {
    fn bytes(&self) -> usize {
        self.area[2] as usize * self.area[3] as usize * 4
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Job {
    Page(usize),
    /// The visible part of a page that is too large to render whole.
    Detail(usize),
    Thumb(usize),
    Text(usize),
}

enum Done {
    Bitmap(Bitmap),
    /// With the number of the edit it belongs to.
    Text(PageText, Vec<Link>, u64),
    Failed,
}

/// A place between two characters: page, then position on it.
type Place = (usize, usize);

struct Password {
    file: Option<edit::Opening>,
    /// Or files whose pages are being added, of which the first one needs it.
    adding: Option<pages::Adding>,
    /// Whether the field for it still has to get the focus.
    begins: bool,
    asks: Asks,
    /// What was wrong with the last one.
    wrong: Option<&'static str>,
}

#[derive(Default)]
struct Search {
    open: bool,
    /// Whether there is a field for what to put there instead, and whether that goes on now.
    replaces: bool,
    replacing_now: bool,
    hits: BTreeMap<usize, Vec<Range<usize>>>,
    /// How far down its page each of them is.
    places: BTreeMap<usize, Vec<f32>>,
    /// The page and index of the hit being shown.
    current: Option<(usize, usize)>,
    running: Option<Task<()>>,
}

/// What is found on a page, and how far down each is.
fn find_on(text: &PageText, query: &str) -> (Vec<Range<usize>>, Vec<f32>) {
    let hits = text.find(query);
    let places = hits.iter().map(|h| text.rects(h.clone()).first().map_or(0.0, |r| (r[1] + r[3]) / 2.0)).collect();
    (hits, places)
}

impl Search {
    fn count(&self) -> usize {
        self.hits.values().map(Vec::len).sum()
    }
}

/// Where the scroll bar of a list is, if not everything fits.
fn scrollbar_of(list: &Scrolled) -> Option<Bounds<Pixels>> {
    let (area, most) = (list.bounds(), list.max_offset().y);
    if most <= px(0.0) || area.size.height <= px(0.0) {
        return None;
    }
    let view = area.size.height;
    let height = (view * (view / (view + most))).max(px(36.0));
    let top = area.top() + (view - height) * (-list.offset().y / most).clamp(0.0, 1.0);
    Some(Bounds::new(point(area.right() - px(SCROLLBAR), top), size(px(SCROLLBAR), height)))
}

fn scrollbar_color(held: bool, t: Theme) -> Hsla {
    t.text.opacity(if held { 0.5 } else { 0.28 })
}

/// What a drag selects: single, double and triple clicks.
#[derive(Clone, Copy, PartialEq)]
enum Unit {
    Character,
    Word,
    Line,
}

/// What is still to be scrolled after steps of a mouse wheel, in window pixels.
#[derive(Default)]
struct Coast {
    pages: (f32, f32),
    thumbs: f32,
    last: Option<Instant>,
}

/// After a tenth of a second, a fifth of the way is left.
const COAST: f32 = 16.0;

#[derive(Clone, Copy, PartialEq)]
enum List {
    Sidebar,
    /// In a panel over the pages.
    Panel,
}

#[derive(Clone, Copy, PartialEq)]
enum Drag {
    /// Selecting text in whole units, starting with this one.
    Select(Unit, (Place, Place)),
    /// Dragging the scroll bar, holding it this far below its top.
    Scrollbar(f32),
    /// The same for the sidebar's.
    ListScrollbar(List, f32),
    /// Changing the width of the sidebar, holding it this far left of its edge.
    SidebarEdge(f32),
    /// Moving, drawing or changing something on a page.
    Markup,
    /// Moving pages in the sidebar, or only pressing on this one, from a position.
    Pages(usize, Point<Pixels>),
    /// The same for a bookmark.
    Bookmark(u32, Point<Pixels>),
    /// Moving the frame for cropping, on this page.
    Crop(usize),
    /// Moving something of the header or footer on this page, or selecting its text.
    Lines(usize),
}

/// How far the sidebar is out, from 0 to 1.
struct Slide {
    open: f32,
    goal: f32,
    moved: Instant,
    /// The number of the document, whether there is one, and whether the window is small.
    kind: (u64, bool, bool),
}

struct Toast {
    text: SharedString,
    there: f32,
    moved: Instant,
}

/// How long a message stays once the mouse leaves it.
const LINGER: std::time::Duration = std::time::Duration::from_secs(2);

pub struct Viewer {
    focus: FocusHandle,
    document: Option<Arc<Document>>,
    versions: edit::Versions,
    markup: markup::Markup,
    comments: comments::Comments,
    float: Option<float::Float>,
    group: group::Group,
    /// For the size of text and pens.
    size_field: Entity<Field>,
    /// The shape of the mouse over something that can be changed.
    cursor: Option<CursorStyle>,
    /// What is dragged on a page goes to the mouse with the next frame.
    move_waits: bool,
    name: SharedString,
    path: Option<PathBuf>,
    /// The picture or Word file that the document was made from, until it is saved as a PDF.
    source: Option<PathBuf>,
    message: Option<SharedString>,
    /// The message as it is on screen, also while it goes away.
    toast: Option<Toast>,
    /// Whether the mouse is over it.
    toast_held: bool,
    /// Counts messages.
    said: u64,
    /// The message, by its number, that is about something saved here.
    saved_at: Option<(u64, PathBuf)>,
    password: Option<Password>,
    password_field: Entity<Field>,
    color_field: Entity<Field>,
    certificate_field: Entity<Field>,
    title_field: Entity<Field>,
    /// Whether the title is being changed.
    titling: bool,
    about: Option<about::About>,
    /// How many pages of a version of the document are scans.
    scans: Option<(Arc<Document>, usize)>,
    licence_scroll: UniformListScrollHandle,
    /// The one of all licences while a single one is shown.
    licences_at: UniformListScrollHandle,
    /// Page sizes in points, and the top of each page without gaps.
    sizes: Vec<(f32, f32)>,
    tops: Vec<f32>,
    /// The top of each thumbnail in units of their width, without margins, and the bottom of the last.
    thumb_tops: Vec<f32>,
    /// With several in a row: the top of each row for thumbnails of width 1, by how many are in a row.
    thumb_rows: Vec<Vec<f32>>,
    widest: f32,
    /// Logical pixels per point.
    pub zoom: f32,
    /// What the zoom follows, if anything.
    fit: Option<Fit>,
    /// How many pages are in a row, if there are that many.
    columns: usize,
    /// The page of a row that was gone to or pressed last. The other one is just as visible.
    aimed: usize,
    /// What a document was opened with. Until it is zoomed or scrolled, it follows the size of the window.
    opened_zoom: f32,
    scroll: (f32, f32),
    /// The corner of the window's content, inside any frame drawn here.
    corner: (f32, f32),
    /// The size of the window's content.
    content: (f32, f32),
    settings_open: bool,
    signing: Option<signature::Signing>,
    /// The size of the page area, as of the last frame.
    view: (f32, f32),
    pixels: f32,
    /// How many edits there were.
    edits: u64,
    /// The last edit of each page that has any.
    edited: HashMap<usize, u64>,
    pages: HashMap<usize, Bitmap>,
    details: HashMap<usize, Bitmap>,
    thumbs: HashMap<usize, Bitmap>,
    texts: HashMap<usize, Arc<PageText>>,
    /// Pages whose text and links are of an older version.
    stale_texts: HashSet<usize>,
    pending: HashSet<Job>,
    failed: HashSet<Job>,
    retired: Vec<Arc<RenderImage>>,
    /// The form fields of pages.
    fields: HashMap<usize, Arc<Vec<pdfrond::FormField>>>,
    /// The field, by page and number, whose choices are shown.
    form_menu: Option<(usize, usize)>,
    spelling: spelling::Checked,
    #[cfg(not(target_family = "wasm"))]
    keeper: recovery::Keeper,
    picked: pages::Picked,
    /// Chosen pages that are being dragged out of the window.
    #[cfg(target_os = "macos")]
    leaving: Option<drag_out::Leaving>,
    /// The panel for the size of pages.
    resizing: Option<page_size::Resizing>,
    detailing: Option<details::Detailing>,
    /// The panel for the password of the file.
    locking: Option<password::Locking>,
    /// The panel that saves a compressed copy.
    compressing: Option<compress::Compressing>,
    stamping: Option<stamps::Stamping>,
    /// What the tools for signatures, stamps and images offer.
    shelf: Option<shelf::Shelf>,
    splitting: Option<split::Splitting>,
    imaging: Option<images::Imaging>,
    finder: Option<finder::Finder>,
    exporting: Option<images::Exporting>,
    /// The panel beside the pages.
    beside: Option<beside::Beside>,
    /// The header and footer, or the watermark, while they are changed.
    repeated: Option<repeated::Repeated>,
    /// The fields that these had until a moment ago, one of which may still have the focus.
    left_fields: Vec<FocusHandle>,
    glide: pages::Glide,
    coast: Coast,
    arrange: arrange::Arrange,
    maker: form_maker::FormMaker,
    redaction: redact::Redaction,
    typed: edit_text::Typed,
    certifying: Option<certificate::Certifying>,
    /// The certificate signatures of the document.
    signed: Vec<certificate::Signed>,
    /// Recognising text, while that goes on.
    recognition: Option<Arc<ocr::Progress>>,
    /// Page pictures that were just replaced, with the frames since and how many pictures the graphics card had refused.
    /// They stay below the new ones until those are sure to show.
    replaced: HashMap<usize, (Bitmap, u8, u64)>,
    clock: u64,
    /// Changes with the document, so that late results for an old one are dropped.
    generation: u64,
    /// The number of the last file chosen to open.
    opening: u64,
    /// Whether that is still on its way, so that this tab is not free for another file.
    is_opening: bool,
    sidebar: bool,
    /// The same where it goes over the pages. It never starts like that, as it would cover them.
    sidebar_over: bool,
    slide: Slide,
    /// Whether the document is locked, as of the last version that was looked at.
    has_password: bool,
    attached: attachments::Attached,
    layers: layers::Layers,
    /// The same for thumbnails and bookmarks, so that switching moves nothing.
    sidebar_size: f32,
    thumb_scroll: ScrollHandle,
    bookmark_scroll: UniformListScrollHandle,
    thumb_range: Range<usize>,
    shown_page: usize,
    bookmarks: Vec<Bookmark>,
    /// The bookmarks whose contents are shown, by id.
    unfolded: HashSet<u32>,
    marking: bookmarks::Marking,
    linking: links::Linking,
    popup: Option<popup::Popup>,
    /// What the sidebar shows.
    side: Side,
    /// Whether the list with the rest of that is open, and the mouse over its button.
    side_list: bool,
    /// The same for the list of how many pages are in a row.
    column_list: bool,
    over_column_list: bool,
    over_side_list: bool,
    page_field: Entity<Field>,
    zoom_menu: bool,
    /// The mouse is over the button of the zoom menu.
    over_zoom: bool,
    menu: Option<menu::OpenMenus>,
    menu_focus: FocusHandle,
    /// When Alt was pressed, if nothing else was since.
    alt_since: Option<Instant>,
    zoom_field: Entity<Field>,
    search_field: Entity<Field>,
    replace_field: Entity<Field>,
    search: Search,
    selection: Option<(Place, Place)>,
    drag: Option<Drag>,
    mouse: Point<Pixels>,
    over_text: bool,
    links: HashMap<usize, Vec<Link>>,
    over_link: Option<Link>,
    /// The link the mouse was pressed on, and where. Moving away selects text instead.
    pressed_link: Option<(Link, Point<Pixels>)>,
    /// Where the view was before each jump, as a page and the points above the view on it.
    history: Vec<Stop>,
    /// And where it was before going back.
    future: Vec<Stop>,
    /// When the zoom last changed, as one gesture is many small changes.
    zoomed: Option<Instant>,
    /// A file being dragged over the window.
    dropping: Vec<PathBuf>,
    /// When the view last scrolled because of a selection past its edge.
    autoscrolled: Option<Instant>,
    /// Scrolling that goes on after a press of the wheel button.
    wheel_scroll: Option<wheel_button::WheelScroll>,
    /// Whether the mouse is over the pages rather than something above or beside them.
    over_pages: bool,
    pub bench: Option<Bench>,
    /// How high the bar with the tabs above this is, if there is one.
    pub tab_bar: Option<f32>,
    _subscriptions: Vec<Subscription>,
}

impl Viewer {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let page_field = cx.new(|cx| Field::new("", cx));
        let color_field = cx.new(|cx| Field::new("", cx));
        let size_field = cx.new(|cx| Field::new("Size", cx));
        let title_field = cx.new(|cx| Field::new("Title", cx));
        let certificate_field = cx.new(|cx| {
            let mut field = Field::new("Password", cx);
            field.masked = true;
            field
        });
        let zoom_field = cx.new(|cx| Field::new("Zoom in %", cx));
        let search_field = cx.new(|cx| Field::new("Find in document", cx));
        let replace_field = cx.new(|cx| Field::new("Replace with", cx));
        let password_field = cx.new(|cx| {
            let mut field = Field::new("Password", cx);
            field.masked = true;
            field
        });
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let markup = markup::Markup::new(cx);
        let comments = comments::Comments::new(cx);
        let [answer_field, name_field] = comments.fields();
        let marking = bookmarks::Marking::new(cx);
        let subscriptions = vec![
            cx.subscribe_in(marking.field(), window, Self::bookmark_event),
            cx.subscribe_in(&replace_field, window, Self::replace_event),
            cx.subscribe_in(answer_field, window, Self::answer_event),
            cx.subscribe_in(name_field, window, Self::name_event),
            cx.subscribe_in(markup.field(), window, Self::markup_event),
            cx.subscribe_in(&color_field, window, Self::color_event),
            cx.subscribe_in(&size_field, window, Self::size_event),
            cx.subscribe_in(&certificate_field, window, Self::certificate_event),
            cx.subscribe_in(&title_field, window, Self::title_event),
            cx.subscribe_in(&page_field, window, Self::page_field_event),
            cx.subscribe_in(&zoom_field, window, Self::zoom_field_event),
            cx.subscribe_in(&search_field, window, Self::search_event),
            cx.subscribe_in(&password_field, window, Self::password_event),
            cx.observe_window_appearance(window, |_, _, cx| cx.notify()),
        ];
        Viewer {
            focus,
            document: None,
            versions: Default::default(),
            name: "".into(),
            path: None,
            source: None,
            message: None,
            toast: None,
            toast_held: false,
            said: 0,
            saved_at: None,
            password: None,
            password_field,
            color_field,
            size_field,
            float: None,
            group: Default::default(),
            certificate_field,
            title_field,
            titling: false,
            about: platform::is_about_privacy().then_some(about::About::Privacy),
            scans: None,
            licence_scroll: UniformListScrollHandle::new(),
            licences_at: UniformListScrollHandle::new(),
            sizes: vec![],
            tops: vec![],
            thumb_tops: vec![0.0],
            thumb_rows: vec![],
            widest: 0.0,
            zoom: FULL,
            fit: None,
            columns: Settings::of(cx).columns,
            aimed: 0,
            opened_zoom: 0.0,
            scroll: (0.0, 0.0),
            corner: (0.0, 0.0),
            content: (0.0, 0.0),
            view: (0.0, 0.0),
            pixels: 1.0,
            edits: 0,
            edited: HashMap::new(),
            markup,
            comments,
            cursor: None,
            move_waits: false,
            stale_texts: HashSet::new(),
            pages: HashMap::new(),
            details: HashMap::new(),
            thumbs: HashMap::new(),
            texts: HashMap::new(),
            pending: HashSet::new(),
            failed: HashSet::new(),
            retired: vec![],
            fields: HashMap::new(),
            form_menu: None,
            spelling: Default::default(),
            #[cfg(not(target_family = "wasm"))]
            keeper: recovery::Keeper::new(),
            picked: Default::default(),
            #[cfg(target_os = "macos")]
            leaving: None,
            resizing: None,
            detailing: None,
            locking: None,
            compressing: None,
            stamping: None,
            shelf: None,
            splitting: None,
            imaging: None,
            finder: None,
            exporting: None,
            beside: None,
            repeated: None,
            left_fields: vec![],
            glide: Default::default(),
            coast: Default::default(),
            arrange: Default::default(),
            maker: form_maker::FormMaker::new(window, cx),
            redaction: Default::default(),
            typed: Default::default(),
            certifying: None,
            signed: vec![],
            recognition: None,
            replaced: HashMap::new(),
            clock: 0,
            generation: 0,
            opening: 0,
            is_opening: false,
            sidebar: Settings::of(cx).sidebar == Sidebar::Shown,
            sidebar_over: false,
            attached: attachments::Attached::new(window, cx),
            layers: Default::default(),
            has_password: false,
            slide: Slide { open: 0.0, goal: 0.0, moved: Instant::now(), kind: (u64::MAX, false, false) },
            sidebar_size: Settings::of(cx).sidebar_width,
            settings_open: false,
            signing: None,
            thumb_scroll: ScrollHandle::new(),
            bookmark_scroll: UniformListScrollHandle::new(),
            thumb_range: 0..0,
            shown_page: 0,
            bookmarks: vec![],
            marking,
            linking: Default::default(),
            popup: None,
            unfolded: HashSet::new(),
            side: Side::Pages,
            side_list: false,
            column_list: false,
            over_column_list: false,
            over_side_list: false,
            page_field,
            zoom_menu: false,
            over_zoom: false,
            menu: None,
            menu_focus: cx.focus_handle(),
            alt_since: None,
            zoom_field,
            search_field,
            replace_field,
            search: Search::default(),
            selection: None,
            drag: None,
            mouse: Point::default(),
            over_text: false,
            links: HashMap::new(),
            over_link: None,
            pressed_link: None,
            history: vec![],
            future: vec![],
            zoomed: None,
            dropping: vec![],
            autoscrolled: None,
            wheel_scroll: None,
            over_pages: false,
            bench: None,
            tab_bar: None,
            _subscriptions: subscriptions,
        }
    }

    // Opening

    fn choose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = platform::choose(platform::Files::Documents, window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let chosen = chosen.await;
            let _ = this.update_in(cx, |this, window, cx| match chosen {
                Ok(Some(file)) => this.load(file, window, cx),
                Ok(None) => {}
                Err(e) => this.say(e, cx),
            });
        })
        .detach();
    }

    pub fn say(&mut self, message: impl Into<SharedString>, cx: &mut Context<Self>) {
        let message: SharedString = message.into();
        // The end of a message is plain to see. Dots that say that something goes on stay.
        let short = message.strip_suffix('.').filter(|m| !m.ends_with('.')).map(|m| m.to_string().into());
        let message: SharedString = short.unwrap_or(message);
        // Longer for more text, and for what went wrong.
        let bad = ["Could not", "Can't"].iter().any(|b| message.starts_with(b));
        let time = std::time::Duration::from_secs_f32((4.0 + message.len() as f32 / 20.0) * if bad { 1.8 } else { 1.0 });
        // These are about something that goes on, and are replaced once it ends.
        let stays = message.ends_with("...");
        self.message = Some(message);
        self.said += 1;
        if !stays {
            self.expire(time, cx);
        }
        cx.notify();
    }

    /// The same about something that was saved. It stays longer, and has a button that shows it.
    pub fn say_saved(&mut self, message: impl Into<SharedString>, path: Option<PathBuf>, cx: &mut Context<Self>) {
        self.say(message, cx);
        if let Some(path) = path.filter(|_| cfg!(not(target_family = "wasm"))) {
            // The time that it had no longer counts.
            self.said += 1;
            self.saved_at = Some((self.said, path));
            self.expire(std::time::Duration::from_secs(12), cx);
        }
    }

    /// Shows the file in the program for files that the system has.
    pub fn show_in_folder(&self, cx: &App) {
        if let Some(path) = self.path() {
            cx.reveal_path(&std::path::absolute(path).unwrap_or(path.into()));
        }
    }

    fn copy_path(&self, cx: &mut App) {
        if let Some(path) = self.path() {
            let path = std::path::absolute(path).unwrap_or(path.into());
            cx.write_to_clipboard(ClipboardItem::new_string(path.to_string_lossy().into_owned()));
        }
    }

    fn show_saved(&mut self, cx: &mut Context<Self>) {
        if let Some((_, path)) = &self.saved_at {
            // Several files went to a folder, which opens. One file is shown in its own.
            if path.is_dir() { cx.open_with_system(path) } else { cx.reveal_path(path) }
        }
        self.message = None;
        cx.notify();
    }

    /// Takes the message away after a time, unless there is another one by then or the mouse is over it.
    fn expire(&mut self, after: std::time::Duration, cx: &mut Context<Self>) {
        let said = self.said;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(after).await;
            let _ = this.update(cx, |this, cx| {
                if this.said == said && !this.toast_held {
                    this.message = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The message to show, and how much it is there, from 0 to 1. It comes and goes smoothly.
    fn move_toast(&mut self, window: &mut Window) -> Option<(SharedString, f32)> {
        let now = Instant::now();
        if let Some(message) = &self.message {
            match &mut self.toast {
                Some(toast) => toast.text = message.clone(),
                None => self.toast = Some(Toast { text: message.clone(), there: 0.0, moved: now }),
            }
        }
        let toast = self.toast.as_mut()?;
        let goal = if self.message.is_some() { 1.0 } else { 0.0 };
        let seconds = (now - toast.moved).as_secs_f32().min(0.05);
        toast.moved = now;
        toast.there = goal + (toast.there - goal) * (-14.0 * seconds).exp();
        if (toast.there - goal).abs() < 0.01 {
            toast.there = goal;
        } else {
            window.request_animation_frame();
        }
        let shown = (toast.text.clone(), toast.there);
        if goal == 0.0 && shown.1 == 0.0 {
            // Its room is gone, so nothing says that the mouse left it.
            (self.toast, self.toast_held) = (None, false);
            return None;
        }
        Some(shown)
    }

    /// Opens a file dropped on the window, or adds it to the page if it is a picture.
    pub fn dropped(&mut self, file: Chosen, window: &mut Window, cx: &mut Context<Self>) {
        if self.document.is_none() {
            return self.load(file, window, cx);
        }
        let read = cx.background_executor().spawn(async move { (markup::read_picture(&file.data), file) });
        cx.spawn_in(window, async move |this, cx| {
            let (picture, file) = read.await;
            let _ = this.update_in(cx, |this, window, cx| match picture {
                Some(picture) if this.document.is_some() => this.place_picture(&picture, cx),
                _ => this.load(file, window, cx),
            });
        })
        .detach();
    }

    pub fn load(&mut self, file: Chosen, window: &mut Window, cx: &mut Context<Self>) {
        if self.tab_bar.is_some() && !self.is_empty() {
            return cx.emit(TabEvent::Open(Cell::new(Some(file))));
        }
        self.unless_modified(edit::After::Open(file), window, cx);
    }

    fn try_open(&mut self, mut opening: edit::Opening, key: Key, window: &mut Window, cx: &mut Context<Self>) {
        self.opening += 1;
        self.is_opening = true;
        let number = self.opening;
        let data = std::mem::take(&mut opening.file.data);
        let origin = crate::open::Origin::of(&opening.file);
        let from = origin.clone();
        let executor = cx.background_executor().clone();
        let open = move |data: Vec<u8>| async move {
            // Opening takes the data, so keep a copy in case it needs a password.
            let encrypted = data.windows(8).any(|w| w == b"/Encrypt") || pdfrond::office::is_locked(&data);
            let copy = if encrypted { data.clone() } else { vec![] };
            let opened = crate::open::document(data, &from, &key, markup::read_picture).map(|(document, is_picture)| {
                let bookmarks = document.bookmarks();
                let signed = certificate::describe(&document);
                (document, bookmarks, is_picture, signed)
            });
            (opened, copy, key)
        };
        cx.spawn_in(window, async move |this, cx| {
            crate::open::prepare(&data, &origin).await;
            let (result, data, key) = executor.spawn(open(data)).await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                // Another file was chosen since.
                _ if this.opening != number => {}
                Ok((document, bookmarks, picture, signed)) => {
                    this.is_opening = false;
                    this.password = None;
                    this.finish_markup(cx);
                    let same = match (&this.document, &opening.instead_of) {
                        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                        (a, b) => a.is_none() && b.is_none(),
                    };
                    let after = edit::After::Show(Box::new(edit::Opened { file: opening.file, document, bookmarks, picture, signed }));
                    // The changes there were at the start may go, but not any made since.
                    if same { this.go_on(after, window, cx) } else { this.unless_modified(after, window, cx) }
                }
                Err(e) => match key.missing(&e) {
                    Some((asks, wrong)) => {
                        this.is_opening = false;
                        opening.file.data = data;
                        this.password = Some(Password { file: Some(opening), adding: None, begins: false, asks, wrong });
                        this.password_field.update(cx, |f, cx| {
                            f.set_text("", cx);
                            f.take_focus(window, cx);
                        });
                        cx.notify();
                    }
                    None => {
                        this.is_opening = false;
                        this.say(format!("Could not open {}: {}", opening.file.name, e.0), cx)
                    }
                },
            });
        })
        .detach();
    }

    /// Works out where the pages go.
    fn lay_out(&mut self, document: &Document) {
        self.sizes = (0..document.page_count()).map(|i| document.page_size(i)).collect();
        let mut top = 0.0;
        self.tops = Vec::with_capacity(self.sizes.len());
        for row in self.sizes.chunks(self.in_row()) {
            self.tops.extend(row.iter().map(|_| top));
            top += row.iter().map(|s| s.1).fold(0.0, f32::max);
        }
        self.thumb_tops = vec![0.0];
        let tall: Vec<f32> = self.sizes.iter().map(|(w, h)| (h / w.max(1.0)).min(THUMB_TALLEST)).collect();
        // Each row is as high as the tallest page in it.
        let rows = |count: usize| {
            let heights = tall.chunks(count.max(1)).map(|row| row.iter().copied().fold(0.0, f32::max));
            std::iter::once(0.0).chain(heights.scan(0.0, |top, h| { *top += h; Some(*top) })).collect()
        };
        self.thumb_rows = (0..=MOST_IN_ROW).map(rows).collect();
        for (w, h) in &self.sizes {
            self.thumb_tops.push(self.thumb_tops.last().unwrap_or(&0.0) + (h / w.max(1.0)).min(THUMB_TALLEST));
        }
        self.widest = self.sizes.iter().map(|s| s.0).fold(0.0, f32::max);
    }

    fn show(&mut self, opened: edit::Opened, window: &mut Window, cx: &mut Context<Self>) {
        let edit::Opened { file, document, bookmarks, picture, signed } = opened;
        self.name = file.name.into();
        let folder = file.path.as_deref().and_then(platform::folder);
        if folder.is_some() && folder != Settings::of(cx).folder {
            // Not worth a message if it can not be stored.
            let _ = Settings::change(cx, |s| s.folder = folder.clone());
        }
        // A picture is not where its document is saved.
        (self.path, self.source) = if picture { (None, file.path) } else { (file.path, None) };
        self.message = None;
        // They were for the other document.
        self.titling = false;
        self.detailing = None;
        self.about.take_if(|a| *a == about::About::Document);
        self.generation += 1;
        self.lay_out(&document);
        self.document = Some(Arc::new(document));
        self.remember_file(cx);
        self.reset_versions(file.stamp);
        #[cfg(not(target_family = "wasm"))]
        if self.was_recovered() {
            self.versions.mark_unsaved();
        }
        self.versions.picture = picture.then_some(folder);
        self.edited.clear();
        self.fields.clear();
        self.form_menu = None;
        self.picked = Default::default();
        self.resizing = None;
        self.locking = None;
        self.compressing = None;
        self.stamping = None;
        self.splitting = None;
        self.imaging = None;
        self.finder = None;
        self.beside = None;
        self.drop_repeated(cx);
        self.glide = Default::default();
        self.arrange.leave();
        self.maker.leave();
        self.redaction = Default::default();
        self.marking.reset();
        self.linking = Default::default();
        self.popup = None;
        self.certifying = None;
        if let Some(summary) = certificate::summary(&signed) {
            self.say(summary, cx);
        }
        self.signed = signed;
        self.stop_recognition(cx);
        self.reset_markup(cx);
        self.group.clear();
        let replaced = self.replaced.drain().map(|(page, (bitmap, ..))| (page, bitmap));
        let bitmaps = self.pages.drain().chain(self.details.drain()).chain(self.thumbs.drain()).chain(replaced);
        self.retired.extend(bitmaps.map(|(_, b)| b.image));
        self.texts.clear();
        self.links.clear();
        self.stale_texts.clear();
        self.over_link = None;
        self.pressed_link = None;
        self.history.clear();
        self.future.clear();
        self.unfolded = bookmarks.iter().filter(|b| b.open).map(|b| b.id).collect();
        if self.side == Side::Bookmarks && bookmarks.is_empty() {
            self.side = Side::Pages;
        }
        self.bookmarks = bookmarks;
        self.reset_comments(cx);
        self.pending.clear();
        self.failed.clear();
        self.selection = None;
        self.drag = None;
        self.search = Search::default();
        self.zoom_menu = false;
        self.scroll = (0.0, 0.0);
        // It would cover what was just opened.
        self.done_with_sidebar();
        let zoom = Settings::of(cx).zoom;
        self.fit = (zoom == Zoom::Width).then_some(Fit::Width);
        // Before the first frame there is no size yet, and that frame does this instead.
        if self.content.0 > 0.0 {
            self.measure();
            self.zoom = self.first_zoom(zoom);
        }
        self.opened_zoom = self.zoom;
        self.thumb_scroll.set_offset(Point::default());
        self.coast = Default::default();
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn password_event(&mut self, _: &Entity<Field>, event: &FieldEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            FieldEvent::Tab { .. } => {}
            FieldEvent::Enter { .. } => self.unlock(window, cx),
            FieldEvent::Escape => self.close_password(window, cx),
            FieldEvent::Changed => {}
        }
    }

    fn unlock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let password = self.password_field.read(cx).text().to_string();
        let certificate = match self.password.as_ref().map(|p| &p.asks) {
            // Its own password can be empty.
            Some(Asks::Certificate(Some(file))) => Some(file.clone()),
            Some(Asks::Password) if !password.is_empty() => None,
            _ => return,
        };
        let key = Key { password, certificate };
        if let Some(opening) = self.password.as_mut().and_then(|p| p.file.take()) {
            self.try_open(opening, key, window, cx);
        } else if let Some(adding) = self.password.as_mut().and_then(|p| p.adding.take()) {
            self.add_files(adding, key, cx);
        }
    }

    /// Chooses the certificate that opens the file.
    fn choose_opener(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = platform::choose(platform::Files::Certificates, window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let chosen = chosen.await;
            let _ = this.update_in(cx, |this, window, cx| match (chosen, &mut this.password) {
                (Ok(Some(chosen)), Some(Password { asks: Asks::Certificate(file), wrong, .. })) => {
                    (*file, *wrong) = (Some((chosen.name, chosen.data.into())), None);
                    this.password_field.update(cx, |f, cx| {
                        f.set_text("", cx);
                        f.take_focus(window, cx);
                    });
                    cx.notify();
                }
                (Err(e), _) => this.say(e, cx),
                _ => {}
            });
        })
        .detach();
    }

    fn close_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(mut adding) = self.password.take().and_then(|p| p.adding) {
            // The others can still be added.
            adding.skip();
            self.add_files(adding, Key::default(), cx);
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn print(&mut self, cx: &mut Context<Self>) {
        if self.has_open_redactions(cx) {
            return;
        }
        self.finish_markup(cx);
        let Some(document) = &self.document else { return };
        // Other programs do the printing, and only know the layers as the file has them.
        let document = match document.with_layers_as_shown() {
            Ok(printed) => Arc::new(printed),
            Err(e) => return self.say(format!("Could not print: {}", e.0), cx),
        };
        let done = platform::print(self.name.to_string(), document, cx);
        cx.spawn(async move |this, cx| {
            if let Err(e) = done.await {
                let _ = this.update(cx, |this, cx| this.say(e, cx));
            }
        })
        .detach();
    }

    // Where things are

    fn top(&self, page: usize) -> f32 {
        self.tops[page] * self.zoom + (self.row(page) + 1) as f32 * self.gap()
    }

    /// The room between pages.
    fn gap(&self) -> f32 {
        (GAP * (self.zoom / FULL).min(1.0)).max(LEAST_GAP)
    }

    fn in_row(&self) -> usize {
        self.columns.min(self.sizes.len()).max(1)
    }

    fn row(&self, page: usize) -> usize {
        page / self.in_row()
    }

    /// How wide a full row is, with pages as wide as the widest.
    fn row_width(&self) -> f32 {
        let count = self.in_row() as f32;
        count * self.widest * self.zoom + (count - 1.0) * self.gap()
    }

    /// The pages that are in a row with one, and itself.
    fn row_of(&self, page: usize) -> Range<usize> {
        let (start, count) = (self.row(page) * self.in_row(), self.in_row());
        start..(start + count).min(self.sizes.len())
    }

    fn height(&self) -> f32 {
        let Some(last) = self.sizes.len().checked_sub(1) else { return 0.0 };
        let high = self.sizes[self.row_of(last)].iter().map(|s| s.1).fold(0.0, f32::max);
        self.top(last) + high * self.zoom + self.gap() + self.repeated.as_ref().map_or(0.0, |r| r.below)
    }

    /// The last one, if there are several in a row.
    fn page_at(&self, y: f32) -> usize {
        let (mut low, mut high) = (0, self.sizes.len());
        while high - low > 1 {
            let middle = (low + high) / 2;
            if self.top(middle) <= y { low = middle } else { high = middle }
        }
        low
    }

    fn visible(&self) -> Range<usize> {
        if self.sizes.is_empty() {
            return 0..0;
        }
        self.row_of(self.page_at(self.scroll.1)).start..self.page_at(self.scroll.1 + self.view.1) + 1
    }

    /// The page that takes up most of the view, or the first of several that do.
    fn current_page(&self) -> usize {
        let shown = |p: usize| {
            let top = self.top(p) - self.scroll.1;
            // Whole pixels, so that pages of the same size count as equal.
            ((top + self.sizes[p].1 * self.zoom).min(self.view.1) - top.max(0.0)).round() as i32
        };
        let page = self.visible().rev().max_by_key(|p| shown(*p)).unwrap_or(0);
        if self.row_of(page).contains(&self.aimed) { self.aimed } else { page }
    }

    /// The left and top of a page within the view, on whole device pixels so it stays sharp.
    fn place(&self, page: usize) -> (f32, f32) {
        let snap = |v: f32| (v * self.pixels).round() / self.pixels;
        // In the middle of its column.
        let (cell, column) = (self.widest * self.zoom, page % self.in_row());
        let left = (self.view.0 - self.row_width()) / 2.0 + column as f32 * (cell + self.gap());
        let x = left + (cell - self.sizes[page].0 * self.zoom) / 2.0 - self.scroll.0;
        (snap(x), snap(self.top(page) - self.scroll.1))
    }

    /// Whether the window is as small as that of a phone.
    fn is_small(&self) -> bool {
        self.content.0 < SMALL
    }

    fn shows_sidebar(&self) -> bool {
        self.document.is_some() && if self.is_small() { self.sidebar_over } else { self.sidebar }
    }

    /// How wide the sidebar is while it shows.
    fn sidebar_shown_width(&self) -> f32 {
        // In a small window it takes at most half, but gets its size back when the window grows.
        self.sidebar_size.min(self.content.0 * if self.is_small() { 0.8 } else { 0.5 })
    }

    /// What the sidebar takes from the pages.
    fn sidebar_width(&self) -> f32 {
        if self.is_small() { 0.0 } else { self.sidebar_shown_width() * self.slide.open }
    }

    /// Moves the sidebar in or out a little after it was toggled. For another document it is there at once.
    fn slide_sidebar(&mut self, window: &mut Window) {
        let now = Instant::now();
        let goal = if self.shows_sidebar() { 1.0 } else { 0.0 };
        let kind = (self.generation, self.document.is_some(), self.is_small());
        let slide = &mut self.slide;
        let seconds = if slide.open == slide.goal { 1.0 / 60.0 } else { (now - slide.moved).as_secs_f32().min(0.05) };
        (slide.moved, slide.goal) = (now, goal);
        slide.open = goal + (slide.open - goal) * (-GLIDING * seconds).exp();
        if std::mem::replace(&mut slide.kind, kind) != kind || (slide.open - goal).abs() < 0.004 {
            slide.open = goal;
        } else {
            window.request_animation_frame();
        }
    }

    /// Closes the sidebar where it is over the pages, after something was chosen in it.
    fn done_with_sidebar(&mut self) {
        self.sidebar_over = false;
    }

    /// Changes the width of the sidebar.
    fn resize_sidebar(&mut self, width: f32) {
        let most = self.content.0 * if self.is_small() { 0.8 } else { 0.5 };
        let width = width.min(most).clamp(*SIDEBAR_WIDTHS.start(), *SIDEBAR_WIDTHS.end()).round();
        self.keep_thumbs(|this| this.sidebar_size = width);
    }

    /// Changes the size of thumbnails, keeping the same ones in view.
    fn keep_thumbs(&mut self, change: impl FnOnce(&mut Self)) {
        let above = -f32::from(self.thumb_scroll.offset().y);
        let first = self.thumb_at(above);
        let part = (above - self.thumb_top(first)) / self.thumb_high(first).max(1.0);
        change(self);
        let above = self.thumb_top(first) + part * self.thumb_high(first);
        self.thumb_scroll.set_offset(point(px(0.0), px(-above)));
    }

    /// How many thumbnails are in a row: as many as fit without being too small to tell apart.
    fn thumbs_in_row(&self) -> usize {
        ((self.sidebar_shown_width() / THUMB_ROOM) as usize).clamp(1, MOST_IN_ROW)
    }

    /// The width of the place for a thumbnail.
    fn thumb_cell(&self) -> f32 {
        let width = if self.shows_sidebar() { self.sidebar_shown_width() } else { 0.0 };
        let count = self.thumbs_in_row() as f32;
        // Besides several, there is no more room than needed beside the scroll bar.
        if count > 1.0 { (width - SCROLLBAR - 6.0) / count } else { width }
    }

    /// How wide thumbnails are.
    fn thumb_width(&self) -> f32 {
        let margin = if self.thumbs_in_row() > 1 { 12.0 } else { THUMB_MARGIN.0 };
        (self.thumb_cell() - margin).max(24.0)
    }

    /// The top of a row of several thumbnails, or the bottom of the last one.
    fn thumb_row_top(&self, row: usize) -> f32 {
        let tops = self.thumb_rows.get(self.thumbs_in_row()).map(Vec::as_slice).unwrap_or_default();
        let row = row.min(tops.len().saturating_sub(1));
        tops.get(row).copied().unwrap_or(0.0) * self.thumb_width() + row as f32 * THUMB_MARGIN.1
    }

    /// The row of several thumbnails at a height in the list.
    fn thumb_row_at(&self, y: f32) -> usize {
        let count = self.sizes.len().div_ceil(self.thumbs_in_row());
        let (mut low, mut high) = (0, count.max(1));
        while high - low > 1 {
            let middle = (low + high) / 2;
            if self.thumb_row_top(middle) <= y { low = middle } else { high = middle }
        }
        low
    }

    /// The top of a thumbnail's row in the list. For the number of pages, the bottom of the last.
    fn thumb_top(&self, page: usize) -> f32 {
        let (page, count, columns) = (page.min(self.sizes.len()), self.sizes.len(), self.thumbs_in_row());
        if columns > 1 {
            let row = if page == count { page.div_ceil(columns) } else { page / columns };
            return self.thumb_row_top(row);
        }
        self.thumb_tops[page] * self.thumb_width() + page as f32 * THUMB_MARGIN.1
    }

    /// How high the place of a thumbnail is.
    fn thumb_high(&self, page: usize) -> f32 {
        let row = page / self.thumbs_in_row();
        if self.thumbs_in_row() > 1 { self.thumb_row_top(row + 1) - self.thumb_row_top(row) } else { self.thumb_top(page + 1) - self.thumb_top(page) }
    }

    /// The left and top of the place of a thumbnail.
    fn thumb_place(&self, page: usize) -> (f32, f32) {
        let columns = self.thumbs_in_row();
        if columns == 1 || page >= self.sizes.len() {
            return (0.0, self.thumb_top(page));
        }
        (3.0 + (page % columns) as f32 * self.thumb_cell(), self.thumb_top(page))
    }

    /// The page whose thumbnail is at a height in the list, the last one if there are several.
    fn thumb_at(&self, y: f32) -> usize {
        let (mut low, mut high) = (0, self.sizes.len());
        while high - low > 1 {
            let middle = (low + high) / 2;
            if self.thumb_top(middle) <= y { low = middle } else { high = middle }
        }
        low
    }

    /// Lets the thumbnails glide as little as needed to show one.
    fn show_thumb(&mut self, page: usize, window: &Window) {
        let above = -f32::from(self.thumb_scroll.offset().y);
        let view = f32::from(self.thumb_scroll.bounds().size.height);
        let (top, bottom) = (self.thumb_top(page), self.thumb_top(page) + self.thumb_high(page));
        if view > 0.0 && !(top >= above && bottom <= above + view) {
            let to = if top < above { top } else { (bottom - view).min(top) };
            // From far away, only the last part.
            let from = above.clamp(to - view, to + view);
            self.thumb_scroll.set_offset(point(px(0.0), px(-from)));
            self.coast.thumbs = to - from;
            window.request_animation_frame();
        }
    }

    /// The zoom to open a document with.
    fn first_zoom(&self, setting: Zoom) -> f32 {
        match setting {
            Zoom::Automatic => self.width_zoom().min(FULL),
            Zoom::Width => self.width_zoom(),
            Zoom::Actual => FULL,
        }
    }

    /// Works out the size of the page area.
    fn measure(&mut self) {
        self.view = ((self.content.0 - self.sidebar_width() - self.beside_width()).max(1.0), (self.content.1 - TOOLBAR).max(1.0));
    }

    fn origin(&self) -> (f32, f32) {
        (self.corner.0 + self.sidebar_width(), self.corner.1 + TOOLBAR)
    }

    /// A window position within the page area.
    fn local(&self, p: Point<Pixels>) -> (f32, f32) {
        let o = self.origin();
        (f32::from(p.x) - o.0, f32::from(p.y) - o.1)
    }

    /// The page nearest to a window position, and the point on it.
    fn point_on_page(&self, p: Point<Pixels>) -> (usize, f32, f32) {
        let (x, y) = self.local(p);
        let last = self.page_at(self.scroll.1 + y.clamp(0.0, self.view.1));
        let from_left = x + self.scroll.0 - (self.view.0 - self.row_width()) / 2.0 + self.gap() / 2.0;
        let column = (from_left / (self.widest * self.zoom + self.gap())).max(0.0) as usize;
        let page = (self.row_of(last).start + column).min(last);
        let (left, top) = self.place(page);
        (page, (x - left) / self.zoom, (y - top) / self.zoom)
    }

    pub fn scroll_to(&mut self, x: f32, y: f32) {
        let spare = ((self.row_width() + 2.0 * self.gap() - self.view.0) / 2.0).max(0.0);
        self.coast.pages = (0.0, 0.0);
        self.scroll = (x.clamp(-spare, spare), y.clamp(0.0, (self.height() - self.view.1).max(0.0)));
    }

    pub fn scroll_by(&mut self, x: f32, y: f32) {
        self.scroll_to(self.scroll.0 + x, self.scroll.1 + y);
    }

    /// Zooms while keeping the document point under `y`, in the middle of the view, in place.
    pub fn zoom_to(&mut self, zoom: f32, y: f32) {
        self.zoom_about(zoom, self.view.0 / 2.0, y);
    }

    /// Zooms while keeping the document point under a point of the view in place.
    fn zoom_about(&mut self, zoom: f32, x: f32, y: f32) {
        if self.sizes.is_empty() {
            return;
        }
        let zoom = zoom.clamp(0.1, 64.0 / 3.0);
        let page = self.page_at(self.scroll.1 + y);
        let within = (self.scroll.1 + y - self.top(page)) / self.zoom;
        let x = x - self.view.0 / 2.0;
        let x = (self.scroll.0 + x) * zoom / self.zoom - x;
        self.zoom = zoom;
        self.scroll_to(x, self.top(page) + within * zoom - y);
    }

    /// The zoom at which the widest page fills the view.
    fn width_zoom(&self) -> f32 {
        let count = self.in_row() as f32;
        ((self.view.0 - (count + 1.0) * GAP - 2.0 * SCROLLBAR) / (count * self.widest).max(1.0)).clamp(0.1, 8.0)
    }

    /// The zoom that a page wants, together with the other in its row.
    fn fit_zoom(&self, fit: Fit, page: usize) -> f32 {
        if fit == Fit::Width {
            return self.width_zoom();
        }
        let (row, count) = (&self.sizes[self.row_of(page)], self.in_row() as f32);
        let (wide, high) = row.iter().fold((0.0_f32, 1.0_f32), |(w, h), s| (w.max(s.0), h.max(s.1)));
        // Columns are as wide as the widest page of all.
        let wide = if count > 1.0 { self.widest } else { wide };
        let across = (self.view.0 - (count + 1.0) * GAP - 2.0 * SCROLLBAR) / (count * wide).max(1.0);
        ((self.view.1 - GAP) / high).min(across).clamp(0.1, 8.0)
    }

    fn zoom_step(&mut self, up: bool, cx: &mut Context<Self>) {
        const STEPS: [f32; 17] =
            [0.1, 0.25, 0.33, 0.5, 0.67, 0.75, 0.9, 1.0, 1.1, 1.25, 1.5, 2.0, 3.0, 4.0, 6.0, 8.0, 16.0];
        let now = self.zoom / FULL;
        let step = if up {
            STEPS.iter().find(|s| **s > now * 1.01)
        } else {
            STEPS.iter().rev().find(|s| **s < now * 0.99)
        };
        if let Some(step) = step {
            self.zooming(|this| {
                this.fit = None;
                this.zoom_to(step * FULL, this.view.1 / 2.0);
            });
            cx.notify();
        }
    }

    fn go_to(&mut self, page: usize, cx: &mut Context<Self>) {
        if page < self.sizes.len() {
            self.aimed = page;
            self.scroll_to(self.scroll.0, self.top(page) - self.gap() / 2.0);
            cx.notify();
        }
    }

    fn place_now(&self) -> Stop {
        let page = self.page_at(self.scroll.1);
        Stop { page, above: (self.scroll.1 - self.top(page)) / self.zoom, across: self.scroll.0, zoom: self.zoom, fit: self.fit }
    }

    fn remember(&mut self, place: Stop) {
        self.future.clear();
        self.history.push(place);
        if self.history.len() > 100 {
            self.history.remove(0);
        }
    }

    /// Goes somewhere else, and remembers from where, if it was not there already.
    fn jump(&mut self, go: impl FnOnce(&mut Self)) {
        if self.sizes.is_empty() {
            return;
        }
        let (place, before) = (self.place_now(), self.scroll.1);
        go(self);
        if (self.scroll.1 - before).abs() >= 1.0 {
            self.zoomed = None;
            self.remember(place);
        }
    }

    /// Changes the zoom, and remembers what it was. Changes shortly after each other count as one.
    fn zooming(&mut self, change: impl FnOnce(&mut Self)) {
        if self.sizes.is_empty() {
            return;
        }
        let place = self.place_now();
        change(self);
        if (self.zoom / place.zoom - 1.0).abs() > 0.001 {
            let goes_on = self.zoomed.replace(Instant::now()).is_some_and(|last| last.elapsed().as_secs_f32() < 1.0);
            if !goes_on {
                self.remember(place);
            }
        }
    }

    /// Goes to where the view was before the last jump or zoom, or else forward again.
    fn back(&mut self, forward: bool, cx: &mut Context<Self>) {
        if self.sizes.is_empty() {
            return;
        }
        let now = self.place_now();
        let (from, to) = if forward { (&mut self.future, &mut self.history) } else { (&mut self.history, &mut self.future) };
        if let Some(stop) = from.pop() {
            to.push(now);
            self.zoomed = None;
            self.fit = stop.fit;
            // The window can have another size now.
            self.zoom = stop.fit.map_or(stop.zoom, |fit| self.fit_zoom(fit, stop.page));
            self.scroll_to(stop.across, self.top(stop.page) + stop.above * self.zoom);
            cx.notify();
        }
    }

    fn follow(&mut self, target: &Target, cx: &mut Context<Self>) {
        match target {
            Target::Address(address) => cx.open_url(address),
            Target::Page(page, height) if *page < self.sizes.len() => {
                self.picked.active = false;
                self.jump(|this| match height {
                    // A little space above, so that the heading does not touch the toolbar.
                    Some(y) if *y > 0.0 => this.scroll_to(this.scroll.0, this.top(*page) + y * this.zoom - this.gap()),
                    _ => this.go_to(*page, cx),
                });
                cx.notify();
            }
            Target::Page(..) => {}
        }
    }

    fn link_at(&self, p: Point<Pixels>) -> Option<&Link> {
        let (page, x, y) = self.point_on_page(p);
        let inside = |l: &&Link| (l.rect[0]..=l.rect[2]).contains(&x) && (l.rect[1]..=l.rect[3]).contains(&y);
        self.links.get(&page)?.iter().rev().find(inside)
    }

    // Rendering and text in the background

    fn detail_area(&self, page: usize) -> Option<(f32, [u32; 4])> {
        let scale = self.zoom * self.pixels;
        if self.page_scale(page) >= scale {
            return None;
        }
        let (left, top) = self.place(page);
        let (w, h) = (self.sizes[page].0 * scale, self.sizes[page].1 * scale);
        let side = |start: f32, view: f32, whole: f32| {
            let a = (-start * self.pixels).max(0.0);
            let b = ((view - start) * self.pixels).min(whole);
            (a.floor(), b.ceil())
        };
        let (x, y) = (side(left, self.view.0, w), side(top, self.view.1, h));
        (x.1 > x.0 && y.1 > y.0).then(|| (scale, [x.0 as u32, y.0 as u32, (x.1 - x.0) as u32, (y.1 - y.0) as u32]))
    }

    /// The scale to render a whole page at.
    fn page_scale(&self, page: usize) -> f32 {
        let (w, h) = self.sizes[page];
        (self.zoom * self.pixels).min((MAX_PIXELS / (w * h).max(1.0)).sqrt())
    }

    fn thumb_scale(&self, page: usize) -> f32 {
        let (w, h) = self.sizes[page];
        (self.thumb_width() / w.max(1.0)).min(self.thumb_width() * THUMB_TALLEST / h.max(1.0)) * self.pixels
    }

    /// The number of the last edit that changed a page.
    fn edit_of(&self, page: usize) -> u64 {
        self.edited.get(&page).copied().unwrap_or(0)
    }

    fn is_ready(&self, page: usize) -> bool {
        self.pages.get(&page).is_some_and(|b| b.scale == self.page_scale(page) && b.edit == self.edit_of(page))
    }

    fn is_sharp(&self, page: usize) -> bool {
        self.is_ready(page)
            && self.detail_area(page).is_none_or(|(scale, area)| {
                self.details.get(&page).is_some_and(|b| b.edit == self.edit_of(page) && covers(b, scale, area))
            })
    }

    pub fn all_sharp(&self) -> bool {
        self.visible().all(|p| self.is_sharp(p))
    }

    /// Starts whatever work matters most, up to the limit.
    fn request(&mut self, cx: &mut Context<Self>) {
        let Some(document) = self.document.clone() else { return };
        let visible = self.visible();
        let mut jobs: Vec<Job> = vec![];
        let page_ready = |p: usize| self.is_ready(p);
        jobs.extend(visible.clone().filter(|p| !page_ready(*p)).map(Job::Page));
        jobs.extend(visible.clone().filter(|p| page_ready(*p) && !self.is_sharp(*p)).map(Job::Detail));
        jobs.extend(visible.clone().filter(|p| !self.texts.contains_key(p) || self.stale_texts.contains(p)).map(Job::Text));
        // Until its size is settled, the old thumbnails are shown at the new size.
        if self.shows_sidebar() && !matches!(self.drag, Some(Drag::SidebarEdge(_))) {
            let ready = |p: &usize| self.thumbs.get(p).is_some_and(|b| b.scale == self.thumb_scale(*p) && b.edit == self.edit_of(*p));
            jobs.extend(self.thumb_range.clone().filter(|p| *p < self.sizes.len() && !ready(p) && (self.thumbs.len() < 40 || !self.is_held(*p))).map(Job::Thumb));
        }
        // Something blurred is there sooner than nothing. Drawing one after the other, it would only hold up the page.
        if JOBS > 1 {
            let bare = |p: &usize| !self.pages.contains_key(p) && !self.replaced.contains_key(p) && !self.thumbs.contains_key(p);
            let at = jobs.iter().take_while(|j| matches!(j, Job::Page(_))).count().min(1);
            let early: Vec<Job> = visible.clone().filter(bare).map(Job::Thumb).collect();
            jobs.retain(|j| !early.contains(j));
            jobs.splice(at..at, early);
        }
        let next = visible.end..(visible.end + 2).min(self.sizes.len());
        let before = visible.start.saturating_sub(1)..visible.start;
        jobs.extend(next.chain(before).filter(|p| !page_ready(*p)).map(Job::Page));

        for job in jobs {
            // What is on the move does not wait for pages that were only scrolled past.
            let urgent = matches!(job, Job::Page(p) | Job::Detail(p) if self.floats_on(p));
            if self.pending.len() >= JOBS + urgent as usize {
                if urgent { continue } else { break }
            }
            if self.failed.contains(&job) || !self.pending.insert(job) {
                continue;
            }
            let document = document.clone();
            let whole = |page: usize, scale: f32| {
                let side = |v: f32| (v * scale).round().max(1.0) as u32;
                (page, scale, [0, 0, side(self.sizes[page].0), side(self.sizes[page].1)])
            };
            let bitmap = match job {
                Job::Page(p) => Some(whole(p, self.page_scale(p))),
                Job::Thumb(p) => Some(whole(p, self.thumb_scale(p))),
                Job::Detail(p) => self.detail_area(p).map(|(scale, area)| (p, scale, area)),
                Job::Text(_) => None,
            };
            let (Job::Page(page) | Job::Thumb(page) | Job::Detail(page) | Job::Text(page)) = job;
            let edit = self.edit_of(page);
            let show = match (job, self.left_out(page)) {
                (Job::Page(_) | Job::Detail(_), Some(ids)) => pdfrond::Show::Without(ids),
                _ => pdfrond::Show::All,
            };
            let task = cx.background_executor().spawn(async move {
                if let Job::Text(page) = job {
                    return Done::Text(document.page_text(page), document.links(page), edit);
                }
                let render = || {
                    let (page, scale, area) = bitmap?;
                    let mut r = document.render_some(page, scale, area, show).ok()?;
                    // GPUI wants BGRA.
                    r.rgba.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
                    let frame = image::Frame::new(image::RgbaImage::from_raw(r.width, r.height, r.rgba)?);
                    Some(Bitmap { image: Arc::new(RenderImage::new([frame])), scale, area, used: 0, edit })
                };
                render().map_or(Done::Failed, Done::Bitmap)
            });
            let generation = self.generation;
            cx.spawn(async move |this, cx| {
                let done = task.await;
                let _ = this.update(cx, |this, cx| {
                    if this.generation != generation {
                        return;
                    }
                    this.pending.remove(&job);
                    this.finish(job, done);
                    cx.notify();
                });
            })
            .detach();
        }
    }

    fn finish(&mut self, job: Job, done: Done) {
        self.clock += 1;
        match (job, done) {
            (Job::Text(page), Done::Text(text, links, edit)) => {
                if edit != self.edit_of(page) {
                    // It is asked for again.
                    return;
                }
                self.stale_texts.remove(&page);
                self.links.insert(page, links);
                self.texts.insert(page, Arc::new(text));
            }
            (_, Done::Bitmap(mut bitmap)) => {
                bitmap.used = self.clock;
                let old = match job {
                    Job::Page(p) => {
                        let old = self.pages.insert(p, bitmap);
                        old.and_then(|old| self.replaced.insert(p, (old, 0, refused()))).map(|(older, ..)| older)
                    }
                    Job::Detail(p) => self.details.insert(p, bitmap),
                    Job::Thumb(p) => self.thumbs.insert(p, bitmap),
                    Job::Text(_) => None,
                };
                self.retired.extend(old.map(|b| b.image));
            }
            _ => {
                self.failed.insert(job);
            }
        }
    }

    /// Frees replaced bitmaps, and the least recently used ones past the limits.
    fn evict(&mut self, window: &mut Window) {
        let visible = self.visible();
        // After zooming out the page itself is sharp enough. An old part would only hide what changes on it.
        let needless = |p: &usize| !visible.contains(p) || self.detail_area(*p).is_none() && self.is_ready(*p);
        let gone: Vec<usize> = self.details.keys().copied().filter(needless).collect();
        self.retired.extend(gone.iter().filter_map(|p| self.details.remove(p)).map(|b| b.image));
        for (map, keep, limit) in
            [(&mut self.pages, &visible, PAGE_CACHE), (&mut self.thumbs, &self.thumb_range, THUMB_CACHE)]
        {
            let mut total: usize = map.values().map(Bitmap::bytes).sum();
            while total > limit {
                let old = map.iter().filter(|(p, _)| !keep.contains(p)).min_by_key(|(_, b)| b.used);
                let Some(page) = old.map(|(p, _)| *p) else { break };
                if let Some(b) = map.remove(&page) {
                    total -= b.bytes();
                    self.retired.push(b.image);
                }
            }
        }
        if self.texts.len() > 64 {
            self.texts.retain(|p, _| visible.contains(p));
            self.links.retain(|p, _| visible.contains(p));
        }
        let refused = refused();
        self.replaced.retain(|page, (bitmap, frames, before)| {
            *frames = if *before == refused { *frames + 1 } else { 0 };
            *before = refused;
            let needed = visible.contains(page) && *frames < 3;
            if !needed {
                self.retired.push(bitmap.image.clone());
            }
            needed
        });
        for image in self.retired.drain(..) {
            let _ = window.drop_image(image);
        }
    }

    pub fn cached(&self) -> usize {
        self.pages.values().map(Bitmap::bytes).sum()
    }

    // Selecting text

    fn selected(&self) -> Option<(Place, Place)> {
        self.selection.map(|(a, b)| if a <= b { (a, b) } else { (b, a) }).filter(|(a, b)| a != b)
    }

    /// The part of a page's text that is selected.
    fn selected_on(&self, page: usize, length: usize) -> Range<usize> {
        let Some((a, b)) = self.selected().filter(|(a, b)| (a.0..=b.0).contains(&page)) else { return 0..0 };
        let start = if a.0 == page { a.1.min(length) } else { 0 };
        let end = if b.0 == page { b.1.min(length) } else { length };
        start..end
    }

    /// The start and end of the character position, word or line nearest to a point.
    fn unit_at(&self, unit: Unit, p: Point<Pixels>) -> Option<(Place, Place)> {
        let (page, x, y) = self.point_on_page(p);
        let text = self.texts.get(&page)?;
        let range = match unit {
            Unit::Character => {
                let at = text.position(x, y);
                at..at
            }
            Unit::Word => text.word(x, y),
            Unit::Line => text.line(x, y),
        };
        Some(((page, range.start), (page, range.end)))
    }

    fn mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // GPUI would move the focus afterwards.
        window.prevent_default();
        self.mouse = e.position;
        self.coast.pages = (0.0, 0.0);
        if self.document.is_none() {
            return self.focus.focus(window, cx);
        }
        let (x, y) = self.local(e.position);
        if x >= self.view.0 - SCROLLBAR
            && let Some((top, height)) = self.scrollbar()
        {
            let grip = if (top..top + height).contains(&y) { y - top } else { height / 2.0 };
            self.drag = Some(Drag::Scrollbar(grip));
            self.drag_scrollbar(y - grip);
            return;
        }
        if self.drop_at(e.position, window, cx) {
            return;
        }
        self.focus.focus(window, cx);
        self.picked.active = false;
        self.marking.choose(None);
        self.aimed = self.point_on_page(e.position).0;
        if self.beside.is_some() {
            self.beside_down(cx);
            return cx.notify();
        }
        if self.repeated.is_some() {
            return self.repeated_down(e, window, cx);
        }
        if !self.markup_down(e, window, cx) {
            let follows = e.click_count == 1 && !e.modifiers.shift && self.markup.tool.is_none();
            self.pressed_link =
                self.link_at(e.position).filter(|_| follows).map(|l| (l.clone(), e.position));
            let (page, x, y) = self.point_on_page(e.position);
            let Some(text) = self.texts.get(&page) else { return };
            let position = (page, text.position(x, y));
            let near = text.is_near(x, y);
            let (w, h) = self.sizes[page];
            let inside = (0.0..=w).contains(&x) && (0.0..=h).contains(&y);
            // Away from text, dragging chooses what was added.
            if self.markup.tool.is_none() && inside && !near && self.pressed_link.is_none() && e.click_count == 1 && !e.modifiers.shift {
                self.start_band(page, (x, y), cx);
                return;
            }
            if e.click_count == 2 && self.markup.tool.is_none() && self.running_at(page, (x, y), window, cx) {
                window.prevent_default();
                return cx.notify();
            }
            let (unit, from) = match (e.click_count, self.selection) {
                // Between two lines, the word next to that is meant.
                (2, _) if near => (Unit::Word, None),
                (3.., _) if near => (Unit::Line, None),
                (_, Some((anchor, _))) if e.modifiers.shift => (Unit::Character, Some((anchor, anchor))),
                _ => (Unit::Character, Some((position, position))),
            };
            if let Some(from) = from.or_else(|| self.unit_at(unit, e.position)) {
                self.drag = Some(Drag::Select(unit, from));
                self.update_drag();
            }
        }
        cx.notify();
    }

    fn mouse_move(&mut self, e: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.document.is_none() {
            return;
        }
        self.mouse = e.position;
        if e.pressed_button.is_none() && self.drag.is_some() {
            // It was let go where we did not see it.
            self.pressed_link = None;
            self.end_drag(window, cx);
        }
        match self.drag {
            // Once a frame is enough, as each step makes a new version, and some mice tell where they are 1000 times a second.
            Some(Drag::Markup) if self.markup.is_dragging() => {
                if !std::mem::replace(&mut self.move_waits, true) {
                    cx.on_next_frame(window, |this, window, cx| this.catch_up(window, cx));
                }
            }
            Some(Drag::Markup) => self.markup_move(window, cx),
            Some(Drag::Crop(page)) => self.drag_crop(page, cx),
            Some(Drag::Lines(page)) => self.drag_lines(page, window, cx),
            Some(_) => {
                if let Some((_, start)) = &self.pressed_link {
                    // A slight movement still counts as a click.
                    if (e.position - *start).magnitude() < 4.0 {
                        return;
                    }
                    self.pressed_link = None;
                }
                self.update_drag();
                #[cfg(target_os = "macos")]
                self.drag_out(window, cx);
                cx.notify();
            }
            None if self.beside.is_some() || self.repeated.is_some() => {
                let cursor = self.crop_cursor(cx).or_else(|| self.lines_cursor());
                if cursor != self.cursor {
                    self.cursor = cursor;
                    cx.notify();
                }
            }
            None => {
                let (page, x, y) = self.point_on_page(e.position);
                let (left, top) = self.local(e.position);
                let inside = (0.0..self.view.0 - SCROLLBAR).contains(&left) && (0.0..self.view.1).contains(&top);
                let over = inside && self.texts.get(&page).is_some_and(|t| t.is_over(x, y));
                let link = if inside && self.markup.tool.is_none() { self.link_at(e.position).cloned() } else { None };
                let cursor = if inside { self.markup_cursor() } else { None };
                if self.is_arranging() || self.is_erasing() || self.is_editing_text() || self.is_placing() || self.has_hint() {
                    // For the outline of what is under the mouse, or of the eraser.
                    cx.notify();
                }
                if over != self.over_text || link != self.over_link || cursor != self.cursor {
                    self.cursor = cursor;
                    self.over_text = over;
                    self.over_link = link;
                    cx.notify();
                }
            }
        }
    }

    /// The cursor for the text of a page, going by how most of it runs.
    fn cursor_of_text(&self, page: usize) -> CursorStyle {
        text_cursor(self.texts.get(&page).map_or(0.0, |t| t.turn() as f32 * 90.0))
    }

    /// Listens to the whole window and beyond, where elements get no mouse events.
    fn follow_drag(cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity();
        let paint = move |_: Bounds<Pixels>, _: (), window: &mut Window, _: &mut App| {
            let moved = this.clone();
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture {
                    moved.update(cx, |this, cx| this.mouse_move(e, window, cx));
                }
            });
            window.on_mouse_event(move |e: &MouseUpEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture && e.button == MouseButton::Left {
                    this.update(cx, |this, cx| this.end_drag(window, cx));
                }
            });
        };
        canvas(|_, _, _| (), paint).absolute()
    }

    /// What the browser pasted. Fields get it from GPUI.
    #[cfg(target_family = "wasm")]
    pub fn pasted_on_page(&mut self, text: String, files: Vec<Chosen>, window: &mut Window, cx: &mut Context<Self>) {
        if self.focus.is_focused(window) {
            self.pasted_files(Some(text), files, cx);
        }
    }

    /// Opens a file dropped anywhere on the window. GPUI's own `on_drop` ignores files if the last input was a key.
    fn catch_drop(cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity();
        let paint = move |_: Bounds<Pixels>, _: (), window: &mut Window, _: &mut App| {
            window.on_mouse_event(move |_: &MouseUpEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture && cx.has_active_drag() {
                    this.update(cx, |this, cx| this.open_dropped(window, cx));
                }
            });
        };
        canvas(|_, _, _| (), paint).absolute()
    }

    fn open_dropped(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let gap = self.picked.gap.take();
        let paths = std::mem::take(&mut self.dropping);
        if paths.is_empty() {
            return;
        }
        #[cfg(target_os = "macos")]
        if let [path] = &paths[..]
            && self.drop_carried(path, gap, window, cx)
        {
            return;
        }
        // On the web, the page itself listens for files.
        #[cfg(target_family = "wasm")]
        let _ = (paths, gap, window, cx);
        #[cfg(not(target_family = "wasm"))]
        {
            let read = |path: PathBuf| {
                let file = platform::read(&path)?;
                // Of another PDFrond that runs. Nothing may be saved there, as it will be deleted.
                #[cfg(target_os = "macos")]
                if crate::macos::drag::is_ours(&path) {
                    return Ok(Chosen { path: None, stamp: None, ..file });
                }
                Ok::<_, SharedString>(file)
            };
            let read = cx.background_executor().spawn(async move { paths.into_iter().map(read).collect::<Vec<_>>() });
            cx.spawn_in(window, async move |this, cx| {
                let (mut files, mut problems) = (vec![], vec![]);
                for file in read.await {
                    match file {
                        Ok(file) => files.push(file),
                        Err(e) => problems.push(e.to_string()),
                    }
                }
                let _ = this.update_in(cx, |this, window, cx| {
                    if !problems.is_empty() {
                        this.say(problems.join(". "), cx);
                    }
                    this.drop_files(files, gap, window, cx);
                });
            })
            .detach();
        }
    }

    /// Files dropped at a place in the web page.
    #[cfg(target_family = "wasm")]
    pub fn dropped_at(&mut self, at: Point<Pixels>, files: Vec<Chosen>, window: &mut Window, cx: &mut Context<Self>) {
        self.mouse = at;
        self.aim();
        let gap = self.picked.gap.take();
        self.drop_files(files, gap, window, cx);
    }

    /// Adds dropped files between the pages of the sidebar, or opens them if they were dropped elsewhere.
    fn drop_files(&mut self, mut files: Vec<Chosen>, gap: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(at) = gap.filter(|_| self.document.is_some()) {
            return self.insert_all(files, at, cx);
        }
        if files.is_empty() {
            return;
        }
        // The others get tabs of their own, which a browser would not allow.
        let more = files.split_off(1);
        for file in files {
            self.dropped(file, window, cx);
        }
        #[cfg(target_family = "wasm")]
        if !more.is_empty() {
            self.say("Only the first file was opened. Drop the others in the sidebar to add their pages.", cx);
        }
        #[cfg(not(target_family = "wasm"))]
        for file in more {
            cx.emit(TabEvent::Open(Cell::new(Some(file))));
        }
    }

    fn end_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.drag.take() {
            Some(Drag::SidebarEdge(_)) => self.keep_sidebar_size(cx),
            Some(Drag::Markup | Drag::Select(..)) => self.markup_up(window, cx),
            Some(Drag::Pages(page, _)) => self.drop_pages(page, cx),
            Some(Drag::Bookmark(id, _)) => self.drop_bookmark(id, cx),
            _ => {}
        }
        if let Some((link, _)) = self.pressed_link.take() {
            self.selection = None;
            self.follow(&link.target, cx);
        }
        cx.notify();
    }

    fn update_drag(&mut self) {
        match self.drag {
            Some(Drag::Select(unit, from)) => {
                if let Some(to) = self.unit_at(unit, self.mouse) {
                    // What the drag started on stays selected in both directions.
                    self.selection = Some(if to.0 < from.0 { (from.1, to.0) } else { (from.0, to.1.max(from.1)) });
                }
            }
            Some(Drag::Scrollbar(grip)) => self.drag_scrollbar(self.local(self.mouse).1 - grip),
            Some(Drag::ListScrollbar(which, grip)) => {
                let list = self.scroll_of(which);
                if let Some(bar) = scrollbar_of(&list) {
                    let (area, most) = (list.bounds(), list.max_offset().y);
                    let part = (self.mouse.y - px(grip) - area.top()) / (area.size.height - bar.size.height);
                    list.set_offset(point(list.offset().x, -most * part.clamp(0.0, 1.0)));
                }
            }
            Some(Drag::SidebarEdge(grip)) => self.resize_sidebar(f32::from(self.mouse.x) + grip - self.corner.0),
            Some(Drag::Pages(_, start)) => self.drag_pages(start),
            Some(Drag::Bookmark(id, start)) => self.drag_bookmark(id, start),
            Some(Drag::Markup | Drag::Crop(_) | Drag::Lines(_)) | None => {}
        }
    }

    /// Moves and zooms with two fingers.
    #[cfg_attr(not(target_family = "wasm"), allow(dead_code))]
    pub fn two_fingers(&mut self, middle: Point<Pixels>, moved: Point<Pixels>, larger: f32, cx: &mut Context<Self>) {
        self.mouse = middle;
        let (x, y) = self.local(middle);
        if self.over_thumbs() {
            return;
        }
        let covered = self.settings_open || self.signing.is_some() || self.about.is_some() || self.resizing.is_some() || self.locking.is_some() || self.linking.is_open() || self.compressing.is_some() || self.stamping.is_some() || self.splitting.is_some() || self.imaging.is_some() || self.password.is_some() || self.is_small() && self.sidebar_over;
        if self.document.is_none() || covered || x < 0.0 || y < 0.0 {
            return;
        }
        self.fit = self.fit.filter(|_| (larger - 1.0).abs() < 0.001);
        self.scroll_by(-f32::from(moved.x), -f32::from(moved.y));
        self.zooming(|this| this.zoom_about(this.zoom * larger, x, y));
        cx.notify();
    }

    /// Whether a finger at a place drags something, or draws, rather than scrolls.
    fn finger_drags(&mut self, at: Point<Pixels>, hold: Hold, cx: &App) -> bool {
        if self.document.is_none() {
            return false;
        }
        self.mouse = at;
        if self.beside.is_some() {
            return hold == Hold::Touch && self.crop_cursor(cx).is_some_and(|c| c != CursorStyle::OpenHand);
        }
        if self.repeated.is_some() {
            return hold == Hold::Touch && self.finger_on_extra();
        }
        match (hold, self.markup.tool()) {
            // For these a tap has to stay one, or a phone would not show its keyboard.
            (_, Some(markup::Tool::Text | markup::Tool::Comment)) => false,
            (Hold::Touch, Some(_)) => true,
            (Hold::Touch, None) => self.finger_on_chosen() == Some(true),
            (Hold::Long, _) => self.finger_on_chosen().is_some(),
        }
    }

    /// Selects a word that a finger stays on. Moving it selects more.
    fn select_word(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        let (page, x, y) = self.point_on_page(at);
        let over = self.texts.get(&page).is_some_and(|t| t.is_over(x, y));
        let Some(word) = self.unit_at(Unit::Word, at).filter(|_| over && self.markup.tool().is_none() && self.beside.is_none()) else { return false };
        self.mouse = at;
        self.selection = Some(word);
        self.drag = Some(Drag::Select(Unit::Word, word));
        cx.notify();
        true
    }

    /// Goes on with what a mouse wheel started. Whether there is more to go.
    fn coast(&mut self) -> bool {
        let ((x, y), thumbs) = (self.coast.pages, self.coast.thumbs);
        if (x, y, thumbs) == (0.0, 0.0, 0.0) {
            self.coast.last = None;
            return false;
        }
        let now = Instant::now();
        let seconds = self.coast.last.replace(now).map_or(1.0 / 60.0, |last| (now - last).as_secs_f32().min(0.05));
        // The last pixel at once.
        let step = |v: f32| if v.abs() < 1.0 { v } else { v * (1.0 - (-COAST * seconds).exp()) };
        if (x, y) != (0.0, 0.0) {
            let before = self.scroll;
            let (dx, dy) = (step(x), step(y));
            self.scroll_by(dx, dy);
            // Unless an end is reached.
            let left = |v: f32, d: f32, moved: bool| if moved { v - d } else { 0.0 };
            self.coast.pages = (left(x, dx, self.scroll.0 != before.0), left(y, dy, self.scroll.1 != before.1));
            if self.drag.is_some() {
                self.update_drag();
            }
        }
        if thumbs != 0.0 {
            let (offset, most) = (self.thumb_scroll.offset(), self.thumb_scroll.max_offset().y);
            let by = step(thumbs);
            let new = (offset.y - px(by)).clamp(-most, px(0.0));
            self.coast.thumbs = if new == offset.y { 0.0 } else { thumbs - by };
            self.thumb_scroll.set_offset(point(offset.x, new));
        }
        true
    }

    /// Whether a movement of the wheel is one of the steps that are smoothed.
    fn is_step(e: &ScrollEvent, cx: &App) -> bool {
        #[cfg(target_family = "wasm")]
        let steps = platform::wheel_steps();
        #[cfg(not(target_family = "wasm"))]
        let steps = false;
        (steps || matches!(e.delta, ScrollDelta::Lines(_))) && Settings::of(cx).smooth == Smooth::On
    }

    /// Scrolls while text is being dragged past the top or bottom.
    fn autoscroll(&mut self, window: &mut Window) {
        if self.coast() {
            window.request_animation_frame();
        }
        self.drop_drawn();
        if self.is_keeping() {
            window.request_animation_frame();
        }
        if self.shows_sidebar() && self.side == Side::Pages && self.glide() {
            window.request_animation_frame();
        }
        if self.shows_sidebar() && self.side == Side::Bookmarks && self.glide_bookmarks() {
            window.request_animation_frame();
        }
        if matches!(self.drag, Some(Drag::Pages(..) | Drag::Bookmark(..))) {
            let now = Instant::now();
            let seconds = self.autoscrolled.replace(now).map_or(0.0, |last| (now - last).as_secs_f32().min(0.1));
            if if self.side == Side::Bookmarks { self.scroll_bookmarks(seconds) } else { self.scroll_thumbs(seconds) } {
                window.request_animation_frame();
            } else {
                self.autoscrolled = None;
            }
            return;
        }
        let y = self.local(self.mouse).1;
        let past = if y < 0.0 { y } else { (y - self.view.1).max(0.0) };
        if !matches!(self.drag, Some(Drag::Select(..))) || past == 0.0 {
            self.autoscrolled = None;
            return;
        }
        let now = Instant::now();
        // By time rather than by frame, since frames come at very different rates.
        let seconds = self.autoscrolled.replace(now).map_or(0.0, |last| (now - last).as_secs_f32().min(0.1));
        self.scroll_by(0.0, (past * 15.0).clamp(-2000.0, 2000.0) * seconds);
        self.update_drag();
        window.request_animation_frame();
    }

    fn copy(&mut self, _: &CopyText, _: &mut Window, cx: &mut Context<Self>) {
        if self.copy_field(cx) || self.copy_pages(cx) || self.copy_things(cx) {
            return;
        }
        let (Some((a, b)), Some(document)) = (self.selected(), self.document.clone()) else { return };
        let known: HashMap<usize, Arc<PageText>> =
            (a.0..=b.0).filter_map(|p| Some((p, self.texts.get(&p)?.clone()))).collect();
        let part = move |page: usize, text: &PageText| {
            let start = if page == a.0 { a.1.min(text.len()) } else { 0 };
            let end = if page == b.0 { b.1.min(text.len()) } else { text.len() };
            text.slice(start..end).to_string()
        };
        if known.len() == b.0 - a.0 + 1 {
            let parts: Vec<String> = (a.0..=b.0).map(|p| part(p, &known[&p])).collect();
            return cx.write_to_clipboard(ClipboardItem::new_string(parts.join("\n")));
        }
        let task = cx.background_executor().spawn(async move {
            let get = |p: usize| known.get(&p).cloned().unwrap_or_else(|| Arc::new(document.page_text(p)));
            (a.0..=b.0).map(|p| part(p, &get(p))).collect::<Vec<_>>().join("\n")
        });
        cx.spawn(async move |_, cx| {
            let text = task.await;
            cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string(text)))
        })
        .detach();
    }

    // The scroll bar

    /// The top and height of the scroll bar's handle, if the document does not fit.
    fn scrollbar(&self) -> Option<(f32, f32)> {
        let (view, whole) = (self.view.1, self.height());
        if whole <= view || view <= 0.0 {
            return None;
        }
        let height = (view * view / whole).max(36.0);
        Some((self.scroll.1 / (whole - view) * (view - height), height))
    }

    fn drag_scrollbar(&mut self, top: f32) {
        if let Some((_, height)) = self.scrollbar() {
            let part = top / (self.view.1 - height).max(1.0);
            self.scroll_to(self.scroll.0, part * (self.height() - self.view.1));
        }
    }

    fn scroll_of(&self, list: List) -> Scrolled {
        Scrolled::Handle(match (list, self.side) {
            (List::Panel, _) => self.licence_scroll.0.borrow().base_handle.clone(),
            (_, Side::Pages) => self.thumb_scroll.clone(),
            (_, Side::Bookmarks) => self.bookmark_scroll.0.borrow().base_handle.clone(),
            (_, Side::Comments) => return self.comments.scrolled(),
            (_, Side::Attachments) => self.attached.scroll(),
            (_, Side::Layers) => self.layers.scroll(),
        })
    }

    fn keep_sidebar_size(&mut self, cx: &mut Context<Self>) {
        let width = self.sidebar_size;
        if let Err(e) = Settings::change(cx, |s| s.sidebar_width = width) {
            self.say(e, cx);
        }
    }

    /// The edge of the sidebar, which can be dragged. A double click brings back the usual width.
    fn draw_sidebar_edge(&self, cx: &mut Context<Self>) -> Div {
        div()
            .absolute()
            .top_0()
            .left(px(self.sidebar_shown_width() - EDGE / 2.0))
            .h_full()
            .w(px(EDGE))
            .cursor(CursorStyle::ResizeLeftRight)
            .group("sidebar-edge")
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left(px(EDGE / 2.0 - 1.0))
                    .h_full()
                    .w(px(1.0))
                    .group_hover("sidebar-edge", |s| s.bg(rgb(0x3b82f6)))
                    .when(matches!(self.drag, Some(Drag::SidebarEdge(_))), |d| d.bg(rgb(0x3b82f6))),
            )
            .occlude()
            .child(touch::handle(Hold::Touch, |_, _| true))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if e.click_count == 2 {
                        this.resize_sidebar(SIDEBAR_WIDTH);
                        this.keep_sidebar_size(cx);
                    } else {
                        this.mouse = e.position;
                        this.drag = Some(Drag::SidebarEdge(this.corner.0 + this.sidebar_shown_width() - f32::from(e.position.x)));
                    }
                    cx.notify();
                }),
            )
    }

    /// Where matches are, along the scroll bar.
    fn draw_ticks(&self) -> Option<impl IntoElement + use<>> {
        self.scrollbar().filter(|_| self.search.open && self.search.count() > 0)?;
        let (whole, view) = (self.height(), self.view.1);
        let at = |page: usize, y: f32| ((self.top(page) + y * self.zoom) / whole * (view - 4.0)).round() as i32;
        // Those at the same height count once.
        let all: std::collections::BTreeSet<i32> =
            self.search.places.iter().filter(|p| *p.0 < self.sizes.len()).flat_map(|(page, places)| places.iter().map(|y| at(*page, *y))).collect();
        let current = self.search.current.and_then(|(page, i)| Some(at(page, *self.search.places.get(&page)?.get(i)?)));
        let paint = move |area: Bounds<Pixels>, _: (), window: &mut Window, _: &mut App| {
            let mut tick = |y: i32, high: f32, color: u32| {
                let place = point(area.left() + px(1.0), area.top() + px(y as f32));
                window.paint_quad(fill(Bounds::new(place, size(area.size.width - px(2.0), px(high))), rgb(color)));
            };
            all.iter().for_each(|y| tick(*y, 2.0, 0xe0b000));
            if let Some(y) = current {
                tick(y - 1, 4.0, 0xff8c00);
            }
        };
        Some(canvas(|_, _, _| (), paint).absolute().top_0().right_0().h_full().w(px(SCROLLBAR)))
    }

    fn draw_scrollbar(&self, which: List, t: Theme, cx: &mut Context<Self>) -> Div {
        let list = self.scroll_of(which);
        let color = scrollbar_color(matches!(self.drag, Some(Drag::ListScrollbar(w, _)) if w == which), t);
        // Painted after the list, whose size is only known by then.
        let paint = move |_: Bounds<Pixels>, _: (), window: &mut Window, _: &mut App| {
            if let Some(bar) = scrollbar_of(&list) {
                window.paint_quad(fill(bar.inset(px(2.0)), color).corner_radii(px(SCROLLBAR / 2.0 - 2.0)));
            }
        };
        div()
            .absolute()
            .top_0()
            .right_0()
            .h_full()
            .w(px(SCROLLBAR))
            .child(canvas(|_, _, _| (), paint).size_full())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    let Some(bar) = scrollbar_of(&this.scroll_of(which)) else { return };
                    cx.stop_propagation();
                    this.mouse = e.position;
                    let on_it = (bar.top()..bar.bottom()).contains(&e.position.y);
                    let grip = if on_it { e.position.y - bar.top() } else { bar.size.height / 2.0 };
                    this.drag = Some(Drag::ListScrollbar(which, grip.into()));
                    this.coast.thumbs = 0.0;
                    this.update_drag();
                    cx.notify();
                }),
            )
    }

    // Searching

    fn find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.document.is_none() {
            return;
        }
        self.search.open = true;
        // Start from the selected text if it is short.
        if let Some((a, b)) = self.selected()
            && a.0 == b.0
            && let Some(text) = self.texts.get(&a.0)
        {
            let text = text.slice(a.1..b.1.min(text.len())).to_string();
            if text.len() < 100 && !text.contains('\n') {
                self.search_field.update(cx, |f, cx| f.set_text(text, cx));
            }
        }
        self.search_field.update(cx, |f, cx| f.take_focus(window, cx));
        self.start_search(cx);
        cx.notify();
    }

    fn find_and_replace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.replaces = true;
        self.find(window, cx);
    }

    fn replace_event(&mut self, _: &Entity<Field>, event: &FieldEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            FieldEvent::Tab { .. } => self.search_field.update(cx, |f, cx| f.take_focus(window, cx)),
            FieldEvent::Changed => {}
            FieldEvent::Enter { .. } => self.replace(false, cx),
            FieldEvent::Escape => self.close_search(window, cx),
        }
    }

    /// Replaces what is shown now and goes on to the next, or replaces all of them as one step to undo.
    fn replace(&mut self, all: bool, cx: &mut Context<Self>) {
        let Some((page, index)) = self.search.current.filter(|_| !self.search.replacing_now && (!all || self.search.running.is_none())) else { return };
        if self.has_open_redactions(cx) {
            return;
        }
        let shown = self.search.current;
        self.finish_markup(cx);
        let Some(document) = self.document.clone().filter(|_| self.search.current == shown) else { return };
        let (query, with) = (self.search_field.read(cx).text().to_string(), self.replace_field.read(cx).text().to_string());
        let pages: Vec<usize> = if all { self.search.hits.keys().copied().collect() } else { vec![page] };
        self.search.replacing_now = true;
        cx.notify();
        let old = document.clone();
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let (mut new, mut done, mut failed): (Option<Arc<Document>>, _, _) = (None, 0, 0);
            for page in pages {
                let (now, query, with) = (new.clone().unwrap_or(document.clone()), query.clone(), with.clone());
                let work = executor.spawn(async move { now.replace_on(page, &query, &with, (!all).then_some(index)) });
                match work.await {
                    Ok(replaced) => {
                        done += replaced.done;
                        failed += replaced.failed;
                        new = replaced.document.map(Arc::new).or(new);
                    }
                    Err(_) => failed += 1,
                }
                if cfg!(target_family = "wasm") {
                    executor.timer(std::time::Duration::from_millis(5)).await;
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.search.replacing_now = false;
                cx.notify();
                if !this.document.as_ref().is_some_and(|d| Arc::ptr_eq(d, &old)) {
                    return this.say("The document has changed. Replace again", cx);
                }
                if let Some(new) = new.and_then(Arc::into_inner) {
                    this.edit(new, if all { "replace all" } else { "replace" }, cx);
                }
                let many = |n: usize| if n == 1 { "1 match".to_string() } else { format!("{n} matches") };
                match (all, failed) {
                    (false, 0) => {
                        // What was found after it, also if the new text is found as well.
                        let more = pdfrond::count_of(&with, &query);
                        this.next_after(page, index + more, cx);
                    }
                    (false, _) => {
                        this.say("This text can't be replaced", cx);
                        this.next_hit(true, cx);
                    }
                    (true, 0) => this.say(format!("Replaced {}", many(done)), cx),
                    (true, _) => this.say(format!("Replaced {}. {} can't be edited", many(done), many(failed)), cx),
                }
            });
        })
        .detach();
    }

    /// Shows the hit with this number on a page, or the next one after it.
    fn next_after(&mut self, page: usize, index: usize, cx: &mut Context<Self>) {
        self.search.current = match index.checked_sub(1) {
            Some(before) => Some((page, before)),
            None => page.checked_sub(1).map(|p| (p, usize::MAX)),
        };
        if self.search.count() == 0 {
            self.search.current = None;
        } else {
            self.next_hit(true, cx);
        }
        cx.notify();
    }

    fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search = Search::default();
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn search_event(&mut self, _: &Entity<Field>, event: &FieldEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            FieldEvent::Tab { .. } if self.search.replaces => self.replace_field.update(cx, |f, cx| f.take_focus(window, cx)),
            FieldEvent::Tab { .. } => {}
            FieldEvent::Changed => self.start_search(cx),
            FieldEvent::Enter { shift } => self.next_hit(!shift, cx),
            FieldEvent::Escape => self.close_search(window, cx),
        }
    }

    fn start_search(&mut self, cx: &mut Context<Self>) {
        self.search.hits.clear();
        self.search.places.clear();
        self.search.current = None;
        self.search.running = None;
        cx.notify();
        let query = self.search_field.read(cx).text().to_string();
        let Some(document) = self.document.clone().filter(|_| !query.trim().is_empty()) else { return };
        let (first, count) = (self.current_page(), self.sizes.len());
        let batch = if cfg!(target_family = "wasm") { 4 } else { 32 };
        self.search.running = Some(cx.spawn(async move |this, cx| {
            // Let quick typing finish.
            cx.background_executor().timer(std::time::Duration::from_millis(80)).await;
            for start in (0..count).step_by(batch) {
                let (document, query) = (document.clone(), query.clone());
                let find = move |i: usize| {
                    let page = (first + i) % count;
                    (page, find_on(&document.page_text(page), &query))
                };
                let work = async move { (start..(start + batch).min(count)).map(find).collect::<Vec<_>>() };
                let found = cx.background_executor().spawn(work).await;
                let updated = this.update(cx, |this, cx| {
                    for (page, (hits, places)) in found.into_iter().filter(|f| !f.1.0.is_empty()) {
                        this.search.hits.insert(page, hits);
                        this.search.places.insert(page, places);
                    }
                    if this.search.current.is_none() && this.search.count() > 0 {
                        this.next_hit(true, cx);
                    }
                    cx.notify();
                });
                if updated.is_err() {
                    return;
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.search.running = None;
                cx.notify();
            });
        }));
    }

    fn next_hit(&mut self, forward: bool, cx: &mut Context<Self>) {
        let all = self.search.hits.iter().flat_map(|(p, hits)| (0..hits.len()).map(move |i| (*p, i)));
        let from = self.search.current;
        let next = if forward {
            let after = |h: &(usize, usize)| from.map_or(h.0 >= self.current_page(), |f| *h > f);
            all.clone().find(after).or_else(|| all.clone().next())
        } else {
            let before = |h: &(usize, usize)| from.is_some_and(|f| *h < f);
            all.clone().filter(before).last().or_else(|| all.last())
        };
        let Some((page, index)) = next else { return };
        self.search.current = next;
        let (Some(document), Some(hit)) = (&self.document, self.search.hits[&page].get(index)) else { return };
        let text = self.texts.get(&page).cloned().unwrap_or_else(|| Arc::new(document.page_text(page)));
        if let Some([_, y0, _, y1]) = text.rects(hit.clone()).first().copied() {
            let (top, bottom) = (self.top(page) + y0 * self.zoom, self.top(page) + y1 * self.zoom);
            if top < self.scroll.1 + 60.0 || bottom > self.scroll.1 + self.view.1 - 40.0 {
                self.scroll_to(self.scroll.0, top - self.view.1 / 3.0);
            }
        }
        cx.notify();
    }

    fn page_field_event(&mut self, _: &Entity<Field>, event: &FieldEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            FieldEvent::Tab { .. } => {}
            FieldEvent::Enter { .. } => {
                if let Ok(page) = self.page_field.read(cx).text().trim().parse::<usize>() {
                    self.jump(|this| this.go_to(page.clamp(1, this.sizes.len().max(1)) - 1, cx));
                }
                self.focus.focus(window, cx);
            }
            FieldEvent::Escape => self.focus.focus(window, cx),
            FieldEvent::Changed => {}
        }
        cx.notify();
    }

    fn zoom_field_event(&mut self, _: &Entity<Field>, event: &FieldEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            FieldEvent::Tab { .. } => {}
            FieldEvent::Enter { .. } => {
                let text = self.zoom_field.read(cx).text().trim().trim_end_matches('%').trim_end().replace(',', ".");
                match text.parse::<f32>() {
                    Ok(percent) if percent.is_finite() && percent > 0.0 => self.choose_zoom(percent, window, cx),
                    _ => {}
                }
            }
            FieldEvent::Escape => self.close_zoom_menu(window, cx),
            FieldEvent::Changed => {}
        }
    }

    fn choose_zoom(&mut self, percent: f32, window: &mut Window, cx: &mut Context<Self>) {
        self.zooming(|this| {
            this.fit = None;
            this.zoom_to(percent / 100.0 * FULL, this.view.1 / 2.0);
        });
        self.close_zoom_menu(window, cx);
    }

    fn toggle_zoom_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.zoom_menu {
            return self.close_zoom_menu(window, cx);
        }
        if self.document.is_some() {
            self.zoom_menu = true;
            let now = format!("{:.0}%", self.zoom / FULL * 100.0);
            self.zoom_field.update(cx, |f, cx| {
                f.set_text(now, cx);
                f.take_focus(window, cx);
            });
            cx.notify();
        }
    }

    fn close_zoom_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.zoom_menu = false;
        self.focus.focus(window, cx);
        cx.notify();
    }

    // Drawing

    /// The zoom in percent, which opens a list to choose from.
    fn zoom_button(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        let open = self.document.is_some();
        let now = self.zoom / FULL * 100.0;
        let button = div()
            .id("zoom")
            .w(px(44.0))
            .py(px(5.0))
            .text_center()
            .rounded(px(6.0))
            .map(|d| match () {
                _ if !open => d.opacity(0.4),
                _ if self.zoom_menu => d.bg(t.pressed),
                _ => d.hover(|s| s.bg(t.hover)).active(|s| s.bg(t.pressed)),
            })
            .child(format!("{now:.0}%"))
            // The toolbar can also be the title bar, and must not move the window from here.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_hover(cx.listener(|this, over: &bool, _, _| this.over_zoom = *over))
            .on_click(cx.listener(|this, _, window, cx| this.toggle_zoom_menu(window, cx)));
        div().relative().child(button).when(self.zoom_menu, |d| d.child(deferred(self.draw_zoom_menu(t, cx))))
    }

    fn draw_zoom_menu(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        const CHOICES: [f32; 9] = [50.0, 75.0, 100.0, 125.0, 150.0, 200.0, 300.0, 400.0, 800.0];
        let now = self.zoom / FULL * 100.0;
        let row = |id: ElementId, on: bool| {
            div()
                .id(id)
                .px_2()
                .py(px(3.0))
                .rounded(px(5.0))
                .map(|d| if on { d.bg(t.pressed) } else { d.hover(|s| s.bg(t.hover)) })
        };
        let choices = CHOICES.map(|percent| {
            row(("zoom", percent as usize).into(), self.fit.is_none() && (now - percent).abs() < 0.5)
                .whitespace_nowrap()
                .child(if percent == 100.0 { "100% (Actual size)".into() } else { format!("{percent}%") })
                .on_click(cx.listener(move |this, _, window, cx| this.choose_zoom(percent, window, cx)))
        });
        let fits = [("zoom-page", "Fit to page", Fit::Page), ("zoom-width", "Fit to width", Fit::Width)].map(|(id, name, fit)| {
            row(id.into(), self.fit == Some(fit)).child(name).on_click(cx.listener(move |this, _, window, cx| {
                this.fit(fit, cx);
                this.close_zoom_menu(window, cx);
            }))
        });
        let line = div().h(px(1.0)).mx_2().my(px(4.0)).flex_none().bg(t.line);
        div()
            .absolute()
            .top(px(36.0))
            .left(px(-50.0))
            .w(px(150.0))
            .p(px(5.0))
            .flex()
            .flex_col()
            .rounded(px(8.0))
            .bg(t.panel)
            .border_1()
            .border_color(t.line)
            .shadow_lg()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                // A click on the button closes it too, by itself.
                if !this.over_zoom {
                    this.close_zoom_menu(window, cx);
                }
            }))
            .child(boxed(&self.zoom_field, t).mb(px(5.0)))
            .children(fits)
            .child(line)
            .children(choices)
    }

    fn draw_page(&mut self, page: usize, t: Theme, cx: &App) -> Div {
        let (left, top) = self.place(page);
        let (w, h) = (self.sizes[page].0 * self.zoom, self.sizes[page].1 * self.zoom);
        let zoom = self.zoom;
        let rect = |r: [f32; 4], color: u32| {
            div()
                .absolute()
                .left(px(r[0] * zoom))
                .top(px(r[1] * zoom))
                .w(px((r[2] - r[0]) * zoom))
                .h(px((r[3] - r[1]) * zoom))
                .bg(rgba(color))
        };
        let mut marks = vec![];
        if let Some(text) = self.texts.get(&page) {
            let shown = |part: Range<usize>, color: u32| -> Vec<AnyElement> {
                if !text.is_slanted() {
                    return text.rects(part).into_iter().map(|r| rect(r, color).into_any_element()).collect();
                }
                let quads = text.quads(part).into_iter().map(|[tl, tr, bl, br]| [tl, tr, br, bl].map(|p| (p.0 * zoom, p.1 * zoom)));
                vec![markup::areas(quads.collect(), rgba(color).into())]
            };
            for (i, hit) in self.search.hits.get(&page).into_iter().flatten().enumerate() {
                let color = if self.search.current == Some((page, i)) { 0xff8c0080 } else { 0xffd60060 };
                marks.extend(shown(hit.clone(), color));
            }
            let selected = self.selected_on(page, text.len());
            marks.extend(shown(selected, 0x2a7fff50));
        }
        let (clock, pixels) = (self.clock, self.pixels);
        let bitmap = |b: &mut Bitmap| {
            b.used = clock;
            // The size of the bitmap itself, unless it is being shown at another scale for now.
            let to_view = zoom / b.scale;
            let size = |v: u32| if b.scale == zoom * pixels { px(v as f32 / pixels) } else { px(v as f32 * to_view) };
            let [x, y, w, h] = b.area;
            img(b.image.clone()).absolute().left(size(x)).top(size(y)).w(size(w)).h(size(h)).object_fit(ObjectFit::Fill)
        };
        // Until the page is drawn, or if the graphics card has no room for it, its thumbnail is better than nothing.
        let below = self.replaced.get_mut(&page).map(|r| &mut r.0).or_else(|| self.thumbs.get_mut(&page)).map(bitmap);
        let whole = self.pages.get_mut(&page).map(bitmap);
        // In the middle of what is in view of it.
        let bare = below.is_none() && whole.is_none();
        let sign = (bare && !self.failed.contains(&Job::Page(page))).then(|| {
            let side = |start: f32, size: f32, view: f32| ((-start).max(0.0) + (view - start).min(size)) / 2.0;
            waiting(("waiting", page), 7.0).absolute().left(px(side(left, w, self.view.0) - 25.0)).top(px(side(top, h, self.view.1) - 4.0))
        });
        // One of an older version may only cover a part.
        let detail = self.details.get_mut(&page).map(bitmap);
        let float = self.float.as_ref().filter(|_| self.floats_on(page)).and_then(|f| f.draw(zoom, pixels));
        let above = self.float.as_ref().filter(|_| self.floats_on(page)).and_then(|f| f.draw_above(zoom, pixels));
        let mut markup = self.draw_markup(page, t);
        markup.extend(self.draw_arranging(page, t));
        markup.extend(self.draw_typing_over(page, t));
        markup.extend(self.draw_group(page, t));
        markup.extend(self.draw_ghost(page, cx));
        markup.extend(self.draw_making(page, t));
        markup.extend(self.draw_redactions(page));
        markup.extend(self.draw_linking(page, t));
        markup.extend(self.draw_certifying(page, t));
        markup.extend(self.draw_crop(page, t, cx));
        markup.extend(self.draw_hint(page, t));
        let fields = self.draw_fields(page);
        div()
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(w))
            .h(px(h))
            .bg(white())
            .shadow_md()
            .child(div().absolute().size_full().overflow_hidden().children(below).children(whole).children(sign.map(fade)).children(detail).children(float)
            .children(above).children(fields).children(marks))
            .children(markup)
    }

    fn draw_thumbs(&mut self, t: Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let range = self.thumbs_in_view();
        self.thumb_range = range.clone();
        self.request(cx);
        let clock = self.clock;
        let height = self.thumb_top(self.sizes.len());
        let picked = self.picked.pages.clone();
        let several = picked.len() > 1;
        let found: HashMap<usize, usize> = match self.search.open {
            true => self.search.hits.iter().filter(|h| range.contains(h.0)).map(|(page, hits)| (*page, hits.len())).collect(),
            false => HashMap::new(),
        };
        let (cell, tight) = (self.thumb_cell(), self.thumbs_in_row() > 1);
        let active = self.has_picked();
        let extra = [Some(self.draw_add(t, cx)), self.draw_gap(t)];
        let shown: Vec<usize> = range.filter(|p| !self.is_held(*p)).collect();
        let row = |page: usize| {
            let scale = self.thumb_scale(page) / self.pixels;
            let (w, h) = (self.sizes[page].0 * scale, self.sizes[page].1 * scale);
            let current = page == self.shown_page;
            let image = self.thumbs.get_mut(&page).map(|b| {
                b.used = clock;
                img(b.image.clone()).size_full().object_fit(ObjectFit::Fill)
            });
            let sign = (image.is_none() && !self.failed.contains(&Job::Thumb(page)))
                .then(|| fade(waiting(("waiting-thumb", page), 3.0).absolute().size_full().items_center().justify_center()));
            div()
                .id(page)
                .absolute()
                .top(px(self.thumb_place(page).1 + self.glide_of(page).1))
                .left(px(self.thumb_place(page).0 + self.glide_of(page).0))
                .w(px(cell))
                .pt_3()
                .flex()
                .flex_col()
                .items_center()
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, e, window, cx| this.thumb_down(page, e, window, cx)))
                .on_mouse_down(MouseButton::Right, cx.listener(move |this, e, window, cx| this.open_page_menu(page, e, window, cx)))
                .when((several || active) && picked.contains(&page), |d| {
                    d.child(div().absolute().inset_0().mx(px(if tight { 1.0 } else { 8.0 })).mt(px(4.0)).rounded(px(6.0)).bg(t.pressed))
                })
                .child(
                    div()
                        .relative()
                        .w(px(w))
                        .h(px(h))
                        .bg(white())
                        .shadow_sm()
                        .when(current, |d| {
                            d.shadow(vec![BoxShadow {
                                color: t.accent,
                                offset: point(px(0.0), px(0.0)),
                                blur_radius: px(0.0),
                                spread_radius: px(3.0),
                                inset: false,
                            }])
                        })
                        .children(image)
                        .children(sign)
                        .children(found.get(&page).map(|count| {
                            // How often what is searched for is on it.
                            let badge = div().absolute().top(px(-5.0)).right(px(-5.0)).min_w(px(16.0)).h(px(16.0)).px(px(4.0));
                            let badge = badge.flex().items_center().justify_center().rounded(px(8.0)).bg(rgb(0xffd600)).text_color(black());
                            badge.text_size(px(10.0)).child(count.to_string())
                        })),
                )
                .child(
                    div()
                        .pt_1()
                        .text_size(px(12.0))
                        .text_color(if current { t.text } else { t.faint })
                        .child(format!("{}", page + 1)),
                )
        };
        let rows: Vec<_> = shown.into_iter().map(row).collect();
        div()
            .id("thumbs")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.thumb_scroll)
            .child(div().id("thumb-list").relative().w_full().on_scroll(cx.listener(|this, e: &ScrollEvent, _, cx| {
                if Self::is_step(e, cx) {
                    // Instead of what the list would do by itself.
                    cx.stop_propagation();
                    this.coast.thumbs -= f32::from(e.delta.pixel_delta(px(40.0)).y);
                    cx.notify();
                } else {
                    // The user knows better where to look than what is still gliding.
                    this.coast.thumbs = 0.0;
                }
            })).h(px(height + pages::ADD)).children(rows).children(extra.into_iter().flatten()).child(touch::handle(Hold::Long, |_, _| true)))
    }

    fn draw_sidebar(&mut self, t: Theme, cx: &mut Context<Self>) -> Div {
        let tabs = self.draw_tabs(t, cx);
        if self.side != Side::Pages {
            self.thumb_range = 0..0;
        }
        let list = match self.side {
            Side::Pages => self.draw_thumbs(t, cx).into_any_element(),
            Side::Bookmarks => self.draw_bookmarks(t, cx),
            Side::Comments => self.draw_comments(t, cx),
            Side::Attachments => self.draw_attachments(t, cx),
            Side::Layers => self.draw_layers(t, cx),
        };
        let below = match self.side {
            Side::Pages => None,
            Side::Bookmarks => Some(self.draw_bookmark_bar(t, cx)),
            Side::Comments => Some(self.draw_comment_filter(t, cx)),
            Side::Attachments => Some(self.draw_attachment_bar(t, cx)),
            Side::Layers => Some(self.draw_layer_bar(t, cx)),
        };
        div()
            .w(px(self.sidebar_shown_width()))
            .h_full()
            .flex_none()
            .absolute()
            .left(px(self.sidebar_shown_width() * (self.slide.open - 1.0)))
            .top_0()
            .when(self.is_small(), |d| d.shadow_xl().occlude())
            .flex()
            .flex_col()
            .bg(t.panel)
            .border_r_1()
            .border_color(t.line)
            .child(tabs)
            .child(div().relative().flex_1().min_h_0().child(list).child(self.draw_scrollbar(List::Sidebar, t, cx)))
            .children(below)
    }

    /// The name of the file. Where it is and its title show when the mouse is over it.
    fn file_name(&self, alone: bool) -> Stateful<Div> {
        let path = self.path().map(|p| std::path::absolute(p).unwrap_or(p.into()).to_string_lossy().into_owned());
        let name = div().id("file-name").pl_2().when(alone, |d| d.pr_2()).min_w_0().truncate().child(self.name.clone());
        if let Some(path) = path { name.tooltip(tip(path)) } else { name }
    }

    /// The title after the name of the file. A click makes it a field.
    fn document_title(&self, t: Theme, cx: &mut Context<Self>) -> Option<Div> {
        let title = self.document.as_ref()?.title().filter(|t| !t.trim().is_empty());
        let dot = self.tab_bar.is_none().then(|| div().px_1().text_color(t.faint).child("\u{b7}"));
        let row = div().flex().items_center().min_w_0().children(dot);
        if self.titling {
            // In place, as wide as what is typed, which the hidden text sees to. Nothing beside it moves when the typing begins.
            let text = SharedString::from(self.title_field.read(cx).text().to_string());
            let text = if text.is_empty() { "Untitled".into() } else { text };
            let field = div()
                .id("title-field")
                .relative()
                .px_1()
                .min_w_0()
                .rounded(px(4.0))
                .bg(t.hover)
                .cursor(CursorStyle::IBeam)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(div().opacity(0.0).truncate().child(text))
                .child(div().absolute().top_0().bottom_0()// With room for the cursor after the last letter.
                    .left_1().right(px(1.0)).child(self.title_field.clone()));
            return Some(row.child(field));
        }
        let shown = div()
            .id("title")
            .px_1()
            .min_w_0()
            .truncate()
            .rounded(px(4.0))
            .hover(|s| s.bg(t.hover))
            .when(title.is_none(), |d| d.text_color(t.faint))
            .child(title.unwrap_or("Untitled".into()))
            .tooltip(tip("Change title".into()))
            // The toolbar can also be the title bar, which moves the window.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _, window, cx| this.edit_title(window, cx)));
        Some(row.child(shown))
    }

    /// How wide the box for the page number is: enough for every number there is, in whatever digits.
    fn number_width(&self, window: &Window) -> Pixels {
        let style = window.text_style();
        let size = px(TEXT);
        let widest = ('0'..='9').map(|digit| {
            let run = TextRun { len: 1, font: style.font(), color: style.color, background_color: None, underline: None, strikethrough: None };
            window.text_system().shape_line(digit.to_string().into(), size, &[run], None).width
        });
        let widest = widest.fold(px(0.0), Pixels::max);
        // One digit would be hard to hit.
        let digits = self.sizes.len().to_string().len().max(2);
        // With the space and the line around it, and the cursor.
        widest * digits as f32 + px(16.0 + 2.0 + 3.0)
    }

    fn toolbar(&mut self, window: &Window, t: Theme, cx: &mut Context<Self>) -> Div {
        let open = self.document.is_some();
        let group = || div().flex().items_center().gap_1();
        let look = |on: bool| match (open, on) {
            (false, _) => Look::Disabled,
            (true, true) => Look::On,
            (true, false) => Look::Normal,
        };
        let between = || div().flex_none().w(px(1.0)).h(px(18.0)).mx(px(3.0)).bg(t.line);
        let able = |on: bool| if on { Look::Normal } else { Look::Disabled };
        // What the menus have too goes first.
        let (wide, small) = (self.content.0 >= NARROW, self.is_small());
        let [undone, redone] = self.steps();
        let bar = div()
            .h(px(TOOLBAR))
            .flex_none()
            .px(px(7.0))
            .flex()
            .items_center()
            .bg(t.panel)
            .border_b_1()
            .border_color(t.line)
            .child(
                group()
                    .flex_1()
                    .min_w_0()
                    // macOS has them in its menu bar.
                    .when(!cfg!(target_os = "macos"), |d| d.child(self.menu_button(t, cx)))
                    .child(
                        icon_button("sidebar", if self.shows_sidebar() { "Hide sidebar (Ctrl+B)" } else { "Show sidebar (Ctrl+B)" }, Look::Normal, t)
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_sidebar(cx))),
                    )
                    .when(wide && Settings::of(cx).history == History::Shown, |d| d
                        .child(
                            icon_button("left", "Back (Alt+Left)", able(!self.history.is_empty()), t)
                                .on_click(cx.listener(|this, _, _, cx| this.back(false, cx))),
                        )
                        .child(
                            icon_button("right", "Forward (Alt+Right)", able(!self.future.is_empty()), t)
                                .on_click(cx.listener(|this, _, _, cx| this.back(true, cx))),
                        ))
                    .when(!small, |d| d.child(
                        icon_button("open", "Open (Ctrl+O)", Look::Normal, t)
                            .on_click(cx.listener(|this, _, window, cx| this.choose(window, cx))),
                    ))
                    .child(
                        {
                            let (icon, tip) = if cfg!(target_family = "wasm") { ("download", "Download (Ctrl+S)") } else { ("save", "Save (Ctrl+S)") };
                            icon_button(icon, tip, able(self.can_save(cx)), t)
                        }
                            .on_click(cx.listener(|this, _, window, cx| this.save(false, None, window, cx))),
                    )
                    .when(!small && self.tab_bar.is_none(), |d| d.child(self.file_name(!wide || self.document.is_none())))
                    .children(self.document_title(t, cx).filter(|_| wide))
                    .when(wide && self.is_modified(cx), |d| d.child(
                        // Without the gap of the group, the dot is in the middle.
                        div().flex().flex_none().ml(px(-4.0)).text_color(t.faint).child(div().px_1().child("\u{b7}")).child(div().px_1().child("Edited")),
                    )),
            )
            // Without a document there are no pages to count or to zoom.
            .child(group().flex_none().when(open, |d| d.child(
                group()
                    .flex_none()
                    .child(
                        div()
                            .w(self.number_width(window))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(boxed(&self.page_field, t)),
                    )
                    .child(div().px_1().whitespace_nowrap().text_color(t.faint).child(format!("/ {}", self.sizes.len())))
                    .when(!small, |d| d
                        .child(between())
                        .child(
                            group()
                                .flex_none()
                                // As over the other numbers, the wheel changes it.
                                .on_scroll(cx.listener(|this, e: &ScrollEvent, _, cx| {
                                    cx.stop_propagation();
                                    let by = this.markup.wheel.turned(e);
                                    if by != 0.0 {
                                        this.zoom_step(by > 0.0, cx);
                                    }
                                }))
                                .child(
                                    icon_button("minus", "Zoom out (Ctrl+-)", look(false), t)
                                        .on_click(cx.listener(|this, _, _, cx| this.zoom_step(false, cx))),
                                )
                                .child(self.zoom_button(t, cx))
                                .child(
                                    icon_button("plus", "Zoom in (Ctrl+=)", look(false), t)
                                        .on_click(cx.listener(|this, _, _, cx| this.zoom_step(true, cx))),
                                ),
                        )
                        .child(between())
                        .child(match self.fit {
                            Some(Fit::Page) => icon_button("width", "Fit to width (Ctrl+2)", look(false), t)
                                .on_click(cx.listener(|this, _, _, cx| this.fit(Fit::Width, cx))),
                            _ => icon_button("fit-page", "Fit to page (Ctrl+3)", look(false), t)
                                .on_click(cx.listener(|this, _, _, cx| this.fit(Fit::Page, cx))),
                        })
                        .child(self.column_button(t, cx))
                        .child(between()))
            ))
            .child(
                group()
                    .child(
                        icon_button_for("undo", "undo", format!("{} (Ctrl+Z)", menu::step_name("Undo", &undone)), able(self.can_undo()), t)
                            .on_click(cx.listener(|this, _, _, cx| this.undo(cx))),
                    )
                    .child(
                        icon_button_for("redo", "redo", format!("{} (Ctrl+Shift+Z)", menu::step_name("Redo", &redone)), able(self.can_redo()), t)
                            .on_click(cx.listener(|this, _, _, cx| this.redo(cx))),
                    )
                    .when(!small, |d| d.child(between()))
                    .child(
                        icon_button("search", "Find (Ctrl+F)", look(self.search.open), t)
                            .on_click(cx.listener(|this, _, window, cx| {
                                if this.search.open { this.close_search(window, cx) } else { this.find(window, cx) }
                            })),
                    )
                    .when(!small, |d| d.child(between()).child(
                        icon_button("settings", "Settings (Ctrl+,)", if self.settings_open { Look::On } else { Look::Normal }, t)
                            .on_click(cx.listener(|this, _, window, cx| this.toggle_settings(window, cx))),
                    ))),
            );
        bar
    }

    /// Shows how many pages are in a row, and opens a list to change that.
    fn column_button(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        const ALL: [(&str, &str); 4] = [("columns-1", "One column"), ("columns-2", "Two columns"), ("columns-3", "Three columns"), ("columns-4", "Four columns")];
        let (now, open) = (self.columns.clamp(1, ALL.len()), self.column_list);
        let button = div()
            .id("columns")
            .h(px(30.0))
            .pl(px(5.0))
            .pr(px(2.0))
            .flex()
            .items_center()
            .rounded(px(6.0))
            .map(|d| if open { d.bg(t.pressed) } else { d.hover(|s| s.bg(t.hover)).tooltip(tip("Pages in a row".into())) })
            .child(svg().path(ALL[now - 1].0).size(px(20.0)).flex_none().text_color(t.text))
            .child(svg().path("down").size(px(12.0)).flex_none().text_color(t.faint))
            // The toolbar can also be the title bar, and must not move the window from here.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_hover(cx.listener(|this, over: &bool, _, _| this.over_column_list = *over))
            .on_click(cx.listener(|this, _, _, cx| {
                this.column_list = !this.column_list;
                cx.notify();
            }));
        let list = open.then(|| {
            let rows = ALL.into_iter().enumerate().map(|(i, (icon, name))| {
                let row = div().id(name).h(px(28.0)).px_2().flex().items_center().gap_3().rounded(px(5.0)).hover(|s| s.bg(t.hover));
                row.child(svg().path(icon).size(px(18.0)).flex_none().text_color(t.text))
                    .child(div().flex_1().whitespace_nowrap().child(name))
                    .when(i + 1 == now, |d| d.child(svg().path("check").size(px(16.0)).flex_none().text_color(t.accent)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.column_list = false;
                        this.set_columns(i + 1, cx);
                        cx.notify();
                    }))
            });
            let panel = div().p(px(5.0)).min_w(px(180.0)).flex().flex_col().rounded(px(8.0)).bg(t.panel).border_1().border_color(t.line).shadow_lg().occlude();
            let panel = panel.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_mouse_down_out(cx.listener(|this, _, _, cx| {
                // A click on the button closes it too, by itself.
                if !this.over_column_list {
                    this.column_list = false;
                    cx.notify();
                }
            }));
            div().absolute().right_0().top(px(34.0)).child(deferred(panel.children(rows)))
        });
        div().relative().flex_none().child(button).children(list)
    }

    fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        if self.document.is_some() {
            let shown = if self.is_small() { &mut self.sidebar_over } else { &mut self.sidebar };
            *shown = !*shown;
            cx.notify();
        }
    }

    /// Zooms as the window or the pages want it now.
    fn refit(&mut self, fit: Fit) {
        if self.sizes.is_empty() {
            return;
        }
        let page = self.current_page();
        self.zoom_to(self.fit_zoom(fit, page), 0.0);
        if fit == Fit::Page {
            self.scroll_to(0.0, self.top(page) - self.gap() / 2.0);
        }
    }

    /// Puts this many pages in each row.
    fn set_columns(&mut self, columns: usize, cx: &mut Context<Self>) {
        let Some(document) = self.document.clone().filter(|_| columns != self.columns) else { return };
        let page = self.current_page();
        let above = (self.scroll.1 - self.top(page)) / self.zoom;
        let more = columns > self.columns;
        self.columns = columns;
        if let Err(e) = Settings::change(cx, |s| s.columns = columns) {
            self.say(e, cx);
        }
        #[cfg(target_os = "macos")]
        {
            let menus = menu::menu_bar(columns, &Settings::of(cx).recent);
            cx.set_menus(menus);
        }
        self.lay_out(&document);
        self.scroll_to(0.0, self.top(page) + above * self.zoom);
        self.aimed = page;
        // So that all of them can be seen.
        match self.fit {
            Some(fit) => self.refit(fit),
            None if more && self.zoom > self.width_zoom() => self.zoom_to(self.width_zoom(), 0.0),
            None => {}
        }
        cx.notify();
    }

    /// A key for the next or previous page scrolls by a view, or by a row if that is what fits.
    fn turn_page(&mut self, down: bool, cx: &mut Context<Self>) {
        if self.fit != Some(Fit::Page) || self.sizes.is_empty() {
            let by = self.view.1 - 40.0;
            return self.nudge(0.0, if down { by } else { -by }, cx);
        }
        self.picked.active = false;
        let row = self.row(self.current_page());
        let row = if down { row + 1 } else { row.saturating_sub(1) };
        self.go_to((row * self.in_row()).min(self.sizes.len() - 1), cx);
    }

    fn new_document(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A sheet of A4.
        match Document::blank(595.28, 841.89) {
            Ok(document) => {
                let file = Chosen { name: "New.pdf".into(), path: None, data: vec![], stamp: None };
                // Like a picture, it is in no PDF file yet.
                let opened = edit::Opened { file, document, bookmarks: vec![], picture: true, signed: vec![] };
                self.show_opened(opened, window, cx);
            }
            Err(e) => self.say(e.0, cx),
        }
    }

    fn fit(&mut self, fit: Fit, cx: &mut Context<Self>) {
        if self.document.is_none() {
            return;
        }
        self.zooming(|this| {
            this.fit = Some(fit);
            this.refit(fit);
        });
        cx.notify();
    }

    fn search_panel(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        let count = self.search.count();
        let empty = self.search_field.read(cx).text().trim().is_empty();
        let status = match self.search.current {
            _ if empty => String::new(),
            Some((page, i)) => {
                let before: usize = self.search.hits.range(..page).map(|(_, h)| h.len()).sum();
                format!("{} of {count}", before + i + 1)
            }
            None if self.search.running.is_some() => "Searching...".into(),
            None => "Not found".into(),
        };
        let can = self.search.current.is_some() && !self.search.replacing_now;
        let replacing = self.search.replaces.then(|| {
            let button = |id: &'static str, name: &'static str| text_button(id, name, false, t).when(!can, |d| d.opacity(0.4));
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(boxed(&self.replace_field, t).flex_1().min_w_0())
                .child(button("replace-one", "Replace").on_click(cx.listener(|this, _, _, cx| this.replace(false, cx))))
                .child(button("replace-all", "Replace all").on_click(cx.listener(|this, _, _, cx| this.replace(true, cx))))
        });
        div()
            .absolute()
            .top(px(8.0))
            .right(px(SCROLLBAR + 8.0))
            .w(px((self.view.0 - SCROLLBAR - 16.0).min(400.0)))
            .p(px(6.0))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .rounded(px(8.0))
            .bg(t.panel)
            .border_1()
            .border_color(t.line)
            .shadow_lg()
            .occlude()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(boxed(&self.search_field, t).flex_1().min_w_0())
                    .child(div().w(px(if self.is_small() { 72.0 } else { 92.0 })).flex_none().text_center().text_color(t.faint).child(status))
                    .child(
                        icon_button("up", "Previous (Shift+Enter)", Look::Normal, t)
                            .on_click(cx.listener(|this, _, _, cx| this.next_hit(false, cx))),
                    )
                    .child(
                        icon_button("down", "Next (Enter)", Look::Normal, t).on_click(cx.listener(|this, _, _, cx| this.next_hit(true, cx))),
                    )
                    .child(
                        icon_button("close", "Close (Escape)", Look::Normal, t)
                            .on_click(cx.listener(|this, _, window, cx| this.close_search(window, cx))),
                    )
            )
            .children(replacing)
    }

    fn toggle_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_open = !self.settings_open;
        self.show_name(cx);
        // So that Escape closes it.
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn settings_panel(&self, t: Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let this = cx.weak_entity();
        let change = move |cx: &mut App, f: &dyn Fn(&mut Settings)| {
            if let Err(e) = Settings::change(cx, f) {
                let _ = this.update(cx, |this, cx| this.say(e, cx));
            }
        };
        let small = self.is_small();
        let row = |name: &'static str, options: Div| {
            // With an id, as several rows have options of the same name.
            div().id(name).flex().items_center().child(div().w(px(if small { 112.0 } else { 150.0 })).flex_none().child(name)).child(options.flex_1())
        };
        let now = Settings::of(cx).clone();
        let spelling = change.clone();
        let wheel_button = change.clone();
        let (appearance, zoom, sidebar, tools_side, page_marks, history, home_end, smooth, acceleration) =
            (change.clone(), change.clone(), change.clone(), change.clone(), change.clone(), change.clone(), change.clone(), change.clone(), change);
        let panel = div()
            .id("settings-panel")
            .w(px(440.0))
            .max_w_full()
            .p_5()
            .flex()
            .flex_col()
            .gap_3()
            .rounded(px(10.0))
            .bg(t.panel)
            .shadow_xl()
            .occlude()
            // Clicks beside it close it.
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_size(px(15.0)).font_weight(FontWeight::SEMIBOLD).child("Settings"))
                    .child(
                        icon_button("close", "Close (Escape)", Look::Normal, t)
                            .on_click(cx.listener(|this, _, window, cx| this.toggle_settings(window, cx))),
                    ),
            )
            .child(row("Appearance", options(Appearance::ALL, now.appearance, t, move |v, _, cx| appearance(cx, &|s| s.appearance = v))))
            .child(row("Zoom on opening", options(Zoom::ALL, now.zoom, t, move |v, _, cx| zoom(cx, &|s| s.zoom = v))))
            .child(row("Sidebar at start", options(Sidebar::ALL, now.sidebar, t, move |v, _, cx| sidebar(cx, &|s| s.sidebar = v))))
            .child(row("Toolbar position", options(ToolsSide::ALL, now.tools_side, t, move |v, _, cx| tools_side(cx, &|s| s.tools_side = v))))
            // In the order of the rows around it, though it is hidden at first.
            .child(row("Bookmarks on pages", options(&[(PageMarks::Shown, "Shown"), (PageMarks::Hidden, "Hidden")], now.page_marks, t, move |v, _, cx| page_marks(cx, &|s| s.page_marks = v))))
            .child(row("Back/forward buttons", options(History::ALL, now.history, t, move |v, _, cx| history(cx, &|s| s.history = v))))
            .child(row("Home/End keys", options(HomeEnd::ALL, now.home_end, t, move |v, _, cx| home_end(cx, &|s| s.home_end = v))))
            .child(row("Your name", boxed(self.comments.name_field(), t)))
            .when(crate::spelling::is_available(), |d| {
                d.child(row("Check spelling", options(Spelling::ALL, now.spelling, t, move |v, _, cx| spelling(cx, &|s| s.spelling = v))))
            })
            // macOS smooths by itself.
            .when(!cfg!(target_os = "macos"), |d| {
                d.child(row("Smooth scrolling", options(Smooth::ALL, now.smooth, t, move |v, _, cx| smooth(cx, &|s| s.smooth = v))))
            })
            .child(row("Wheel button scrolls", options(WheelButton::ALL, now.wheel_button, t, move |v, _, cx| wheel_button(cx, &|s| s.wheel_button = v))))
            .when(cfg!(target_os = "linux"), |d| {
                let choose = move |v, _: &mut Window, cx: &mut App| {
                    #[cfg(target_os = "linux")]
                    if v == Acceleration::On {
                        gpui_renderer_wgpu::try_card_again();
                    }
                    acceleration(cx, &|s| s.acceleration = v)
                };
                d.child(row("Hardware acceleration", options(Acceleration::ALL, now.acceleration, t, choose)))
            })
            .child(div().flex().child(
                text_button("about-app", "About PDFrond", false, t)
                    .on_click(cx.listener(|this, _, window, cx| this.show_about(Some(about::About::App), window, cx))),
            ));
        Self::over_pages().id("settings").on_click(cx.listener(|this, _, window, cx| this.toggle_settings(window, cx))).child(panel)
    }

    /// Dims the pages behind a panel. Below the toolbar, so that the window can still be moved and closed.
    /// How far above the bottom right corner messages are, and how wide they can be: beside the tools if there is room, and else above.
    fn corner_place(&self, cx: &App) -> (f32, f32) {
        let beside = Settings::of(cx).tools_side != ToolsSide::Bottom;
        // What belongs to a tool can be wider than the bar with all of them.
        let bars = match self.markup.tool {
            None if beside => 0.0,
            Some(_) if self.has_options_beside(cx) => 0.0,
            None => TOOLS.min(self.view.0),
            Some(_) if self.has_field_bar() => 620.0,
            Some(markup::Tool::Watermark) => 720.0,
            Some(_) => TOOLS.min(self.view.0),
        };
        let room = (self.content.0 - self.sidebar_width() - bars) / 2.0 - 36.0;
        match () {
            _ if !self.markup.open => (20.0, 560.0),
            _ if room >= 240.0 => (20.0, room.min(560.0)),
            _ if self.markup.tool.is_none() || self.has_options_beside(cx) => (if beside { 20.0 } else { 68.0 }, 560.0),
            _ if self.has_field_bar() => (212.0, 560.0),
            _ => (118.0, 560.0),
        }
    }

    fn over_pages() -> Div {
        div().absolute().top(px(TOOLBAR)).bottom_0().w_full().px_2().occlude().bg(rgba(0x00000060)).flex().items_center().justify_center()
    }

    fn panel(t: Theme) -> Div {
        div().w(px(360.0)).max_w_full().p_5().flex().flex_col().gap_3().rounded(px(10.0)).bg(t.panel).shadow_xl()
    }

    fn panel_title(title: &'static str) -> Div {
        div().text_size(px(15.0)).font_weight(FontWeight::SEMIBOLD).child(title)
    }

    fn password_panel(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        let asked = self.password.as_ref();
        let wrong = asked.and_then(|p| p.wrong);
        let certificate = match asked.map(|p| &p.asks) {
            Some(Asks::Certificate(file)) => Some(file.as_ref().map(|f| SharedString::from(f.0.clone()))),
            _ => None,
        };
        let adding = asked.and_then(|p| p.adding.as_ref()).and_then(|a| a.name());
        let name = asked.and_then(|p| p.file.as_ref()).map(|f| f.file.name.as_str()).or(adding).unwrap_or("this file");
        let action = if adding.is_some() { "Add" } else { "Open" };
        let panel = Self::panel(t)
            .child(Self::panel_title(if certificate.is_some() { "Certificate required" } else { "Password required" }))
            .child(div().text_color(t.faint).child(match (wrong, &certificate) {
                (Some(wrong), _) => wrong.to_string(),
                (None, Some(_)) => format!("{name} is locked for the owners of some certificates. Choose yours to {}.", if adding.is_some() { "add it" } else { "open it" }),
                (None, None) => format!("{name} is password protected. Enter the password to {}.", if adding.is_some() { "add it" } else { "open it" }),
            }))
            .when_some(certificate.clone(), |d, file| {
                let choose = text_button("opener-file", if file.is_some() { "Change..." } else { "Choose file..." }, file.is_none(), t)
                    .on_click(cx.listener(|this, _, window, cx| this.choose_opener(window, cx)));
                let has = file.is_some();
                let shown = div().flex_1().min_w_0().truncate().when(!has, |d| d.text_color(t.faint)).child(file.unwrap_or("A .p12 or .pfx file".into()));
                d.child(div().flex().items_center().gap_3().child(choose).child(shown))
                    .when(has, |d| d.child(div().text_color(t.faint).child("Certificate password")))
            })
            .when(!matches!(certificate, Some(None)), |d| d.child(password::password_box("open-password", &self.password_field, None, t, cx)))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap_2()
                    .child(
                        text_button("cancel", "Cancel", false, t)
                            .on_click(cx.listener(|this, _, window, cx| this.close_password(window, cx))),
                    )
                    .child(
                        text_button("unlock", action, true, t)
                            .when(matches!(certificate, Some(None)), |d| d.opacity(0.4))
                            .on_click(cx.listener(|this, _, window, cx| this.unlock(window, cx))),
                    ),
            );
        Self::over_pages().child(panel)
    }

    fn welcome(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_2()
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        text_button("choose", "Open file", true, t)
                            .on_click(cx.listener(|this, _, window, cx| this.choose(window, cx))),
                    )
                    .child(
                        text_button("new", "New PDF", false, t)
                            .on_click(cx.listener(|this, _, window, cx| this.new_document(window, cx))),
                    ),
            )
            .child(div().text_color(t.faint).child("or drop a file here"))
            .children(self.draw_recent(t, cx))
    }

    /// Takes fingers that drag something on a page, or select text.
    fn touch_pages(&self, cx: &mut Context<Self>) -> Div {
        let (now, long, select) = (cx.entity(), cx.entity(), cx.entity());
        let select = canvas(
            |area, window, _| window.insert_hitbox(area, HitboxBehavior::Normal),
            move |_, area, window, _| {
                window.on_mouse_event(move |e: &LongPressEvent, pass, window, cx| {
                    let free = e.phase == TouchPhase::Started && pass == DispatchPhase::Bubble && !window.default_prevented();
                    if free && area.is_hovered(window) && select.update(cx, |this, cx| this.select_word(e.start_position, cx)) {
                        window.prevent_default();
                    }
                });
            },
        );
        div()
            .absolute()
            .size_full()
            // Below the other, as whatever is later comes first.
            .child(select.absolute().size_full())
            .child(touch::handle(Hold::Touch, move |at, cx| now.update(cx, |this, cx| this.finger_drags(at, Hold::Touch, cx))))
            .child(touch::handle(Hold::Long, move |at, cx| long.update(cx, |this, cx| this.finger_drags(at, Hold::Long, cx))))
    }

    fn draw_pages(&mut self, t: Theme, cx: &mut Context<Self>) -> Div {
        let visible = self.visible();
        let pages: Vec<Div> = visible.map(|p| self.draw_page(p, t, cx)).collect();
        let bar = self.scrollbar().map(|(top, height)| {
            div()
                .absolute()
                .right(px(2.0))
                .top(px(top + 2.0))
                .w(px(SCROLLBAR - 4.0))
                .h(px(height - 4.0))
                .rounded_full()
                .bg(scrollbar_color(matches!(self.drag, Some(Drag::Scrollbar(_))), t))
        });
        let ticks = self.draw_ticks();
        let marks = self.draw_page_marks(t, cx);
        let pages = div()
            .id("pages")
            .key_context("Pages")
            .track_focus(&self.focus)
            .size_full()
            .overflow_hidden()
            .bg(t.desk)
            .map(|d| match () {
                _ if matches!(self.drag, Some(Drag::Markup | Drag::Crop(_) | Drag::Lines(_))) => d.cursor(match self.cursor {
                    Some(CursorStyle::OpenHand) => CursorStyle::ClosedHand,
                    other => other.unwrap_or(CursorStyle::Arrow),
                }),
                _ if self.drag.is_none() && self.cursor.is_some() => d.cursor(self.cursor.unwrap_or(CursorStyle::Arrow)),
                _ if self.drag.is_none() && self.over_link.is_some() => d.cursor(CursorStyle::PointingHand),
                _ if self.over_text || matches!(self.drag, Some(Drag::Select(..))) => d.cursor(self.cursor_of_text(self.point_on_page(self.mouse).0)),
                _ => d,
            })
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                this.over_pages = *over;
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::right_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::wheel_down))
            .on_scroll(cx.listener(|this, e: &ScrollEvent, window, cx| {
                let d = e.delta.pixel_delta(px(40.0));
                if e.modifiers.secondary(cx) {
                    let (x, y) = this.local(e.position);
                    this.zooming(|this| {
                        this.fit = None;
                        this.zoom_about(this.zoom * (f32::from(d.y) / 500.0).exp(), x, y);
                    });
                } else if Self::is_step(e, cx) {
                    let (x, y) = this.coast.pages;
                    this.coast.pages = (x - f32::from(d.x), y - f32::from(d.y));
                } else {
                    this.scroll_by(-f32::from(d.x), -f32::from(d.y));
                }
                this.update_drag();
                if this.drag == Some(Drag::Markup) {
                    this.markup_move(window, cx);
                }
                cx.notify();
            }))
            .on_pinch(cx.listener(|this, e: &PinchEvent, _, cx| {
                let (x, y) = this.local(e.position);
                this.zooming(|this| {
                    this.fit = None;
                    this.zoom_about(this.zoom * (1.0 + e.delta), x, y);
                });
                cx.notify();
            }))
            .children(pages)
            .children(marks)
            .children(ticks)
            .children(bar)
            .child(self.touch_pages(cx))
            .when(self.document.is_none(), |d| d.child(self.welcome(t, cx)));
        // Where a link leads, as in browsers.
        let address = self.over_link.as_ref().and_then(|l| match &l.target {
            Target::Address(address) => Some(address.clone()),
            Target::Page(page, ..) => Some(format!("Page {}", page + 1).into()),
        });
        let address = address.map(|address| {
            div()
                .absolute()
                .left(px(8.0))
                .bottom(px(8.0))
                .max_w(relative(0.8))
                .px_2()
                .py_1()
                .rounded(px(6.0))
                .bg(t.panel)
                .border_1()
                .border_color(t.line)
                .shadow_sm()
                .text_size(px(12.0))
                .truncate()
                .child(address)
        });
        // The search field is not inside the pages, whose keys would get in the way of typing.
        // The same goes for text on a page.
        let lines = self.draw_lines(t, cx);
        let typing = self.draw_typing(t, cx).or_else(|| self.draw_text_field());
        let form_menu = self.draw_form_menu(t, cx);
        let card = self.card(t, cx).or_else(|| self.text_card(t, cx)).or_else(|| self.arrange_card(t, cx)).or_else(|| self.group_card(t, cx));
        // What is dragged in the sidebar is held wherever the mouse goes.
        let holds = self.holds_pages() || self.marking.held;
        let hand = holds.then(|| canvas(|_, _, _| (), |_, _, window, _| window.set_window_cursor_style(CursorStyle::ClosedHand)).absolute().size_0());
        let tools = (self.markup.open && self.document.is_some() && self.beside.is_none()).then(|| self.tools(t, cx));
        div()
            .relative()
            .flex_1()
            .h_full()
            .min_w_0()
            .overflow_hidden()
            .child(pages)
            .children(address)
            .children(lines)
            .children(typing)
            .children(form_menu)
            .children(card)
            .children(hand)
            .children(tools)
            .when(self.search.open, |d| d.child(self.search_panel(t, cx)))
    }
}

/// Whether a detail bitmap is at the right scale and includes an area.
fn covers(b: &Bitmap, scale: f32, area: [u32; 4]) -> bool {
    let [x, y, w, h] = b.area;
    b.scale == scale && x <= area[0] && y <= area[1] && x + w >= area[0] + area[2] && y + h >= area[1] + area[3]
}

impl Focusable for Viewer {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Viewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::of(window, cx);
        self.clock += 1;
        #[cfg(target_os = "macos")]
        if window.is_window_active() {
            menu::follow(self.about_menus(), self.steps(), cx);
        }
        // Typing can end in many ways, and its field no longer shows then.
        self.leave_field(window, cx);
        self.leave_title(window, cx);
        self.leave_line(window, cx);
        self.leave_naming(window, cx);
        self.follow_attachments(window, cx);
        self.follow_layers();
        // The key is not kept longer than it is needed.
        if matches!(self.certifying, Some(certificate::Certifying::Placing { .. })) && !self.is_certifying() {
            self.certifying = None;
        }
        // A file that was dragged out of the window says no more.
        if !cx.has_active_drag() && !matches!(self.drag, Some(Drag::Pages(..))) && !self.picked.awaited {
            self.picked.gap = None;
        }
        self.pixels = window.scale_factor();
        let content = frame::content(window);
        let bar = self.tab_bar.unwrap_or(0.0);
        self.corner = (content.origin.x.into(), f32::from(content.origin.y) + bar);
        let size = size(content.size.width, content.size.height - px(bar));
        let old = self.view;
        self.content = (size.width.into(), size.height.into());
        self.slide_sidebar(window);
        let sidebar = self.slide.open > 0.0;
        self.measure();
        if old != self.view {
            if let Some(fit) = self.fit {
                self.refit(fit);
            } else if self.document.is_some() && (self.zoom, self.scroll) == (self.opened_zoom, (0.0, 0.0)) {
                self.zoom = self.first_zoom(Settings::of(cx).zoom);
                self.opened_zoom = self.zoom;
            }
            self.scroll_by(0.0, 0.0);
        }
        self.autoscroll(window);
        self.wheel_scroll_on(window);
        self.slide_shelf(window);
        if self.password.as_mut().is_some_and(|p| std::mem::take(&mut p.begins)) {
            self.password_field.update(cx, |f, cx| {
                f.masked = true;
                f.set_text("", cx);
                f.take_focus(window, cx);
            });
        }
        self.share_options(cx);
        self.update_float(window);
        self.update_text(cx);
        self.show_repeated(cx);
        self.follow_line(window, cx);
        // Not at every size on the way to another one.
        if self.slide.open == self.slide.goal {
            self.request(cx);
        }
        self.evict(window);
        Bench::tick(self, window, cx);

        let page = if self.sizes.is_empty() { 0 } else { self.current_page() };
        if page != self.shown_page {
            self.shown_page = page;
            self.show_thumb(page, window);
        }
        let label = if self.document.is_some() { (page + 1).to_string() } else { String::new() };
        if !self.page_field.read(cx).is_focused(window) && self.page_field.read(cx).text() != label {
            self.page_field.update(cx, |f, cx| f.set_text(label, cx));
        }

        self.follow_comments(window, cx);
        let sidebar = sidebar.then(|| self.draw_sidebar(t, cx));
        let (beside_pages, over) = if self.is_small() {
            // A tap beside it closes it.
            let close = cx.listener(|this, _: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                this.sidebar_over = false;
                cx.notify();
            });
            let behind = || div().absolute().size_full().occlude().bg(rgba(0x00000060)).opacity(self.slide.open).on_mouse_down(MouseButton::Left, close);
            (None, sidebar.map(|s| div().absolute().size_full().child(behind()).child(s)))
        } else {
            // It moves behind the edge of the window, and the pages make room.
            (sidebar.map(|s| div().relative().flex_none().h_full().w(px(self.sidebar_width())).overflow_hidden().child(s)), None)
        };
        // In the middle of the pages, like the tools.
        let beside = self.sidebar_width();
        let (up, widest) = self.corner_place(cx);
        let clear = if self.markup.open && Settings::of(cx).tools_side == ToolsSide::Right { 58.0 } else { 0.0 };
        // Above what tells how far work in the background is.
        let up = up + 64.0 * [self.recognition.is_some(), self.exporting.is_some()].iter().filter(|b| **b).count() as f32;
        let message = self.move_toast(window).map(|(m, there)| {
            div()
                .absolute()
                .bottom(px(up - 14.0 * (1.0 - there)))
                .opacity(there)
                .left(px(beside))
                .right_0()
                .pl_2()
                .pr(px(if self.is_small() { 8.0 } else { 20.0 } + clear))
                .flex()
                .justify_end()
                .child(
                    div()
                        .id("message")
                        .on_hover(cx.listener(|this, over: &bool, _, cx| {
                            this.toast_held = *over;
                            if !over {
                                this.expire(LINGER, cx);
                            }
                        }))
                        .max_w(px(widest))
                        .min_w_0()
                        .pl_4()
                        .pr_2()
                        .py_2()
                        .flex()
                        .items_center()
                        .gap_3()
                        .rounded(px(8.0))
                        .bg(t.panel)
                        .border_1()
                        .border_color(t.line)
                        .shadow_lg()
                        .occlude()
                        // The button is below, as there can be little room beside the tools.
                        .child(div().min_w_0().flex().flex_col().items_start().child(m).children(self.saved_at.as_ref().filter(|s| s.0 == self.said).map(|_| {
                            let button = div().id("show-saved").ml(px(-6.0)).px(px(6.0)).py(px(2.0)).rounded(px(5.0)).text_color(t.accent);
                            button.hover(|s| s.bg(t.hover)).child(menu::SHOW).on_click(cx.listener(|this, _, _, cx| this.show_saved(cx)))
                        })))
                        .child(icon_button("close", "Dismiss", Look::Normal, t).on_click(cx.listener(|this, _, _, cx| {
                            this.message = None;
                            cx.notify();
                        }))),
                )
        });
        let password = self.password.is_some().then(|| self.password_panel(t, cx));

        let page_menu = self.draw_page_menu(t, cx);
        let popup = self.draw_popup(t, cx);
        let spelling_menu = self.draw_spelling_menu(t, cx);
        let recognition = self.draw_recognition(t, cx);
        let certifying = self.certificate_panel(t, cx);
        let about = self.about_panel(t, cx);
        let page_size = self.page_size_panel(t, cx);
        let locking = self.locking_panel(t, cx);
        let linking = self.linking_panel(t, cx);
        let compressing = self.compressing_panel(t, cx);
        let stamping = self.stamps_panel(t, cx);
        let splitting = self.splitting_panel(t, cx);
        let imaging = self.imaging_panel(t, cx);
        let finder = self.draw_finder(t, cx);
        let exporting = self.draw_exporting(t, cx);
        let redacting = self.redact_panel(t, cx);
        let asking = self.versions.asking.is_some().then(|| self.save_panel(t, cx));
        #[cfg(not(target_family = "wasm"))]
        let found = self.found_panel(t, cx);
        #[cfg(target_family = "wasm")]
        let found: Option<Div> = None;

        let signing = self.signature_panel(t, cx).filter(|_| password.is_none());
        let settings = (self.settings_open && password.is_none()).then(|| self.settings_panel(t, cx));

        let content = div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .text_size(px(TEXT))
            .line_height(px(20.0))
            .text_color(t.text)
            .on_action(cx.listener(|this, _: &Open, window, cx| this.choose(window, cx)))
            .on_action(cx.listener(|this, _: &ShowAbout, window, cx| this.show_about(Some(about::About::App), window, cx)))
            .on_action(cx.listener(|this, _: &ShowLicences, window, cx| this.show_about(Some(about::About::Licences), window, cx)))
            .on_action(cx.listener(|this, _: &RemovePersonal, window, cx| this.remove_personal(window, cx)))
            .on_action(cx.listener(|this, _: &ShowPrivacy, window, cx| this.show_about(Some(about::About::Privacy), window, cx)))
            .on_action(cx.listener(|_, _: &ShowSource, _, cx| cx.open_url(about::SOURCE)))
            .on_action(cx.listener(|this, _: &CopyPath, _, cx| this.copy_path(cx)))
            .on_action(cx.listener(|this, _: &ShowInFolder, _, cx| this.show_in_folder(cx)))
            .on_action(cx.listener(|this, _: &ShowDocument, window, cx| this.show_document(window, cx)))
            .on_action(cx.listener(|this, _: &Recognize, window, cx| this.recognize(window, cx)))
            .on_action(cx.listener(|this, _: &Redact, _, cx| this.pick(Some(markup::Tool::Redact), cx)))
            .on_action(cx.listener(|this, _: &FindAction, window, cx| this.open_finder(window, cx)))
            .on_action(cx.listener(|this, _: &AddLink, window, cx| this.add_link(window, cx)))
            .on_action(cx.listener(|this, _: &AddSignature, window, cx| this.open_shelf(shelf::Stock::Signature, window, cx)))
            .on_action(cx.listener(|this, _: &SignWithCertificate, window, cx| this.sign_with_certificate(window, cx)))
            .on_action(cx.listener(|this, _: &Close, window, cx| this.unless_modified(edit::After::Close, window, cx)))
            .on_action(cx.listener(|this, _: &Save, window, cx| this.save(false, None, window, cx)))
            .on_action(cx.listener(|this, _: &SaveAs, window, cx| this.save(true, None, window, cx)))
            .on_action(cx.listener(|this, _: &Undo, _, cx| this.undo(cx)))
            .on_action(cx.listener(|this, _: &UndoTyping, _, cx| if this.is_typing_on_page() || this.repeated.is_some() { this.undo(cx) }))
            .on_action(cx.listener(|this, _: &RedoTyping, _, cx| if this.is_typing_on_page() || this.repeated.is_some() { this.redo(cx) }))
            .on_action(cx.listener(|this, _: &Redo, _, cx| this.redo(cx)))
            .on_action(cx.listener(|this, _: &Markup, _, cx| this.toggle_markup(cx)))
            .on_action(cx.listener(|this, _: &Highlight, _, cx| this.pick(Some(markup::Tool::Mark(pdfrond::Mark::Highlight)), cx)))
            .on_action(cx.listener(|this, _: &TextBox, _, cx| this.pick(Some(markup::Tool::Text), cx)))
            .on_action(cx.listener(|this, _: &AddTextBox, _, cx| this.pick(Some(markup::Tool::Text), cx)))
            .on_action(cx.listener(|this, _: &Underline, _, cx| this.pick(Some(markup::Tool::Mark(pdfrond::Mark::Underline)), cx)))
            .on_action(cx.listener(|this, _: &Bold, _, cx| {
                // Without text for it, the same keys are for the sidebar.
                if !this.toggle_face(None, true, cx) {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &Italic, _, cx| {
                this.toggle_face(None, false, cx);
            }))
            .on_action(cx.listener(|this, _: &PastePicture, _, cx| this.paste(cx)))
            .on_action(cx.listener(|this, _: &Remove, _, cx| if this.has_bookmarks_chosen() { this.delete_bookmarks(cx) } else { this.remove_chosen(cx) }))
            .on_action(cx.listener(|this, _: &RotateRight, _, cx| this.rotate(1, cx)))
            .on_action(cx.listener(|this, _: &RotateLeft, _, cx| this.rotate(-1, cx)))
            .on_action(cx.listener(|this, _: &Confirm, window, cx| {
                if this.splitting.is_some() && this.versions.asking.is_none() {
                    return this.split_now(window, cx);
                }
                if this.imaging.is_some() && this.versions.asking.is_none() {
                    return this.export_images(window, cx);
                }
                if this.beside.is_some() && this.versions.asking.is_none() {
                    return this.apply_beside(window, cx);
                }
                if this.repeated.is_some() && this.versions.asking.is_none() {
                    this.leave_repeated(window, cx);
                    return;
                }
                #[cfg(not(target_family = "wasm"))]
                if this.versions.asking.is_none() {
                    return this.open_found(window, cx);
                }
                this.answer_save(window, cx)
            }))
            .on_action(cx.listener(|this, _: &Print, _, cx| this.print(cx)))
            .on_action(cx.listener(|this, _: &ShowRecent, window, cx| this.show_recent(window, cx)))
            .on_action(cx.listener(|this, e: &OpenRecent, window, cx| this.open_recent(e.0.clone(), window, cx)))
            .on_action(cx.listener(|this, _: &Find, window, cx| this.find(window, cx)))
            .on_action(cx.listener(|this, _: &FindReplace, window, cx| this.find_and_replace(window, cx)))
            .on_action(cx.listener(|this, _: &FindNext, _, cx| this.next_hit(true, cx)))
            .on_action(cx.listener(|this, _: &FindPrevious, _, cx| this.next_hit(false, cx)))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(|this, _: &Cut, _, cx| this.cut_things(cx)))
            .on_action(cx.listener(|_, _: &Minimize, window, _| window.minimize_window()))
            .on_action(cx.listener(|_, _: &ZoomWindow, window, _| window.zoom_window()))
            .on_action(cx.listener(|_, _: &FullScreen, window, _| window.toggle_fullscreen()))
            .on_action(cx.listener(|this, _: &Home, _, cx| this.home_or_end(false, cx)))
            .on_action(cx.listener(|this, _: &End, _, cx| this.home_or_end(true, cx)))
            .on_action(cx.listener(|this, _: &ToPage, window, cx| {
                if this.document.is_some() {
                    this.page_field.update(cx, |f, cx| f.take_focus(window, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &Flatten, _, cx| this.flatten(cx)))
            .on_action(cx.listener(|this, _: &EditText, _, cx| this.start_editing_text(cx)))
            .on_action(cx.listener(|this, _: &DeleteAnnotations, _, cx| this.delete_annotations(cx)))
            .on_action(cx.listener(|this, _: &SelectAll, _, cx| {
                if this.pick_all_pages() || this.choose_all_bookmarks() || this.group_all(cx) {
                    return cx.notify();
                }
                this.selection = this.sizes.len().checked_sub(1).map(|last| ((0, 0), (last, usize::MAX)));
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ZoomIn, _, cx| this.zoom_step(true, cx)))
            .on_action(cx.listener(|this, _: &ZoomOut, _, cx| this.zoom_step(false, cx)))
            .on_action(cx.listener(|this, _: &ActualSize, _, cx| {
                this.zooming(|this| {
                    this.fit = None;
                    this.zoom_to(FULL, this.view.1 / 2.0);
                });
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Back, _, cx| {
                // Letting go of Alt is not for the menus.
                this.alt_since = None;
                this.back(false, cx)
            }))
            .on_action(cx.listener(|this, _: &Forward, _, cx| {
                this.alt_since = None;
                this.back(true, cx)
            }))
            .on_action(cx.listener(|this, _: &FitWidth, _, cx| this.fit(Fit::Width, cx)))
            .on_action(cx.listener(|this, _: &FitPage, _, cx| this.fit(Fit::Page, cx)))
            .on_action(cx.listener(|this, _: &OneColumn, _, cx| this.set_columns(1, cx)))
            .on_action(cx.listener(|this, _: &TwoColumns, _, cx| this.set_columns(2, cx)))
            .on_action(cx.listener(|this, _: &ThreeColumns, _, cx| this.set_columns(3, cx)))
            .on_action(cx.listener(|this, _: &FourColumns, _, cx| this.set_columns(4, cx)))
            .on_action(cx.listener(|this, _: &NewDocument, window, cx| this.new_document(window, cx)))
            .on_action(cx.listener(|this, _: &SaveClean, _, cx| this.save_clean(cx)))
            .on_action(cx.listener(|this, _: &SetPassword, window, cx| this.open_locking(window, cx)))
            .on_action(cx.listener(|this, _: &AddAttachment, window, cx| this.add_attachment(window, cx)))
            .on_action(cx.listener(|this, _: &SplitFile, window, cx| this.open_splitting(window, cx)))
            .on_action(cx.listener(|this, _: &AddStamp, window, cx| this.open_shelf(shelf::Stock::Stamp, window, cx)))
            .on_action(cx.listener(|this, _: &Compress, _, cx| this.open_compressing(cx)))
            .on_action(cx.listener(|this, _: &AddPageNumbers, window, cx| this.open_header_footer(true, window, cx)))
            .on_action(cx.listener(|this, _: &EditHeaderFooter, window, cx| this.open_header_footer(false, window, cx)))
            .on_action(cx.listener(|this, _: &EditWatermark, window, cx| this.open_watermark(window, cx)))
            .on_action(cx.listener(|this, _: &CropPages, window, cx| {
                let pages = this.picked_pages();
                this.open_crop(if pages.len() > 1 { pages } else { vec![] }, window, cx)
            }))
            .on_action(cx.listener(|this, _: &SaveWord, _, cx| this.save_word(cx)))
            .on_action(cx.listener(|this, _: &SaveImages, window, cx| this.open_imaging(vec![], window, cx)))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| this.toggle_sidebar(cx)))
            .on_action(cx.listener(|this, _: &LineUp, _, cx| this.nudge(0.0, -60.0, cx)))
            .on_action(cx.listener(|this, _: &LineDown, _, cx| this.nudge(0.0, 60.0, cx)))
            .on_action(cx.listener(|this, _: &ScrollLeft, _, cx| this.nudge(-60.0, 0.0, cx)))
            .on_action(cx.listener(|this, _: &ScrollRight, _, cx| this.nudge(60.0, 0.0, cx)))
            .on_action(cx.listener(|this, _: &PageUp, _, cx| this.turn_page(false, cx)))
            .on_action(cx.listener(|this, _: &PageDown, _, cx| this.turn_page(true, cx)))
            .on_action(cx.listener(|this, _: &FirstPage, _, cx| this.jump(|this| this.nudge(0.0, f32::MIN, cx))))
            .on_action(cx.listener(|this, _: &LastPage, _, cx| this.jump(|this| this.nudge(0.0, f32::MAX, cx))))
            .on_action(cx.listener(|this, _: &ShowSettings, window, cx| this.toggle_settings(window, cx)))
            .on_action(cx.listener(|this, _: &Dismiss, window, cx| {
                if this.stop_wheel_scroll(cx) {
                    return;
                }
                if this.versions.asking.is_some() {
                    return this.answer_cancel(cx);
                }
                #[cfg(not(target_family = "wasm"))]
                if !this.keeper.found.is_empty() {
                    // They are asked about again the next time.
                    this.keeper.found.clear();
                    return cx.notify();
                }
                if this.signing.is_some() {
                    return this.close_signing(cx);
                }
                if this.is_choosing_certificate() {
                    return this.stop_certifying(window, cx);
                }
                if this.about.is_some() {
                    return this.show_about(None, window, cx);
                }
                if this.settings_open {
                    return this.toggle_settings(window, cx);
                }
                if this.close_page_menu() {
                    return cx.notify();
                }
                if this.close_finder(window, cx) || this.close_page_size(window, cx) || this.close_locking(window, cx) || this.close_linking(window, cx) || this.close_compressing(window, cx) || this.close_stamps(window, cx) || this.close_splitting(window, cx) || this.close_imaging(window, cx) || this.close_beside(window, cx) || this.put_pages_back(cx) || this.leave_markup(window, cx) {
                    return;
                }
                this.selection = None;
                this.message = None;
                this.close_search(window, cx);
            }))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, window, cx| {
                if this.drag.is_none() {
                    this.mouse_move(e, window, cx);
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, window, cx| {
                // The two halves of a tap come without a frame between them, in which `follow_drag` would have been added.
                if this.drag.is_some() {
                    this.end_drag(window, cx);
                }
            }))
            .capture_key_down(cx.listener(|this, _, _, _| this.alt_since = None))
            .capture_any_mouse_down(cx.listener(|this, _, _, _| {
                this.alt_since = None;
                this.note_lists();
            }))
            .when(!cfg!(any(target_os = "macos", target_family = "wasm")), |d| d.on_modifiers_changed(cx.listener(Self::alt_tapped)))
            .on_drag_move(cx.listener(|this, e: &DragMoveEvent<ExternalPaths>, _, cx| {
                this.dropping = e.drag(cx).paths().to_vec();
                this.mouse = e.event.position;
                this.aim();
                #[cfg(target_os = "macos")]
                this.ignore_own(cx);
                cx.notify();
            }))
            .child(self.toolbar(window, t, cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .children(beside_pages)
                    .child(self.draw_pages(t, cx))
                    .children(self.draw_beside(t, cx))
                    .children(over)
                    .when(self.shows_sidebar() && self.slide.open == 1.0, |d| d.child(self.draw_sidebar_edge(cx))),
            )
            .children(self.draw_held(t))
            .children(message)
            .children(settings)
            .children(signing)
            .children(password)
            .children(page_menu)
            .children(popup)
            .children(spelling_menu)
            .children(certifying)
            .children(about)
            .children(page_size)
            .children(locking)
            .children(linking)
            .children(compressing)
            .children(stamping)
            .children(splitting)
            .children(imaging)
            .children(finder)
            .children(redacting)
            .children(recognition)
            .children(exporting)
            .children(asking)
            .children(found)
            .children(self.menu_backdrop(cx))
            .children(self.draw_wheel_scroll(t, cx))
            .child(touch::follow({
                let this = cx.weak_entity();
                move |cx| {
                    let _ = this.update(cx, |this, cx| this.drop_drag(cx));
                }
            }))
            .when(self.drag.is_some(), |d| d.child(Self::follow_drag(cx)))
            .when(cx.has_active_drag(), |d| d.child(Self::catch_drop(cx)));
        content
    }
}

impl Viewer {
    /// What the Home and End keys do depends on a setting.
    fn home_or_end(&mut self, end: bool, cx: &mut Context<Self>) {
        match Settings::of(cx).home_end {
            HomeEnd::Document => self.jump(|this| this.nudge(0.0, if end { f32::MAX } else { f32::MIN }, cx)),
            HomeEnd::Page if !self.sizes.is_empty() => {
                let page = self.current_page();
                let bottom = self.top(page) + self.sizes[page].1 * self.zoom + self.gap() / 2.0 - self.view.1;
                let to = if end { bottom.max(self.top(page) - self.gap() / 2.0) } else { self.top(page) - self.gap() / 2.0 };
                self.jump(|this| this.nudge(0.0, to - this.scroll.1, cx));
            }
            _ => {}
        }
    }

    fn nudge(&mut self, x: f32, y: f32, cx: &mut Context<Self>) {
        self.picked.active = false;
        self.scroll_by(x, y);
        cx.notify();
    }
}
