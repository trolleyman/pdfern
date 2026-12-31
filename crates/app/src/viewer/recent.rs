//! The files that were opened last, on the empty window and in the menus.
use super::*;

/// How many are kept.
const MOST: usize = 8;

/// Opens a file from the menu for these.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = pdfrond, no_json)]
pub struct OpenRecent(pub PathBuf);

/// With the newest first, and each only once.
fn with(all: &[PathBuf], new: PathBuf) -> Vec<PathBuf> {
    let old = all.iter().filter(|p| **p != new).cloned();
    std::iter::once(new.clone()).chain(old).take(MOST).collect()
}

/// The name of a file, and the folder it is in, short enough to read.
pub fn in_words(path: &std::path::Path) -> (String, String) {
    let text = |p: Option<&std::ffi::OsStr>| p.unwrap_or_default().to_string_lossy().into_owned();
    (text(path.file_name()), text(path.parent().and_then(|p| p.file_name())))
}

/// Both side by side, for a row in a list.
pub(super) fn name_and_folder(path: &std::path::Path, t: Theme) -> [Div; 2] {
    let (name, folder) = in_words(path);
    [div().flex_1().min_w_0().truncate().child(name), div().flex_none().max_w(px(120.0)).truncate().text_color(t.faint).child(folder)]
}

impl Viewer {
    pub(super) fn remember_file(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.path.clone().filter(|p| p.is_absolute()) else { return };
        #[cfg(target_os = "macos")]
        if crate::macos::drag::is_ours(&path) {
            return;
        }
        if Settings::of(cx).recent.first() != Some(&path) {
            Self::change_recent(|all| *all = with(all, path), cx);
        }
    }

    fn change_recent(f: impl FnOnce(&mut Vec<PathBuf>), cx: &mut Context<Self>) {
        // Not worth a message if it can not be stored.
        let _ = Settings::change(cx, |s| f(&mut s.recent));
        #[cfg(target_os = "macos")]
        {
            let settings = Settings::of(cx);
            let menus = menu::menu_bar(settings.columns, &settings.recent);
            cx.set_menus(menus);
        }
    }

    /// Files have no path on the web, so there are none to open again.
    #[cfg(target_family = "wasm")]
    pub(super) fn open_recent(&mut self, _: PathBuf, _: &mut Window, _: &mut Context<Self>) {}

    #[cfg(not(target_family = "wasm"))]
    pub(super) fn open_recent(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let from = path.clone();
        let read = cx.background_executor().spawn(async move { platform::read(&from) });
        cx.spawn_in(window, async move |this, cx| {
            let read = read.await;
            let _ = this.update_in(cx, |this, window, cx| match read {
                Ok(file) => this.load(file, window, cx),
                Err(e) => {
                    // It may be on a disk that is not there now. If its folder is there, it is gone.
                    if path.parent().is_some_and(|p| p.is_dir()) && !path.exists() {
                        Self::change_recent(|all| all.retain(|p| *p != path), cx);
                    }
                    this.say(e, cx);
                }
            });
        })
        .detach();
    }

    /// The list on the empty window.
    pub(super) fn draw_recent(&self, t: Theme, cx: &mut Context<Self>) -> Option<Div> {
        let recent = Settings::of(cx).recent.clone();
        if recent.is_empty() {
            return None;
        }
        let row = |(i, path): (usize, PathBuf)| {
            div()
                .id(("recent", i))
                .px_3()
                .py(px(5.0))
                .rounded(px(6.0))
                .flex()
                .items_center()
                .gap_3()
                .hover(|s| s.bg(t.hover))
                .tooltip(crate::style::tip(path.to_string_lossy().into_owned()))
                .children(name_and_folder(&path, t))
                .on_click(cx.listener(move |this, _, window, cx| this.open_recent(path.clone(), window, cx)))
        };
        let clear = div()
            .id("clear-recent")
            .px_2()
            .py(px(2.0))
            .rounded(px(5.0))
            .text_color(t.faint)
            .hover(|s| s.bg(t.hover))
            .child("Clear")
            .on_click(cx.listener(|_, _, _, cx| Self::change_recent(Vec::clear, cx)));
        let title = div().pl_3().pr_1().pb_1().flex().items_center().justify_between().child(div().text_color(t.faint).child("Recent")).child(clear);
        let rows: Vec<_> = recent.into_iter().enumerate().map(row).collect();
        Some(div().pt_6().px_4().w(px(420.0)).max_w_full().flex().flex_col().child(title).children(rows))
    }
}

#[cfg(test)]
mod tests {
    use super::{MOST, in_words, with};
    use std::path::{Path, PathBuf};

    #[test]
    fn the_newest_is_first_and_only_there_once() {
        let mut all = vec![];
        for name in ["/a", "/b", "/a", "/c"] {
            all = with(&all, name.into());
        }
        assert_eq!(all, ["/c", "/a", "/b"].map(PathBuf::from));
        all = (0..20).fold(all, |all, i| with(&all, format!("/{i}").into()));
        assert_eq!((all.len(), &all[0]), (MOST, &PathBuf::from("/19")));
    }

    #[test]
    fn says_where_a_file_is() {
        assert_eq!(in_words(Path::new("/home/x/Plants/Ferns.pdf")), ("Ferns.pdf".into(), "Plants".into()));
        assert_eq!(in_words(Path::new("/Ferns.pdf")), ("Ferns.pdf".into(), "".into()));
    }
}
