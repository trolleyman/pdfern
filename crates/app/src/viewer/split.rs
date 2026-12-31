//! Splitting a document into several files.
use super::beside::{labelled, read_number};
use super::images::{Exporting, Place, free_base};
use super::*;
use pdfrond::Target;
use std::ops::Range;
use std::path::Path;
use std::time::Duration;

/// The panel while it is open.
pub(super) struct Splitting {
    document: Arc<Document>,
    by: By,
    every: Entity<Field>,
    size: Entity<Field>,
    /// Where the outermost bookmarks lead, in the order of the pages.
    marks: Vec<(usize, String)>,
    /// The parts by size, once they are known, and the work for that.
    sized: Option<Vec<Range<usize>>>,
    _work: Option<Task<()>>,
    _subscriptions: [Subscription; 2],
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum By {
    Pages,
    Bookmarks,
    Size,
}

const ALL: [(By, &str); 3] = [(By::Pages, "Pages"), (By::Bookmarks, "Bookmarks"), (By::Size, "File size")];
/// How long to wait after a key before measuring files.
const REST: Duration = Duration::from_millis(400);

/// Every few pages.
fn every(count: usize, few: usize) -> Vec<Range<usize>> {
    (0..count).step_by(few.max(1)).map(|start| start..(start + few).min(count)).collect()
}

/// From each of these pages to the next. What comes before the first is a part as well.
fn at_marks(count: usize, marks: &[(usize, String)]) -> Vec<Range<usize>> {
    let mut starts: Vec<usize> = std::iter::once(0).chain(marks.iter().map(|m| m.0)).filter(|p| *p < count).collect();
    starts.dedup();
    let ends = starts.iter().copied().skip(1).chain([count]).collect::<Vec<_>>();
    starts.into_iter().zip(ends).map(|(a, b)| a..b).collect()
}

/// The most pages from `start` whose file is not larger than `most`, but at least one. `guess` is how many that may be.
fn fitting(start: usize, count: usize, guess: usize, fits: impl Fn(Range<usize>) -> bool) -> usize {
    let left = count - start;
    // The most that is known to fit, and the fewest that do not.
    let (mut good, mut bad) = (1, left + 1);
    let mut next = guess.clamp(1, left);
    while bad - good > 1 {
        if next <= good || next >= bad {
            next = good + (bad - good) / 2;
        }
        if fits(start..start + next) {
            good = next;
            next *= 2;
        } else {
            bad = next;
        }
    }
    good
}

/// The file with some of the pages.
fn part_of(document: &Document, pages: Range<usize>) -> Result<Vec<u8>, String> {
    let pages: Vec<usize> = pages.collect();
    // Attached files only go with the first part, as each would be as large otherwise.
    let is_first = pages.first() == Some(&0);
    let part = document.only_pages(&pages).map(|d| if is_first { d } else { d.without_listed_attachments() });
    part.map(|d| d.save_anew()).map_err(|e| e.0)
}

/// Without what file names can not have, and not too long.
fn cleaned(title: &str) -> String {
    let plain: String = title.chars().map(|c| if c.is_control() || r#"/\:*?"<>|"#.contains(c) { ' ' } else { c }).collect();
    let short: String = plain.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(60).collect();
    short.trim_end_matches(['.', ' ']).to_string()
}

/// The names of the files. The numbers have as many digits, so that they sort well.
fn names(base: &str, titles: &[Option<String>]) -> Vec<String> {
    let wide = titles.len().to_string().len();
    let name = |(i, title): (usize, &Option<String>)| match title.as_deref().map(cleaned).filter(|t| !t.is_empty()) {
        Some(title) => format!("{base} {:0wide$} - {title}.pdf", i + 1),
        None => format!("{base} {:0wide$}.pdf", i + 1),
    };
    titles.iter().enumerate().map(name).collect()
}

impl Splitting {
    fn parts(&self, cx: &App) -> Result<Vec<Range<usize>>, SharedString> {
        let count = self.document.page_count();
        match self.by {
            By::Pages => {
                let few = read_number(self.every.read(cx).text(), "pages", 1.0..=1e6).ok_or("Enter a number of pages")?;
                Ok(every(count, few.round() as usize))
            }
            By::Bookmarks if self.marks.is_empty() => Err("This document has no bookmarks".into()),
            By::Bookmarks => Ok(at_marks(count, &self.marks)),
            By::Size => {
                self.most(cx).ok_or("Enter a size from 0.1 MB")?;
                self.sized.clone().ok_or("Calculating...".into())
            }
        }
    }

    /// The largest size of a file in bytes.
    fn most(&self, cx: &App) -> Option<usize> {
        read_number(self.size.read(cx).text(), "MB", 0.1..=1e5).map(|mb| (mb as f64 * 1e6) as usize)
    }

    /// What to say about the files that it will make.
    fn summary(&self, cx: &App) -> Result<String, SharedString> {
        let parts = self.parts(cx)?;
        match parts.len() {
            1 => Err("This would make only 1 file".into()),
            count => Ok(format!("{count} files")),
        }
    }
}

impl Viewer {
    pub(super) fn open_splitting(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.exporting.is_some() {
            return self.say("Files are already being saved", cx);
        }
        if self.has_open_redactions(cx) {
            return;
        }
        self.finish_markup(cx);
        let Some(document) = (if self.beside.is_some() { self.base() } else { self.document.clone() }) else { return };
        if document.page_count() < 2 {
            return self.say("There is only 1 page, so it can't be split", cx);
        }
        self.picked.active = false;
        self.marking.choose(None);
        let mut marks: Vec<(usize, String)> = document
            .bookmarks()
            .into_iter()
            .filter(|b| b.depth == 0)
            .filter_map(|b| if let Some(Target::Page(page, _)) = b.target { Some((page, b.title)) } else { None })
            .collect();
        marks.sort_by_key(|m| m.0);
        marks.dedup_by_key(|m| m.0);
        let [every, size] = [("10", "1"), ("10", "10")].map(|(name, text)| {
            cx.new(|cx| {
                let mut field = Field::new(name, cx);
                field.set_text(text.to_string(), cx);
                field
            })
        });
        let subscriptions = [&every, &size].map(|f| {
            cx.subscribe_in(f, window, |this, _, event, window, cx| match event {
                FieldEvent::Changed => this.measure_parts(cx),
                FieldEvent::Enter { .. } => this.split_now(window, cx),
                FieldEvent::Escape => {
                    this.close_splitting(window, cx);
                }
                FieldEvent::Tab { .. } => {}
            })
        });
        every.update(cx, |f, cx| f.take_focus(window, cx));
        self.splitting = Some(Splitting { document, by: By::Pages, every, size, marks, sized: None, _work: None, _subscriptions: subscriptions });
        cx.notify();
    }

    /// Whether the panel was open.
    pub(super) fn close_splitting(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let was_open = self.splitting.take().is_some();
        if was_open {
            self.focus.focus(window, cx);
            cx.notify();
        }
        was_open
    }

    /// Finds out in the background which pages fit in files of the chosen size.
    fn measure_parts(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let Some(panel) = &mut self.splitting else { return };
        (panel.sized, panel._work) = (None, None);
        let Some(most) = panel.most(cx).filter(|_| panel.by == By::Size) else { return };
        let (document, count) = (panel.document.clone(), panel.document.page_count());
        let executor = cx.background_executor().clone();
        panel._work = Some(cx.spawn(async move |this, cx| {
            executor.timer(REST).await;
            let (mut parts, mut start, mut guess): (Vec<Range<usize>>, _, _) = (vec![], 0, 8);
            while start < count {
                let document = document.clone();
                let fits = move |pages: Range<usize>| part_of(&document, pages).is_ok_and(|data| data.len() <= most);
                guess = executor.spawn(async move { fitting(start, count, guess, fits) }).await;
                parts.push(start..start + guess);
                start += guess;
                if cfg!(target_family = "wasm") {
                    executor.timer(Duration::from_millis(20)).await;
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.splitting.iter_mut().for_each(|p| p.sized = Some(parts.clone()));
                cx.notify();
            });
        }));
    }

    /// Asks for a folder and saves the parts there. The open document stays as it is.
    pub(super) fn split_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = self.splitting.as_ref().filter(|p| p.summary(cx).is_ok()) else { return };
        let Ok(parts) = panel.parts(cx) else { return };
        let document = panel.document.clone();
        let title = |part: &Range<usize>| panel.marks.iter().find(|m| panel.by == By::Bookmarks && m.0 == part.start).map(|m| m.1.clone());
        let titles: Vec<Option<String>> = parts.iter().map(title).collect();
        self.close_splitting(window, cx);
        let base = Path::new(&*self.name).with_extension("").to_string_lossy().into_owned();
        let count = parts.len();
        let web = cfg!(target_family = "wasm");
        let place = if web { platform::choose_place(format!("{base}.zip"), None, cx) } else { platform::choose_folder(cx) };
        cx.spawn(async move |this, cx| {
            let path = match place.await {
                Ok(Some(path)) => path,
                Ok(None) => return,
                Err(e) => return drop(this.update(cx, |this, cx| this.say(e, cx))),
            };
            let shown = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned();
            let saved_at = path.clone();
            let executor = cx.background_executor().clone();
            let mut place = if web { Place::Zip(path, pdfrond::office::Zip::new(&comments::today().1)) } else { Place::Folder(path) };
            let mut files = names(&base, &titles);
            let mut kept = "";
            if let Place::Folder(folder) = &place {
                let (folder, was) = (folder.clone(), base.clone());
                let free = executor.spawn(async move { free_base(&was, |base| names(base, &titles), |name| folder.join(name).exists()) }).await;
                if free != base {
                    // The rest of the names stays.
                    files = files.iter().map(|f| format!("{free}{}", &f[base.len()..])).collect();
                    kept = ". Existing files were kept";
                }
            }
            let started = this.update(cx, |this, cx| {
                if this.exporting.is_some() {
                    this.say("Files are already being saved", cx);
                    return false;
                }
                this.message = None;
                this.exporting = Some(Exporting::new("Saving file", count));
                true
            });
            if !started.unwrap_or(false) {
                return;
            }
            let (mut done, mut problem) = (0, None);
            for (part, name) in parts.into_iter().zip(files) {
                match this.update(cx, |this, cx| this.export_goes_on(done, cx)) {
                    Ok(true) => {}
                    Ok(false) => break,
                    // The tab or the window was closed.
                    Err(_) => return,
                }
                if web {
                    executor.timer(Duration::from_millis(20)).await;
                }
                let document = document.clone();
                let work = executor.spawn(async move {
                    let made = part_of(&document, part).and_then(|data| place.put(&name, &data));
                    (place, made)
                });
                let made;
                (place, made) = work.await;
                if let Err(e) = made {
                    problem = Some(format!("Could not save file {}: {e}", done + 1));
                    break;
                }
                done += 1;
            }
            let is_zip = matches!(place, Place::Zip(..));
            if done == count {
                problem = place.finish().err();
            }
            let files = |n: usize| if n == 1 { "1 file".to_string() } else { format!("{n} files") };
            let message = match problem {
                None if done == count => format!("Saved {} to {shown}{kept}", files(done)),
                stopped => {
                    let stopped = stopped.unwrap_or("Cancelled".into());
                    if done == 0 || is_zip { stopped } else { format!("{stopped}. {} saved to {shown}", files(done)) }
                }
            };
            let _ = this.update(cx, |this, cx| {
                this.exporting = None;
                this.say_saved(message, (done > 0 && !is_zip).then_some(saved_at), cx);
            });
        })
        .detach();
    }

    pub(super) fn splitting_panel(&self, t: Theme, cx: &mut Context<Self>) -> Option<Div> {
        let panel = self.splitting.as_ref()?;
        let this = cx.weak_entity();
        let choose = move |by: By, window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                let Some(panel) = &mut this.splitting else { return };
                panel.by = by;
                match by {
                    By::Pages => panel.every.clone().update(cx, |f, cx| f.take_focus(window, cx)),
                    By::Size => panel.size.clone().update(cx, |f, cx| f.take_focus(window, cx)),
                    By::Bookmarks => this.focus.focus(window, cx),
                }
                this.measure_parts(cx);
            });
        };
        let summary = panel.summary(cx);
        let can = summary.is_ok();
        let number = |name: &'static str, field: &Entity<Field>, unit: &'static str| {
            labelled(name, t).h(px(30.0)).child(boxed(field, t).w(px(80.0))).child(div().text_color(t.faint).child(unit))
        };
        let buttons = div()
            .pt_1()
            .flex()
            .flex_wrap()
            .justify_end()
            .gap_2()
            .child(text_button("split-cancel", "Cancel", false, t).on_click(cx.listener(|this, _, window, cx| {
                this.close_splitting(window, cx);
            })))
            .child(
                text_button("split-save", "Split...", true, t)
                    .when(!can, |d| d.opacity(0.4))
                    .on_click(cx.listener(|this, _, window, cx| this.split_now(window, cx))),
            );
        let content = Self::panel(t)
            .w(px(420.0))
            .child(Self::panel_title("Split into files"))
            .child(labelled("Split by", t).child(div().id("split-by").flex_1().child(options(&ALL, panel.by, t, choose))))
            // All are as high, so that nothing moves when changing between them.
            .child(match panel.by {
                By::Pages => number("Every", &panel.every, "pages"),
                By::Bookmarks => labelled("At each", t).h(px(30.0)).child(div().text_color(t.faint).child("outermost bookmark")),
                By::Size => number("At most", &panel.size, "MB per file"),
            })
            .child(div().text_color(t.faint).child(summary.map_or_else(|e| e, |s| s.into())))
            .child(buttons);
        Some(Self::over_pages().child(content))
    }
}

#[cfg(test)]
mod tests {
    use super::{at_marks, every, fitting, names};

    #[test]
    fn parts_have_all_pages() {
        assert_eq!(every(7, 3), [0..3, 3..6, 6..7]);
        let mark = |p: usize| (p, String::new());
        assert_eq!(at_marks(9, &[mark(2), mark(5)]), [0..2, 2..5, 5..9]);
        assert_eq!(at_marks(9, &[mark(0), mark(5), mark(20)]), [0..5, 5..9]);
    }

    #[test]
    fn as_many_as_fit() {
        for (most, guess) in [(1, 1), (3, 8), (8, 8), (9, 2), (100, 5)] {
            assert_eq!(fitting(0, 20, guess, |r| r.len() <= most), most.min(20));
        }
        // One that is too large gets a file of its own.
        assert_eq!(fitting(4, 20, 8, |_| false), 1);
        assert_eq!(fitting(19, 20, 8, |_| true), 1);
    }

    #[test]
    fn names_can_be_saved() {
        let titles = [None, Some("1/2: What? ".to_string()), Some("...".into())];
        assert_eq!(names("A", &titles), ["A 1.pdf", "A 2 - 1 2 What.pdf", "A 3.pdf"]);
        assert_eq!(names("A", &vec![None; 10])[0], "A 01.pdf");
    }
}
