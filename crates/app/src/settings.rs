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
    Zoom, "zoom", Automatic "automatic" "Automatic", Width "width" "Fit width", Actual "actual" "100%"
);
choice!(
    /// Whether to draw with the graphics card.
    Acceleration, "hardware-acceleration", On "on" "On", Off "off" "Off"
);
choice!(Sidebar, "sidebar", Shown "shown" "Shown", Hidden "hidden" "Hidden");
choice!(
    /// The tools at the bottom of the pages.
    Tools, "tools", Shown "shown" "Shown", Hidden "hidden" "Hidden"
);

#[derive(Clone, PartialEq, Debug)]
pub struct Settings {
    pub appearance: Appearance,
    pub zoom: Zoom,
    /// Whether the sidebar is there when the app starts.
    pub sidebar: Sidebar,
    pub acceleration: Acceleration,
    pub tools: Tools,
    /// Set by dragging its edge.
    pub sidebar_width: f32,
    /// Where the last file was opened, to start there next time.
    pub folder: Option<PathBuf>,
}

/// How wide the sidebar can be, and is at first.
pub const SIDEBAR_WIDTHS: std::ops::RangeInclusive<f32> = 140.0..=480.0;
pub const SIDEBAR_WIDTH: f32 = 200.0;

impl Global for Settings {}

impl Settings {
    fn read(text: &str) -> Settings {
        let folder = text.lines().rev().find_map(|l| l.strip_prefix("folder="));
        let width = text.lines().rev().find_map(|l| l.trim().strip_prefix("sidebar-width=")?.parse().ok());
        Settings {
            appearance: Appearance::read(text),
            zoom: Zoom::read(text),
            sidebar: Sidebar::read(text),
            acceleration: Acceleration::read(text),
            tools: Tools::read(text),
            sidebar_width: width.filter(|w| SIDEBAR_WIDTHS.contains(w)).unwrap_or(SIDEBAR_WIDTH),
            folder: folder.map(PathBuf::from).filter(|f| f.is_absolute()),
        }
    }

    fn text(&self) -> String {
        let folder = self.folder.as_ref().and_then(|f| f.to_str()).filter(|f| !f.contains(['\n', '\r']));
        self.appearance.line()
            + &self.zoom.line()
            + &self.sidebar.line()
            + &self.acceleration.line()
            + &self.tools.line()
            + &format!("sidebar-width={}\n", self.sidebar_width)
            + &folder.map(|f| format!("folder={f}\n")).unwrap_or_default()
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
        let folder = if cfg!(target_os = "windows") {
            var("APPDATA")
        } else if cfg!(target_os = "macos") {
            var("HOME").map(|h| h.join("Library/Application Support"))
        } else {
            var("XDG_CONFIG_HOME").or_else(|| Some(var("HOME")?.join(".config")))
        };
        Some(folder?.join("pdfrond/settings"))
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

/// The signature, kept apart from the settings.
#[cfg(not(target_family = "wasm"))]
pub mod signature {
    use std::io::{Error, ErrorKind, Result, Write};
    use std::path::PathBuf;

    fn path() -> Option<PathBuf> {
        Some(super::store::path()?.with_file_name("signature"))
    }

    pub fn load() -> Option<Vec<u8>> {
        std::fs::read(path()?).ok()
    }

    pub fn save(data: &[u8]) -> Result<()> {
        let path = path().ok_or_else(|| Error::new(ErrorKind::NotFound, "no home folder"))?;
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

    pub fn remove() -> Result<()> {
        match path().map(std::fs::remove_file) {
            Some(Err(e)) if e.kind() != ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}

#[cfg(target_family = "wasm")]
pub mod signature {
    fn storage() -> Option<web_sys::Storage> {
        web_sys::window()?.local_storage().ok()?
    }

    pub fn load() -> Option<Vec<u8>> {
        // Two digits for each byte, as only text can be stored.
        let text = storage()?.get_item("signature").ok()??;
        text.as_bytes().chunks(2).map(|b| u8::from_str_radix(std::str::from_utf8(b).ok()?, 16).ok()).collect()
    }

    pub fn save(data: &[u8]) -> Result<(), &'static str> {
        let text: String = data.iter().map(|b| format!("{b:02x}")).collect();
        storage().and_then(|s| s.set_item("signature", &text).ok()).ok_or("the browser does not allow it")
    }

    pub fn remove() -> Result<(), &'static str> {
        storage().and_then(|s| s.remove_item("signature").ok()).ok_or("the browser does not allow it")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_back_what_it_writes() {
        let settings = Settings { appearance: Appearance::Dark, zoom: Zoom::Width, sidebar: Sidebar::Hidden, acceleration: Acceleration::Off, tools: Tools::Hidden, sidebar_width: 312.0, folder: Some("/a folder/=b ".into()) };
        assert_eq!(Settings::read(&settings.text()), settings);
    }

    #[test]
    fn uses_defaults_for_what_it_does_not_know() {
        let settings = Settings::read("appearance=purple\nnonsense\nzoom=actual\nsidebar-width=1e9");
        let expected =
            Settings { appearance: Appearance::System, zoom: Zoom::Actual, sidebar: Sidebar::Shown, acceleration: Acceleration::On, tools: Tools::Shown, sidebar_width: SIDEBAR_WIDTH, folder: None };
        assert_eq!(settings, expected);
    }
}
