//! PDFrond. The same code runs on the desktop and the web.
//!
//! Desktop: `pdfrond [file.pdf] [--bench]`. Web: `?file=path` opens a file from the same site.
#![cfg_attr(target_family = "wasm", no_main)]
// Without this, Windows opens a console next to the window.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod author;
mod bench;
mod field;
mod frame;
#[cfg(not(target_family = "wasm"))]
mod ghost;
#[cfg(target_os = "macos")]
mod macos;
mod ocr;
mod open;
mod platform;
#[cfg(not(target_family = "wasm"))]
mod recovery;
mod settings;
#[cfg(any(all(unix, not(target_os = "macos")), windows, test))]
mod single;
mod spelling;
mod style;
mod tabs;
mod tool_options;
mod touch;
mod viewer;
#[cfg(any(windows, test))]
mod windows_print;

use gpui::*;
use platform::Chosen;
use tabs::Tabs;

fn start_app(file: Option<Result<Chosen, SharedString>>, bench: bool, cx: &mut App) -> Task<Result<WindowHandle<Tabs>>> {
    settings::Settings::load(cx);
    cx.bind_keys(viewer::keys(cx));
    cx.bind_keys(field::keys(cx));
    #[cfg(target_os = "macos")]
    {
        let settings = settings::Settings::of(cx);
        let menus = viewer::menu::menu_bar(settings.columns, &settings.recent);
        cx.set_menus(menus);
    }
    #[cfg(not(target_family = "wasm"))]
    recovery::start();
    let window = open_window(file, bench, cx);
    #[cfg(target_os = "linux")]
    cx.spawn(async move |cx| {
        loop {
            gpui_renderer_wgpu::missing::picture().await;
            cx.background_executor().timer(std::time::Duration::from_millis(200)).await;
            cx.update(|cx| cx.refresh_windows());
        }
    })
    .detach();
    cx.on_window_closed(|cx, _| {
        #[cfg(target_os = "macos")]
        if macos::can_quit_now() {
            return cx.quit();
        }
        if cx.windows().is_empty() {
            cx.quit();
        }
    })
    .detach();
    cx.on_action(|_: &viewer::NewWindow, cx| {
        #[cfg(target_family = "wasm")]
        platform::open_tab(cx);
        #[cfg(not(target_family = "wasm"))]
        open_window(None, false, cx).detach_and_log_err(cx);
    });
    cx.on_action(|_: &viewer::Quit, cx| {
        // There, the system asks first whether it can.
        #[cfg(target_os = "macos")]
        cx.quit();
        // Elsewhere each window asks by itself, and the app ends with the last one.
        #[cfg(not(target_os = "macos"))]
        for window in cx.windows().into_iter().filter_map(|w| w.downcast::<Tabs>()) {
            cx.defer(move |cx| {
                let _ = window.update(cx, |tabs, window, cx| tabs.close_window(window, cx));
            });
        }
    });
    cx.activate(true);
    window
}

pub(crate) fn open_window(file: Option<Result<Chosen, SharedString>>, bench: bool, cx: &mut App) -> Task<Result<WindowHandle<Tabs>>> {
    let mut bounds = Bounds::centered(None, size(px(1400.0), px(900.0)), cx);
    // Not exactly over another one.
    let step = px(28.0 * (cx.windows().len() % 8) as f32);
    bounds.origin = bounds.origin + point(step, step);
    let mut options = window_options(bounds);
    if bench {
        // GPUI limits windows without focus to 30 frames per second, and off screen there is no focus.
        options.inactive_frame_interval = None;
    }
    cx.open_window(options, move |window, cx| {
        cx.new(|cx| {
            let tabs = Tabs::new(window, cx);
            tabs.viewer().clone().update(cx, |viewer, cx| {
                viewer.bench = bench.then(bench::Bench::new);
                match file {
                    Some(Ok(file)) => viewer.load(file, window, cx),
                    Some(Err(e)) => viewer.say(e, cx),
                    None => {}
                }
            });
            #[cfg(target_family = "wasm")]
            {
                let (this, window) = (cx.entity(), window.to_async(cx));
                platform::wheel_steps();
                platform::on_two_fingers({
                    let (this, window) = (this.clone(), window.clone());
                    move |x, y, dx, dy, larger| {
                        let this = this.clone();
                        let _ = window.clone().update(|_, cx| {
                            let viewer = this.read(cx).viewer().clone();
                            viewer.update(cx, |v, cx| v.two_fingers(point(px(x), px(y)), point(px(dx), px(dy)), larger, cx))
                        });
                    }
                });
                platform::on_paste({
                    let (this, window) = (this.clone(), window.clone());
                    move |text, files| {
                        let this = this.clone();
                        let _ = window.clone().update(|window, cx| {
                            let viewer = this.read(cx).viewer().clone();
                            viewer.update(cx, |v, cx| v.pasted_on_page(text, files, window, cx))
                        });
                    }
                });
                platform::on_drop(move |x, y, files| {
                    let this = this.clone();
                    let _ = window.clone().update(|window, cx| {
                        let viewer = this.read(cx).viewer().clone();
                        viewer.update(cx, |v, cx| v.dropped_at(point(px(x), px(y)), files, window, cx))
                    });
                });
            }
            tabs
        })
    })
}

fn window_options(bounds: Bounds<Pixels>) -> WindowOptions {
    // The tabs are in the title bar. On X11 the system keeps its own, as not every desktop there leaves it to the app.
    let own = !cfg!(target_os = "linux") || std::env::var_os("WAYLAND_DISPLAY").is_some_and(|d| !d.is_empty());
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(px(360.0), px(400.0))),
        titlebar: Some(TitlebarOptions {
            title: Some("PDFrond".into()),
            appears_transparent: true,
            traffic_light_position: Some(point(px(13.0), px(12.0))),
        }),
        app_owns_titlebar_drag: true,
        app_id: Some("pdfrond".into()),
        window_decorations: Some(if own { WindowDecorations::Client } else { WindowDecorations::Server }),
        ..Default::default()
    }
}

/// Opens a window for a tab that was dragged out of another, with its corner at a point.
#[cfg(not(target_family = "wasm"))]
fn open_moved(moved: viewer::Moved, corner: Option<Point<Pixels>>, cx: &mut App) {
    let mut bounds = Bounds::centered(None, size(px(1400.0), px(900.0)), cx);
    if let Some(front) = cx.active_window().and_then(|w| w.update(cx, |_, window, _| window.bounds()).ok()) {
        bounds.size = front.size;
    }
    bounds.origin = corner.unwrap_or(bounds.origin);
    cx.open_window(window_options(bounds), move |window, cx| {
        cx.new(|cx| {
            let mut tabs = Tabs::new(window, cx);
            tabs.take_in(moved, None, window, cx);
            tabs
        })
    })
    .detach_and_log_err(cx);
}

/// Does what the system asks for: opening files from the Finder, and asking before quitting.
#[cfg(target_os = "macos")]
fn follow_system(
    window: Task<Result<WindowHandle<Tabs>>>,
    mut asked: futures_channel::mpsc::UnboundedReceiver<macos::Asked>,
    cx: &mut App,
) {
    use futures_util::StreamExt;
    macos::ask_before_quitting();
    cx.background_executor().spawn(async { macos::drag::clear() }).detach();
    cx.on_action(|_: &viewer::Hide, cx| cx.hide());
    cx.on_action(|_: &viewer::HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &viewer::ShowAll, cx| cx.unhide_other_apps());
    cx.spawn(async move |cx| {
        window.await?;
        while let Some(asked) = asked.next().await {
            match asked {
                macos::Asked::Open(path) => {
                    let file = cx.background_executor().spawn(async move { platform::read(&path) }).await;
                    cx.update(|cx| open_asked(file, cx));
                }
                // Those with changes ask, and the last answer quits.
                macos::Asked::Quit => cx.update(|cx| {
                    for window in cx.windows().into_iter().filter_map(|w| w.downcast::<Tabs>()) {
                        let _ = window.update(cx, |tabs, window, cx| tabs.close_if_unsaved(window, cx));
                    }
                    cx.activate(true);
                }),
            }
        }
        Result::<()>::Ok(())
    })
    .detach_and_log_err(cx);
}

/// Writes warnings and errors of the libraries to the terminal.
#[cfg(not(target_family = "wasm"))]
struct Logger;

#[cfg(not(target_family = "wasm"))]
impl log::Log for Logger {
    fn enabled(&self, about: &log::Metadata) -> bool {
        // zbus warns each time a file chooser closes before it has read everything about it, which harms nothing.
        about.level() <= if about.target().starts_with("zbus") { log::Level::Error } else { log::Level::Warn }
    }
    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            eprintln!("{}: {}: {}", record.level(), record.target(), record.args());
        }
    }
    fn flush(&self) {}
}

#[cfg(not(target_family = "wasm"))]
fn main() {
    let _ = log::set_logger(&Logger).map(|_| log::set_max_level(log::LevelFilter::Warn));
    // By default glibc keeps freed page bitmaps, about 1 GB of them after a lot of zooming.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    unsafe {
        libc::mallopt(libc::M_MMAP_THRESHOLD, 256 << 10);
    }
    // Recognising text would take 2 GB with one thread for each of many cores, and is hardly faster. SAFETY: no other thread yet.
    if std::env::var_os("RTEN_NUM_THREADS").is_none() {
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get().clamp(1, 6));
        unsafe { std::env::set_var("RTEN_NUM_THREADS", threads.to_string()) };
    }
    pdfrond::set_system_fonts(platform::system_font);
    pdfrond::set_named_fonts(platform::named_font);
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let bench = args.iter().any(|a| a == "--bench");
    let path = args.iter().find(|a| !a.to_string_lossy().starts_with("--")).map(std::path::PathBuf::from);
    #[cfg(not(target_os = "macos"))]
    let asked = {
        let (send, asked) = futures_channel::mpsc::unbounded();
        if !bench && single::hand_over(&path, move |a| drop(send.unbounded_send(a))) {
            return;
        }
        asked
    };
    let file = path.map(|p| platform::read(&p));
    let app = gpui_platform::application().with_assets(style::Assets);
    #[cfg(target_os = "macos")]
    let asked = macos::listen(&app);
    app.run(move |cx: &mut App| {
        let window = start_app(file, bench, cx);
        #[cfg(target_os = "macos")]
        follow_system(window, asked, cx);
        #[cfg(not(target_os = "macos"))]
        {
            window.detach_and_log_err(cx);
            follow_starts(asked, cx);
        }
    });
}

/// Opens what the system starts the program again for, in the window that was used last.
#[cfg(not(any(target_os = "macos", target_family = "wasm")))]
fn follow_starts(mut asked: futures_channel::mpsc::UnboundedReceiver<single::Asked>, cx: &mut App) {
    use futures_util::StreamExt;
    cx.spawn(async move |cx| {
        while let Some(path) = asked.next().await {
            let Some(path) = path else {
                cx.update(|cx| open_window(None, false, cx).detach_and_log_err(cx));
                continue;
            };
            let file = cx.background_executor().spawn(async move { platform::read(&path) }).await;
            cx.update(|cx| open_asked(file, cx));
        }
    })
    .detach();
}

/// Opens a file that the system asks for in the window that was used last.
#[cfg(not(target_family = "wasm"))]
fn open_asked(file: Result<Chosen, SharedString>, cx: &mut App) {
    let front = cx.active_window().and_then(|w| w.downcast::<Tabs>());
    let Some(window) = front.or_else(|| cx.windows().into_iter().find_map(|w| w.downcast::<Tabs>())) else { return };
    let _ = window.update(cx, |tabs, window, cx| {
        match file {
            Ok(file) => tabs.open(file, window, cx),
            Err(e) => tabs.say(e, cx),
        }
        window.activate_window();
    });
    cx.activate(true);
}

#[cfg(target_family = "wasm")]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn start() {
    gpui_platform::web_init();
    wasm_bindgen_futures::spawn_local(async {
        let address = web_sys::window().unwrap().location().href().unwrap_or_default();
        let query = web_sys::Url::new(&address).map(|u| u.search_params());
        let get = |key: &str| query.as_ref().ok().and_then(|q| q.get(key));
        let bench = get("bench").is_some();
        let file = match get("file") {
            Some(path) => Some(match fetch(&path).await {
                Some(data) => Ok(Chosen { name: path.rsplit('/').next().unwrap_or_default().into(), path: None, data, stamp: None }),
                None => Err(format!("Could not load {path}").into()),
            }),
            None => None,
        };
        // Browsers do not share their fonts, so one has to come with the page.
        let font = fetch("font.ttf").await;
        gpui_platform::application().with_assets(style::Assets).run(move |cx: &mut App| {
            if let Some(font) = font {
                cx.text_system().add_fonts(vec![font.into()]).unwrap();
            }
            start_app(file, bench, cx).detach_and_log_err(cx);
        });
    });
}

/// Gets a file from this site.
#[cfg(target_family = "wasm")]
async fn fetch(path: &str) -> Option<Vec<u8>> {
    use wasm_bindgen::JsCast;
    use wasm_bindgen_futures::JsFuture;
    let window = web_sys::window()?;
    let base = window.location().href().ok()?;
    // Only from here: an address in the link must not make the app fetch from elsewhere.
    let url = web_sys::Url::new_with_base(path, &base).ok()?;
    if url.origin() != window.location().origin().ok()? {
        return None;
    }
    let response: web_sys::Response = JsFuture::from(window.fetch_with_str(&url.href())).await.ok()?.unchecked_into();
    if !response.ok() {
        return None;
    }
    let buffer = JsFuture::from(response.array_buffer().ok()?).await.ok()?;
    Some(js_sys::Uint8Array::new(&buffer).to_vec())
}
