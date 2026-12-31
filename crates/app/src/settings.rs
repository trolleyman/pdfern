//! The user's settings. Stored as lines of `name=value`: a file on the desktop, local storage on the web.
use gpui::{App, Global};
use std::path::PathBuf;

/// A setting that is one of a few named values. The first is the default.
macro_rules! choice {
    ($(#[$doc:meta])* $name:ident, $key:literal, $($value:ident $stored:literal $label:literal),*) => {
        $(#[$doc])*
        #[derive(Clone, Copy, PartialEq, Debug)]
        pub enum $name { $($value),* }
        impl $name {
            pub const ALL: &[(Self, &str)] = &[$((Self::$value, $label)),*];
            fn read(text: &str) -> Self {
                let stored = text.lines().rev().find_map(|l| l.trim().strip_prefix(concat!($key, "=")));
                match stored {
                    $(Some($stored) => Self::$value,)*
                    _ => Self::ALL[0].0,
                }
            }
            fn line(self) -> String {
                match self { $(Self::$value => concat!($key, "=", $stored, "\n").into()),* }
            }
        }
    };
}
choice!(Appearance, "appearance", System "system" "System", Light "light" "Light", Dark "dark" "Dark");
choice!(
    /// The zoom when a document opens. `Automatic` is 100%, or less if the page is wider than the window.
    Zoom, "zoom", Automatic "automatic" "Automatic", Width "width" "Fit to width", Actual "actual" "100%"
);
choice!(
    /// Whether to draw with the graphics card.
    Acceleration, "hardware-acceleration", On "on" "On", Off "off" "Off"
);
choice!(
    /// Whether pages glide after the wheel of a mouse, which moves in steps. Touchpads are smooth by themselves.
    Smooth, "smooth-scrolling", On "on" "On", Off "off" "Off"
);
choice!(
    /// Whether a press of the wheel button scrolls to where the mouse goes.
    WheelButton, "wheel-button", On "on" "On", Off "off" "Off"
);

impl WheelButton {
    /// Only on Windows do people expect it. On Linux, some paste with that button.
    const USUAL: WheelButton = if cfg!(windows) { WheelButton::On } else { WheelButton::Off };
}

choice!(Sidebar, "sidebar", Shown "shown" "Shown", Hidden "hidden" "Hidden");
choice!(
    /// The tools at the bottom of the pages.
    Tools, "tools", Shown "shown" "Shown", Hidden "hidden" "Hidden"
);
choice!(
    /// Where those are.
    ToolsSide, "tools-side", Bottom "bottom" "Bottom", Left "left" "Left", Right "right" "Right"
);
choice!(
    /// What the Home and End keys do. With Ctrl they always go to the ends of the document.
    HomeEnd, "home-end", Document "document" "Document", Page "page" "Page", Off "off" "Nothing"
);
choice!(
    /// The buttons for going back and forward.
    History, "history-buttons", Shown "shown" "Shown", Hidden "hidden" "Hidden"
);
choice!(
    /// Whether words in text boxes that may be wrong are marked.
    Spelling, "check-spelling", On "on" "On", Off "off" "Off"
);

choice!(
    /// Whether bookmarks show at the left edge of the pages that they lead to.
    PageMarks, "page-marks", Hidden "hidden" "Hidden", Shown "shown" "Shown"
);

#[derive(Clone, PartialEq, Debug)]
pub struct Settings {
    pub appearance: Appearance,
    pub zoom: Zoom,
    /// Whether the sidebar is there when the app starts.
    pub sidebar: Sidebar,
    pub acceleration: Acceleration,
    pub tools: Tools,
    pub tools_side: ToolsSide,
    pub smooth: Smooth,
    pub wheel_button: WheelButton,
    pub history: History,
    pub home_end: HomeEnd,
    pub spelling: Spelling,
    pub page_marks: PageMarks,
    /// How many pages are next to each other.
    pub columns: usize,
    /// Set by dragging its edge.
    pub sidebar_width: f32,
    /// Where the last file was opened, to start there next time.
    pub folder: Option<PathBuf>,
    /// The files that were opened last, the newest first.
    pub recent: Vec<PathBuf>,
    /// The files of tabs that were closed, the last at the end. Those that went with their window are together.
    pub closed: Vec<Vec<PathBuf>>,
    /// The images that were put on pages last, the newest first.
    pub images: Vec<PathBuf>,
    /// Which signature and which stamp were chosen last, by their places.
    pub last_signature: usize,
    pub last_stamp: usize,
    /// The name for comments. If it is empty, that is the one the system has.
    pub author: String,
    /// Custom colours that were used before, the newest first, with how opaque they are in percent.
    pub colors: Vec<([u8; 3], u8)>,
    pub tool_options: crate::tool_options::ToolOptions,
}

/// How many of those are kept.
pub const MOST_COLORS: usize = 8;

/// Such as `1e8bd8 60`.
fn read_color(text: &str) -> Option<([u8; 3], u8)> {
    let (color, opacity) = text.trim().split_once(' ')?;
    let [_, r, g, b] = u32::from_str_radix(color, 16).ok().filter(|_| color.len() == 6)?.to_be_bytes();
    Some(([r, g, b], opacity.parse().ok().filter(|o| (1..=100).contains(o))?))
}

/// Each `closed=` begins a new one, to which the lines `closed-with=` after it belong.
fn read_closed(text: &str) -> Vec<Vec<PathBuf>> {
    let mut all: Vec<Vec<PathBuf>> = vec![];
    for line in text.lines() {
        let (first, path) = match (line.strip_prefix("closed="), line.strip_prefix("closed-with=")) {
            (Some(path), _) => (true, PathBuf::from(path)),
            (_, Some(path)) => (false, PathBuf::from(path)),
            _ => continue,
        };
        match all.last_mut().filter(|_| !first) {
            _ if !path.is_absolute() => {}
            Some(files) => files.push(path),
            None => all.push(vec![path]),
        }
    }
    all
}

/// How wide the sidebar can be, and is at first.
pub const SIDEBAR_WIDTHS: std::ops::RangeInclusive<f32> = 140.0..=900.0;
pub const SIDEBAR_WIDTH: f32 = 264.0;

/// How many pages can be in a row.
pub const COLUMNS: std::ops::RangeInclusive<usize> = 1..=4;

impl Global for Settings {}

impl Settings {
    fn read(text: &str) -> Settings {
        let folder = text.lines().rev().find_map(|l| l.strip_prefix("folder="));
        let author = text.lines().rev().find_map(|l| l.strip_prefix("author="));
        let width = text.lines().rev().find_map(|l| l.trim().strip_prefix("sidebar-width=")?.parse().ok());
        let place = |key: &str| text.lines().rev().find_map(|l| l.trim().strip_prefix(key)?.parse().ok()).unwrap_or(0);
        let count = |key: &str, allowed: std::ops::RangeInclusive<usize>| {
            let stored = text.lines().rev().find_map(|l| l.trim().strip_prefix(key)?.parse().ok());
            stored.filter(|n| allowed.contains(n)).unwrap_or(1)
        };
        Settings {
            appearance: Appearance::read(text),
            zoom: Zoom::read(text),
            sidebar: Sidebar::read(text),
            acceleration: Acceleration::read(text),
            tools: Tools::read(text),
            tools_side: ToolsSide::read(text),
            smooth: Smooth::read(text),
            wheel_button: if text.contains("wheel-button=") { WheelButton::read(text) } else { WheelButton::USUAL },
            history: History::read(text),
            home_end: HomeEnd::read(text),
            spelling: Spelling::read(text),
            page_marks: PageMarks::read(text),
            columns: count("columns=", COLUMNS),
            sidebar_width: width.filter(|w| SIDEBAR_WIDTHS.contains(w)).unwrap_or(SIDEBAR_WIDTH),
            folder: folder.map(PathBuf::from).filter(|f| f.is_absolute()),
            recent: text.lines().filter_map(|l| l.strip_prefix("recent=")).map(PathBuf::from).filter(|f| f.is_absolute()).collect(),
            closed: read_closed(text),
            images: text.lines().filter_map(|l| l.strip_prefix("image=")).map(PathBuf::from).filter(|f| f.is_absolute()).collect(),
            last_signature: place("last-signature="),
            last_stamp: place("last-stamp="),
            author: author.unwrap_or_default().trim().into(),
            colors: text.lines().filter_map(|l| read_color(l.strip_prefix("colour=")?)).take(MOST_COLORS).collect(),
            tool_options: crate::tool_options::ToolOptions::read(text),
        }
    }

    fn text(&self) -> String {
        let folder = self.folder.as_ref().and_then(|f| f.to_str()).filter(|f| !f.contains(['\n', '\r']));
        self.appearance.line()
            + &self.zoom.line()
            + &self.sidebar.line()
            + &self.acceleration.line()
            + &self.tools.line()
            + &self.tools_side.line()
            + &self.smooth.line()
            + &self.wheel_button.line()
            + &self.history.line()
            + &self.home_end.line()
            + &self.spelling.line()
            + &self.page_marks.line()
            + &format!("columns={}\n", self.columns)
            + &format!("sidebar-width={}\n", self.sidebar_width)
            + &folder.map(|f| format!("folder={f}\n")).unwrap_or_default()
            + &self.recent.iter().filter_map(|p| p.to_str()).filter(|p| !p.contains(['\n', '\r'])).map(|p| format!("recent={p}\n")).collect::<String>()
            + &self.closed.iter().flat_map(|files| files.iter().enumerate()).filter_map(|(i, p)| Some((i, p.to_str().filter(|p| !p.contains(['\n', '\r']))?))).map(|(i, p)| format!("{}={p}\n", if i == 0 { "closed" } else { "closed-with" })).collect::<String>()
            + &self.images.iter().filter_map(|p| p.to_str()).filter(|p| !p.contains(['\n', '\r'])).map(|p| format!("image={p}\n")).collect::<String>()
            + &self.colors.iter().map(|([r, g, b], opacity)| format!("colour={r:02x}{g:02x}{b:02x} {opacity}\n")).collect::<String>()
            + &format!("last-signature={}\nlast-stamp={}\n", self.last_signature, self.last_stamp)
            + &self.tool_options.text()
            + &format!("author={}\n", self.author.replace(['\n', '\r'], " "))
    }

    pub fn load(cx: &mut App) {
        let settings = Self::read(&store::load().unwrap_or_default());
        settings.apply();
        cx.set_global(settings);
    }

    /// Tells the renderer, which can only change on Linux.
    fn apply(&self) {
        #[cfg(target_os = "linux")]
        gpui_renderer_wgpu::draw_with_software(self.acceleration == Acceleration::Off);
    }

    pub fn of(cx: &App) -> &Settings {
        cx.global::<Settings>()
    }

    /// Applies the change to all windows, and stores it.
    pub fn change(cx: &mut App, f: impl FnOnce(&mut Settings)) -> Result<(), String> {
        // Another window may have changed something else since.
        let mut settings = store::load().map_or_else(|| Self::of(cx).clone(), |text| Self::read(&text));
        f(&mut settings);
        let text = settings.text();
        settings.apply();
        cx.set_global(settings);
        cx.refresh_windows();
        store::save(&text).map_err(|e| format!("Could not save the settings: {e}"))
    }
}

#[cfg(not(target_family = "wasm"))]
mod store {
    use std::io::{Error, ErrorKind, Result};
    use std::path::PathBuf;

    pub fn path() -> Option<PathBuf> {
        let var = |name| std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute());
        // For tests, which have to leave what the user has alone. macOS does not let them choose another home folder.
        if let Some(folder) = var("PDFROND_DATA") {
            return Some(folder.join("settings"));
        }
        #[cfg(windows)]
        if let Some(folder) = std::env::current_exe().ok().and_then(|exe| portable(&exe)) {
            return Some(folder.join("settings"));
        }
        let folder = if cfg!(target_os = "windows") {
            var("APPDATA")
        } else if cfg!(target_os = "macos") {
            var("HOME").map(|h| h.join("Library/Application Support"))
        } else {
            var("XDG_CONFIG_HOME").or_else(|| Some(var("HOME")?.join(".config")))
        };
        Some(folder?.join("pdfrond/settings"))
    }

    /// The folder of the portable version, which is next to the program and keeps everything there.
    #[cfg(any(windows, test))]
    fn portable(exe: &std::path::Path) -> Option<PathBuf> {
        Some(exe.parent()?.join("PDFrond data")).filter(|f| f.is_dir())
    }

    #[test]
    fn portable_needs_its_folder() {
        let folder = tempfile::tempdir().unwrap();
        let exe = folder.path().join("pdfrond.exe");
        assert_eq!(portable(&exe), None);
        std::fs::create_dir(folder.path().join("PDFrond data")).unwrap();
        assert_eq!(portable(&exe), Some(folder.path().join("PDFrond data")));
    }

    pub fn load() -> Option<String> {
        std::fs::read_to_string(path()?).ok()
    }

    pub fn save(text: &str) -> Result<()> {
        let path = path().ok_or_else(|| Error::new(ErrorKind::NotFound, "no home folder"))?;
        std::fs::create_dir_all(path.parent().expect("a file in a folder"))?;
        // In one step, so that a crash can not leave half a file.
        let new = path.with_extension("new");
        std::fs::write(&new, text)?;
        std::fs::rename(new, path)
    }
}

#[cfg(target_family = "wasm")]
mod store {
    fn storage() -> Option<web_sys::Storage> {
        web_sys::window()?.local_storage().ok()?
    }

    pub fn load() -> Option<String> {
        storage()?.get_item("settings").ok()?
    }

    pub fn save(text: &str) -> Result<(), &'static str> {
        storage().and_then(|s| s.set_item("settings", text).ok()).ok_or("the browser does not allow it")
    }
}

/// Where the app keeps what it remembers.
#[cfg(not(target_family = "wasm"))]
pub fn folder() -> Option<PathBuf> {
    Some(store::path()?.parent()?.to_path_buf())
}

/// The signatures, kept apart from the settings.
pub mod signatures {
    use super::signature_files as files;

    /// Each after its length.
    fn pack(all: &[Vec<u8>]) -> Vec<u8> {
        all.iter().flat_map(|s| [&(s.len() as u32).to_be_bytes()[..], s].concat()).collect()
    }

    fn unpack(mut data: &[u8]) -> Vec<Vec<u8>> {
        let mut all = vec![];
        while let Some((length, rest)) = data.split_first_chunk::<4>() {
            let Some((one, rest)) = rest.split_at_checked(u32::from_be_bytes(*length) as usize) else { break };
            all.push(one.to_vec());
            data = rest;
        }
        all
    }

    pub fn load() -> Vec<Vec<u8>> {
        // Up to version 0.1.0 there was only one.
        files::load("signatures").map(|d| unpack(&d)).unwrap_or_else(|| files::load("signature").into_iter().collect())
    }

    pub fn save(all: &[Vec<u8>]) -> Result<(), String> {
        files::save("signatures", &pack(all)).map_err(|e| e.to_string())?;
        files::remove("signature").map_err(|e| e.to_string())
    }

    /// The stamps, each a picture or a few lines of text.
    pub fn stamps() -> Vec<Vec<u8>> {
        files::load("stamps").map(|d| unpack(&d)).unwrap_or_default()
    }

    pub fn save_stamps(all: &[Vec<u8>]) -> Result<(), String> {
        files::save("stamps", &pack(all)).map_err(|e| e.to_string())
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn keeps_several() {
            let all = vec![b"one".to_vec(), vec![], vec![0; 300]];
            assert_eq!(super::unpack(&super::pack(&all)), all);
            assert_eq!(super::unpack(b"\0\0\0\x09half"), Vec::<Vec<u8>>::new());
        }
    }
}

#[cfg(not(target_family = "wasm"))]
mod signature_files {
    use std::io::{Error, ErrorKind, Result, Write};
    use std::path::PathBuf;

    fn path(name: &str) -> Option<PathBuf> {
        Some(super::store::path()?.with_file_name(name))
    }

    pub fn load(name: &str) -> Option<Vec<u8>> {
        std::fs::read(path(name)?).ok()
    }

    pub fn save(name: &str, data: &[u8]) -> Result<()> {
        let path = path(name).ok_or_else(|| Error::new(ErrorKind::NotFound, "no home folder"))?;
        std::fs::create_dir_all(path.parent().expect("a file in a folder"))?;
        let new = path.with_extension("new");
        let _ = std::fs::remove_file(&new);
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        // Nobody else on the computer can read it.
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        options.open(&new)?.write_all(data)?;
        std::fs::rename(new, path)
    }

    pub fn remove(name: &str) -> Result<()> {
        match path(name).map(std::fs::remove_file) {
            Some(Err(e)) if e.kind() != ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}

#[cfg(target_family = "wasm")]
mod signature_files {
    fn storage() -> Option<web_sys::Storage> {
        web_sys::window()?.local_storage().ok()?
    }

    pub fn load(name: &str) -> Option<Vec<u8>> {
        // Two digits for each byte, as only text can be stored.
        let text = storage()?.get_item(name).ok()??;
        text.as_bytes().chunks(2).map(|b| u8::from_str_radix(std::str::from_utf8(b).ok()?, 16).ok()).collect()
    }

    pub fn save(name: &str, data: &[u8]) -> Result<(), &'static str> {
        let text: String = data.iter().map(|b| format!("{b:02x}")).collect();
        storage().and_then(|s| s.set_item(name, &text).ok()).ok_or("the browser does not allow it")
    }

    pub fn remove(name: &str) -> Result<(), &'static str> {
        storage().and_then(|s| s.remove_item(name).ok()).ok_or("the browser does not allow it")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_back_what_it_writes() {
        // Without a drive, a path on Windows is not a whole one.
        let path = |p: &str| PathBuf::from(if cfg!(windows) { format!("C:{p}") } else { p.into() });
        let settings = Settings { appearance: Appearance::Dark, zoom: Zoom::Width, sidebar: Sidebar::Hidden, acceleration: Acceleration::Off, tools: Tools::Hidden, tools_side: ToolsSide::Left, smooth: Smooth::Off, wheel_button: WheelButton::On, history: History::Hidden, home_end: HomeEnd::Off, spelling: Spelling::Off, page_marks: PageMarks::Shown, columns: 3, sidebar_width: 312.0, folder: Some(path("/a folder/=b ")), recent: vec![path("/b=c.pdf"), path("/a.pdf ")], closed: vec![vec![path("/one.pdf")], vec![path("/two.pdf"), path("/three=.pdf")]], images: vec![path("/a = b.png")], last_signature: 2, last_stamp: 1, author: "Ada = Ben".into(), colors: vec![([30, 139, 216], 60), ([0, 0, 1], 100)], tool_options: Default::default() };
        assert_eq!(Settings::read(&settings.text()), settings);
    }

    #[test]
    fn uses_defaults_for_what_it_does_not_know() {
        let settings = Settings::read("appearance=purple\nnonsense\nzoom=actual\nsidebar-width=1e9\ncolumns=0\nthumbnail-columns=99");
        let expected =
            Settings { appearance: Appearance::System, zoom: Zoom::Actual, sidebar: Sidebar::Shown, acceleration: Acceleration::On, tools: Tools::Shown, tools_side: ToolsSide::Bottom, smooth: Smooth::On, wheel_button: WheelButton::USUAL, history: History::Shown, home_end: HomeEnd::Document, spelling: Spelling::On, page_marks: PageMarks::Hidden, columns: 1, sidebar_width: SIDEBAR_WIDTH, folder: None, recent: vec![], closed: vec![], images: vec![], last_signature: 0, last_stamp: 0, author: String::new(), colors: vec![], tool_options: Default::default() };
        assert_eq!(settings, expected);
    }
}
