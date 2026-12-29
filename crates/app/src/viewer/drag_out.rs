//! Dragging the chosen pages out of the window, as a PDF of only those.
//!
//! In the sidebar they are dragged to another place, see `pages`. When the mouse leaves the window they go back to their places,
//! and the system drags a file instead. Other windows of ours take the pages from memory.
use super::*;
use crate::macos::drag::{self, Picture};

/// Pages that are being made into a file. That can take a while, so it is done once, and not while the window waits.
pub(super) struct Leaving {
    from: Arc<Document>,
    pages: Vec<usize>,
    /// Missing until it is done.
    made: Option<Made>,
    /// Gives up if this is dropped.
    _task: Task<()>,
}

struct Made {
    path: PathBuf,
    document: Arc<Document>,
    picture: Picture,
}

/// The pages dragged out last, for all windows.
struct Carried {
    path: PathBuf,
    document: Arc<Document>,
    /// The window they are from.
    from: EntityId,
}

impl Global for Carried {}

/// The largest that a page is at the mouse, in window pixels.
const LARGEST: (f32, f32) = (110.0, 140.0);

/// Pages by their numbers, such as "page 3" or "pages 1, 4-6". They have to be in order.
fn page_list(pages: &[usize]) -> String {
    let mut runs: Vec<(usize, usize)> = vec![];
    for page in pages.iter().map(|p| p + 1) {
        match runs.last_mut() {
            Some((_, last)) if *last + 1 == page => *last = page,
            _ => runs.push((page, page)),
        }
    }
    if pages.len() == 1 {
        return format!("page {}", pages[0] + 1);
    }
    if runs.len() > 5 {
        return format!("{} pages", pages.len());
    }
    let runs: Vec<String> = runs.iter().map(|(a, b)| if a == b { a.to_string() } else { format!("{a}-{b}") }).collect();
    format!("pages {}", runs.join(", "))
}

/// The name of the file for some pages of a document.
fn file_name(document: &str, pages: &[usize]) -> String {
    // The Finder shows a colon as a slash.
    let name = document.replace(['/', ':', '\0'], "-");
    let stem = std::path::Path::new(&name).file_stem().unwrap_or_default().to_string_lossy().into_owned();
    // Names can have 255 bytes.
    let end = (0..=stem.len().min(180)).rev().find(|i| stem.is_char_boundary(*i)).unwrap_or(0);
    // One that starts with a dot is hidden.
    let stem = stem[..end].trim().trim_start_matches('.');
    format!("{} - {}.pdf", if stem.is_empty() { "Document" } else { stem }, page_list(pages))
}

/// Writes the file and draws its first page.
fn make(from: &Document, pages: &[usize], name: &str) -> Result<Made, String> {
    drag::clear();
    let document = from.only_pages(pages).map_err(|e| e.0)?;
    // All of them are the document as it is, with its signatures.
    let data = if pages.len() == from.page_count() { document.save() } else { document.save_anew() };
    let first = *pages.first().ok_or("there are none")?;
    let (w, h) = from.page_size(first);
    let scale = (LARGEST.0 / w.max(1.0)).min(LARGEST.1 / h.max(1.0)) * 2.0;
    let drawn = from.render(first, scale).map_err(|e| e.0)?;
    let picture = Picture { width: drawn.width, height: drawn.height, rgba: drawn.rgba };
    let path = drag::write(name, &data).map_err(|e| e.to_string())?;
    Ok(Made { path, document: document.into(), picture })
}

impl Viewer {
    /// Whether pages are being dragged, and the mouse is outside of the window with them.
    fn has_left(&self, window: &Window) -> bool {
        let inside = Bounds::new(Point::default(), window.viewport_size()).contains(&self.mouse);
        matches!(self.drag, Some(Drag::Pages(..))) && self.picked.gap.is_some() && !inside
    }

    /// Lets the system go on with dragging pages once the mouse leaves the window.
    pub(super) fn drag_out(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.has_left(window) {
            return;
        }
        let Some(from) = self.document.clone() else { return };
        let pages = self.picked_pages();
        if self.leaving.as_ref().is_some_and(|l| Arc::ptr_eq(&l.from, &from) && l.pages == pages) {
            return self.hand_over(window, cx);
        }
        let name = file_name(&self.name, &pages);
        let making = cx.background_executor().spawn({
            let (from, pages) = (from.clone(), pages.clone());
            async move { make(&from, &pages, &name) }
        });
        let task = cx.spawn_in(window, async move |this, cx| {
            let made = making.await;
            let _ = this.update_in(cx, |this, window, cx| match made {
                Ok(made) => {
                    if let Some(leaving) = &mut this.leaving {
                        leaving.made = Some(made);
                    }
                    // It may have been let go, or be back in the window.
                    if this.has_left(window) {
                        this.hand_over(window, cx);
                    }
                }
                Err(e) => {
                    this.put_pages_back(cx);
                    this.say(format!("Could not drag the pages out: {e}"), cx);
                }
            });
        });
        self.leaving = Some(Leaving { from, pages, made: None, _task: task });
    }

    /// Puts the pages back in the list, and gives their file to the system, if it is ready.
    fn hand_over(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Leaving { pages, made: Some(made), .. }) = self.leaving.take_if(|l| l.made.is_some()) else { return };
        self.put_pages_back(cx);
        let Some(view) = drag::view(window) else { return };
        cx.set_global(Carried { path: made.path.clone(), document: made.document, from: cx.entity_id() });
        // The system sends events at once, which GPUI can not take while it deals with this one.
        cx.foreground_executor().spawn(async move { drag::start(&view, &made.path, &made.picture, pages.len()) }).detach();
    }

    /// Lets nothing happen to pages that are dragged back into the window they are from.
    pub(super) fn ignore_own(&mut self, cx: &Context<Self>) {
        let own = |path: &PathBuf| cx.try_global::<Carried>().is_some_and(|c| c.from == cx.entity_id() && c.path == *path);
        if self.dropping.as_ref().is_some_and(own) {
            self.dropping = None;
            self.picked.gap = None;
        }
    }

    /// Takes pages of another window: into the document if they were dropped in the sidebar, or else as a new one. Whether it was such.
    pub(super) fn drop_carried(&mut self, path: &std::path::Path, gap: Option<usize>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(document) = cx.try_global::<Carried>().filter(|c| c.path == path).map(|c| c.document.clone()) else { return false };
        if let Some(at) = gap.filter(|_| self.document.is_some()) {
            self.place_pages(&document, at, cx);
            return true;
        }
        let all: Vec<usize> = (0..document.page_count()).collect();
        let Ok(document) = document.only_pages(&all) else { return false };
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        // Like a new document, it is in no file yet that stays.
        let file = Chosen { name, path: None, data: vec![], stamp: None };
        let (bookmarks, signed) = (document.bookmarks(), certificate::describe(&document));
        let opened = edit::Opened { file, document, bookmarks, picture: true, signed };
        self.unless_modified(edit::After::Show(Box::new(opened)), window, cx);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{file_name, make, page_list};
    use pdfrond_pdf::Document;

    #[test]
    fn lists_of_pages() {
        assert_eq!(page_list(&[2]), "page 3");
        assert_eq!(page_list(&[1, 2, 3, 4]), "pages 2-5");
        assert_eq!(page_list(&[0, 3, 4, 8]), "pages 1, 4-5, 9");
        assert_eq!(page_list(&[0, 2, 4, 6, 8, 10]), "6 pages");
    }

    #[test]
    fn names_of_files() {
        assert_eq!(file_name("Bird.pdf", &[2]), "Bird - page 3.pdf");
        assert_eq!(file_name("Version 1.2.docx", &[1, 2, 3, 4]), "Version 1.2 - pages 2-5.pdf");
        assert_eq!(file_name("a/b:c.pdf", &[0]), "a-b-c - page 1.pdf");
        assert_eq!(file_name("", &[0]), "Document - page 1.pdf");
        let long = file_name(&"\u{e9}".repeat(200), &[0]);
        assert!(long.len() < 255 && long.ends_with("\u{e9} - page 1.pdf"));
    }

    #[test]
    fn makes_a_file_of_the_pages() {
        let sheet = |h: f32| Document::blank(100.0, h).unwrap();
        let three = sheet(110.0).insert_pages(&sheet(120.0), 1).unwrap().insert_pages(&sheet(130.0), 2).unwrap();
        let made = make(&three, &[1, 2], "Birds - pages 2-3.pdf").unwrap();
        let written = Document::open(std::fs::read(&made.path).unwrap()).unwrap();
        std::fs::remove_dir_all(made.path.parent().unwrap()).unwrap();
        let heights = |d: &Document| (0..d.page_count()).map(|p| d.page_size(p).1).collect::<Vec<_>>();
        assert_eq!((heights(&written), heights(&made.document)), (vec![120.0, 130.0], vec![120.0, 130.0]));
        assert_eq!(made.picture.rgba.len(), (made.picture.width * made.picture.height * 4) as usize);
        assert!(made.picture.width <= 220 && made.picture.height <= 280);
    }
}
