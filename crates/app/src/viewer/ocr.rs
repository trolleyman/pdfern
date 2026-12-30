//! Recognising the text of scans, so that it can be selected and searched.
use super::*;
use crate::ocr;
use pdfrond_pdf::Word;
use std::time::Duration;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

#[derive(Default)]
pub(super) struct Progress {
    stop: AtomicBool,
    done: AtomicU32,
    /// 0 until it is known.
    pages: AtomicU32,
}

impl Viewer {
    pub(super) fn recognize(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_markup(cx);
        let Some(document) = self.document.clone().filter(|_| self.recognition.is_none()) else { return };
        let progress = Arc::new(Progress::default());
        self.recognition = Some(progress.clone());
        self.message = None;
        let file = self.versions.file();
        cx.spawn_in(window, {
            let progress = progress.clone();
            async move |this, cx| {
                let result = match ocr::Models::load().await {
                    Some(models) => {
                        let work = work(document.clone(), progress.clone(), models, cx.background_executor().clone());
                        cx.background_executor().spawn(work).await
                    }
                    None => Err("the recognition data could not be loaded. Check your connection and try again.".into()),
                };
                // Not in the middle of dragging something.
                while this.read_with(cx, |this, _| this.drag.is_some() || this.is_dragging_color()).unwrap_or(false) {
                    cx.background_executor().timer(Duration::from_millis(100)).await;
                }
                let _ = this.update_in(cx, |this, window, cx| {
                    // Not if it was stopped, or another file is open.
                    if !this.recognition.as_ref().is_some_and(|p| Arc::ptr_eq(p, &progress)) || !Arc::ptr_eq(&file, &this.versions.file()) {
                        return;
                    }
                    this.recognition = None;
                    match result {
                        Ok(found) => this.add_recognized(&document, found, window, cx),
                        Err(e) => this.say(format!("Could not recognise text: {e}"), cx),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
        // Shows how far it is.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(200)).await;
                let running = this.update(cx, |this, cx| {
                    cx.notify();
                    this.recognition.as_ref().is_some_and(|p| Arc::ptr_eq(p, &progress))
                });
                if !running.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    /// How many pages are scans, once that is known.
    pub(super) fn scan_count(&self) -> Option<usize> {
        let (counted, count) = self.scans.as_ref()?;
        self.document.as_ref().is_some_and(|d| Arc::ptr_eq(d, counted)).then_some(*count)
    }

    /// Counts the pages that are scans, for the menu and the panel about the document.
    pub(super) fn count_scans(&mut self, cx: &mut Context<Self>) {
        let Some(document) = self.document.clone() else { return };
        if self.scans.as_ref().is_some_and(|s| Arc::ptr_eq(&s.0, &document)) {
            return;
        }
        self.scans = None;
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let mut count = 0;
            // A few at a time, so that the web version, which has no other threads, does not stop.
            for start in (0..document.page_count()).step_by(8) {
                let pages = document.clone();
                let end = (start + 8).min(document.page_count());
                count += executor.spawn(async move { (start..end).filter(|p| pages.is_scan(*p)).count() }).await;
                let wanted = this.read_with(cx, |this, _| this.about.is_some() || this.menu.is_some()).unwrap_or(false);
                if !wanted {
                    return;
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.scans = Some((document, count));
                this.tell_scans(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn add_recognized(&mut self, from: &Document, found: Found, window: &mut Window, cx: &mut Context<Self>) {
        if found.scans == 0 {
            return self.say("No scanned pages found.", cx);
        }
        // Whoever is typing goes on typing.
        let typing = self.pause_typing(cx);
        let Some(document) = self.document.clone() else { return };
        // Pages may have moved or gone since.
        let came = document.pages_from(from);
        let mut new: Option<Document> = None;
        let mut pages = 0;
        for (was, words) in found.words.iter().filter(|(_, words)| !words.is_empty()) {
            let Some(page) = came.iter().position(|c| *c == Some(*was)) else { continue };
            let now = new.as_ref().unwrap_or(&document);
            if now.page_size(page) != from.page_size(*was) || now.page_turn(page) != from.page_turn(*was) {
                continue;
            }
            match now.add_words(page, words) {
                Ok(more) => (new, pages) = (Some(more), pages + 1),
                Err(e) => self.say(format!("Could not add text to page {}: {}", page + 1, e.0), cx),
            }
        }
        match new {
            Some(new) => {
                self.edit(new, "recognise text", cx);
                let pages = if pages == 1 { "1 page".to_string() } else { format!("{pages} pages") };
                self.say(format!("Text recognised on {pages}."), cx);
            }
            None => self.say("No text found.", cx),
        }
        self.resume_typing(typing, window, cx);
    }

    pub(super) fn stop_recognition(&mut self, cx: &mut Context<Self>) {
        if let Some(progress) = self.recognition.take() {
            progress.stop.store(true, Ordering::Relaxed);
        }
        cx.notify();
    }

    pub(super) fn draw_recognition(&self, t: Theme, cx: &mut Context<Self>) -> Option<Div> {
        let progress = self.recognition.as_ref()?;
        let (done, pages) = (progress.done.load(Ordering::Relaxed), progress.pages.load(Ordering::Relaxed));
        let text = if pages > 0 { format!("Recognising text, page {} of {pages}", (done + 1).min(pages)) } else { "Recognising text".into() };
        let cancel = text_button("stop-reading", "Cancel", false, t).on_click(cx.listener(|this, _, _, cx| this.stop_recognition(cx)));
        Some(self.progress_card(text, done as f32 / pages.max(1) as f32, cancel, 0.0, t, cx))
    }

    /// Something in the corner that says how far work in the background is, from 0 to 1. `above` is how much higher it goes.
    pub(super) fn progress_card(&self, text: String, part: f32, cancel: Stateful<Div>, above: f32, t: Theme, cx: &App) -> Div {
        let bar = div().h(px(4.0)).w_full().rounded(px(2.0)).bg(t.pressed).child(div().h_full().w(relative(part)).rounded(px(2.0)).bg(t.accent));
        let card = div()
            // As wide with every text, so that it does not jump.
            .w(px(360.0))
            .max_w_full()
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
            .child(div().flex_1().flex().flex_col().gap_1().child(text).child(bar))
            .child(cancel);
        let (up, widest) = self.corner_place(cx);
        let right = if self.is_small() { 8.0 } else { 20.0 };
        div().absolute().bottom(px(up + above)).right(px(right)).max_w(px(widest)).pl_2().child(card)
    }
}

struct Found {
    /// How many pages had no text.
    scans: usize,
    words: Vec<(usize, Vec<Word>)>,
}

async fn work(document: Arc<Document>, progress: Arc<Progress>, models: ocr::Models, executor: BackgroundExecutor) -> Result<Found, String> {
    let goes_on = || !progress.stop.load(Ordering::Relaxed);
    // On the web this runs between frames, so it has to make room for them.
    let pause = || executor.timer(Duration::from_millis(if cfg!(target_family = "wasm") { 20 } else { 0 }));
    let mut scans = vec![];
    for page in 0..document.page_count() {
        if !goes_on() {
            break;
        }
        if document.is_scan(page) {
            scans.push(page);
        }
        if page % 20 == 19 {
            pause().await;
        }
    }
    let mut found = Found { scans: scans.len(), words: vec![] };
    if scans.is_empty() {
        return Ok(found);
    }
    let reader = ocr::Reader::new(models)?;
    progress.pages.store(scans.len() as u32, Ordering::Relaxed);
    for page in scans {
        pause().await;
        if !goes_on() {
            break;
        }
        // One bad page does not spoil the others.
        if let Ok(lines) = reader.find(&document, page) {
            let mut words = vec![];
            let step = if cfg!(target_family = "wasm") { 1 } else { lines.count().max(1) };
            for start in (0..lines.count()).step_by(step) {
                pause().await;
                if !goes_on() {
                    return Ok(found);
                }
                words.extend(reader.read(&lines, start..(start + step).min(lines.count())).unwrap_or_default());
            }
            // Stamps and page numbers that are text already do not need it twice.
            let text = document.text(page).unwrap_or_default();
            words.retain(|w| {
                let (x, y) = ((w.rect[0] + w.rect[2]) / 2.0, (w.rect[1] + w.rect[3]) / 2.0);
                !text.iter().any(|c| x >= c.x && x <= c.x + c.width && y >= c.y && y <= c.y + c.height)
            });
            found.words.push((page, words));
        }
        progress.done.fetch_add(1, Ordering::Relaxed);
    }
    Ok(found)
}
