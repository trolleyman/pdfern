//! Prototype viewer in GPUI, to compare with the web viewer. Same code on desktop and web.
//!
//! Desktop: `pdfern-app file.pdf [--bench]`. Web: fetches `file.pdf` next to the page, and
//! benchmarks if the address contains `bench`.
#![cfg_attr(target_family = "wasm", no_main)]

use gpui::*;
use pdfern_pdf::Document;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

#[cfg(not(target_family = "wasm"))]
use std::time::Instant;
#[cfg(target_family = "wasm")]
use web_time::Instant;

const TOOLBAR: f32 = 40.0;
const GAP: f32 = 16.0;
/// Bitmap memory to keep.
const CACHE: usize = 256 << 20;

struct Bitmap {
    image: Arc<RenderImage>,
    scale: f32,
    bytes: usize,
    used: u64,
}

struct Viewer {
    document: Arc<Document>,
    name: SharedString,
    sizes: Vec<(f32, f32)>,
    /// The top of each page in points, without gaps.
    tops: Vec<f32>,
    widest: f32,
    zoom: f32,
    /// Position of the view in pixels.
    scroll: (f32, f32),
    bitmaps: HashMap<usize, Bitmap>,
    pending: HashSet<usize>,
    retired: Vec<Arc<RenderImage>>,
    clock: u64,
    bench: Option<Bench>,
}

struct Bench {
    phase: usize,
    started: Instant,
    last: Instant,
    frames: Vec<f32>,
    soft: usize,
    report: String,
}

const PHASES: [(&str, f32); 5] =
    [("scroll 2,000 px/s", 2000.0), ("scroll 10,000 px/s", 10_000.0), ("scroll 50,000 px/s", 50_000.0), ("zoom to 300%", 0.0), ("scroll zoomed in", 3000.0)];

impl Viewer {
    fn new(document: Document, name: String, bench: bool) -> Self {
        let sizes: Vec<_> = (0..document.page_count()).map(|i| document.page_size(i)).collect();
        let mut top = 0.0;
        let tops = sizes
            .iter()
            .map(|s| {
                top += s.1;
                top - s.1
            })
            .collect();
        let now = Instant::now();
        Viewer {
            document: Arc::new(document),
            name: name.into(),
            widest: sizes.iter().map(|s| s.0).fold(0.0, f32::max),
            sizes,
            tops,
            zoom: 96.0 / 72.0,
            scroll: (0.0, 0.0),
            bitmaps: HashMap::new(),
            pending: HashSet::new(),
            retired: Vec::new(),
            clock: 0,
            bench: bench.then(|| Bench { phase: 0, started: now, last: now, frames: vec![], soft: 0, report: String::new() }),
        }
    }

    fn top(&self, page: usize) -> f32 {
        self.tops[page] * self.zoom + (page + 1) as f32 * GAP
    }

    fn height(&self) -> f32 {
        self.sizes.last().map_or(0.0, |s| self.top(self.sizes.len() - 1) + s.1 * self.zoom + GAP)
    }

    fn page_at(&self, y: f32) -> usize {
        let (mut low, mut high) = (0, self.sizes.len());
        while high - low > 1 {
            let middle = (low + high) / 2;
            if self.top(middle) <= y { low = middle } else { high = middle }
        }
        low
    }

    fn visible(&self, view: f32) -> Range<usize> {
        self.page_at(self.scroll.1)..self.page_at(self.scroll.1 + view) + 1
    }

    fn scroll_to(&mut self, x: f32, y: f32, view: (f32, f32)) {
        let spare = ((self.widest * self.zoom + 2.0 * GAP - view.0) / 2.0).max(0.0);
        self.scroll = (x.clamp(-spare, spare), y.clamp(0.0, (self.height() - view.1).max(0.0)));
    }

    /// Zooms while keeping the document point under `y` in place.
    fn zoom_to(&mut self, zoom: f32, y: f32, view: (f32, f32)) {
        let zoom = zoom.clamp(0.1, 8.0);
        let page = self.page_at(self.scroll.1 + y);
        let within = (self.scroll.1 + y - self.top(page)) / self.zoom;
        let x = self.scroll.0 * zoom / self.zoom;
        self.zoom = zoom;
        self.scroll_to(x, self.top(page) + within * zoom - y, view);
    }

    /// Starts rendering what is visible, nearest first, then the pages next to it.
    fn request(&mut self, view: f32, pixels: f32, cx: &mut Context<Self>) {
        let visible = self.visible(view);
        let scale = self.zoom * pixels;
        let next = visible.end..(visible.end + 2).min(self.sizes.len());
        let before = visible.start.saturating_sub(1)..visible.start;
        for page in visible.chain(next).chain(before) {
            if self.pending.len() >= 4 {
                break;
            }
            if self.pending.contains(&page) || self.bitmaps.get(&page).is_some_and(|b| b.scale == scale) {
                continue;
            }
            self.pending.insert(page);
            let document = self.document.clone();
            let task = cx.background_executor().spawn(async move {
                let mut r = document.render(page, scale).ok()?;
                // GPUI wants BGRA.
                r.rgba.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
                let bytes = r.rgba.len();
                let frame = image::Frame::new(image::RgbaImage::from_raw(r.width, r.height, r.rgba)?);
                Some((Arc::new(RenderImage::new([frame])), bytes))
            });
            cx.spawn(async move |this, cx| {
                let done = task.await;
                let _ = this.update(cx, |this, cx| {
                    this.pending.remove(&page);
                    this.clock += 1;
                    if let Some((image, bytes)) = done {
                        let bitmap = Bitmap { image, scale, bytes, used: this.clock };
                        this.retired.extend(this.bitmaps.insert(page, bitmap).map(|b| b.image));
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }

    /// Frees replaced bitmaps, and the least recently used ones past the limit.
    fn evict(&mut self, visible: &Range<usize>, window: &mut Window) {
        let mut total: usize = self.bitmaps.values().map(|b| b.bytes).sum();
        while total > CACHE {
            let old = self.bitmaps.iter().filter(|(p, _)| !visible.contains(p)).min_by_key(|(_, b)| b.used);
            let Some(page) = old.map(|(p, _)| *p) else { break };
            if let Some(b) = self.bitmaps.remove(&page) {
                total -= b.bytes;
                self.retired.push(b.image);
            }
        }
        for image in self.retired.drain(..) {
            let _ = window.drop_image(image);
        }
    }

    fn step_bench(&mut self, view: (f32, f32), sharp: bool, cx: &mut Context<Self>) {
        let Some(mut bench) = self.bench.take() else { return };
        let now = Instant::now();
        let elapsed = (now - bench.started).as_secs_f32();
        let frame = (now - bench.last).as_secs_f32();
        bench.last = now;
        // Let each phase settle first.
        if elapsed > 1.0 {
            bench.frames.push(frame * 1000.0);
            bench.soft += !sharp as usize;
            let speed = PHASES[bench.phase].1;
            if speed > 0.0 {
                self.scroll_to(0.0, self.scroll.1 + speed * frame, view);
            } else {
                self.zoom_to((self.zoom * (1.0 + frame)).min(4.0), view.1 / 2.0, view);
            }
        }
        if elapsed > 4.0 {
            let f = &mut bench.frames;
            f.sort_by(f32::total_cmp);
            let at = |q: f32| f[((f.len() - 1) as f32 * q) as usize];
            bench.report += &format!(
                "{:<20} median {:5.1}  p95 {:5.1}  max {:5.1}  frames {:4}  soft {:4}  memory {} MB, cache {} MB\n",
                PHASES[bench.phase].0, at(0.5), at(0.95), at(1.0), f.len(), bench.soft,
                memory(), self.bitmaps.values().map(|b| b.bytes).sum::<usize>() >> 20
            );
            bench.frames.clear();
            bench.soft = 0;
            bench.phase += 1;
            bench.started = now;
            if bench.phase == PHASES.len() {
                #[cfg(not(target_family = "wasm"))]
                {
                    print!("{}", bench.report);
                    cx.quit();
                }
                #[cfg(target_family = "wasm")]
                web_sys::console::log_1(&format!("bench done\n{}", bench.report).into());
                return;
            }
        }
        self.bench = Some(bench);
        cx.notify();
    }
}

/// Resident memory in MB, or 0 where that is not known.
fn memory() -> usize {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let line = status.lines().find_map(|l| l.strip_prefix("VmRSS:"));
    line.and_then(|l| l.split_whitespace().next()?.parse::<usize>().ok()).unwrap_or(0) >> 10
}

impl Render for Viewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let size = window.viewport_size();
        let view = (f32::from(size.width), f32::from(size.height) - TOOLBAR);
        self.clock += 1;
        let visible = self.visible(view.1);
        let pixels = window.scale_factor();
        let sharp = visible.clone().all(|p| self.bitmaps.get(&p).is_some_and(|b| b.scale == self.zoom * pixels));
        self.request(view.1, pixels, cx);
        self.evict(&visible, window);
        if self.bench.is_some() {
            cx.on_next_frame(window, move |this, _, cx| this.step_bench(view, sharp, cx));
        }

        let pages = visible.clone().map(|page| {
            let (w, h) = (self.sizes[page].0 * self.zoom, self.sizes[page].1 * self.zoom);
            let bitmap = self.bitmaps.get_mut(&page).map(|b| {
                b.used = self.clock;
                b.image.clone()
            });
            div()
                .absolute()
                .left(px(((view.0 - w) / 2.0 - self.scroll.0).round()))
                .top(px((self.top(page) - self.scroll.1).round()))
                .w(px(w))
                .h(px(h))
                .bg(white())
                .shadow_md()
                .children(bitmap.map(|b| img(b).size_full().object_fit(ObjectFit::Fill)))
        });
        let pages: Vec<_> = pages.collect();

        let label = format!("Page {} of {}", self.page_at(self.scroll.1 + view.1 / 2.0) + 1, self.sizes.len());
        let button = |id: &'static str, text: &'static str| {
            div().id(id).px_2().py_1().rounded_md().hover(|s| s.bg(rgb(0xe4e4e6))).child(text)
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .text_size(px(13.0))
            .text_color(rgb(0x2a2a2c))
            .child(
                div()
                    .h(px(TOOLBAR))
                    .flex_none()
                    .px_3()
                    .flex()
                    .items_center()
                    .justify_between()
                    .bg(rgb(0xf6f6f7))
                    .border_b_1()
                    .border_color(rgb(0xd4d4d8))
                    .child(div().w(px(240.0)).truncate().child(self.name.clone()))
                    .child(label)
                    .child(
                        div()
                            .w(px(240.0))
                            .flex()
                            .items_center()
                            .justify_end()
                            .child(button("out", "-").on_click(cx.listener(move |this, _, _, cx| {
                                this.zoom_to(this.zoom / 1.25, view.1 / 2.0, view);
                                cx.notify();
                            })))
                            .child(div().w(px(52.0)).text_center().child(format!("{:.0}%", self.zoom * 75.0)))
                            .child(button("in", "+").on_click(cx.listener(move |this, _, _, cx| {
                                this.zoom_to(this.zoom * 1.25, view.1 / 2.0, view);
                                cx.notify();
                            }))),
                    ),
            )
            .child(
                div()
                    .id("pages")
                    .relative()
                    .flex_1()
                    .w_full()
                    .overflow_hidden()
                    .bg(rgb(0xdcdce0))
                    .on_scroll(cx.listener(move |this, e: &ScrollEvent, _, cx| {
                        let d = e.delta.pixel_delta(px(40.0));
                        if e.modifiers.control {
                            let y = f32::from(e.position.y) - TOOLBAR;
                            this.zoom_to(this.zoom * (f32::from(d.y) / 300.0).exp(), y, view);
                        } else {
                            this.scroll_to(this.scroll.0 - f32::from(d.x), this.scroll.1 - f32::from(d.y), view);
                        }
                        cx.notify();
                    }))
                    .children(pages),
            )
    }
}

fn open(data: Vec<u8>, name: String, bench: bool, cx: &mut App) {
    let document = match Document::open(data) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("Could not open {name}: {}", e.0);
            return cx.quit();
        }
    };
    let bounds = Bounds::centered(None, size(px(1400.0), px(900.0)), cx);
    let mut options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
    if bench {
        // GPUI limits windows without focus to 30 frames per second, and off screen there is no focus.
        options.inactive_frame_interval = None;
    }
    cx.open_window(options, move |_, cx| cx.new(|_| Viewer::new(document, name, bench))).detach_and_log_err(cx);
    cx.on_window_closed(|cx, _| cx.quit()).detach();
    cx.activate(true);
}

#[cfg(not(target_family = "wasm"))]
fn main() {
    // By default glibc keeps freed page bitmaps, about 1 GB of them after a lot of zooming.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    unsafe {
        libc::mallopt(libc::M_MMAP_THRESHOLD, 256 << 10);
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let bench = args.iter().any(|a| a == "--bench");
    let Some(path) = args.iter().find(|a| !a.starts_with("--")).cloned() else {
        eprintln!("usage: pdfern-app <file.pdf> [--bench]");
        std::process::exit(2);
    };
    let data = std::fs::read(&path).unwrap_or_else(|e| {
        eprintln!("Could not read {path}: {e}");
        std::process::exit(1);
    });
    let name = path.rsplit('/').next().unwrap_or_default().to_string();
    gpui_platform::application().run(move |cx: &mut App| open(data, name, bench, cx));
}

#[cfg(target_family = "wasm")]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn start() {
    gpui_platform::web_init();
    wasm_bindgen_futures::spawn_local(async {
        let window = web_sys::window().unwrap();
        let bench = window.location().href().is_ok_and(|h| h.contains("bench"));
        let data = fetch("file.pdf").await;
        // Browsers do not share their fonts, so one has to come with the page.
        let font = fetch("font.ttf").await;
        gpui_platform::application().run(move |cx: &mut App| {
            cx.text_system().add_fonts(vec![font.into()]).unwrap();
            open(data, "file.pdf".into(), bench, cx)
        });
    });
}

#[cfg(target_family = "wasm")]
async fn fetch(path: &str) -> Vec<u8> {
    use wasm_bindgen::JsCast;
    let window = web_sys::window().unwrap();
    let response = wasm_bindgen_futures::JsFuture::from(window.fetch_with_str(path)).await.unwrap();
    let response: web_sys::Response = response.unchecked_into();
    let buffer = wasm_bindgen_futures::JsFuture::from(response.array_buffer().unwrap()).await.unwrap();
    js_sys::Uint8Array::new(&buffer).to_vec()
}
