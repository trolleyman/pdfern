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
    /// Changing the title of the document.
    Title,
}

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
static LOGO: LazyLock<Arc<Image>> =
    LazyLock::new(|| Arc::new(Image::from_bytes(ImageFormat::Png, include_bytes!("../../assets/app/pdfrond-256.png").to_vec())));

/// The height of a row in the list of licences.
const ROW: f32 = 28.0;

impl Viewer {
    pub(super) fn show_about(&mut self, what: Option<About>, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_open = false;
        self.about = what;
        self.focus.focus(window, cx);
        if what == Some(About::Title) {
            self.finish_markup(cx);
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
            FieldEvent::Escape => self.show_about(None, window, cx),
            _ => {}
        }
    }

    fn change_title(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = self.title_field.read(cx).text().trim().to_string();
        if let Some(document) = self.document.clone().filter(|d| d.title().unwrap_or_default() != title) {
            match document.with_title(&title) {
                Ok(new) => self.edit(new, cx),
                Err(e) => self.say(format!("Could not change the title: {}", e.0), cx),
            }
        }
        self.show_about(None, window, cx);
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
                .px_2()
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
    fn list_panel(&self, title: &'static str, list: UniformList, back: Stateful<Div>, t: Theme) -> Div {
        let frame = div().h(px((self.content.1 - 260.0).clamp(120.0, 560.0))).overflow_hidden().p_2().rounded(px(5.0));
        Self::panel(t)
            .w(px((self.content.0 - 80.0).min(700.0)))
            .child(Self::panel_title(title))
            .child(frame.bg(t.field).border_1().border_color(t.line).child(list.size_full()))
            .child(div().flex().justify_end().child(back))
    }

    pub(super) fn about_panel(&self, t: Theme, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let close = |id: &'static str, label: &'static str, strong: bool, to: Option<About>| {
            text_button(id, label, strong, t).on_click(cx.listener(move |this, _, window, cx| this.show_about(to, window, cx)))
        };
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
                                .child(div().text_color(t.faint).child(concat!("Version ", env!("CARGO_PKG_VERSION")))),
                        ),
                )
                .child(div().child("Fast, open source, local-first PDF editor for desktop and web").child(div().text_color(t.faint).child("MIT licence")))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(close("licences", "Licences", false, Some(About::Licences)))
                        .child(
                            text_button("source", "Source code", false, t)
                                .on_click(|_, _, cx| cx.open_url("https://github.com/trolleyman/pdfrond")),
                        )
                        .child(div().flex_1())
                        .child(close("about-close", "Close", true, None)),
                ),
            About::Licences => {
                let list = uniform_list("licences", LICENCES.len() + 2, cx.processor(Self::draw_licences)).track_scroll(&self.licence_scroll);
                self.list_panel("Licences", list, close("licences-back", "Back", true, Some(About::App)), t)
            }
            About::Licence(at) => {
                let licence = &LICENCES[at];
                let list = uniform_list(("licence", at), licence.lines.len(), cx.processor(Self::draw_licence)).text_size(px(12.0));
                self.list_panel(licence.name, list, close("licence-back", "Back", true, Some(About::Licences)), t)
            }
            About::Title => Self::panel(t)
                .child(Self::panel_title("Document title"))
                .child(boxed(&self.title_field, t))
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap_2()
                        .child(close("title-cancel", "Cancel", false, None))
                        .child(text_button("title-change", "Change", true, t).on_click(cx.listener(|this, _, window, cx| this.change_title(window, cx)))),
                ),
        };
        Some(Self::over_pages().id("about").child(panel))
    }
}
