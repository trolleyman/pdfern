//! Recognising the text of scans, so that it can be selected and searched.
use super::*;
use crate::ocr;
use pdfern_pdf::Word;
use std::time::Duration;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// Recognising text, from the first question to the last page.
pub(super) enum Recognition {
    /// Whether the models may be downloaded.
    Asking,
    Running(Arc<Progress>),
}

#[derive(Default)]
pub(super) struct Progress {
    stop: AtomicBool,
    /// The part of the download that is done, in thousandths.
    loaded: AtomicU32,
    /// Pages, once the download is over.
    done: AtomicU32,
    pages: AtomicU32,
}

impl Viewer {
    pub(super) fn recognize(&mut self, cx: &mut Context<Self>) {
        if self.document.is_none() || matches!(self.recognition, Some(Recognition::Running(_))) {
            return;
        }
        self.finish_markup(cx);
        if ocr::is_ready() { self.start_recognition(cx) } else { self.recognition = Some(Recognition::Asking) }
        cx.notify();
    }

    fn start_recognition(&mut self, cx: &mut Context<Self>) {
        let Some(document) = self.document.clone() else { return };
        let progress = Arc::new(Progress::default());
        self.recognition = Some(Recognition::Running(progress.clone()));
        self.message = None;
        let (file, shown) = (self.versions.file(), document.clone());
        let (seen, watched) = (progress.clone(), progress.clone());
        // A thread of its own, as it takes long.
        let (send, receive) = futures_channel::oneshot::channel();
        std::thread::spawn(move || drop(send.send(work(&document, &progress))));
        cx.spawn(async move |this, cx| {
            let result = receive.await.unwrap_or_else(|_| Err("it stopped unexpectedly".into()));
            let _ = this.update(cx, |this, cx| {
                if !matches!(&this.recognition, Some(Recognition::Running(p)) if Arc::ptr_eq(p, &seen)) {
                    return;
                }
                this.recognition = None;
                cx.notify();
                if seen.stop.load(Ordering::Relaxed) || !Arc::ptr_eq(&file, &this.versions.file()) {
                    return;
                }
                match result {
                    Ok(found) => this.add_recognized(&shown, found, cx),
                    Err(e) => this.say(format!("Could not recognise the text: {e}."), cx),
                }
            });
        })
        .detach();
        // Shows how far it is.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(200)).await;
                let running = this.update(cx, |this, cx| {
                    cx.notify();
                    matches!(&this.recognition, Some(Recognition::Running(p)) if Arc::ptr_eq(p, &watched))
                });
                if !running.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
    }

    fn add_recognized(&mut self, from: &Document, found: Found, cx: &mut Context<Self>) {
        if found.scans == 0 {
            return self.say("Every page already has text that can be selected.", cx);
        }
        self.finish_markup(cx);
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
                Err(e) => self.say(format!("Could not add the text of page {}: {}", page + 1, e.0), cx),
            }
        }
        match new {
            Some(new) => {
                self.edit(new, cx);
                let pages = if pages == 1 { "1 page".to_string() } else { format!("{pages} pages") };
                self.say(format!("The text of {pages} can be selected and searched now."), cx);
            }
            None => self.say("No text was found.", cx),
        }
    }

    pub(super) fn stop_recognition(&mut self, cx: &mut Context<Self>) {
        if let Some(Recognition::Running(progress)) = self.recognition.take() {
            progress.stop.store(true, Ordering::Relaxed);
        }
        cx.notify();
    }

    pub(super) fn is_asking_to_download(&self) -> bool {
        matches!(self.recognition, Some(Recognition::Asking))
    }

    pub(super) fn draw_recognition(&self, t: Theme, cx: &mut Context<Self>) -> Option<Div> {
        let cancel = text_button("stop-reading", "Cancel", false, t).on_click(cx.listener(|this, _, _, cx| this.stop_recognition(cx)));
        match self.recognition.as_ref()? {
            Recognition::Asking => {
                let panel = Self::panel(t)
                    .child(Self::panel_title("Recognise text"))
                    .child(div().text_color(t.faint).child(
                        "The text of scanned pages can be made selectable and searchable. This needs a download of 12 MB, only once, from the ocrs project. Your documents stay on this computer.",
                    ))
                    .child(div().text_color(t.faint).child("It knows the letters of English. Accents and other scripts come out wrong."))
                    .child(div().pt_1().flex().justify_end().gap_2().child(cancel).child(
                        text_button("download", "Download", true, t).on_click(cx.listener(|this, _, _, cx| {
                            this.start_recognition(cx);
                            cx.notify();
                        })),
                    ));
                Some(Self::over_pages().child(panel))
            }
            Recognition::Running(progress) => {
                let get = |v: &AtomicU32| v.load(Ordering::Relaxed);
                let (done, pages) = (get(&progress.done), get(&progress.pages));
                let (text, part) = if pages > 0 {
                    (format!("Recognising text, page {} of {pages}", (done + 1).min(pages)), done as f32 / pages as f32)
                } else if get(&progress.loaded) > 0 {
                    ("Downloading".to_string(), get(&progress.loaded) as f32 / 1000.0)
                } else {
                    ("Starting".to_string(), 0.0)
                };
                let bar = div().h(px(4.0)).w_full().rounded(px(2.0)).bg(t.pressed).child(div().h_full().w(relative(part)).rounded(px(2.0)).bg(t.accent));
                let card = div()
                    // As wide with every text, so that it does not jump.
                    .w(px(360.0))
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
                let bottom = px(if self.markup.open { 76.0 } else { 20.0 });
                Some(div().absolute().bottom(bottom).w_full().flex().justify_center().child(card))
            }
        }
    }
}

struct Found {
    /// How many pages had no text.
    scans: usize,
    words: Vec<(usize, Vec<Word>)>,
}

fn work(document: &Document, progress: &Progress) -> Result<Found, String> {
    let goes_on = || !progress.stop.load(Ordering::Relaxed);
    if !ocr::is_ready() {
        ocr::download(|part| {
            progress.loaded.store((part * 1000.0) as u32, Ordering::Relaxed);
            goes_on()
        })?;
    }
    let mut found = Found { scans: 0, words: vec![] };
    if !goes_on() {
        return Ok(found);
    }
    // A stamp or page number that was added to a scan is not the text of the page.
    let is_scan = |page: &usize| {
        let letters = document.text(*page).map_or(0, |t| t.iter().filter(|c| !c.text.trim().is_empty()).count());
        letters < 20 && goes_on()
    };
    let scans: Vec<usize> = (0..document.page_count()).filter(is_scan).collect();
    found.scans = scans.len();
    if scans.is_empty() {
        return Ok(found);
    }
    let reader = ocr::Reader::new()?;
    progress.pages.store(scans.len() as u32, Ordering::Relaxed);
    for page in scans {
        if !goes_on() {
            break;
        }
        // One bad page does not spoil the others.
        if let Ok(words) = reader.read(document, page) {
            found.words.push((page, words));
        }
        progress.done.fetch_add(1, Ordering::Relaxed);
    }
    Ok(found)
}
