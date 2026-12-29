//! Keeping copies of changes that are not saved, and offering those that a crash left behind.
use super::*;
use crate::recovery::{About, Left, Slot, ago};
use std::time::Duration;

/// How soon after a change there is a copy. Large documents, which take long to write, wait longer.
const SOON: Duration = Duration::from_secs(3);
const LATEST: Duration = Duration::from_secs(300);

#[derive(Default)]
pub(super) struct Keeper {
    slot: Slot,
    /// The version of which there is a copy.
    kept: Option<Arc<Document>>,
    task: Option<Task<()>>,
    /// How long writing the last copy took.
    took: Duration,
    /// The one being opened again, and the one that is open until it has a copy of its own.
    opening: Option<Left>,
    opened: Option<Left>,
    /// What a crash left behind, to ask about.
    pub(super) found: Vec<Left>,
}

impl Keeper {
    pub(super) fn new() -> Self {
        Keeper { found: crate::recovery::take_found(), ..Default::default() }
    }

    /// The changes are saved, or given up.
    pub(super) fn forget(&mut self) {
        if self.kept.take().is_some() || self.task.take().is_some() {
            self.slot.forget();
        }
        if let Some(left) = self.opened.take() {
            left.remove();
        }
    }
}

impl Viewer {
    /// Makes a copy a little later if something changed. Called for each frame, and mostly does nothing.
    pub(super) fn keep_copy(&mut self, cx: &mut Context<Self>) {
        if !self.is_modified(cx) {
            return self.keeper.forget();
        }
        let is_kept = |this: &Self| this.keeper.kept.as_ref().zip(this.typed_version()).is_some_and(|(a, b)| Arc::ptr_eq(a, &b));
        if self.keeper.task.is_some() || self.document.is_none() || is_kept(self) {
            return;
        }
        let wait = (self.keeper.took * 20).clamp(SOON, LATEST);
        self.keeper.task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let start = this.update(cx, |this, _| {
                let document = this.typed_version()?;
                let slot = this.keeper.slot.clone();
                Some((document, slot.turn(), slot, this.about_file()))
            });
            let Ok(Some((document, turn, slot, about))) = start else { return };
            let copied = document.clone();
            let written = cx.background_executor().spawn(async move {
                let start = Instant::now();
                (slot.keep(turn, &about, &copied.save()), start.elapsed())
            });
            let (written, took) = written.await;
            let _ = this.update(cx, |this, cx| {
                match written {
                    Ok(()) => {
                        if let Some(left) = this.keeper.opened.take() {
                            left.remove();
                        }
                    }
                    // A full disk, for one. The next change tries again.
                    Err(e) => log::warn!("no copy of unsaved changes: {e}"),
                }
                this.keeper.took = took;
                this.keeper.kept = Some(document);
                this.keeper.task = None;
                // There may have been more changes meanwhile.
                cx.notify();
            });
        }));
    }

    fn about_file(&self) -> About {
        let name = if self.versions.picture.is_some() {
            // The copy is a PDF by now.
            std::path::Path::new(&*self.name).with_extension("pdf").to_string_lossy().into_owned()
        } else {
            self.name.to_string()
        };
        About { name, path: self.path.clone(), stamp: self.versions.stamp().and_then(platform::Stamp::parts) }
    }

    /// Opens a copy as the document it is of, with its changes still to be saved.
    pub fn recover(&mut self, left: Left, window: &mut Window, cx: &mut Context<Self>) {
        let data = match std::fs::read(&left.copy) {
            Ok(data) => data,
            Err(e) => return self.say(format!("Could not open the copy of {}: {e}", left.about.name), cx),
        };
        let About { name, path, stamp } = left.about.clone();
        self.keeper.opening = Some(left);
        self.load(Chosen { name, path, data, stamp: stamp.map(platform::Stamp::new) }, window, cx);
    }

    /// Whether the document that was just opened is such a copy.
    pub(super) fn was_recovered(&mut self) -> bool {
        self.keeper.forget();
        let ours = |l: &Left| l.about.name == *self.name && l.about.path == self.path;
        self.keeper.opened = self.keeper.opening.take().filter(ours);
        self.keeper.opened.is_some()
    }

    pub(super) fn open_found(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut found = std::mem::take(&mut self.keeper.found).into_iter();
        if self.document.is_none()
            && let Some(first) = found.next()
        {
            self.recover(first, window, cx);
        }
        for left in found {
            cx.defer(move |cx| crate::open_recovered(left, cx));
        }
        cx.notify();
    }

    pub(super) fn found_panel(&self, t: Theme, cx: &mut Context<Self>) -> Option<Div> {
        let found = &self.keeper.found;
        if found.is_empty() {
            return None;
        }
        let row = |left: &Left| {
            let name = div().flex_1().min_w_0().truncate().child(left.about.name.clone());
            div().flex().gap_3().child(name).child(div().flex_none().text_color(t.faint).child(ago(left.when)))
        };
        let text = if found.len() == 1 { "This file had changes that were not saved:" } else { "These files had changes that were not saved:" };
        let discard = text_button("discard-found", "Discard", false, t).on_click(cx.listener(|this, _, _, cx| {
            std::mem::take(&mut this.keeper.found).iter().for_each(Left::remove);
            cx.notify();
        }));
        let later = text_button("later", "Not now", false, t).on_click(cx.listener(|this, _, _, cx| {
            this.keeper.found.clear();
            cx.notify();
        }));
        let open = text_button("open-found", "Open", true, t).on_click(cx.listener(|this, _, window, cx| this.open_found(window, cx)));
        let panel = Self::panel(t)
            .child(Self::panel_title("PDFrond did not close properly"))
            .child(div().text_color(t.faint).child(text))
            .child(div().id("found").max_h(px(220.0)).overflow_y_scroll().flex().flex_col().gap_2().children(found.iter().map(row)))
            .child(div().pt_1().flex().gap_2().child(discard).child(div().flex_1()).child(later).child(open));
        Some(Self::over_pages().child(panel))
    }
}
