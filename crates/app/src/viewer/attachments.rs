//! The files within the document, in the sidebar.
use super::comments::{Side, small, today};
use super::popup::Subject;
use super::*;
use pdfrond_pdf::Attachment;

pub(super) struct Attached {
    pub(super) list: Vec<Attachment>,
    /// The version that they are of.
    of: Option<Arc<Document>>,
    /// The one whose name is being typed.
    naming: Option<usize>,
    field: Entity<Field>,
    scroll: ScrollHandle,
    _subscription: Subscription,
}

const ROW: f32 = 44.0;

/// How it opens.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Way {
    /// In a tab here.
    Here,
    /// In the program that the system has for it.
    Outside,
    /// Not at all, as it could do harm, or nobody knows what it is.
    Saved,
}

fn ending(name: &str) -> String {
    name.rsplit_once('.').map(|(_, end)| end.trim().to_lowercase()).unwrap_or_default()
}

/// Only what is known to be a mere document opens. Old office files can have macros in them, and pages of the web scripts.
fn way_of(name: &str) -> Way {
    match ending(name).as_str() {
        "pdf" | "docx" | "pptx" | "md" | "markdown" | "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "tif" | "tiff" => Way::Here,
        "txt" | "csv" | "json" | "xml" | "xlsx" | "odt" | "ods" | "odp" | "mp3" | "m4a" | "wav" | "mp4" | "mov" => Way::Outside,
        _ => Way::Saved,
    }
}

impl Attached {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Viewer>) -> Attached {
        let field = cx.new(|cx| Field::new("Name", cx));
        let subscription = cx.subscribe_in(&field, window, |this: &mut Viewer, _, event, window, cx| {
            match event {
                FieldEvent::Changed => return,
                FieldEvent::Escape => this.attached.naming = None,
                _ => this.finish_attachment_name(cx),
            }
            this.focus.focus(window, cx);
            cx.notify();
        });
        Attached { list: vec![], of: None, naming: None, field, scroll: ScrollHandle::new(), _subscription: subscription }
    }

    pub(super) fn scroll(&self) -> ScrollHandle {
        self.scroll.clone()
    }
}

impl Viewer {
    /// Looks for attachments again if the document is another one now.
    pub(super) fn follow_attachments(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.attached.naming.is_some() && !self.attached.field.read(cx).is_focused(window) {
            self.finish_attachment_name(cx);
        }
        let same = match (&self.attached.of, &self.document) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        };
        if same {
            return;
        }
        self.attached.of = self.document.clone();
        let Some(document) = self.document.clone() else {
            self.attached.list.clear();
            return;
        };
        let of = document.clone();
        let list = cx.background_executor().spawn(async move { document.attachments() });
        cx.spawn(async move |this, cx| {
            let list = list.await;
            let _ = this.update(cx, |this, cx| {
                if !this.attached.of.as_ref().is_some_and(|d| Arc::ptr_eq(d, &of)) || this.attached.list == list {
                    return;
                }
                this.attached.list = list;
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn add_attachment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = platform::choose_some(platform::Files::Any, true, window, cx);
        cx.spawn(async move |this, cx| {
            let files = match chosen.await {
                Ok(files) if files.is_empty() => return,
                Ok(files) => files,
                Err(e) => return drop(this.update(cx, |this, cx| this.say(e, cx))),
            };
            let Ok(Some(document)) = this.update(cx, |this, cx| {
                this.finish_markup(cx);
                this.document.clone()
            }) else {
                return;
            };
            let (old, date, count) = (document.clone(), today().1, files.len());
            let work = cx.background_executor().spawn(async move {
                let mut new = document.with_attachment(&files[0].name, &files[0].data, &date);
                for file in &files[1..] {
                    new = new.with_attachment(&file.name, &file.data, &date);
                }
                new
            });
            let new = work.await;
            let _ = this.update(cx, |this, cx| {
                if !this.document.as_ref().is_some_and(|d| Arc::ptr_eq(d, &old)) {
                    return this.say("The document has changed. Add the attachment again", cx);
                }
                this.edit(new, if count == 1 { "add attachment" } else { "add attachments" }, cx);
                this.side = Side::Attachments;
                if this.is_small() { this.sidebar_over = true } else { this.sidebar = true }
            });
        })
        .detach();
    }

    /// Reads one in the background, and goes on with its name and contents.
    fn with_attachment_data(
        &mut self,
        at: usize,
        window: &Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, String, Vec<u8>, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let (Some(one), Some(document)) = (self.attached.list.get(at).cloned(), self.attached.of.clone()) else { return };
        let id = one.id.clone();
        let data = cx.background_executor().spawn(async move { document.attachment_data(&id) });
        cx.spawn_in(window, async move |this, cx| {
            let data = data.await;
            let _ = this.update_in(cx, |this, window, cx| match data {
                Ok(data) => then(this, one.name, data, window, cx),
                Err(e) => this.say(format!("Could not read {}: {}", one.name, e.0), cx),
            });
        })
        .detach();
    }

    pub(super) fn open_attachment(&mut self, at: usize, window: &Window, cx: &mut Context<Self>) {
        let Some(name) = self.attached.list.get(at).map(|a| a.name.clone()) else { return };
        match way_of(&name) {
            Way::Here => self.with_attachment_data(at, window, cx, |this, name, data, window, cx| {
                // In a tab of its own, or instead of this document where there are none.
                this.load(Chosen { name, path: None, data, stamp: None }, window, cx);
            }),
            #[cfg(not(target_family = "wasm"))]
            Way::Outside => self.with_attachment_data(at, window, cx, |this, name, data, _, cx| {
                // The other program may read it at any time, so it stays until the system clears such files.
                let put = tempfile::Builder::new().prefix("pdfrond-").tempdir().map_err(|e| e.to_string()).and_then(|folder| {
                    let path = folder.keep().join(cleaned(&name));
                    platform::put(&path, &data).map(|()| path)
                });
                match put {
                    Ok(path) => cx.open_with_system(&path),
                    Err(e) => this.say(format!("Could not open {name}: {e}"), cx),
                }
            }),
            _ => self.save_attachment(at, window, cx),
        }
    }

    pub(super) fn save_attachment(&mut self, at: usize, window: &Window, cx: &mut Context<Self>) {
        let folder = self.path.as_deref().and_then(platform::folder);
        self.with_attachment_data(at, window, cx, move |_, name, data, _, cx| {
            let place = platform::choose_place(cleaned(&name), folder, cx);
            cx.spawn(async move |this, cx| {
                let path = match place.await {
                    Ok(Some(path)) => path,
                    Ok(None) => return,
                    Err(e) => return drop(this.update(cx, |this, cx| this.say(e, cx))),
                };
                let shown = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned();
                let done = cx.background_executor().spawn(async move { platform::put(&path, &data).map(|()| path) }).await;
                let _ = this.update(cx, |this, cx| match done {
                    Ok(path) => this.say_saved(format!("Saved {shown}"), Some(path), cx),
                    Err(e) => this.say(format!("Could not save {shown}: {e}"), cx),
                });
            })
            .detach();
        });
    }

    pub(super) fn name_attachment(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.attached.list.get(at).map(|a| a.name.clone()) else { return };
        self.finish_markup(cx);
        self.attached.naming = Some(at);
        self.attached.field.update(cx, |f, cx| {
            f.set_text(name, cx);
            f.take_focus(window, cx);
        });
        cx.notify();
    }

    fn finish_attachment_name(&mut self, cx: &mut Context<Self>) {
        let Some(one) = self.attached.naming.take().and_then(|at| self.attached.list.get(at).cloned()) else { return };
        let name = self.attached.field.read(cx).text().split_whitespace().collect::<Vec<_>>().join(" ");
        let Some(document) = self.document.clone().filter(|_| !name.is_empty() && name != one.name) else { return };
        match document.rename_attachment(&one.id, &name) {
            Ok(new) => self.edit(new, "rename attachment", cx),
            Err(e) => self.say(format!("Could not rename the attachment: {}", e.0), cx),
        }
    }

    pub(super) fn delete_attachment(&mut self, at: usize, cx: &mut Context<Self>) {
        self.finish_markup(cx);
        let (Some(one), Some(document)) = (self.attached.list.get(at).cloned(), self.document.clone()) else { return };
        match document.remove_attachment(&one.id) {
            Ok(new) => self.edit(new, "delete attachment", cx),
            Err(e) => self.say(format!("Could not delete the attachment: {}", e.0), cx),
        }
    }

    /// Whether double clicks open one, rather than save it.
    pub(super) fn can_open_attachment(&self, at: usize) -> bool {
        let way = self.attached.list.get(at).map(|a| way_of(&a.name));
        way == Some(Way::Here) || way == Some(Way::Outside) && !cfg!(target_family = "wasm")
    }

    pub(super) fn draw_attachments(&self, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        if self.attached.list.is_empty() {
            return div().p(px(14.0)).text_color(t.faint).child("No attachments").into_any_element();
        }
        let menu = self.popup.as_ref().map(|p| p.subject);
        let row = |(i, a): (usize, &Attachment)| {
            let about = match (a.size.map(compress::written), a.page()) {
                (Some(size), Some(page)) => format!("{size}, page {}", page + 1),
                (Some(size), None) => size,
                (None, Some(page)) => format!("Page {}", page + 1),
                (None, None) => ending(&a.name).to_uppercase(),
            };
            let name = if self.attached.naming == Some(i) {
                let field = boxed(&self.attached.field, t).px_1().py(px(0.0)).cursor(CursorStyle::IBeam);
                field.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            } else {
                div().truncate().child(a.name.clone())
            };
            let icon = match ending(&a.name).as_str() {
                "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "tif" | "tiff" => "picture",
                _ => "page",
            };
            let hint = if a.description.is_empty() { a.name.clone() } else { format!("{}\n{}", a.name, a.description) };
            div()
                .id(("attachment", i))
                .h(px(ROW))
                .flex_none()
                .pl(px(10.0))
                .pr(px(SCROLLBAR + 2.0))
                .flex()
                .items_center()
                .gap_2()
                .map(|d| if menu == Some(Subject::Attachment(i)) { d.bg(t.pressed) } else { d.hover(|s| s.bg(t.hover)) })
                .child(svg().path(icon).size(px(18.0)).flex_none().text_color(t.faint))
                .child(div().flex_1().min_w_0().child(name).child(div().text_size(px(11.5)).line_height(px(15.0)).text_color(t.faint).child(about)))
                .when(self.attached.naming != Some(i) && menu.is_none(), |d| d.tooltip(tip(hint)))
                .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                    if e.click_count() == 2 {
                        this.open_attachment(i, window, cx);
                    }
                }))
                .on_mouse_down(MouseButton::Right, cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.open_popup(e.position, Subject::Attachment(i), cx);
                }))
        };
        let rows: Vec<_> = self.attached.list.iter().enumerate().map(row).collect();
        div().id("attachments").size_full().overflow_y_scroll().track_scroll(&self.attached.scroll).flex().flex_col().children(rows).into_any_element()
    }

    pub(super) fn draw_attachment_bar(&self, t: Theme, cx: &mut Context<Self>) -> Div {
        let count = self.attached.list.len();
        let text = if count == 1 { "1 attachment".into() } else { format!("{count} attachments") };
        let add = small("new-attachment", "plus", "Add attachment...", false, t)
            .on_click(cx.listener(|this, _, window, cx| this.add_attachment(window, cx)));
        let row = div().flex_none().h(px(30.0)).pl(px(14.0)).pr(px(6.0)).flex().items_center().border_t_1().border_color(t.line);
        row.text_size(px(12.0)).child(div().flex_1().min_w_0().truncate().text_color(t.faint).child(text)).child(add)
    }
}

/// A name that every system takes.
fn cleaned(name: &str) -> String {
    let clean: String = name.chars().map(|c| if c.is_control() || r#"/\:*?"<>|"#.contains(c) { '-' } else { c }).collect();
    let clean = clean.trim_start_matches('.').trim_end_matches(['.', ' ']);
    if clean.is_empty() { "Attachment".into() } else { clean.into() }
}

#[cfg(test)]
mod tests {
    use super::{Way, cleaned, way_of};

    #[test]
    fn programs_never_open() {
        for name in ["a.exe", "a.pdf.exe", "run.sh", "x.command", "a.app", "page.html", "old.doc", "macro.xlsm", "a.svg", "noend", "a.lnk", "a.pdf "] {
            let expected = if name == "a.pdf " { Way::Here } else { Way::Saved };
            assert_eq!(way_of(name), expected, "{name}");
        }
        assert_eq!((way_of("A.PDF"), way_of("sums.xlsx")), (Way::Here, Way::Outside));
    }

    #[test]
    fn names_stay_in_their_folder() {
        assert_eq!(cleaned("../../x.txt"), "-..-x.txt");
        assert_eq!((cleaned(".."), cleaned("a:b.csv")), ("Attachment".into(), "a-b.csv".into()));
    }
}
