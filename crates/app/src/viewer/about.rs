//! What PDFrond is and what it contains, and the title of the document.
use super::*;
use crate::field::FieldEvent;
use std::sync::LazyLock;

/// Panels that are about the app or the document as a whole.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum About {
    App,
    Licences,
    /// One of them, by its place in the list.
    Licence(usize),
    /// What happens with the data of users.
    Privacy,
    /// The file and its title.
    Document,
}

/// The same as on GitHub, as paragraphs. Those of links have a name and an address.
static PRIVACY: LazyLock<Vec<(&str, Option<&str>)>> = LazyLock::new(|| {
    let text = include_str!("../../../../PRIVACY.md");
    let lines = text.lines().filter(|l| !l.is_empty() && !l.starts_with('#'));
    let link = |line: &'static str| line.strip_prefix("- [")?.strip_suffix(')')?.split_once("](");
    lines.map(|line| link(line).map_or((line, None), |(name, address)| (name, Some(address)))).collect()
});

/// Something that PDFrond contains.
struct Licence {
    name: &'static str,
    kind: &'static str,
    lines: Vec<&'static str>,
}

/// Made by `scripts/licences.py`. PDFrond itself comes first.
static LICENCES: LazyLock<Vec<Licence>> = LazyLock::new(|| {
    let mut parts = include_str!("../../assets/licences.txt").split("\n\u{c}\n");
    let list = parts.next().unwrap_or_default();
    let texts: Vec<&str> = parts.collect();
    let read = |line: &'static str| {
        let mut fields = line.split('\t');
        let (name, kind) = (fields.next()?, fields.next()?);
        let found = fields.next()?.split(',').filter_map(|n| texts.get(n.parse::<usize>().ok()?));
        let mut lines = vec![];
        for text in found {
            if !lines.is_empty() {
                lines.extend(["", "", ""]);
            }
            lines.extend(text.lines());
        }
        Some(Licence { name, kind, lines })
    };
    list.lines().filter_map(read).collect()
});
pub(super) static LOGO: LazyLock<Arc<Image>> =
    LazyLock::new(|| Arc::new(Image::from_bytes(ImageFormat::Png, include_bytes!("../../assets/app/pdfrond-256.png").to_vec())));

/// The height of a row in the list of licences.
const ROW: f32 = 28.0;

pub(super) const SOURCE: &str = "https://github.com/trolleyman/pdfrond";

impl Viewer {
    pub(super) fn show_document(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.document.is_some() {
            self.show_about(Some(About::Document), window, cx);
        }
    }

    pub(super) fn show_about(&mut self, what: Option<About>, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_open = false;
        if matches!(what, Some(About::Licence(_))) {
            // The list of all of them stays where it is.
            self.licences_at = std::mem::take(&mut self.licence_scroll);
        } else if matches!(self.about, Some(About::Licence(_))) {
            self.licence_scroll = std::mem::take(&mut self.licences_at);
        }
        self.about = what;
        self.focus.focus(window, cx);
        if what == Some(About::Document) {
            self.finish_markup(cx);
        }
        self.end_details(what, window, cx);
        if what == Some(About::Document) {
            self.count_scans(cx);
        }
        cx.notify();
    }

    /// Makes the title in the toolbar a field to type in.
    pub(super) fn edit_title(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.document.is_some() {
            self.finish_markup(cx);
            self.titling = true;
            let title = self.document.as_ref().and_then(|d| d.title()).unwrap_or_default();
            self.title_field.update(cx, |f, cx| {
                f.set_text(title, cx);
                f.take_focus(window, cx);
            });
        }
        cx.notify();
    }

    pub(super) fn title_event(&mut self, _: &Entity<Field>, event: &FieldEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            FieldEvent::Enter { .. } => self.change_title(window, cx),
            FieldEvent::Escape => {
                self.titling = false;
                self.focus.focus(window, cx);
                cx.notify();
            }
            // Its place grows with it.
            FieldEvent::Changed => cx.notify(),
            _ => {}
        }
    }

    /// A press elsewhere is as good as Enter.
    pub(super) fn leave_title(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.titling && !self.title_field.read(cx).is_focused(window) {
            let focus = window.focused(cx);
            self.change_title(window, cx);
            if let Some(focus) = focus {
                focus.focus(window, cx);
            }
        }
    }

    /// The title that is being typed, if it is another one than before.
    pub(super) fn typed_title(&self, cx: &App) -> Option<String> {
        let title = self.title_field.read(cx).text().trim().to_string();
        let before = self.document.as_ref()?.title().unwrap_or_default();
        (self.titling && before.trim() != title).then_some(title)
    }

    fn change_title(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.keep_title(cx);
        self.titling = false;
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Puts the title that is being typed in the document.
    pub(super) fn keep_title(&mut self, cx: &mut Context<Self>) {
        if let (Some(title), Some(document)) = (self.typed_title(cx), self.document.clone()) {
            match document.with_title(&title) {
                Ok(new) => self.edit(new, "change title", cx),
                Err(e) => self.say(format!("Could not change the title: {}", e.0), cx),
            }
        }
    }

    /// Rows of the list: a heading and PDFrond, then another heading and everything else.
    fn draw_licences(&mut self, range: Range<usize>, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = Theme::of(window, cx);
        let heading = |text: &'static str| {
            div().h(px(ROW)).px_2().flex().items_center().text_color(t.faint).child(text).into_any_element()
        };
        let row = |i: usize| {
            let at = match i {
                0 => return heading("This app"),
                1 => 0,
                2 => return heading("Third party"),
                _ => i - 2,
            };
            let licence = &LICENCES[at];
            div()
                .id(i)
                .w_full()
                .h(px(ROW))
                .pl_2()
                // Beside the scroll bar.
                .pr(px(SCROLLBAR + 6.0))
                .flex()
                .items_center()
                .gap_3()
                .rounded(px(5.0))
                .hover(|s| s.bg(t.hover))
                .child(div().flex_1().min_w_0().truncate().child(licence.name))
                .child(div().flex_none().text_color(t.faint).child(licence.kind))
                .on_click(cx.listener(move |this, _, window, cx| this.show_about(Some(About::Licence(at)), window, cx)))
                .into_any_element()
        };
        range.map(row).collect()
    }

    fn draw_licence(&mut self, range: Range<usize>, _: &mut Window, _: &mut Context<Self>) -> Vec<Div> {
        let Some(About::Licence(at)) = self.about else { return vec![] };
        let line = |line: &&'static str| div().h(px(17.0)).whitespace_nowrap().child(if line.is_empty() { " " } else { line });
        LICENCES[at].lines.get(range).unwrap_or_default().iter().map(line).collect()
    }

    /// A panel with a list, as high as there is room.
    fn list_panel(&self, title: &'static str, list: UniformList, back: About, t: Theme, cx: &mut Context<Self>) -> Div {
        let frame = div().relative().h(px((self.content.1 - 200.0).clamp(120.0, 600.0))).overflow_hidden().py_2().pl_2().rounded(px(5.0));
        let back = icon_button("left", "Back", Look::Normal, t)
            .on_click(cx.listener(move |this, _, window, cx| this.show_about(Some(back), window, cx)));
        let list = list.size_full().track_scroll(&self.licence_scroll);
        Self::panel(t)
            .w(px((self.content.0 - if self.is_small() { 16.0 } else { 80.0 }).min(700.0)))
            .child(div().flex().items_center().gap_2().ml(px(-6.0)).child(back).child(Self::panel_title(title)))
            .child(frame.bg(t.field).border_1().border_color(t.line).child(list).child(self.draw_scrollbar(List::Panel, t, cx)))
    }

    pub(super) fn about_panel(&self, t: Theme, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let close = |id: &'static str, label: &'static str, strong: bool, to: Option<About>| {
            text_button(id, label, strong, t).on_click(cx.listener(move |this, _, window, cx| this.show_about(to, window, cx)))
        };
        let label = |name: &'static str| div().w(px(84.0)).flex_none().text_color(t.faint).child(name);
        let path = self.path().map(|p| std::path::absolute(p).unwrap_or(p.into()));
        let folder = path.as_ref().and_then(|p| p.parent()).map(|p| SharedString::from(p.to_string_lossy().into_owned()));
        let pages = SharedString::from(self.sizes.len().to_string());
        let scans = self.scan_count();
        let scanned = SharedString::from(match scans {
            None => "...".to_string(),
            Some(0) => "None".into(),
            Some(1) => "1 page".into(),
            Some(n) => format!("{n} pages"),
        });
        let facts = [("File", Some(self.name.clone())), ("Folder", folder), ("Pages", Some(pages)), ("Scans", Some(scanned))].into_iter().chain(self.origin_facts());
        let facts = div().flex().flex_col().gap_1().children(
            facts.filter_map(|(name, v)| Some(div().flex().gap_3().child(label(name)).child(div().flex_1().min_w_0().child(v?)))),
        );
        let panel = match self.about? {
            About::App => Self::panel(t)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_4()
                        .child(img(LOGO.clone()).flex_none().size(px(72.0)))
                        .child(
                            div()
                                .child(div().text_size(px(20.0)).font_weight(FontWeight::SEMIBOLD).child("PDFrond"))
                                .child(div().text_color(t.faint).child(concat!("Version ", env!("CARGO_PKG_VERSION"))))
                                .child(div().text_color(t.faint).child("MIT licence")),
                        ),
                )
                .child("Fast, open source, local-first PDF editor for desktop and web")
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(close("licences", "Licences", false, Some(About::Licences)))
                        .child(close("privacy", "Privacy", false, Some(About::Privacy)))
                        .child(
                            text_button("source", "Source code", false, t)
                                .on_click(|_, _, cx| cx.open_url(SOURCE)),
                        )
                        .child(div().flex_1())
                        .child(close("about-close", "Close", true, None)),
                ),
            About::Privacy => {
                let back = icon_button("left", "Back", Look::Normal, t)
                    .on_click(cx.listener(|this, _, window, cx| this.show_about(Some(About::App), window, cx)));
                let lines = PRIVACY.iter().enumerate().map(|(i, (text, address))| match address {
                    None => div().child(*text).into_any_element(),
                    Some(address) => div()
                        .id(("privacy-link", i))
                        .text_color(t.accent)
                        .cursor_pointer()
                        .hover(|s| s.underline())
                        .child(*text)
                        .tooltip(tip((*address).into()))
                        .on_click(|_, _, cx| cx.open_url(address))
                        .into_any_element(),
                });
                let text = div().id("privacy-text").max_h(px((self.content.1 - 180.0).max(120.0))).overflow_y_scroll().flex().flex_col().gap(px(10.0));
                Self::panel(t)
                    .w(px((self.content.0 - 24.0).min(520.0)))
                    .child(div().flex().items_center().gap_2().ml(px(-6.0)).child(back).child(Self::panel_title("Privacy")))
                    .child(text.children(lines))
                    .child(div().flex().justify_end().child(close("privacy-close", "Close", true, None)))
            }
            About::Licences => {
                let list = uniform_list("licences", LICENCES.len() + 2, cx.processor(Self::draw_licences));
                self.list_panel("Licences", list, About::App, t, cx)
            }
            About::Licence(at) => {
                let licence = &LICENCES[at];
                let list = uniform_list(("licence", at), licence.lines.len(), cx.processor(Self::draw_licence)).text_size(px(12.0));
                self.list_panel(licence.name, list, About::Licences, t, cx)
            }
            About::Document => Self::panel(t)
                .w(px(440.0))
                .child(Self::panel_title("Document details"))
                .children(self.draw_details(label, t))
                .child(facts)
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .when(scans.is_some_and(|n| n > 0) && self.recognition.is_none(), |d| {
                            d.child(text_button("recognise", "Recognise text", false, t).on_click(cx.listener(|this, _, window, cx| {
                                this.show_about(None, window, cx);
                                this.recognize(window, cx);
                            })))
                        })
                        .child(self.personal_button(t, cx))
                        .child(div().flex_1())
                        .child(close("document-close", "Close", true, None))
                ),
        };
        Some(Self::over_pages().id("about").child(panel))
    }
}

#[cfg(test)]
mod tests {
    use super::PRIVACY;

    #[test]
    fn privacy_can_be_read() {
        assert!(PRIVACY[0].0.starts_with("PDFrond does not collect any data"));
        let links: Vec<_> = PRIVACY.iter().filter_map(|l| l.1).collect();
        assert!(links.len() == 2 && links.iter().all(|l| l.starts_with("https://") && !l.contains(['(', ')'])));
        assert!(PRIVACY.iter().all(|l| !l.0.contains("](")));
        // SignPath asks for exactly this.
        let sentence = "This program will not transfer any information to other networked systems unless specifically requested by the user or the person installing or operating it.";
        assert!(PRIVACY.iter().any(|l| l.0.contains(sentence)));
    }
}
