//! The renderers behind one interface, and the code that runs inside child processes.
//!
//! A child reports on stdout, one record per line, each starting with `@` so that anything a
//! library prints is ignored:
//!   @open <ms> | @pages <n> | @page <index> <ms> <width> <height> | @warn <text>
//!   @error <text> | @rss <kB> | @done

use crate::image::Image;
use crate::{Result, parse};
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings};
use pdfrond_pdf::Document;
use std::path::Path;
use std::time::Instant;

pub const RENDER: &str = "__render";
pub const PERF: &str = "__perf";

#[derive(Clone, Copy, PartialEq)]
pub enum Engine {
    Ours,
    Hayro,
}

impl Engine {
    pub fn name(self) -> &'static str {
        match self {
            Engine::Ours => "ours",
            Engine::Hayro => "hayro",
        }
    }

    pub fn parse(name: &str) -> Result<Engine> {
        match name {
            "ours" => Ok(Engine::Ours),
            "hayro" => Ok(Engine::Hayro),
            _ => Err(format!("unknown engine: {name}")),
        }
    }
}

struct Page {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
    warnings: Vec<String>,
}

type RenderFn<'a> = &'a mut dyn FnMut(usize, f32) -> Result<Page>;

/// Open `data` and call `body` with the open time in ms, the page count and a page renderer.
fn with_document(
    engine: Engine,
    data: Vec<u8>,
    body: impl FnOnce(f64, usize, RenderFn) -> Result<()>,
) -> Result<()> {
    let start = Instant::now();
    match engine {
        Engine::Ours => {
            let doc = Document::open(data).map_err(|e| e.0)?;
            let count = doc.page_count();
            body(ms_since(start), count, &mut |index, scale| {
                let page = doc.render(index, scale).map_err(|e| e.0)?;
                Ok(Page {
                    width: page.width,
                    height: page.height,
                    rgba: page.rgba,
                    warnings: page.warnings,
                })
            })
        }
        Engine::Hayro => {
            let pdf = Pdf::new(data).map_err(|e| format!("{e:?}"))?;
            let count = pdf.pages().len();
            let open_ms = ms_since(start);
            let cache = RenderCache::new();
            let interpreter = InterpreterSettings::default();
            let settings = RenderSettings::default();
            body(open_ms, count, &mut |index, scale| {
                let page = pdf.pages().get(index).ok_or("no such page")?;
                let pixmap = hayro::render(
                    page,
                    &cache,
                    &interpreter,
                    &settings,
                    &PixmapSettings { x_scale: scale, y_scale: scale, bg_color: WHITE },
                );
                Ok(Page {
                    width: pixmap.width().into(),
                    height: pixmap.height().into(),
                    rgba: pixmap.data_as_u8_slice().to_vec(),
                    warnings: vec![],
                })
            })
        }
    }
}

/// `<engine> <file> <first page index> <page limit> <scale> <out.ppm>`: render pages and save the
/// first of them.
pub fn render_child(args: &[&str]) -> Result<()> {
    let [engine, file, first, limit, scale, out] = args else {
        return Err("bad child arguments".into());
    };
    let first: usize = parse(first, "page")?;
    let limit: usize = parse(limit, "limit")?;
    let scale: f32 = parse(scale, "scale")?;
    let data = read(file)?;
    let result = with_document(Engine::parse(engine)?, data, |open_ms, count, render| {
        println!("@open {open_ms}");
        println!("@pages {count}");
        if first >= count {
            return Err(format!("page {} of {count} does not exist", first + 1));
        }
        for index in first..count.min(first + limit) {
            let start = Instant::now();
            // Keep going after a bad page: later pages may still panic.
            let page = match render(index, scale) {
                Ok(page) => page,
                Err(e) => {
                    report_error(&format!("page {}: {e}", index + 1));
                    continue;
                }
            };
            println!("@page {index} {} {} {}", ms_since(start), page.width, page.height);
            for warning in &page.warnings {
                println!("@warn {}", one_line(warning));
            }
            if page.rgba.len() != page.width as usize * page.height as usize * 4 {
                report_error(&format!("page {}: wrong buffer size", index + 1));
                continue;
            }
            if page.rgba.chunks_exact(4).any(|p| p[3] != 255) {
                println!("@warn [harness] output is not opaque");
            }
            if index == first {
                Image::from_rgba(page.width, page.height, &page.rgba).write_ppm(Path::new(out))?;
            }
        }
        Ok(())
    });
    if let Err(e) = result {
        report_error(&e);
    }
    println!("@done");
    Ok(())
}

/// `<engine> <file> <scale> <max pages>`: time a sample of evenly spaced pages.
pub fn perf_child(args: &[&str]) -> Result<()> {
    let [engine, file, scale, max] = args else {
        return Err("bad child arguments".into());
    };
    let scale: f32 = parse(scale, "scale")?;
    let max: usize = parse(max, "max pages")?;
    let data = read(file)?;
    with_document(Engine::parse(engine)?, data, |open_ms, count, render| {
        println!("@open {open_ms}");
        println!("@pages {count}");
        let samples = count.min(max);
        for sample in 0..samples {
            let index = if samples < 2 { 0 } else { sample * (count - 1) / (samples - 1) };
            let start = Instant::now();
            match std::hint::black_box(render(index, scale)) {
                Ok(page) => {
                    println!("@page {index} {} {} {}", ms_since(start), page.width, page.height);
                }
                Err(e) => report_error(&format!("page {}: {e}", index + 1)),
            }
        }
        Ok(())
    })?;
    println!("@rss {}", peak_rss_kb().ok_or("no VmHWM in /proc/self/status")?);
    println!("@done");
    Ok(())
}

fn report_error(message: &str) {
    println!("@error {}", one_line(message));
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(200).collect()
}

fn read(file: &str) -> Result<Vec<u8>> {
    std::fs::read(file).map_err(|e| format!("{file}: {e}"))
}

fn ms_since(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.0
}

fn peak_rss_kb() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find_map(|line| line.strip_prefix("VmHWM:"))?;
    line.trim().trim_end_matches("kB").trim().parse().ok()
}
