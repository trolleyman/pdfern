//! `--bench`: scrolls and zooms for 20 seconds and prints how long the frames took.
use crate::viewer::Viewer;
use gpui::{Context, Window};

#[cfg(not(target_family = "wasm"))]
use std::time::Instant;
#[cfg(target_family = "wasm")]
use web_time::Instant;

const PHASES: [(&str, f32); 5] =
    [("scroll 2,000 px/s", 2000.0), ("scroll 10,000 px/s", 10_000.0), ("scroll 50,000 px/s", 50_000.0), ("zoom to 300%", 0.0), ("scroll zoomed in", 3000.0)];

pub struct Bench {
    phase: usize,
    started: Instant,
    last: Instant,
    frames: Vec<f32>,
    soft: usize,
    report: String,
}

impl Bench {
    pub fn new() -> Bench {
        let now = Instant::now();
        Bench { phase: 0, started: now, last: now, frames: vec![], soft: 0, report: String::new() }
    }

    /// Asks for the next step, if a benchmark is running.
    pub fn tick(viewer: &Viewer, window: &mut Window, cx: &mut Context<Viewer>) {
        if viewer.bench.is_some() {
            let sharp = viewer.all_sharp();
            cx.on_next_frame(window, move |viewer, _, cx| Self::step(viewer, sharp, cx));
        }
    }

    fn step(viewer: &mut Viewer, sharp: bool, cx: &mut Context<Viewer>) {
        let Some(mut bench) = viewer.bench.take() else { return };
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
                viewer.scroll_by(0.0, speed * frame);
            } else {
                viewer.zoom_to((viewer.zoom * (1.0 + frame)).min(4.0), 400.0);
            }
        }
        if elapsed > 4.0 {
            let f = &mut bench.frames;
            f.sort_by(f32::total_cmp);
            let at = |q: f32| f[((f.len() - 1) as f32 * q) as usize];
            bench.report += &format!(
                "{:<20} median {:5.1}  p95 {:5.1}  max {:5.1}  frames {:4}  soft {:4}  memory {} MB, cache {} MB\n",
                PHASES[bench.phase].0, at(0.5), at(0.95), at(1.0), f.len(), bench.soft,
                memory(), viewer.cached() >> 20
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
        viewer.bench = Some(bench);
        cx.notify();
    }
}

/// Resident memory in MB, or 0 where that is not known.
fn memory() -> usize {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let line = status.lines().find_map(|l| l.strip_prefix("VmRSS:"));
    line.and_then(|l| l.split_whitespace().next()?.parse::<usize>().ok()).unwrap_or(0) >> 10
}
