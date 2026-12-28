//! A signature to put on pages, drawn or from a picture. It is kept for the next time.
use super::markup::{Spot, lines};
use super::*;
use crate::settings::signature as store;
use pdfrond_pdf::{New, Rgb};
use std::cell::Cell;
use std::rc::Rc;

/// The size of the pad, in window pixels. A signature that fills it is `ON_PAGE` points wide.
const PAD: Spot = (420.0, 150.0);
const ON_PAGE: f32 = 190.0;
const PEN: f32 = 3.0;
const INK: Rgb = [26, 26, 26];
/// Larger pictures are made smaller.
const MOST: u32 = 1200;

#[derive(Clone)]
enum Signature {
    /// Points on the pad.
    Drawn(Vec<Vec<Spot>>),
    /// A PNG file, and the same to show.
    Picture(Vec<u8>, Arc<Image>),
}

pub(super) struct Signing {
    signature: Signature,
    /// Whether the mouse is drawing.
    drawing: bool,
    /// Where the pad is in the window.
    pad: Rc<Cell<Point<Pixels>>>,
}

impl Signature {
    fn is_blank(&self) -> bool {
        matches!(self, Signature::Drawn(strokes) if strokes.is_empty())
    }

    fn picture(png: Vec<u8>) -> Signature {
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

    fn data(&self) -> Vec<u8> {
        match self {
            Signature::Picture(png, _) => png.clone(),
            Signature::Drawn(strokes) => {
                let line = |s: &Vec<Spot>| s.iter().map(|p| format!("{:.1},{:.1}", p.0, p.1)).collect::<Vec<_>>().join(" ");
                strokes.iter().map(line).collect::<Vec<_>>().join("\n").into_bytes()
            }
        }
    }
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

fn on_pad(at: Point<Pixels>, pad: &Cell<Point<Pixels>>) -> Spot {
    let p = at - pad.get();
    (f32::from(p.x).clamp(0.0, PAD.0), f32::from(p.y).clamp(0.0, PAD.1))
}

impl Viewer {
    pub(super) fn sign(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.document.is_none() {
            return;
        }
        self.pick(None, cx);
        let signature = store::load().and_then(Signature::read).unwrap_or(Signature::Drawn(vec![]));
        self.signing = Some(Signing { signature, drawing: false, pad: Default::default() });
        // So that Escape closes it.
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn close_signing(&mut self, cx: &mut Context<Self>) {
        self.signing = None;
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
                    (Ok(png), Some(signing)) => signing.signature = Signature::picture(png),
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
            signing.signature = Signature::Drawn(vec![]);
        }
        if let Err(e) = store::remove() {
            self.say(format!("Could not remove the signature: {e}"), cx);
        }
        cx.notify();
    }

    fn add_signature(&mut self, cx: &mut Context<Self>) {
        let Some(signing) = self.signing.take_if(|s| !s.signature.is_blank()) else { return };
        match &signing.signature {
            Signature::Drawn(strokes) => {
                let all = || strokes.iter().flatten();
                let side = |f: fn(&Spot) -> f32| {
                    let (least, most) = all().map(f).fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(v), b.max(v)));
                    (least, most - least)
                };
                let ((left, w), (top, h)) = (side(|p| p.0), side(|p| p.1));
                let scale = ON_PAGE / PAD.0;
                let (page, middle, fit) = self.spot_for((w + PEN) * scale, (h + PEN) * scale);
                let scale = scale * fit;
                let on_page = |p: &Spot| (middle.0 + (p.0 - left - w / 2.0) * scale, middle.1 + (p.1 - top - h / 2.0) * scale);
                let strokes: Vec<Vec<Spot>> = strokes.iter().map(|s| s.iter().map(on_page).collect()).collect();
                self.add_chosen(page, New::Drawing { strokes: &strokes, width: PEN * scale, color: INK }, cx);
            }
            Signature::Picture(png, _) => {
                let Some(picture) = markup::read_picture(png) else { return };
                let scale = (ON_PAGE * 0.8 / picture.width as f32).min(ON_PAGE * 0.4 / picture.height as f32);
                self.put_picture(&picture, scale, cx);
            }
        }
        if let Err(e) = store::save(&signing.signature.data()) {
            self.say(format!("Could not save the signature: {e}"), cx);
        }
        cx.notify();
    }

    fn draw_signature(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(signing) = &mut self.signing else { return };
        let p = on_pad(e.position, &signing.pad);
        if let Signature::Drawn(strokes) = &mut signing.signature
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
            && let Signature::Drawn(strokes) = &mut signing.signature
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
        let blank = signing.signature.is_blank();
        let pad = signing.pad.clone();
        let shown = match &signing.signature {
            Signature::Drawn(_) if blank => {
                let hint = div().text_color(black().opacity(0.45)).child("Draw your signature here");
                div().size_full().flex().items_center().justify_center().child(hint).into_any_element()
            }
            Signature::Drawn(strokes) => {
                let strokes = strokes.clone();
                lines(move |at| strokes.iter().map(|s| s.iter().map(|p| at(*p)).collect()).collect(), PEN, markup::color(INK))
            }
            Signature::Picture(png, image) => {
                // Its size is at the start of the file.
                let side = |at: usize| png.get(at..at + 4).map_or(1.0, |b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]).max(1) as f32);
                let (w, h) = (side(16), side(20));
                let scale = ((PAD.0 - 24.0) / w).min((PAD.1 - 24.0) / h);
                let picture = img(image.clone()).flex_none().w(px(w * scale)).h(px(h * scale));
                div().size_full().flex().items_center().justify_center().child(picture).into_any_element()
            }
        };
        // White like a page, also in dark mode.
        let area = div()
            .id("signature")
            .relative()
            .w(px(PAD.0))
            .h(px(PAD.1))
            .rounded(px(6.0))
            .overflow_hidden()
            .bg(white())
            .border_1()
            .border_color(t.line)
            .cursor(CursorStyle::Crosshair)
            .child(canvas(move |area, _, _| pad.set(area.origin), |_, _, _, _| ()).absolute().size_full())
            .child(shown)
            .on_mouse_down(MouseButton::Left, cx.listener(|this, e: &MouseDownEvent, _, cx| {
                let Some(signing) = &mut this.signing else { return };
                let p = on_pad(e.position, &signing.pad);
                if let Signature::Drawn(strokes) = &mut signing.signature {
                    strokes.push(vec![p]);
                    signing.drawing = true;
                    cx.notify();
                }
            }));
        let panel = Self::panel(t)
            .w(px(PAD.0 + 40.0))
            .child(Self::panel_title("Signature"))
            .child(area)
            .child(div().text_color(t.faint).child("Saved on this computer"))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        text_button("signature-picture", "Use a picture...", false, t)
                            .on_click(cx.listener(|this, _, window, cx| this.sign_with_picture(window, cx))),
                    )
                    .child(
                        text_button("signature-clear", "Clear", false, t)
                            .when(blank, |d| d.opacity(0.4))
                            .on_click(cx.listener(|this, _, _, cx| this.clear_signature(cx))),
                    )
                    .child(
                        text_button("signature-certificate", "Certificate...", false, t)
                            .on_click(cx.listener(|this, _, window, cx| this.choose_certificate(window, cx))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        text_button("signature-cancel", "Cancel", false, t)
                            .on_click(cx.listener(|this, _, _, cx| this.close_signing(cx))),
                    )
                    .child(
                        text_button("signature-add", "Add to page", true, t)
                            .when(blank, |d| d.opacity(0.4))
                            .on_click(cx.listener(|this, _, _, cx| this.add_signature(cx))),
                    ),
            );
        let drawing = signing.drawing;
        Some(Self::over_pages().child(panel).when(drawing, |d| d.child(super::color::follow(cx, Self::draw_signature, Self::end_stroke))))
    }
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
