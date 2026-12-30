//! Stamps to put on pages: "Approved" and the like, and own pictures, which are kept for the next time.
use super::signature::{Signature, card, small_button};
use super::*;
use crate::settings::{StampDetails, signatures as store};
use pdfrond_pdf::{New, Rgb, RubberStamp};

const GREEN: Rgb = [30, 125, 70];
const RED: Rgb = [196, 40, 40];
const BLUE: Rgb = [30, 90, 180];
const STAMPS: [(&str, Rgb); 9] = [
    ("Approved", GREEN),
    ("Not approved", RED),
    ("Paid", GREEN),
    ("Received", BLUE),
    ("Reviewed", BLUE),
    ("Draft", BLUE),
    ("Final", GREEN),
    ("Confidential", RED),
    ("Void", RED),
];
/// Of a card, in window pixels.
const CARD: (f32, f32) = (134.0, 72.0);
/// How wide a picture is on the page at first, and how high at most, in points.
const PICTURE: (f32, f32) = (150.0, 110.0);
/// Larger pictures are made smaller.
const MOST: u32 = 1200;

pub(super) struct Stamping {
    /// The own pictures.
    own: Vec<Signature>,
    /// Which one is asked about before it is removed.
    removing: Option<usize>,
}

fn as_png(data: &[u8]) -> Option<Vec<u8>> {
    use image::ImageDecoder;
    let mut decoder = image::ImageReader::new(std::io::Cursor::new(data)).with_guessed_format().ok()?.into_decoder().ok()?;
    let orientation = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut picture = image::DynamicImage::from_decoder(decoder).ok()?;
    picture.apply_orientation(orientation);
    if picture.width().max(picture.height()) > MOST {
        picture = picture.resize(MOST, MOST, image::imageops::FilterType::Triangle);
    }
    let mut png = std::io::Cursor::new(vec![]);
    picture.into_rgba8().write_to(&mut png, image::ImageFormat::Png).ok()?;
    Some(png.into_inner())
}

impl Viewer {
    pub(super) fn open_stamps(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.document.is_none() {
            return;
        }
        self.pick(None, cx);
        let own = store::stamps().into_iter().map(Signature::picture).collect();
        self.stamping = Some(Stamping { own, removing: None });
        // So that Escape closes it.
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Whether the panel was open.
    pub(super) fn close_stamps(&mut self, cx: &mut Context<Self>) -> bool {
        let was_open = self.stamping.take().is_some();
        if was_open {
            cx.notify();
        }
        was_open
    }

    /// The line below the name of a stamp.
    fn stamp_details(&self, cx: &App) -> String {
        if Settings::of(cx).stamp_details == StampDetails::Hidden {
            return String::new();
        }
        let (name, date) = (comments::own_name(cx), comments::today().0);
        if name.is_empty() { date } else { format!("{name}, {date}") }
    }

    fn add_stamp(&mut self, at: usize, cx: &mut Context<Self>) {
        self.close_stamps(cx);
        let (name, color) = STAMPS[at];
        let details = self.stamp_details(cx);
        let Some(document) = self.document.clone() else { return };
        let stamp = RubberStamp { name, details: &details, color };
        let (w, h) = document.stamp_size(&stamp);
        let (page, middle, fit) = self.spot_for(w, h);
        self.add_chosen(page, New::Stamp { stamp, center: middle, scale: fit }, cx);
    }

    fn add_own_stamp(&mut self, at: usize, cx: &mut Context<Self>) {
        let png = self.stamping.as_ref().and_then(|s| s.own.get(at)).map(Signature::data);
        self.close_stamps(cx);
        let Some(picture) = png.and_then(|p| markup::read_picture(&p)) else { return };
        let scale = (PICTURE.0 / picture.width as f32).min(PICTURE.1 / picture.height as f32);
        self.put_picture(&picture, scale, cx);
        if self.markup.chosen_place().is_some() {
            self.name_step("add stamp");
        }
    }

    fn keep_stamps(&mut self, cx: &mut Context<Self>) {
        let Some(stamping) = &self.stamping else { return };
        let all: Vec<Vec<u8>> = stamping.own.iter().map(Signature::data).collect();
        if let Err(e) = store::save_stamps(&all) {
            self.say(format!("Could not save the stamps: {e}"), cx);
        }
        cx.notify();
    }

    fn new_stamp(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = platform::choose(platform::Files::Pictures, window, cx);
        cx.spawn(async move |this, cx| {
            let chosen = match chosen.await {
                Ok(Some(file)) => file,
                Ok(None) => return,
                Err(e) => return drop(this.update(cx, |this, cx| this.say(e, cx))),
            };
            let picture = cx.background_executor().spawn(async move { as_png(&chosen.data).ok_or(chosen.name) }).await;
            let _ = this.update(cx, |this, cx| match (picture, &mut this.stamping) {
                (Ok(png), Some(stamping)) => {
                    stamping.own.push(Signature::picture(png));
                    this.keep_stamps(cx);
                }
                (Err(name), _) => this.say(format!("Can't read {name}"), cx),
                _ => {}
            });
        })
        .detach();
    }

    fn ask_about_stamp(&mut self, at: Option<usize>, cx: &mut Context<Self>) {
        if let Some(stamping) = &mut self.stamping {
            stamping.removing = at;
            cx.notify();
        }
    }

    pub(super) fn stamps_panel(&self, t: Theme, cx: &mut Context<Self>) -> Option<Div> {
        let stamping = self.stamping.as_ref()?;
        let details: SharedString = self.stamp_details(cx).into();
        let stamps = STAMPS.iter().enumerate().map(|(i, (name, color))| {
            let color = markup::color(*color);
            let face = div().max_w(px(CARD.0 - 12.0)).px(px(7.0)).py(px(3.0)).rounded(px(5.0)).border_2().border_color(color).text_color(color);
            let face = face.flex().flex_col().items_center().child(div().text_size(px(12.5)).font_weight(FontWeight::BOLD).child(name.to_uppercase()));
            let face = face.when(!details.is_empty(), |d| d.child(div().max_w_full().truncate().text_size(px(7.5)).line_height(px(10.0)).child(details.clone())));
            card(("stamp", i), t)
                .flex()
                .items_center()
                .justify_center()
                .hover(|s| s.border_color(t.accent))
                .child(face)
                .on_click(cx.listener(move |this, _, _, cx| this.add_stamp(i, cx)))
        });
        let own = stamping.own.iter().enumerate().map(|(i, picture)| {
            let group = SharedString::from(format!("own-stamp-{i}"));
            let remove = div()
                .id(("own-stamp-remove", i))
                .absolute()
                .top(px(3.0))
                .right(px(3.0))
                .size(px(22.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(5.0))
                .bg(t.panel)
                .invisible()
                .group_hover(group.clone(), |s| s.visible())
                .child(svg().path("delete").size(px(14.0)).text_color(t.text))
                .tooltip(tip("Remove".into()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.ask_about_stamp(Some(i), cx);
                }));
            let keep = small_button(("own-stamp-keep", i), "Keep", t).on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.ask_about_stamp(None, cx);
            }));
            let gone = small_button(("own-stamp-gone", i), "Remove", t).on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                if let Some(stamping) = &mut this.stamping {
                    stamping.removing = None;
                    stamping.own.remove(i);
                }
                this.keep_stamps(cx);
            }));
            let ask = div().absolute().size_full().bg(t.panel).flex().flex_col().items_center().justify_center().gap_1();
            let ask = ask.child("Remove it?").child(div().flex().gap_1().child(keep).child(gone));
            let asking = stamping.removing == Some(i);
            card(("own-stamp", i), t)
                .group(group)
                .hover(|s| s.border_color(t.accent))
                .child(picture.draw(CARD))
                .map(|d| if asking { d.child(ask) } else { d.child(remove) })
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.stamping.as_ref().is_some_and(|s| s.removing.is_none()) {
                        this.add_own_stamp(i, cx);
                    }
                }))
        });
        let new = div()
            .id("stamp-new")
            .w(px(CARD.0))
            .h(px(CARD.1))
            .rounded(px(6.0))
            .border_1()
            .border_dashed()
            .border_color(t.faint)
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_1()
            .text_color(t.faint)
            .hover(|s| s.bg(t.hover))
            .child(svg().path("plus").size(px(18.0)).text_color(t.faint))
            .child("Add picture...")
            .on_click(cx.listener(|this, _, window, cx| this.new_stamp(window, cx)));
        let this = cx.weak_entity();
        let choice = options(StampDetails::ALL, Settings::of(cx).stamp_details, t, move |v, _, cx| {
            if let Err(e) = Settings::change(cx, |s| s.stamp_details = v) {
                let _ = this.update(cx, |this, cx| this.say(e, cx));
            }
        });
        let panel = Self::panel(t).w(px((self.content.0 - 24.0).min(460.0))).occlude();
        let panel = panel
            .child(Self::panel_title("Stamps"))
            .child(div().id("stamps").max_h(px(330.0)).overflow_y_scroll().flex().flex_wrap().gap(px(9.0)).children(stamps).children(own).child(new))
            .child(div().flex().items_center().gap_3().child(div().flex_none().child("Name and date")).child(choice))
            .child(div().flex().justify_end().child(text_button("stamps-cancel", "Cancel", false, t).on_click(cx.listener(|this, _, _, cx| {
                this.close_stamps(cx);
            }))));
        Some(Self::over_pages().child(panel))
    }
}
