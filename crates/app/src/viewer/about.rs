//! What PDFern is and what it contains, and the title of the document.
use super::*;
use crate::field::FieldEvent;
use std::sync::LazyLock;

/// Panels that are about the app or the document as a whole.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum About {
    App,
    Licences,
    /// Changing the title of the document.
    Title,
}

/// Made by `scripts/licences.py`.
static LICENCES: LazyLock<Vec<&str>> = LazyLock::new(|| include_str!("../../assets/licences.txt").lines().collect());
static LOGO: LazyLock<Arc<Image>> =
    LazyLock::new(|| Arc::new(Image::from_bytes(ImageFormat::Png, include_bytes!("../../assets/app/pdfern-256.png").to_vec())));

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

    fn draw_licences(&mut self, range: Range<usize>, _: &mut Window, _: &mut Context<Self>) -> Vec<Div> {
        LICENCES[range].iter().map(|line| div().h(px(17.0)).whitespace_nowrap().child(if line.is_empty() { " " } else { line })).collect()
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
                                .child(div().text_size(px(20.0)).font_weight(FontWeight::SEMIBOLD).child("PDFern"))
                                .child(div().text_color(t.faint).child(concat!("Version ", env!("CARGO_PKG_VERSION")))),
                        ),
                )
                .child("A fast PDF editor. Your documents stay on your computer.")
                .child(
                    div()
                        .text_color(t.faint)
                        .child("Under the MIT licence. Text is recognised with ocrs, and the interface uses GPUI. The licences list everything else it contains."),
                )
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(close("licences", "Licences", false, Some(About::Licences)))
                        .child(
                            text_button("source", "Source code", false, t)
                                .on_click(|_, _, cx| cx.open_url("https://github.com/trolleyman/pdfern")),
                        )
                        .child(div().flex_1())
                        .child(close("about-close", "Close", true, None)),
                ),
            About::Licences => {
                let list = uniform_list("licence-lines", LICENCES.len(), cx.processor(Self::draw_licences));
                Self::panel(t)
                    .w(px((self.content.0 - 80.0).min(760.0)))
                    .child(Self::panel_title("Licences"))
                    .child(
                        div()
                            .h(px((self.content.1 - 260.0).clamp(120.0, 560.0)))
                            .overflow_hidden()
                            .p_2()
                            .rounded(px(5.0))
                            .bg(t.field)
                            .border_1()
                            .border_color(t.line)
                            .text_size(px(12.0))
                            .child(list.size_full()),
                    )
                    .child(div().flex().justify_end().child(close("licences-back", "Back", true, Some(About::App))))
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
