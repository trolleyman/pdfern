//! Choosing, saving and printing files, which work differently on the desktop and the web.
use gpui::{App, SharedString, Task, Window};
use pdfrond::Document;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// A file the user chose. There is no path on the web.
pub struct Chosen {
    pub name: String,
    pub path: Option<PathBuf>,
    pub data: Vec<u8>,
    /// What the file looked like just before it was read.
    pub stamp: Option<Stamp>,
}

/// What to choose from.
#[derive(Clone, Copy, PartialEq)]
pub enum Files {
    /// PDFs, and pictures, office and Markdown files to turn into one.
    Documents,
    Pictures,
    /// With a private key, for signing.
    Certificates,
    Any,
}

/// The kinds of pictures that can be read.
const PICTURES: [&str; 8] = ["png", "jpg", "jpeg", "webp", "gif", "bmp", "tif", "tiff"];
/// And of office files.
const OFFICE: [&str; 2] = ["docx", "pptx"];
/// And of Markdown files, which nothing but their name tells from other text.
pub const MARKDOWN: [&str; 2] = ["md", "markdown"];

/// Where a document was saved. There is no path on the web.
pub struct Saved {
    pub name: String,
    pub path: Option<PathBuf>,
    pub stamp: Option<Stamp>,
}

/// Whether the address of the page asks for the statement about privacy, so that others can link to it.
pub fn is_about_privacy() -> bool {
    #[cfg(target_family = "wasm")]
    return web_sys::window().and_then(|w| w.location().hash().ok()).is_some_and(|h| h == "#privacy");
    #[cfg(not(target_family = "wasm"))]
    false
}

/// Shows the file chooser for a single file.
pub fn choose(files: Files, window: &Window, cx: &App) -> Task<Result<Option<Chosen>, SharedString>> {
    let chosen = choose_some(files, false, window, cx);
    cx.spawn(async move |_| Ok(chosen.await?.into_iter().next()))
}

/// What is in a file, or `None` for whatever reason.
#[cfg(not(target_family = "wasm"))]
pub fn read_plain(path: &std::path::Path) -> Option<Vec<u8>> {
    std::fs::read(path).ok()
}

/// There are no paths on the web.
#[cfg(target_family = "wasm")]
pub fn read_plain(_: &std::path::Path) -> Option<Vec<u8>> {
    None
}

/// Why a file could not be read or written, without the numbers of the system.
#[cfg(not(target_family = "wasm"))]
fn reason(e: &std::io::Error) -> String {
    use std::io::ErrorKind;
    match e.kind() {
        ErrorKind::NotFound => "it no longer exists".into(),
        ErrorKind::PermissionDenied => "permission denied".into(),
        ErrorKind::StorageFull => "the disk is full".into(),
        ErrorKind::ReadOnlyFilesystem => "the location is read-only".into(),
        _ => e.to_string(),
    }
}

#[cfg(not(target_family = "wasm"))]
mod desktop {
    use super::*;
    #[cfg(target_os = "linux")]
    use crate::settings::Settings;
    use pdfrond::{Script, SystemFont, Wanted};
    use std::collections::BTreeMap;
    use std::io::{Error, ErrorKind, Write};
    use skrifa::MetadataProvider;
    use std::sync::{LazyLock, Mutex};

    pub fn read(path: &Path) -> Result<Chosen, SharedString> {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let stamp = stamp(path);
        match std::fs::read(path) {
            Ok(data) => Ok(Chosen { name, path: Some(path.into()), data, stamp }),
            Err(e) => Err(format!("Could not read {name}: {}", reason(&e)).into()),
        }
    }

    /// The folder of a file.
    pub fn folder(path: &Path) -> Option<PathBuf> {
        Some(std::path::absolute(path).ok()?.parent()?.into())
    }

    /// Shows the file chooser, in the folder of the last file. GPUI's own can not be told the folder.
    #[cfg(target_os = "linux")]
    pub fn choose_some(files: Files, several: bool, window: &Window, cx: &App) -> Task<Result<Vec<Chosen>, SharedString>> {
        use ashpd::desktop::file_chooser::{FileFilter, OpenFileRequest};
        use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
        let handle = HasWindowHandle::window_handle(window).map(|w| w.as_raw());
        let display = window.display_handle().map(|d| d.as_raw());
        let folder = Settings::of(cx).folder.clone().filter(|f| f.is_dir());
        let background = cx.background_executor().clone();
        cx.spawn(async move |_| {
            // Ties the dialog to the window.
            let parent = match &handle {
                Ok(handle) => ashpd::WindowIdentifier::from_raw_handle(handle, display.ok().as_ref()).await,
                Err(_) => None,
            };
            let any_case = |end: &str| -> String {
                end.chars().map(|c| if c.is_alphabetic() { format!("[{c}{}]", c.to_uppercase()) } else { c.into() }).collect()
            };
            let pictures = |name: &str| {
                PICTURES.iter().fold(FileFilter::new(name), |f, end| f.glob(&format!("*.{}", any_case(end)))).mimetype("image/*")
            };
            let filters = match files {
                Files::Documents => vec![
                    OFFICE.iter().chain(&MARKDOWN).fold(
                        pictures("PDFs, pictures, Word, PowerPoint and Markdown").mimetype("application/pdf").glob("*.[pP][dD][fF]"),
                        |f, end| f.glob(&format!("*.{}", any_case(end))),
                    ),
                    FileFilter::new("All files").glob("*"),
                ],
                Files::Pictures => vec![pictures("Pictures"), FileFilter::new("All files").glob("*")],
                Files::Any => vec![FileFilter::new("All files").glob("*")],
                Files::Certificates => vec![
                    FileFilter::new("Certificates").glob("*.[pP]12").glob("*.[pP][fF][xX]"),
                    FileFilter::new("All files").glob("*"),
                ],
            };
            let shown = async {
                let request = OpenFileRequest::default()
                    .identifier(parent)
                    .modal(true)
                    .multiple(several)
                    .title("Open")
                    .accept_label("Open")
                    .current_folder::<PathBuf>(folder)?
                    // Some file choosers start with all files otherwise.
                    .current_filter(filters.first().cloned())
                    .filters(filters);
                request.send().await?.response()
            };
            let chosen = match shown.await {
                Ok(chosen) => chosen,
                Err(ashpd::Error::Response(_)) => return Ok(vec![]),
                Err(_) => return Err("Could not show the file chooser".into()),
            };
            let paths = chosen.uris().iter().filter_map(|uri| url::Url::parse(uri.as_str()).ok()?.to_file_path().ok());
            let paths: Vec<PathBuf> = paths.collect();
            background.spawn(async move { paths.iter().map(|p| read(p)).collect() }).await
        })
    }

    /// The same on macOS, which remembers the folder by itself.
    #[cfg(target_os = "macos")]
    pub fn choose_some(files: Files, several: bool, _: &Window, cx: &App) -> Task<Result<Vec<Chosen>, SharedString>> {
        let types: Vec<&str> = match files {
            Files::Documents => PICTURES.into_iter().chain(OFFICE).chain(MARKDOWN).chain(["pdf"]).collect(),
            Files::Pictures => PICTURES.to_vec(),
            Files::Certificates => vec!["p12", "pfx"],
            Files::Any => vec![],
        };
        let paths = crate::macos::choose(&types, several);
        cx.background_executor().spawn(async move { paths.await.unwrap_or_default().iter().map(|p| read(p)).collect() })
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    pub fn choose_some(_files: Files, several: bool, _: &Window, cx: &App) -> Task<Result<Vec<Chosen>, SharedString>> {
        let options = gpui::PathPromptOptions { files: true, directories: false, multiple: several, prompt: Some("Open".into()) };
        let paths = cx.prompt_for_paths(options);
        cx.background_executor().spawn(async move {
            match paths.await {
                Ok(Ok(Some(paths))) => paths.iter().map(|p| read(p)).collect(),
                Ok(Err(_)) => Err("Could not show the file chooser. Drop the file on the window instead.".into()),
                _ => Ok(vec![]),
            }
        })
    }

    /// The size and time of a file, by which to notice that another program changed it.
    #[derive(PartialEq)]
    pub struct Stamp(u64, Option<std::time::SystemTime>);

    impl Stamp {
        pub fn new((size, time): (u64, std::time::SystemTime)) -> Stamp {
            Stamp(size, Some(time))
        }

        pub fn parts(&self) -> Option<(u64, std::time::SystemTime)> {
            Some((self.0, self.1?))
        }
    }

    pub fn stamp(path: &Path) -> Option<Stamp> {
        let about = std::fs::metadata(path).ok()?;
        Some(Stamp(about.len(), about.modified().ok()))
    }

    /// Writes a file in one step, so that it is never left half written.
    fn write(path: &Path, data: &[u8]) -> std::io::Result<()> {
        // A link stays a link.
        let path = std::fs::canonicalize(path).unwrap_or(path.into());
        let old = std::fs::metadata(&path).ok().map(|m| m.permissions());
        if old.as_ref().is_some_and(|p| p.readonly()) {
            return Err(Error::new(ErrorKind::PermissionDenied, "it is read-only"));
        }
        let folder = path.parent().unwrap_or(Path::new("."));
        let mut builder = tempfile::Builder::new();
        builder.prefix(".pdfrond-");
        // What new files get, less what the user does not allow.
        #[cfg(unix)]
        builder.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o666));
        let mut new = match builder.tempfile_in(folder) {
            Ok(new) => new,
            // No new files are allowed there, but this one may still be.
            Err(e) if e.kind() == ErrorKind::PermissionDenied => return std::fs::write(path, data),
            Err(e) => return Err(e),
        };
        new.write_all(data)?;
        if let Some(old) = old {
            new.as_file().set_permissions(old)?;
        }
        #[cfg(target_os = "macos")]
        crate::macos::copy_attributes(&path, new.path());
        new.as_file().sync_all()?;
        new.persist(path)?;
        Ok(())
    }

    /// Saves to a file, or asks where if there is no path. `None` if the user cancelled.
    pub fn save(
        name: String,
        folder: Option<PathBuf>,
        path: Option<PathBuf>,
        document: Arc<Document>,
        cx: &App,
    ) -> Task<Result<Option<Saved>, SharedString>> {
        let asked = path.is_none().then(|| {
            let folder = folder.and_then(|f| std::path::absolute(f).ok()).or_else(std::env::home_dir).unwrap_or("/".into());
            cx.prompt_for_new_path(&folder, Some(&name))
        });
        cx.background_executor().spawn(async move {
            let path = match (path, asked) {
                (Some(path), _) => path,
                (None, Some(asked)) => match asked.await {
                    Ok(Ok(Some(path))) => path,
                    Ok(Err(_)) => return Err("Could not show the file chooser".into()),
                    _ => return Ok(None),
                },
                (None, None) => return Ok(None),
            };
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            match write(&path, &document.save()) {
                Ok(()) => Ok(Some(Saved { name, stamp: stamp(&path), path: Some(path) })),
                Err(e) => Err(format!("Could not save {name}: {}", reason(&e)).into()),
            }
        })
    }

    /// Asks where to put a file of another kind. `None` if the user cancelled.
    pub fn choose_place(name: String, folder: Option<PathBuf>, cx: &App) -> Task<Result<Option<PathBuf>, SharedString>> {
        let folder = folder.and_then(|f| std::path::absolute(f).ok()).or_else(std::env::home_dir).unwrap_or("/".into());
        let asked = cx.prompt_for_new_path(&folder, Some(&name));
        cx.background_executor().spawn(async move {
            match asked.await {
                Ok(Ok(path)) => Ok(path),
                Ok(Err(_)) => Err("Could not show the file chooser".into()),
                Err(_) => Ok(None),
            }
        })
    }

    /// Asks for a folder to put several files in. `None` if the user cancelled.
    pub fn choose_folder(cx: &App) -> Task<Result<Option<PathBuf>, SharedString>> {
        let options = gpui::PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Save here".into()) };
        let asked = cx.prompt_for_paths(options);
        cx.background_executor().spawn(async move {
            match asked.await {
                Ok(Ok(paths)) => Ok(paths.and_then(|p| p.into_iter().next())),
                Ok(Err(_)) => Err("Could not show the file chooser".into()),
                Err(_) => Ok(None),
            }
        })
    }

    pub fn put(path: &Path, data: &[u8]) -> Result<(), String> {
        write(path, data).map_err(|e| reason(&e))
    }

    /// The desktop asks when the window closes, so there is nothing to do. For quitting on macOS, see `macos.rs`.
    pub fn set_unsaved(_: bool) {}

    /// Finds a font of the system for East Asian text whose document lacks one.
    pub fn system_font(wanted: Wanted) -> Option<SystemFont> {
        // For Linux, macOS and Windows, best first. The last ones have both simplified and traditional Chinese.
        let (serif, sans): (&[&str], &[&str]) = match wanted.script {
            Script::Japanese => (
                &["Noto Serif CJK JP", "Noto Serif JP", "Source Han Serif", "IPAMincho", "Hiragino Mincho ProN", "Yu Mincho", "MS Mincho"],
                &["Noto Sans CJK JP", "Noto Sans JP", "Source Han Sans", "IPAGothic", "Hiragino Sans", "Yu Gothic", "MS Gothic"],
            ),
            Script::Korean => (
                &["Noto Serif CJK KR", "Noto Serif KR", "Source Han Serif K", "NanumMyeongjo", "AppleMyungjo", "Batang"],
                &["Noto Sans CJK KR", "Noto Sans KR", "Source Han Sans K", "NanumGothic", "Apple SD Gothic Neo", "Malgun Gothic"],
            ),
            Script::Character(c) => return character_font(c),
            Script::SimplifiedChinese => (
                &["Noto Serif CJK SC", "Noto Serif SC", "Source Han Serif SC", "AR PL UMing CN", "Songti SC", "SimSun"],
                &["Noto Sans CJK SC", "Noto Sans SC", "Source Han Sans SC", "WenQuanYi Micro Hei", "WenQuanYi Zen Hei", "PingFang SC", "Microsoft YaHei"],
            ),
            Script::TraditionalChinese => (
                &["Noto Serif CJK TC", "Noto Serif TC", "Source Han Serif TC", "AR PL UMing TW", "Songti TC", "PMingLiU"],
                &["Noto Sans CJK TC", "Noto Sans TC", "Source Han Sans TC", "PingFang TC", "Microsoft JhengHei"],
            ),
        };
        let (first, second) = if wanted.serif { (serif, sans) } else { (sans, serif) };
        let families: Vec<_> =
            first.iter().chain(second).chain(&["Droid Sans Fallback", "Arial Unicode MS"]).map(|n| fontdb::Family::Name(n)).collect();
        let weight = if wanted.bold { fontdb::Weight::BOLD } else { fontdb::Weight::NORMAL };
        let id = FONTS.query(&fontdb::Query { families: &families, weight, ..Default::default() })?;
        load_font(id)
    }

    /// Finds an installed font by the name that a document has for it, as `pdfrond::plain_name` writes it.
    pub fn named_font(name: &str) -> Option<SystemFont> {
        // Some names leave out that a font is upright, others have it.
        let is_it = |f: &&fontdb::FaceInfo| {
            let own = pdfrond::plain_name(&f.post_script_name);
            own == name || own.strip_suffix("roman").or(own.strip_suffix("normal")) == Some(name)
        };
        let exact = FONTS.faces().find(is_it);
        // The upright one of a family can have any name.
        let family = |f: &&fontdb::FaceInfo| {
            let plain = f.style == fontdb::Style::Normal && f.weight == fontdb::Weight::NORMAL && f.stretch == fontdb::Stretch::Normal;
            plain && f.families.iter().any(|(n, _)| pdfrond::plain_name(n) == name)
        };
        load_font(exact.or_else(|| FONTS.faces().find(family))?.id)
    }

    static FONTS: LazyLock<fontdb::Database> = LazyLock::new(|| {
        let mut fonts = fontdb::Database::new();
        fonts.load_system_fonts();
        fonts
    });

    /// A font with a character, preferably one that goes with Helvetica.
    fn character_font(c: char) -> Option<SystemFont> {
        static FOUND: Mutex<BTreeMap<char, Option<fontdb::ID>>> = Mutex::new(BTreeMap::new());
        let known = FOUND.lock().unwrap().get(&c).copied();
        let id = known.unwrap_or_else(|| {
            let good = ["Liberation Sans", "Arial", "Helvetica", "Noto Sans", "DejaVu Sans", "Noto Sans CJK SC", "Segoe UI", "Microsoft YaHei"];
            let has = |id: &fontdb::ID| {
                let glyph = |data: &[u8], index| Some(skrifa::FontRef::from_index(data, index).ok()?.charmap().map(c)?.to_u32());
                FONTS.with_face_data(*id, glyph).flatten().is_some_and(|g| g != 0)
            };
            let rank = |f: &&fontdb::FaceInfo| {
                let named = |test: &dyn Fn(&str) -> bool| f.families.iter().any(|(n, _)| test(n));
                good.iter().position(|g| named(&|n| n == *g)).unwrap_or_else(|| {
                    // Fonts for a single script, then any, and last those that are only there so that something shows.
                    let last = named(&|n| ["Unifont", "Mono", "Bitmap", "LastResort"].iter().any(|w| n.contains(w)));
                    good.len() + if named(&|n| n.starts_with("Noto Sans")) { 0 } else if last { 2 } else { 1 }
                })
            };
            let mut faces: Vec<_> =
                FONTS.faces().filter(|f| f.style == fontdb::Style::Normal && f.weight == fontdb::Weight::NORMAL && f.stretch == fontdb::Stretch::Normal).collect();
            faces.sort_by_key(rank);
            let found = faces.into_iter().map(|f| f.id).find(has);
            FOUND.lock().unwrap().insert(c, found);
            found
        });
        load_font(id?)
    }

    fn load_font(id: fontdb::ID) -> Option<SystemFont> {
        static FOUND: Mutex<BTreeMap<fontdb::ID, SystemFont>> = Mutex::new(BTreeMap::new());
        if let Some(font) = FOUND.lock().unwrap().get(&id) {
            return Some(font.clone());
        }
        // Mapped rather than read, because they are up to 20 MB. SAFETY: installed fonts are replaced, not changed in place.
        let (data, index) = match FONTS.face_source(id)? {
            (fontdb::Source::File(path), index) => {
                let map = unsafe { memmap2::Mmap::map(&std::fs::File::open(path).ok()?).ok()? };
                (Arc::new(map) as Arc<dyn AsRef<[u8]> + Send + Sync>, index)
            }
            (fontdb::Source::Binary(data), index) | (fontdb::Source::SharedFile(_, data), index) => {
                (Arc::new(data.as_ref().as_ref().to_vec()) as _, index)
            }
        };
        FOUND.lock().unwrap().insert(id, (data.clone(), index));
        Some((data, index))
    }

    /// Shows the print dialog of the system for a PDF.
    #[cfg(target_os = "linux")]
    pub fn print(name: String, document: Arc<Document>, cx: &App) -> Task<Result<(), SharedString>> {
        use ashpd::desktop::print::{PrintOptions, PrintProxy};
        use std::io::Seek;
        cx.background_executor().spawn(async move {
            let mut file = tempfile::tempfile().map_err(|e| format!("Could not print: {e}"))?;
            file.write_all(&document.save_unlocked()).and_then(|_| file.rewind()).map_err(|e| format!("Could not print: {e}"))?;
            let shown = async {
                let proxy = PrintProxy::new().await?;
                proxy.print(None, &name, &file, PrintOptions::default()).await?.response()
            };
            match shown.await {
                Ok(()) | Err(ashpd::Error::Response(ashpd::desktop::ResponseError::Cancelled)) => Ok(()),
                Err(ashpd::Error::Response(_)) => Err("Printing failed".into()),
                Err(_) => Err("Could not show the print dialog".into()),
            }
        })
    }

    #[cfg(target_os = "macos")]
    pub fn print(name: String, document: Arc<Document>, cx: &App) -> Task<Result<(), SharedString>> {
        cx.background_executor().spawn(async move {
            crate::macos::print(name, document.save_unlocked());
            Ok(())
        })
    }

    #[cfg(windows)]
    pub fn print(name: String, document: Arc<Document>, cx: &App) -> Task<Result<(), SharedString>> {
        let owner = crate::windows_print::owner();
        cx.background_executor().spawn(async move { crate::windows_print::print(&name, &document, owner).map_err(Into::into) })
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    pub fn print(_: String, _: Arc<Document>, _: &App) -> Task<Result<(), SharedString>> {
        Task::ready(Err("Printing does not work on this system. Save the file, and print it with another program.".into()))
    }
}
#[cfg(not(target_family = "wasm"))]
pub use desktop::*;

#[cfg(target_family = "wasm")]
mod web {
    use super::*;
    use wasm_bindgen::prelude::*;
    use wasm_bindgen_futures::JsFuture;

    #[wasm_bindgen(inline_js = r#"
        export function choose_files(accept, several) {
            return new Promise((resolve) => {
                const input = document.createElement("input");
                input.type = "file";
                input.accept = accept;
                input.multiple = several;
                input.style.display = "none";
                document.body.append(input);
                const done = async () => {
                    const files = [...input.files];
                    input.remove();
                    const read = async (file) => [file.name, new Uint8Array(await file.arrayBuffer())];
                    resolve(await Promise.all(files.map(read)));
                };
                input.addEventListener("change", done);
                input.addEventListener("cancel", done);
                input.click();
            });
        }
        export function print_pdf(data) {
            const url = URL.createObjectURL(new Blob([data], { type: "application/pdf" }));
            const frame = document.createElement("iframe");
            frame.id = "print";
            frame.style.cssText = "position:fixed;right:0;bottom:0;width:0;height:0;border:0";
            document.getElementById("print")?.remove();
            frame.onload = () => {
                frame.contentWindow.focus();
                frame.contentWindow.print();
            };
            frame.src = url;
            document.body.append(frame);
        }
        export function open_tab() {
            window.open(location.pathname, "_blank");
        }
        export function save_file(name, data) {
            const type = name.endsWith(".pdf") ? "application/pdf" : "application/octet-stream";
            const url = URL.createObjectURL(new Blob([data], { type }));
            const link = document.createElement("a");
            link.href = url;
            link.download = name;
            link.click();
            setTimeout(() => URL.revokeObjectURL(url), 60000);
        }
        export function set_unsaved(unsaved) {
            window.onbeforeunload = unsaved ? (event) => event.preventDefault() : null;
        }
        // GPUI only follows one finger. With a second one down, it is told that the first is gone, and gets neither until both are.
        export function on_two_fingers(callback) {
            const fingers = new Map();
            let both = false;
            let last = null;
            const measure = () => {
                const [a, b] = [...fingers.values()];
                return { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2, apart: Math.max(Math.hypot(a.x - b.x, a.y - b.y), 1) };
            };
            const listen = (name, act) => addEventListener(name, (event) => {
                if (event.pointerType !== "touch" || event.passed_on) return;
                if (act(event)) {
                    event.stopImmediatePropagation();
                    event.preventDefault();
                }
            }, { capture: true, passive: false });
            listen("pointerdown", (event) => {
                if (event.target.tagName !== "CANVAS") return false;
                fingers.set(event.pointerId, { x: event.clientX, y: event.clientY, target: event.target });
                if (fingers.size < 2) return both;
                if (!both) {
                    both = true;
                    const [id, first] = fingers.entries().next().value;
                    const gone = new PointerEvent("pointercancel", {
                        pointerId: id, pointerType: "touch", clientX: first.x, clientY: first.y, bubbles: true });
                    gone.passed_on = true;
                    first.target.dispatchEvent(gone);
                }
                last = fingers.size === 2 ? measure() : null;
                return true;
            });
            listen("pointermove", (event) => {
                const finger = fingers.get(event.pointerId);
                if (!finger) return false;
                [finger.x, finger.y] = [event.clientX, event.clientY];
                if (both && fingers.size === 2) {
                    const now = measure();
                    if (last) callback(now.x, now.y, now.x - last.x, now.y - last.y, now.apart / last.apart);
                    last = now;
                }
                return both;
            });
            const up = (event) => {
                fingers.delete(event.pointerId);
                last = null;
                const was = both;
                if (!fingers.size) both = false;
                return was;
            };
            listen("pointerup", up);
            listen("pointercancel", up);
        }
        // With Cmd+V or Ctrl+V. The browser lets the page have the clipboard then, without asking the user.
        export function on_pasted(callback) {
            addEventListener("paste", async (event) => {
                const text = event.clipboardData?.getData("text/plain") ?? "";
                // They are only there until this function first waits.
                const files = [...(event.clipboardData?.files ?? [])];
                callback(text, await Promise.all(files.map(async (f) => [f.name, new Uint8Array(await f.arrayBuffer())])));
            }, true);
        }
        // Most browsers give the steps of a mouse wheel in pixels, like a touchpad. In the older numbers a step is 120, while a touchpad has
        // three for each pixel.
        let stepped = null;
        export function wheel_steps() {
            if (stepped === null) {
                stepped = false;
                addEventListener("wheel", (event) => {
                    const step = (old, now) => old !== 0 && old % 120 === 0 && Math.abs(Math.abs(now) * 3 - Math.abs(old)) > 0.5;
                    stepped = event.deltaMode === 1 || step(event.wheelDeltaY, event.deltaY) || step(event.wheelDeltaX, event.deltaX);
                }, { capture: true, passive: true });
            }
            return stepped;
        }
        export function on_file_drop(callback) {
            addEventListener("drop", async (event) => {
                const files = [...(event.dataTransfer?.files ?? [])];
                if (!files.length) return;
                event.preventDefault();
                const [x, y] = [event.clientX, event.clientY];
                const read = async (file) => [file.name, new Uint8Array(await file.arrayBuffer())];
                callback(x, y, await Promise.all(files.map(read)));
            }, true);
        }
    "#)]
    extern "C" {
        fn choose_files(accept: &str, several: bool) -> js_sys::Promise;
        fn print_pdf(data: &[u8]);
        fn save_file(name: &str, data: &[u8]);
        #[wasm_bindgen(js_name = open_tab)]
        fn show_tab();
        /// Whether the browser should ask before leaving the page.
        pub fn set_unsaved(unsaved: bool);
        /// Whether the last movement of the wheel was a step of a mouse. It only knows after the first call.
        pub fn wheel_steps() -> bool;
        fn on_file_drop(callback: &Closure<dyn FnMut(f32, f32, js_sys::Array)>);
        fn on_pasted(callback: &Closure<dyn FnMut(String, js_sys::Array)>);
        #[wasm_bindgen(js_name = on_two_fingers)]
        fn listen_to_two_fingers(callback: &Closure<dyn FnMut(f32, f32, f32, f32, f32)>);
    }

    pub fn folder(_: &Path) -> Option<PathBuf> {
        None
    }

    pub fn open_tab(_: &App) {
        show_tab();
    }

    /// Files that came as pairs of a name and content.
    fn files_of(files: js_sys::Array) -> Vec<Chosen> {
        let file = |file: JsValue| {
            let pair: js_sys::Array = file.unchecked_into();
            let data = js_sys::Uint8Array::new(&pair.get(1)).to_vec();
            Chosen { name: pair.get(0).as_string().unwrap_or_default(), path: None, data, stamp: None }
        };
        files.to_vec().into_iter().map(file).collect()
    }

    pub fn choose_some(files: Files, several: bool, _: &Window, cx: &App) -> Task<Result<Vec<Chosen>, SharedString>> {
        let pictures = PICTURES.map(|p| format!(".{p}")).join(",");
        let accept = match files {
            Files::Pictures => pictures,
            Files::Documents => format!("application/pdf,.pdf,{},{pictures}", OFFICE.into_iter().chain(MARKDOWN).map(|o| format!(".{o}")).collect::<Vec<_>>().join(",")),
            Files::Certificates => ".p12,.pfx".into(),
            Files::Any => String::new(),
        };
        let promise = choose_files(&accept, several);
        cx.foreground_executor().spawn(async move {
            let Ok(value) = JsFuture::from(promise).await else { return Err("Could not read the file".into()) };
            Ok(files_of(value.unchecked_into()))
        })
    }

    pub fn print(_: String, document: Arc<Document>, _: &App) -> Task<Result<(), SharedString>> {
        print_pdf(&document.save_unlocked());
        Task::ready(Ok(()))
    }

    /// Files have no path here, so none can be changed by others.
    #[derive(PartialEq)]
    pub struct Stamp;

    pub fn stamp(_: &Path) -> Option<Stamp> {
        None
    }

    /// Downloads the document.
    pub fn save(
        name: String,
        _: Option<PathBuf>,
        _: Option<PathBuf>,
        document: Arc<Document>,
        _: &App,
    ) -> Task<Result<Option<Saved>, SharedString>> {
        save_file(&name, &document.save());
        Task::ready(Ok(Some(Saved { name, path: None, stamp: None })))
    }

    /// Downloads have no place to choose, only a name.
    pub fn choose_place(name: String, _: Option<PathBuf>, _: &App) -> Task<Result<Option<PathBuf>, SharedString>> {
        Task::ready(Ok(Some(name.into())))
    }

    /// There are no folders here. Several files go in a zip file.
    pub fn choose_folder(_: &App) -> Task<Result<Option<PathBuf>, SharedString>> {
        Task::ready(Ok(None))
    }

    pub fn put(path: &Path, data: &[u8]) -> Result<(), String> {
        save_file(&path.to_string_lossy(), data);
        Ok(())
    }

    /// Calls `f` for every movement of two fingers: where their middle is, how far it moved, and by how much they are further apart.
    pub fn on_two_fingers(f: impl FnMut(f32, f32, f32, f32, f32) + 'static) {
        let closure = Closure::new(f);
        listen_to_two_fingers(&closure);
        closure.forget();
    }

    /// Calls `f` for whatever is pasted: its text, and files, such as images. Either can be empty.
    pub fn on_paste(mut f: impl FnMut(String, Vec<Chosen>) + 'static) {
        let closure = Closure::new(move |text: String, files: js_sys::Array| f(text, files_of(files)));
        on_pasted(&closure);
        closure.forget();
    }

    /// Calls `f` for files dropped on the page, with where that was.
    pub fn on_drop(mut f: impl FnMut(f32, f32, Vec<Chosen>) + 'static) {
        let closure = Closure::new(move |x: f32, y: f32, files: js_sys::Array| f(x, y, files_of(files)));
        on_file_drop(&closure);
        closure.forget();
    }
}
#[cfg(target_family = "wasm")]
pub use web::*;

#[cfg(all(test, target_os = "macos"))]
mod font_tests {
    use pdfrond::Document;
    use std::sync::Arc;

    /// Headers and watermarks take letters that Helvetica lacks from fonts of the system, and draw joined ones as shapes.
    #[test]
    fn headers_in_other_scripts() {
        pdfrond::set_system_fonts(super::system_font);
        let facts = pdfrond::Facts { date: "", file: "", time: "D:20261229120000Z" };
        let document = Document::blank(400.0, 300.0).unwrap();
        let texts = ["\u{3A9}\u{17C} {page}", "\u{4E2D}", "\u{5E9}\u{5DC}\u{5D5}\u{5DD}", "\u{41F}\u{440}", "", ""].map(str::to_string);
        let wanted = pdfrond::HeaderFooter { texts, size: 12.0, margin: 20.0, color: [0; 3], pages: None, skip_first: false, start: 1, extras: vec![] };
        let new = Document::open(document.with_header_footer(Some(&wanted), facts, None).unwrap().save()).unwrap();
        let text: String = new.text(0).unwrap().iter().map(|c| c.text.as_str()).collect();
        assert_eq!(text, "\u{3A9}\u{17C} 1\u{4E2D}\u{41F}\u{440}");
        // The third is Hebrew, on the right of the top.
        let picture = new.render_area(0, 1.0, [340, 15, 50, 25]).unwrap();
        assert!(picture.rgba.chunks_exact(4).filter(|p| p[0] < 128).count() > 20);
        assert_eq!(new.header_footer(), Some(wanted));
        assert!(new.with_header_footer(None, facts, None).unwrap().text(0).unwrap().is_empty());
    }

    /// A letter that the font of a document lacks comes from the same one of the system, as part of the file.
    #[test]
    fn missing_letters_come_from_the_installed_font() {
        pdfrond::set_system_fonts(super::system_font);
        pdfrond::set_named_fonts(super::named_font);
        assert!(super::named_font("arialbold").is_some() && super::named_font("timesnewroman").is_some());
        let content = "BT /F 10 Tf 20 100 Td (abc) Tj ET";
        let file = format!(
            "%PDF-1.7\n1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj 2 0 obj <</Type/Pages/Count 1/Kids[3 0 R]>> endobj\n\
             3 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 300 200]/Contents 4 0 R/Resources<</Font<</F 5 0 R>>>>>> endobj\n\
             4 0 obj <</Length {}>> stream\n{content}\nendstream endobj\n\
             5 0 obj <</Type/Font/Subtype/TrueType/BaseFont/Arial-BoldMT/Encoding/WinAnsiEncoding/FirstChar 97/LastChar 99/Widths[556 611 556]>> endobj\n\
             trailer <</Root 1 0 R/Size 6>>",
            content.len()
        );
        let document = Document::open(file.into_bytes()).unwrap();
        let items = Arc::new(document.items(0).unwrap());
        let mut passage = document.passage(0, &items, (22.0, 98.0)).unwrap().unwrap();
        passage.retype(&document, "abxc \u{3A9}\u{17C}\u{4E2D}", 13);
        assert!(passage.lacking().is_empty());
        let saved = passage.written(&document).unwrap().save();
        assert!(saved.windows(5).any(|w| w == b"Arial") && saved.windows(9).any(|w| w == b"FontFile2"));
        assert!(saved.len() < 60_000, "{} bytes", saved.len());
        let new = Document::open(saved).unwrap();
        assert_eq!(new.page_text(0).find("abxc \u{3A9}\u{17C}\u{4E2D}").len(), 1);
        // The letters are there to see: as many dark pixels as the four from the system need.
        let dark = |d: &Document| d.render(0, 3.0).unwrap().rgba.chunks_exact(4).filter(|p| p[0] < 100).count();
        assert!(dark(&new) > 2 * dark(&document));
        // The next time, the letters of that font are used.
        let items = Arc::new(new.items(0).unwrap());
        let mut again = new.passage(0, &items, (22.0, 98.0)).unwrap().unwrap();
        again.retype(&new, "abxxc \u{3A9}\u{17C}\u{4E2D}", 4);
        assert!(again.written(&new).is_ok());
    }
}
