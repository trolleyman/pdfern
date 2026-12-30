//! The panel that saves a compressed copy of the file, and says first how small it gets.
use super::*;
use pdfrond_pdf::{Level, Shrinker};
use std::time::Duration;

/// The panel while it is open. Closing it stops the work.
pub(super) struct Compressing {
    document: Arc<Document>,
    /// The size as it would be saved now, once it is known.
    now: Option<usize>,
    /// From 0 to 1.
    progress: f32,
    /// What the smaller versions are made from, and their sizes by level, once all is done.
    done: Option<(Arc<Shrinker>, [usize; 3])>,
    chosen: Level,
    _work: Task<()>,
}

const LEVELS: [(Level, &str, &str); 3] = [
    (Level::Best, "Best quality", "Images up to 300 dpi, for printing"),
    (Level::Good, "Good for email", "Images up to 150 dpi, for screens"),
    (Level::Small, "Smallest", "Images up to 96 dpi, with visible loss"),
];

/// How long to work before showing how far it is.
const PART: Duration = Duration::from_millis(50);

/// A size as people read it.
pub(super) fn written(bytes: usize) -> String {
    match bytes {
        0..1000 => format!("{bytes} bytes"),
        1000..999_500 => format!("{} KB", (bytes + 500) / 1000),
        _ => format!("{:.1} MB", bytes as f64 / 1e6),
    }
}

impl Compressing {
    /// The size at a level, if it is known and smaller than now by at least one percent.
    fn size(&self, level: Level) -> Option<usize> {
        let (_, sizes) = self.done.as_ref()?;
        Some(sizes[level as usize]).filter(|s| self.now.is_some_and(|now| *s < now - now / 100))
    }
}

impl Viewer {
    pub(super) fn open_compressing(&mut self, cx: &mut Context<Self>) {
        if self.has_open_redactions(cx) {
            return;
        }
        self.finish_markup(cx);
        let Some(document) = self.document.clone() else { return };
        let executor = cx.background_executor().clone();
        let work = cx.spawn({
            let document = document.clone();
            async move |this, cx| {
                let set = |this: &WeakEntity<Self>, cx: &mut AsyncApp, change: &dyn Fn(&mut Compressing)| {
                    let _ = this.update(cx, |this, cx| {
                        this.compressing.as_mut().map(change);
                        cx.notify();
                    });
                };
                // On the web everything runs between frames, so it has to make room for them.
                let pause = || executor.timer(Duration::from_millis(if cfg!(target_family = "wasm") { 20 } else { 0 }));
                pause().await;
                let (now, mut work) = executor.spawn(async move { (document.save().len(), Shrinker::new(&document)) }).await;
                set(&this, cx, &|s| s.now = Some(now));
                loop {
                    let more;
                    (work, more) = executor
                        .spawn(async move {
                            let start = Instant::now();
                            let mut more = true;
                            while more && start.elapsed() < PART {
                                more = work.step();
                            }
                            (work, more)
                        })
                        .await;
                    let progress = work.progress();
                    set(&this, cx, &|s| s.progress = progress);
                    if !more {
                        break;
                    }
                    pause().await;
                }
                let work = Arc::new(work);
                let mut sizes = [0; 3];
                for level in Level::ALL {
                    let work = work.clone();
                    sizes[level as usize] = executor.spawn(async move { work.finish(level).len() }).await;
                    pause().await;
                }
                set(&this, cx, &|s| {
                    s.done = Some((work.clone(), sizes));
                    // A better one if that is as small, or any that helps if the chosen one does not.
                    let most = s.size(s.chosen).unwrap_or(usize::MAX);
                    s.chosen = Level::ALL.into_iter().find(|l| s.size(*l).is_some_and(|size| size <= most)).unwrap_or(s.chosen);
                });
            }
        });
        self.compressing = Some(Compressing { document, now: None, progress: 0.0, done: None, chosen: Level::Good, _work: work });
        cx.notify();
    }

    /// Whether the panel was open.
    pub(super) fn close_compressing(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let was_open = self.compressing.take().is_some();
        if was_open {
            self.focus.focus(window, cx);
            cx.notify();
        }
        was_open
    }

    /// Asks where to save the smaller copy. The open document and its file stay as they are.
    fn save_compressed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = self.compressing.as_ref().filter(|s| s.size(s.chosen).is_some()) else { return };
        let (Some((work, _)), Some(now)) = (&panel.done, panel.now) else { return };
        let (work, level, document) = (work.clone(), panel.chosen, panel.document.clone());
        self.close_compressing(window, cx);
        let made = cx.background_executor().spawn(async move {
            let data = work.finish(level);
            (data.len(), document.reopen(data))
        });
        let folder = self.path.as_deref().and_then(platform::folder);
        let name = std::path::Path::new(&*self.name).with_extension("").to_string_lossy().into_owned();
        let name = format!("{name} compressed.pdf");
        cx.spawn(async move |this, cx| {
            let (size, made) = made.await;
            let written_to = this.update(cx, |_, cx| match made {
                Ok(copy) => platform::save(name, folder, None, copy.into(), cx),
                Err(e) => Task::ready(Err(format!("Could not compress the file: {}", e.0).into())),
            });
            let Ok(written_to) = written_to else { return };
            let written_to = written_to.await;
            let _ = this.update(cx, |this, cx| match written_to {
                Ok(Some(place)) => {
                    this.say_saved(format!("Saved {}: compressed from {} to {}", place.name, written(now), written(size)), place.path, cx)
                }
                Ok(None) => {}
                Err(e) => this.say(e, cx),
            });
        })
        .detach();
    }

    pub(super) fn compressing_panel(&self, t: Theme, cx: &mut Context<Self>) -> Option<Div> {
        let panel = self.compressing.as_ref()?;
        let is_done = panel.done.is_some();
        let helps = Level::ALL.into_iter().any(|l| panel.size(l).is_some());
        let about = match panel.now {
            _ if is_done && !helps => "This file can't be compressed any further.".to_string(),
            Some(now) => format!("Current size: {}. Saved as a compressed copy.", written(now)),
            None => "Saved as a compressed copy.".into(),
        };
        let row = |(level, name, meaning): (Level, &'static str, &'static str)| {
            let size = panel.size(level);
            let chosen = panel.chosen == level && (helps || !is_done);
            let saved = size.zip(panel.now).map(|(size, now)| format!("{}% smaller", ((now - size) as f64 / now as f64 * 100.0).round().min(99.0)));
            let right = match size {
                Some(size) => written(size),
                None if is_done => "No reduction".into(),
                None => "...".into(),
            };
            div()
                .id(name)
                .px_3()
                .py(px(6.0))
                .flex()
                .items_center()
                .gap_3()
                .rounded(px(6.0))
                .border_1()
                .border_color(if chosen { t.accent } else { t.line })
                .bg(t.field)
                .map(|d| if is_done && size.is_none() { d.opacity(0.5) } else { d.hover(|s| s.bg(t.hover)) })
                .child(div().flex_1().min_w_0().child(name).child(div().text_color(t.faint).child(meaning)))
                .child(div().flex_none().text_right().child(right).child(div().h(px(20.0)).text_color(t.faint).children(saved)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(panel) = this.compressing.as_mut().filter(|s| s.done.is_none() || s.size(level).is_some()) {
                        panel.chosen = level;
                        cx.notify();
                    }
                }))
        };
        // It leaves its room when it is done, so that nothing moves.
        let bar = div().h(px(4.0)).w_full().rounded(px(2.0)).when(!is_done, |d| {
            d.bg(t.pressed).child(div().h_full().w(relative(panel.progress)).rounded(px(2.0)).bg(t.accent))
        });
        let can = panel.size(panel.chosen).is_some();
        let panel = Self::panel(t)
            .w(px(420.0))
            .child(Self::panel_title("Compress PDF"))
            .child(div().text_color(t.faint).child(about))
            .child(div().flex().flex_col().gap_2().children(LEVELS.map(row)))
            .child(bar)
            .when(!self.signed.is_empty(), |d| d.child("This file is signed. The signature will not be valid in the compressed copy."))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap_2()
                    .child(text_button("compress-cancel", if is_done && !helps { "Close" } else { "Cancel" }, false, t).on_click(cx.listener(
                        |this, _, window, cx| {
                            this.close_compressing(window, cx);
                        },
                    )))
                    .child(
                        text_button("compress-save", if cfg!(target_family = "wasm") { "Download" } else { "Save as..." }, true, t)
                            .when(!can, |d| d.opacity(0.4))
                            .on_click(cx.listener(|this, _, window, cx| this.save_compressed(window, cx))),
                    ),
            );
        Some(Self::over_pages().child(panel))
    }
}

#[cfg(test)]
mod tests {
    use super::written;

    #[test]
    fn sizes_are_short() {
        let all = [999, 1000, 1499, 999_499, 999_500, 12_340_000].map(written);
        assert_eq!(all, ["999 bytes", "1 KB", "1 KB", "999 KB", "1.0 MB", "12.3 MB"]);
    }
}
