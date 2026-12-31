//! Stamps to put on pages. People make their own, of a word or a picture, and these are kept for the next time.
use super::markup::STRONG;
use super::shelf::{Thing, around};
use super::signature::Signature;
use super::*;
use crate::settings::signatures as store;
use pdfrond::{New, Rgb, RubberStamp};

/// How wide a picture is on the page at first, and how high at most, in points.
const PICTURE: (f32, f32) = (150.0, 110.0);
/// Larger pictures are made smaller.
const MOST: u32 = 1200;
/// The most letters of a word on a stamp.
const LONGEST: usize = 60;
/// What a stored stamp of a word starts with.
const HEAD: &str = "stamp of a word";

/// A stamp of a word, with what is to be below it when it is used.
#[derive(Clone, PartialEq, Debug)]
pub(super) struct Wording {
    word: String,
    color: Rgb,
    author: bool,
    date: bool,
    time: bool,
}

#[derive(Clone)]
pub(super) enum Stamp {
    Word(Wording),
    Picture(Signature),
}

impl Wording {
    fn new() -> Wording {
        Wording { word: String::new(), color: STRONG[2], author: true, date: true, time: false }
    }

    /// The line below the word. `now` is the date and the time.
    fn details(&self, name: &str, now: &(String, String)) -> String {
        let parts = [(self.author, name), (self.date, &now.0), (self.time, &now.1)];
        parts.iter().filter(|p| p.0 && !p.1.is_empty()).map(|p| p.1).collect::<Vec<_>>().join(", ")
    }

    fn data(&self) -> Vec<u8> {
        let [r, g, b] = self.color;
        let flags = [self.author, self.date, self.time].map(|on| if on { '1' } else { '0' });
        format!("{HEAD}\n{r:02x}{g:02x}{b:02x}\n{}\n{}", String::from_iter(flags), self.word).into_bytes()
    }

    fn read(data: &[u8]) -> Option<Wording> {
        let mut lines = std::str::from_utf8(data).ok()?.splitn(4, '\n');
        if lines.next()? != HEAD {
            return None;
        }
        let color = u32::from_str_radix(lines.next()?, 16).ok()?.to_be_bytes();
        let flags = lines.next()?.as_bytes();
        let on = |i: usize| flags.get(i) == Some(&b'1');
        let word = lines.next().filter(|w| !w.trim().is_empty())?.to_string();
        Some(Wording { word, color: [color[1], color[2], color[3]], author: on(0), date: on(1), time: on(2) })
    }
}

impl Stamp {
    pub(super) fn saved() -> Vec<Stamp> {
        let read = |data: Vec<u8>| match Wording::read(&data) {
            Some(word) => Some(Stamp::Word(word)),
            None => data.starts_with(b"\x89PNG").then(|| Stamp::Picture(Signature::picture(data))),
        };
        store::stamps().into_iter().filter_map(read).collect()
    }

    pub(super) fn data(&self) -> Vec<u8> {
        match self {
            Stamp::Word(word) => word.data(),
            Stamp::Picture(picture) => picture.data(),
        }
    }

    /// How large it is on a page at first, in points.
    pub(super) fn size(&self, document: &Document, cx: &App) -> Option<(f32, f32)> {
        match self {
            Stamp::Word(word) => {
                let details = word.details(&comments::own_name(cx), &comments::date_and_time());
                Some(document.stamp_size(&RubberStamp { name: &word.word, details: &details, color: word.color }))
            }
            Stamp::Picture(picture) => {
                let picture = picture.pixels()?;
                let scale = (PICTURE.0 / picture.0).min(PICTURE.1 / picture.1);
                Some((picture.0 * scale, picture.1 * scale))
            }
        }
    }

    /// Calls `f` with it as something to add to a page, `fit` as large as at first. `name` is who puts it there.
    pub(super) fn with_new<R>(&self, middle: (f32, f32), fit: f32, name: &str, f: impl FnOnce(New) -> R) -> Option<R> {
        match self {
            Stamp::Word(word) => {
                let details = word.details(name, &comments::date_and_time());
                let stamp = RubberStamp { name: &word.word, details: &details, color: word.color };
                Some(f(New::Stamp { stamp, center: middle, scale: fit }))
            }
            Stamp::Picture(picture) => {
                let picture = markup::read_picture(&picture.data())?;
                let scale = (PICTURE.0 / picture.width as f32).min(PICTURE.1 / picture.height as f32) * fit;
                Some(f(New::Picture { shape: around(&picture, middle, scale), picture: &picture }))
            }
        }
    }

    /// It in the middle of a card.
    pub(super) fn draw(&self, area: (f32, f32), cx: &App) -> AnyElement {
        match self {
            Stamp::Word(word) => {
                let details = word.details(&comments::own_name(cx), &comments::date_and_time());
                face(&word.word, &details, word.color, (area.0 - 10.0, 11.0)).into_any_element()
            }
            Stamp::Picture(picture) => picture.draw(area),
        }
    }
}

/// One that is being made.
struct Making {
    wording: Wording,
    /// Whether it is to be a picture instead, and that once it was chosen.
    by_picture: bool,
    picture: Option<Signature>,
    field: Entity<Field>,
    _subscription: Subscription,
}

pub(super) struct Stamping {
    new: Making,
}

/// A picture as a PNG file, no larger than `most` pixels on its longer side.
pub(super) fn as_png(data: &[u8], most: u32) -> Option<Vec<u8>> {
    use image::ImageDecoder;
    let mut decoder = image::ImageReader::new(std::io::Cursor::new(data)).with_guessed_format().ok()?.into_decoder().ok()?;
    let orientation = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut picture = image::DynamicImage::from_decoder(decoder).ok()?;
    picture.apply_orientation(orientation);
    if picture.width().max(picture.height()) > most {
        picture = picture.resize(most, most, image::imageops::FilterType::Triangle);
    }
    let mut png = std::io::Cursor::new(vec![]);
    picture.into_rgba8().write_to(&mut png, image::ImageFormat::Png).ok()?;
    Some(png.into_inner())
}

/// A stamp of a word as it will look, in the middle of an area.
fn face(word: &str, details: &str, color: Rgb, (wide, large): (f32, f32)) -> Div {
    let color = markup::color(color);
    let word = div().max_w_full().truncate().text_size(px(large)).line_height(px(large * 1.35)).font_weight(FontWeight::BOLD).child(word.to_uppercase());
    let face = div().max_w(px(wide)).px(px(large * 0.6)).py(px(large * 0.25)).rounded(px(5.0)).border_2().border_color(color).text_color(color);
    let face = face.flex().flex_col().items_center().child(word);
    let small = (large * 0.45).max(7.5);
    let face = face.when(!details.is_empty(), |d| d.child(div().max_w_full().truncate().text_size(px(small)).line_height(px(small * 1.35)).child(details.to_string())));
    div().size_full().flex().items_center().justify_center().child(face)
}

impl Viewer {
    /// Whether the panel was open.
    pub(super) fn close_stamps(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let was_open = self.stamping.take().is_some();
        if was_open {
            self.leave_empty_shelf(cx);
            self.focus.focus(window, cx);
            cx.notify();
        }
        was_open
    }

    pub(super) fn make_stamp(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let field = cx.new(|cx| {
            let mut field = Field::new("Text, such as Approved", cx);
            field.longest = Some(LONGEST);
            field
        });
        let subscription = cx.subscribe_in(&field, window, |this: &mut Viewer, field, event, window, cx| match event {
            FieldEvent::Changed => {
                let word = field.read(cx).text().to_string();
                this.change_stamp(cx, |w| w.word = word);
            }
            FieldEvent::Enter { .. } => this.add_new_stamp(window, cx),
            FieldEvent::Escape => drop(this.close_stamps(window, cx)),
            FieldEvent::Tab { .. } => {}
        });
        field.update(cx, |f, cx| f.take_focus(window, cx));
        self.stamping = Some(Stamping { new: Making { wording: Wording::new(), by_picture: false, picture: None, field, _subscription: subscription } });
        cx.notify();
    }

    fn change_stamp(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Wording)) {
        if let Some(Stamping { new }) = &mut self.stamping {
            change(&mut new.wording);
            cx.notify();
        }
    }

    /// The one being made, once there is enough of it.
    fn made_stamp(&self) -> Option<Stamp> {
        let new = &self.stamping.as_ref()?.new;
        if new.by_picture {
            return new.picture.clone().map(Stamp::Picture);
        }
        let word = new.wording.word.trim();
        (!word.is_empty()).then(|| Stamp::Word(Wording { word: word.into(), ..new.wording.clone() }))
    }

    /// Saves the new one, which then follows the mouse to where it should go.
    fn add_new_stamp(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(made) = self.made_stamp() else { return };
        self.stamping = None;
        self.focus.focus(window, cx);
        self.put_on_shelf(Thing::Stamp(made), cx);
    }

    fn choose_stamp_picture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = platform::choose(platform::Files::Pictures, window, cx);
        cx.spawn(async move |this, cx| {
            let chosen = match chosen.await {
                Ok(Some(file)) => file,
                Ok(None) => return,
                Err(e) => return drop(this.update(cx, |this, cx| this.say(e, cx))),
            };
            let picture = cx.background_executor().spawn(async move { as_png(&chosen.data, MOST).ok_or(chosen.name) }).await;
            let _ = this.update(cx, |this, cx| match (picture, this.stamping.as_mut().map(|s| &mut s.new)) {
                (Ok(png), Some(new)) => {
                    new.picture = Some(Signature::picture(png));
                    cx.notify();
                }
                (Err(name), _) => this.say(format!("Can't read {name}"), cx),
                _ => {}
            });
        })
        .detach();
    }

    pub(super) fn stamps_panel(&self, t: Theme, cx: &mut Context<Self>) -> Option<Div> {
        let stamping = self.stamping.as_ref()?;
        let panel = Self::panel(t).w(px((self.content.0 - 24.0).min(460.0))).occlude();
        let panel = self.new_stamp(&stamping.new, panel, t, cx);
        Some(Self::over_pages().child(panel))
    }

    fn new_stamp(&self, new: &Making, panel: Div, t: Theme, cx: &mut Context<Self>) -> Div {
        let this = cx.entity();
        let tabs = options(&[(false, "Text"), (true, "Picture")], new.by_picture, t, move |by_picture, window, cx| {
            this.update(cx, |this, cx| {
                let Some(Stamping { new }) = &mut this.stamping else { return };
                new.by_picture = by_picture;
                if by_picture {
                    this.focus.focus(window, cx);
                } else {
                    new.field.update(cx, |f, cx| f.take_focus(window, cx));
                }
                cx.notify();
            });
        });
        let wide = (self.content.0 - 64.0).min(420.0);
        // White like a page, also in dark mode.
        let area = div().w(px(wide)).h(px(120.0)).rounded(px(6.0)).overflow_hidden().bg(white()).border_1().border_color(t.line);
        let wording = &new.wording;
        let area = match (&new.picture, new.by_picture) {
            (Some(picture), true) => area.child(picture.draw((wide, 120.0))),
            (None, true) => {
                let choose = text_button("stamp-picture", "Choose picture...", false, t);
                let choose = choose.on_click(cx.listener(|this, _, window, cx| this.choose_stamp_picture(window, cx)));
                area.bg(t.panel).flex().items_center().justify_center().child(choose)
            }
            (_, false) => {
                let details = wording.details(&comments::own_name(cx), &comments::date_and_time());
                let blank = wording.word.trim().is_empty();
                let word = if blank { "Approved" } else { &wording.word };
                area.child(face(word, &details, wording.color, (wide - 30.0, 25.0)).when(blank, |d| d.opacity(0.35)))
            }
        };
        let ready = self.made_stamp().is_some();
        let panel = panel
            .child(Self::panel_title("New stamp"))
            .child(tabs)
            .child(area);
        let panel = if new.by_picture {
            panel
        } else {
            // White would not show on a page.
            let colors = STRONG.into_iter().filter(|c| *c != [255; 3]).enumerate().map(|(i, c)| {
                div()
                    .id(("stamp-color", i))
                    .size(px(22.0))
                    .rounded_full()
                    .border_2()
                    .border_color(if c == wording.color { t.accent } else { transparent_black() })
                    .p(px(2.0))
                    .child(div().size_full().rounded_full().bg(markup::color(c)))
                    .on_click(cx.listener(move |this, _, _, cx| this.change_stamp(cx, |w| w.color = c)))
            });
            let part = |id: &'static str, name: &'static str, on: bool, turn: fn(&mut Wording)| {
                let tick = div().size(px(16.0)).flex_none().rounded(px(4.0)).border_1().flex().items_center().justify_center();
                let tick = if on {
                    tick.bg(t.accent).border_color(t.accent).child(svg().path("check").size(px(13.0)).text_color(white()))
                } else {
                    tick.bg(t.field).border_color(t.faint)
                };
                let row = div().id(id).px(px(6.0)).py(px(3.0)).rounded(px(5.0)).flex().items_center().gap(px(6.0)).hover(|s| s.bg(t.hover));
                row.child(tick).child(name).on_click(cx.listener(move |this, _, _, cx| this.change_stamp(cx, turn)))
            };
            let parts = [
                part("stamp-author", "Author", wording.author, |w| w.author = !w.author),
                part("stamp-date", "Date", wording.date, |w| w.date = !w.date),
                part("stamp-time", "Time", wording.time, |w| w.time = !w.time),
            ];
            panel
                .child(boxed(&new.field, t).cursor(CursorStyle::IBeam))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(div().flex().gap(px(4.0)).children(colors))
                        .child(div().flex().gap(px(2.0)).mr(px(-6.0)).children(parts)),
                )
        };
        let again = (new.by_picture && new.picture.is_some())
            .then(|| text_button("stamp-other", "Other picture...", false, t).on_click(cx.listener(|this, _, window, cx| this.choose_stamp_picture(window, cx))));
        panel.child(
            div()
                .flex()
                .gap_2()
                // Where there is no room, they go on below.
                .flex_wrap()
                .justify_end()
                .children(again)
                .child(div().flex_1())
                .child(text_button("stamps-cancel", "Cancel", false, t).on_click(cx.listener(|this, _, window, cx| {
                    this.close_stamps(window, cx);
                })))
                .child(
                    text_button("stamp-add", "Save and place", true, t)
                        .when(!ready, |d| d.opacity(0.4))
                        .on_click(cx.listener(|this, _, window, cx| this.add_new_stamp(window, cx))),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::Wording;

    #[test]
    fn words_are_kept() {
        let one = Wording { word: "Paid\nin full \u{e4}".into(), color: [1, 200, 30], author: false, date: true, time: true };
        assert_eq!(Wording::read(&one.data()), Some(one.clone()));
        for bad in [&b""[..], b"\x89PNG", b"stamp of a word\nzz\n111\nPaid", b"stamp of a word\n000000\n111\n "] {
            assert_eq!(Wording::read(bad), None);
        }
        let now = ("30 December 2026".to_string(), "14:05".to_string());
        assert_eq!(one.details("Ada", &now), "30 December 2026, 14:05");
        assert_eq!(Wording { author: true, date: false, time: false, ..one.clone() }.details("Ada", &now), "Ada");
        assert_eq!(Wording { author: true, date: false, time: false, ..one }.details("", &now), "");
    }
}
