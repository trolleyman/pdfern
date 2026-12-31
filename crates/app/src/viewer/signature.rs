//! Signatures to put on pages, drawn or from a picture. They are kept for the next time.
use super::markup::{Spot, lines};
use super::*;
use super::shelf::{Thing, around};
use crate::settings::signatures as store;
use pdfrond::{New, Rgb};
use std::cell::Cell;
use std::rc::Rc;

/// The size of the pad, in window pixels. A signature that fills it is `ON_PAGE` points wide.
const PAD: Spot = (420.0, 150.0);
const ON_PAGE: f32 = 190.0;
const PEN: f32 = 3.0;
const INK: Rgb = [26, 26, 26];
/// Larger pictures are made smaller.
const MOST: u32 = 1200;

/// The nearest half point, for a number in the bar that is easy to read.
fn tidy_width(width: f32) -> f32 {
    ((width * 2.0).round() / 2.0).max(0.5)
}

/// The size of a saved one, in window pixels.
const CARD: Spot = (134.0, 72.0);

#[derive(Clone)]
pub(super) enum Signature {
    /// Points on the pad.
    Drawn(Vec<Vec<Spot>>),
    /// A PNG file, and the same to show.
    Picture(Vec<u8>, Arc<Image>),
}

pub(super) struct Signing {
    /// The one that is being made.
    new: Signature,
    /// Whether it comes from a picture.
    by_picture: bool,
    /// Whether the mouse is drawing.
    drawing: bool,
    /// Where the pad is in the window.
    pad: Rc<Cell<Point<Pixels>>>,
}

impl Signature {
    fn is_blank(&self) -> bool {
        matches!(self, Signature::Drawn(strokes) if strokes.is_empty())
    }

    pub(super) fn picture(png: Vec<u8>) -> Signature {
        let image = Arc::new(Image::from_bytes(ImageFormat::Png, png.clone()));
        Signature::Picture(png, image)
    }

    /// Lines of points for a drawn one, or else a picture file.
    fn read(data: Vec<u8>) -> Option<Signature> {
        if data.starts_with(b"\x89PNG") {
            return Some(Self::picture(data));
        }
        let point = |p: &str| {
            let (x, y) = p.split_once(',')?;
            let (x, y) = (x.parse::<f32>().ok()?, y.parse::<f32>().ok()?);
            ((0.0..=PAD.0).contains(&x) && (0.0..=PAD.1).contains(&y)).then_some((x, y))
        };
        let strokes: Option<Vec<Vec<Spot>>> =
            std::str::from_utf8(&data).ok()?.lines().filter(|l| !l.is_empty()).map(|l| l.split(' ').map(point).collect()).collect();
        strokes.filter(|s| !s.is_empty()).map(Signature::Drawn)
    }

    pub(super) fn saved() -> Vec<Signature> {
        store::load().into_iter().filter_map(Self::read).collect()
    }

    /// The box around a drawn one: left, top, width and height.
    fn bounds(strokes: &[Vec<Spot>]) -> [f32; 4] {
        let side = |f: fn(&Spot) -> f32| {
            let (least, most) = strokes.iter().flatten().map(f).fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(v), b.max(v)));
            (least, (most - least).max(0.0))
        };
        let ((left, w), (top, h)) = (side(|p| p.0), side(|p| p.1));
        [left, top, w, h]
    }

    /// It in the middle of an area, as large as fits.
    pub(super) fn draw(&self, area: Spot) -> AnyElement {
        let (w, h) = (area.0 - 20.0, area.1 - 16.0);
        match self {
            Signature::Drawn(strokes) => {
                let [left, top, sw, sh] = Self::bounds(strokes);
                let k = (w / (sw + PEN)).min(h / (sh + PEN)).min(1.0);
                let place = |p: &Spot| (area.0 / 2.0 + (p.0 - left - sw / 2.0) * k, area.1 / 2.0 + (p.1 - top - sh / 2.0) * k);
                let strokes: Vec<Vec<Spot>> = strokes.iter().map(|s| s.iter().map(place).collect()).collect();
                lines(move |at| strokes.iter().map(|s| s.iter().map(|p| at(*p)).collect()).collect(), (PEN * k).max(1.0), markup::color(INK))
            }
            Signature::Picture(png, image) => {
                let (pw, ph) = picture_size(png);
                let k = (w / pw).min(h / ph);
                let picture = img(image.clone()).flex_none().w(px(pw * k)).h(px(ph * k));
                div().size_full().flex().items_center().justify_center().child(picture).into_any_element()
            }
        }
    }

    /// The size of a picture in pixels.
    pub(super) fn pixels(&self) -> Option<Spot> {
        if let Signature::Picture(png, _) = self { Some(picture_size(png)) } else { None }
    }

    /// How large it is on a page at first, in points.
    pub(super) fn size(&self) -> Spot {
        match self {
            Signature::Drawn(strokes) => {
                let [_, _, w, h] = Self::bounds(strokes);
                ((w + PEN) * ON_PAGE / PAD.0, (h + PEN) * ON_PAGE / PAD.0)
            }
            Signature::Picture(png, _) => {
                let (w, h) = picture_size(png);
                let scale = (ON_PAGE * 0.8 / w).min(ON_PAGE * 0.4 / h);
                (w * scale, h * scale)
            }
        }
    }

    /// Calls `f` with it as something to add to a page, `fit` as large as at first.
    pub(super) fn with_new<R>(&self, middle: Spot, fit: f32, f: impl FnOnce(New) -> R) -> Option<R> {
        match self {
            Signature::Drawn(strokes) => {
                let [left, top, w, h] = Self::bounds(strokes);
                let scale = ON_PAGE / PAD.0 * fit;
                let on_page = |p: &Spot| (middle.0 + (p.0 - left - w / 2.0) * scale, middle.1 + (p.1 - top - h / 2.0) * scale);
                let strokes: Vec<Vec<Spot>> = strokes.iter().map(|s| s.iter().map(on_page).collect()).collect();
                Some(f(New::Drawing { strokes: &strokes, width: tidy_width(PEN * scale), color: INK }))
            }
            Signature::Picture(png, _) => {
                let picture = markup::read_picture(png)?;
                let scale = self.size().0 * fit / picture.width as f32;
                Some(f(New::Picture { shape: around(&picture, middle, scale), picture: &picture }))
            }
        }
    }

    /// For the look of a certificate signature.
    pub(super) fn with_mark<T>(&self, f: impl FnOnce(Option<pdfrond::SignatureMark>) -> T) -> T {
        match self {
            Signature::Drawn(strokes) => f(Some(pdfrond::SignatureMark::Strokes(strokes, PEN))),
            Signature::Picture(png, _) => match markup::read_picture(png) {
                Some(picture) => f(Some(pdfrond::SignatureMark::Picture(&picture))),
                None => f(None),
            },
        }
    }

    pub(super) fn data(&self) -> Vec<u8> {
        match self {
            Signature::Picture(png, _) => png.clone(),
            Signature::Drawn(strokes) => {
                let line = |s: &Vec<Spot>| s.iter().map(|p| format!("{:.1},{:.1}", p.0, p.1)).collect::<Vec<_>>().join(" ");
                strokes.iter().map(line).collect::<Vec<_>>().join("\n").into_bytes()
            }
        }
    }
}

/// The size of a PNG file, which is at its start.
fn picture_size(png: &[u8]) -> Spot {
    let side = |at: usize| png.get(at..at + 4).map_or(1.0, |b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]).max(1) as f32);
    (side(16), side(20))
}

/// Takes the paper away from a picture of a signature, and what is around it. As a PNG file.
fn cut_out(data: &[u8]) -> Option<Vec<u8>> {
    use image::ImageDecoder;
    let mut decoder = image::ImageReader::new(std::io::Cursor::new(data)).with_guessed_format().ok()?.into_decoder().ok()?;
    let orientation = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut picture = image::DynamicImage::from_decoder(decoder).ok()?;
    picture.apply_orientation(orientation);
    if picture.width().max(picture.height()) > MOST {
        picture = picture.resize(MOST, MOST, image::imageops::FilterType::Triangle);
    }
    let mut ink = picture.into_rgba8();
    if ink.pixels().all(|p| p[3] == 255) {
        remove_paper(&mut ink);
    }
    let used = ink.enumerate_pixels().filter(|(_, _, p)| p[3] > 40);
    let edges = used.fold(None, |r: Option<[u32; 4]>, (x, y, _)| {
        let r = r.unwrap_or([x, y, x, y]);
        Some([r[0].min(x), r[1].min(y), r[2].max(x), r[3].max(y)])
    });
    let [left, top, right, bottom] = edges?;
    let ink = image::imageops::crop_imm(&ink, left, top, right - left + 1, bottom - top + 1).to_image();
    let mut png = std::io::Cursor::new(vec![]);
    ink.write_to(&mut png, image::ImageFormat::Png).ok()?;
    Some(png.into_inner())
}

/// Makes what is as light as the paper around it transparent, also in a photo with a shadow over it.
fn remove_paper(picture: &mut image::RgbaImage) {
    let (w, h) = picture.dimensions();
    let block = (w.max(h) / 16).max(8);
    let light = |p: &image::Rgba<u8>| p[0].max(p[1]).max(p[2]);
    // The lightest colour of each block is the paper.
    let paper = image::RgbaImage::from_fn(w.div_ceil(block), h.div_ceil(block), |bx, by| {
        let (xs, ys) = (bx * block..((bx + 1) * block).min(w), by * block..((by + 1) * block).min(h));
        *ys.flat_map(|y| xs.clone().map(move |x| (x, y))).map(|(x, y)| picture.get_pixel(x, y)).max_by_key(|p| light(p)).expect("a block has pixels")
    });
    let paper = image::imageops::resize(&paper, w, h, image::imageops::FilterType::Triangle);
    for (p, paper) in picture.pixels_mut().zip(paper.pixels()) {
        let share = (0..3).map(|i| p[i] as f32 / paper[i].max(1) as f32).fold(1.0, f32::min);
        let alpha = ((0.82 - share) / 0.35).clamp(0.0, 1.0);
        for i in 0..3 {
            // What the ink is without the paper that shines through.
            let ink = (p[i] as f32 - paper[i] as f32 * (1.0 - alpha)) / alpha.max(0.01);
            p[i] = ink.clamp(0.0, 255.0) as u8;
        }
        p[3] = (alpha * 255.0) as u8;
    }
}

/// `scale` is how large the pad is shown.
fn on_pad(at: Point<Pixels>, pad: &Cell<Point<Pixels>>, scale: f32) -> Spot {
    let p = at - pad.get();
    ((f32::from(p.x) / scale).clamp(0.0, PAD.0), (f32::from(p.y) / scale).clamp(0.0, PAD.1))
}

impl Viewer {
    /// The pad is smaller where it does not fit, such as on a phone.
    fn pad_scale(&self) -> f32 {
        ((self.content.0 - 56.0) / PAD.0).clamp(0.3, 1.0)
    }

    pub(super) fn make_signature(&mut self, cx: &mut Context<Self>) {
        self.signing = Some(Signing { new: Signature::Drawn(vec![]), by_picture: false, drawing: false, pad: Default::default() });
        cx.notify();
    }

    pub(super) fn close_signing(&mut self, cx: &mut Context<Self>) {
        self.signing = None;
        self.leave_empty_shelf(cx);
        cx.notify();
    }

    fn sign_with_picture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = platform::choose(platform::Files::Pictures, window, cx);
        cx.spawn(async move |this, cx| {
            let chosen = match chosen.await {
                Ok(Some(file)) => file,
                Ok(None) => return,
                Err(e) => return drop(this.update(cx, |this, cx| this.say(e, cx))),
            };
            let picture = cx.background_executor().spawn(async move { cut_out(&chosen.data).ok_or(chosen.name) }).await;
            let _ = this.update(cx, |this, cx| {
                match (picture, &mut this.signing) {
                    (Ok(png), Some(signing)) => (signing.new, signing.by_picture) = (Signature::picture(png), true),
                    (Err(name), _) => this.say(format!("No signature found in {name}"), cx),
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn clear_signature(&mut self, cx: &mut Context<Self>) {
        if let Some(signing) = &mut self.signing {
            signing.new = Signature::Drawn(vec![]);
        }
        cx.notify();
    }

    /// Saves the new one, which then follows the mouse to where it should go.
    fn add_new_signature(&mut self, cx: &mut Context<Self>) {
        let Some(signing) = self.signing.take_if(|s| !s.new.is_blank()) else { return };
        self.put_on_shelf(Thing::Signature(signing.new), cx);
    }

    fn draw_signature(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        let scale = self.pad_scale();
        let Some(signing) = &mut self.signing else { return };
        let p = on_pad(e.position, &signing.pad, scale);
        if let Signature::Drawn(strokes) = &mut signing.new
            && let Some(stroke) = strokes.last_mut()
            && stroke.last().is_none_or(|l| (l.0 - p.0).hypot(l.1 - p.1) > 1.5)
        {
            stroke.push(p);
            cx.notify();
        }
    }

    /// Takes back the last line of a signature that is being drawn.
    pub(super) fn undo_stroke(&mut self, cx: &mut Context<Self>) {
        if let Some(signing) = &mut self.signing
            && let Signature::Drawn(strokes) = &mut signing.new
        {
            signing.drawing = false;
            strokes.pop();
            cx.notify();
        }
    }

    fn end_stroke(&mut self, cx: &mut Context<Self>) {
        if let Some(signing) = &mut self.signing {
            signing.drawing = false;
            cx.notify();
        }
    }

    pub(super) fn signature_panel(&self, t: Theme, cx: &mut Context<Self>) -> Option<Div> {
        let signing = self.signing.as_ref()?;
        let panel = Self::panel(t).w(px(PAD.0 * self.pad_scale() + 40.0));
        let panel = self.new_signature(signing, panel, t, cx);
        let panel = panel.occlude();
        let drawing = signing.drawing;
        Some(Self::over_pages().child(panel).when(drawing, |d| d.child(super::color::follow(cx, Self::draw_signature, Self::end_stroke))))
    }

    fn new_signature(&self, signing: &Signing, panel: Div, t: Theme, cx: &mut Context<Self>) -> Div {
        let new = &signing.new;
        let (blank, k) = (new.is_blank(), self.pad_scale());
        let hint = |text: &'static str| {
            div().size_full().flex().items_center().justify_center().child(div().text_color(black().opacity(0.45)).child(text)).into_any_element()
        };
        let shown = match new {
            Signature::Drawn(_) if signing.by_picture => {
                let choose = text_button("signature-picture", "Choose picture...", false, t);
                let choose = choose.on_click(cx.listener(|this, _, window, cx| this.sign_with_picture(window, cx)));
                div().size_full().flex().items_center().justify_center().bg(t.panel).child(choose).into_any_element()
            }
            Signature::Drawn(_) if blank => hint("Draw your signature here"),
            Signature::Drawn(strokes) => {
                let strokes = strokes.clone();
                lines(move |at| strokes.iter().map(|s| s.iter().map(|p| at((p.0 * k, p.1 * k))).collect()).collect(), PEN * k, markup::color(INK))
            }
            picture => picture.draw((PAD.0 * k, PAD.1 * k)),
        };
        let pad = signing.pad.clone();
        let draws = !signing.by_picture;
        // White like a page, also in dark mode.
        let area = div()
            .id("signature")
            .relative()
            .w(px(PAD.0 * k))
            .h(px(PAD.1 * k))
            .rounded(px(6.0))
            .overflow_hidden()
            .bg(white())
            .border_1()
            .border_color(t.line)
            .when(draws, |d| d.cursor(CursorStyle::Crosshair))
            .child(canvas(move |area, _, _| pad.set(area.origin), |_, _, _, _| ()).absolute().size_full())
            .child(shown)
            .when(draws, |d| {
                d.child(crate::touch::handle(crate::touch::Hold::Touch, |_, _| true)).on_mouse_down(MouseButton::Left, cx.listener(|this, e: &MouseDownEvent, _, cx| {
                    let scale = this.pad_scale();
                    let Some(signing) = &mut this.signing else { return };
                    let p = on_pad(e.position, &signing.pad, scale);
                    if let Signature::Drawn(strokes) = &mut signing.new {
                        strokes.push(vec![p]);
                        signing.drawing = true;
                        cx.notify();
                    }
                }))
            });
        let this = cx.entity();
        let tabs = options(&[(false, "Draw"), (true, "Picture")], signing.by_picture, t, move |by_picture, _, cx| {
            this.update(cx, |this, cx| {
                if let Some(signing) = this.signing.as_mut().filter(|s| s.by_picture != by_picture) {
                    (signing.new, signing.by_picture) = (Signature::Drawn(vec![]), by_picture);
                    cx.notify();
                }
            });
        });
        panel
            .child(Self::panel_title("New signature"))
            .child(tabs)
            .child(area)
            .child(
                div()
                    .flex()
                    .gap_2()
                    // Where there is no room, they go on below.
                    .flex_wrap()
                    .justify_end()
                    .child(
                        text_button("signature-clear", "Clear", false, t)
                            .when(blank, |d| d.opacity(0.4))
                            .on_click(cx.listener(|this, _, _, cx| this.clear_signature(cx))),
                    )
                    .child(div().flex_1())
                    .child(text_button("signature-cancel", "Cancel", false, t).on_click(cx.listener(|this, _, _, cx| this.close_signing(cx))))
                    .child(
                        text_button("signature-add", "Save and place", true, t)
                            .when(blank, |d| d.opacity(0.4))
                            .on_click(cx.listener(|this, _, _, cx| this.add_new_signature(cx))),
                    ),
            )
    }

    /// Cards to choose how a certificate signature looks. `None` is only the name and date.
    pub(super) fn signature_choices(saved: &[Signature], chosen: Option<usize>, t: Theme, cx: &mut Context<Self>) -> Div {
        let one = |i: Option<usize>, shown: AnyElement| {
            card(("look", i.map_or(0, |i| i + 1)), t)
                .when(i == chosen, |d| d.border_2().border_color(t.accent))
                .when(i != chosen, |d| d.hover(|s| s.border_color(t.accent)))
                .child(shown)
                .on_click(cx.listener(move |this, _, _, cx| this.choose_look(i, cx)))
        };
        let text = div().size_full().flex().flex_col().items_center().justify_center().text_size(px(12.0)).text_color(black().opacity(0.7));
        let plain = one(None, text.child("Name").child("and date").into_any_element());
        let marks = saved.iter().enumerate().map(|(i, s)| one(Some(i), s.draw(CARD)));
        div().flex().flex_wrap().gap(px(9.0)).child(plain).children(marks)
    }
}

/// White like a page, also in dark mode.
pub(super) fn card(id: impl Into<ElementId>, t: Theme) -> Stateful<Div> {
    let card = div().id(id).relative().w(px(CARD.0)).h(px(CARD.1)).rounded(px(6.0)).overflow_hidden();
    card.bg(white()).border_1().border_color(t.line)
}

pub(super) fn small_button(id: impl Into<ElementId>, label: &'static str, t: Theme) -> Stateful<Div> {
    let button = div().id(id).px_2().py(px(2.0)).rounded(px(5.0)).text_size(px(12.0)).child(label);
    button.bg(t.field).border_1().border_color(t.line).hover(|s| s.bg(t.hover))
}

#[cfg(test)]
mod tests {
    use super::{Signature, cut_out};

    #[test]
    fn keeps_a_drawn_signature() {
        let strokes = vec![vec![(1.0, 2.5), (30.0, 40.0)], vec![(9.0, 9.0)]];
        let Some(Signature::Drawn(read)) = Signature::read(Signature::Drawn(strokes.clone()).data()) else { panic!() };
        assert_eq!(read, strokes);
        assert!(Signature::read(b"1,2 nonsense".to_vec()).is_none());
        assert!(Signature::read(b"1,2 1e9,3".to_vec()).is_none());
        assert!(Signature::read(vec![]).is_none());
    }

    #[test]
    fn takes_the_paper_away() {
        // Blue ink on paper that gets darker to the right.
        let photo = image::RgbImage::from_fn(400, 200, |x, y| {
            let paper = 250 - (x / 4) as u8;
            if (100..300).contains(&x) && (90..100).contains(&y) { image::Rgb([20, 30, 120]) } else { image::Rgb([paper; 3]) }
        });
        let mut file = std::io::Cursor::new(vec![]);
        photo.write_to(&mut file, image::ImageFormat::Png).unwrap();
        let ink = image::load_from_memory(&cut_out(file.get_ref()).unwrap()).unwrap().into_rgba8();
        assert_eq!(ink.dimensions(), (200, 10));
        let p = ink.get_pixel(100, 5);
        assert!(p[3] > 240 && p[2] > p[0], "{p:?}");
        let blank = image::RgbImage::from_pixel(50, 50, image::Rgb([240; 3]));
        let mut file = std::io::Cursor::new(vec![]);
        blank.write_to(&mut file, image::ImageFormat::Png).unwrap();
        assert!(cut_out(file.get_ref()).is_none());
    }
}
