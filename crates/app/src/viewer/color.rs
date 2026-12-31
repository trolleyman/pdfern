//! Choosing any colour, with the mouse or by its number.
use super::markup::color;
use super::*;
use crate::settings::MOST_COLORS;
use pdfrond::Rgb;
use std::cell::Cell;
use std::rc::Rc;

const SQUARE: (f32, f32) = (220.0, 130.0);
const STRIP: f32 = 14.0;

pub(super) struct Picker {
    /// For what is chosen on the page, or else for what is made next.
    chosen: bool,
    /// For the inside of a figure rather than its line.
    inside: bool,
    /// From 0 to 1. The square shows the last two.
    hue: f32,
    strength: f32,
    light: f32,
    opacity: f32,
    held: Option<Part>,
    /// Whether another colour was picked since it opened.
    changed: bool,
    /// The colour when the mouse button went down.
    before: Rgb,
    opacity_before: f32,
    square: Rc<Cell<Point<Pixels>>>,
    strip: Rc<Cell<Point<Pixels>>>,
    opacity_strip: Rc<Cell<Point<Pixels>>>,
}

#[derive(Clone, Copy, PartialEq)]
enum Part {
    Square,
    Strip,
    Opacity,
}

fn to_rgb(hue: f32, strength: f32, light: f32) -> Rgb {
    [5.0, 3.0, 1.0].map(|n| {
        let k = (n + hue * 6.0) % 6.0;
        ((light - light * strength * k.min(4.0 - k).clamp(0.0, 1.0)) * 255.0).round() as u8
    })
}

/// Hue, strength and light.
fn from_rgb(c: Rgb) -> (f32, f32, f32) {
    let [r, g, b] = c.map(|v| v as f32 / 255.0);
    let (most, least) = (r.max(g).max(b), r.min(g).min(b));
    let range = most - least;
    let hue = match () {
        _ if range == 0.0 => 0.0,
        _ if most == r => ((g - b) / range).rem_euclid(6.0),
        _ if most == g => (b - r) / range + 2.0,
        _ => (r - g) / range + 4.0,
    };
    (hue / 6.0, if most > 0.0 { range / most } else { 0.0 }, most)
}

pub(super) fn number(c: Rgb) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

/// A colour as `#1f5fbf`, or as how much red, green and blue it has, such as `31, 95, 191`.
pub(super) fn from_number(text: &str) -> Option<Rgb> {
    let inner = text.trim().trim_start_matches("rgb").trim_matches(['(', ')']);
    let parts: Vec<&str> = inner.split([',', ' ', ';']).filter(|p| !p.is_empty()).collect();
    if parts.len() > 1 {
        let parts: Vec<u8> = parts.iter().map(|p| p.parse().ok()).collect::<Option<_>>()?;
        return parts.try_into().ok();
    }
    let digits = text.trim().trim_start_matches('#');
    let digits = match digits.len() {
        3 => digits.chars().flat_map(|c| [c, c]).collect(),
        6 => digits.to_string(),
        _ => return None,
    };
    if !digits.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let n = u32::from_str_radix(&digits, 16).ok()?;
    Some([(n >> 16) as u8, (n >> 8) as u8, n as u8])
}

/// The colour that is meant by the middle one of 5 by 5 pixels. The edges of letters are paler than they are, so on one it is what
/// stands out the most from what is around it.
fn meant(rgba: &[u8]) -> Option<Rgb> {
    let all: Vec<Rgb> = rgba.chunks_exact(4).map(|p| [p[0], p[1], p[2]]).collect();
    let middle = *all.get(12)?;
    let around = *all.iter().max_by_key(|c| all.iter().filter(|o| o == c).count())?;
    let apart = |c: &Rgb| (0..3).map(|i| (c[i] as i32 - around[i] as i32).pow(2)).sum::<i32>();
    // In a photo no colour is there often.
    let is_plain = all.iter().filter(|c| **c == around).count() >= 6;
    if middle == around || !is_plain { Some(middle) } else { all.into_iter().max_by_key(apart) }
}

impl Viewer {
    /// Opens or closes it. It starts with the custom colour that is known, which is then used.
    pub(super) fn toggle_picker(&mut self, chosen: bool, custom: Option<(Rgb, f32)>, _: &mut Window, cx: &mut Context<Self>) {
        let open = self.markup.picker.as_ref().map(|p| p.chosen);
        self.close_picker(cx);
        if open != Some(chosen)
            && let Some(now) = self.text_color(cx).filter(|_| chosen).or_else(|| self.color_now(chosen))
        {
            let used = (now, self.opacity_now(chosen));
            let (now, opacity) = custom.unwrap_or((now, 1.0));
            if custom.is_some_and(|c| c != used) {
                self.use_color(chosen, now, opacity, cx);
            }
            let (hue, strength, light) = from_rgb(now);
            let (square, strip, opacity_strip) = Default::default();
            self.markup.picker =
                Some(Picker { chosen, inside: self.markup.for_inside(), hue, strength, light, opacity, held: None, changed: false, before: now, opacity_before: opacity, square, strip, opacity_strip });
            self.color_field.update(cx, |f, cx| f.set_text(number(now), cx));
        }
        cx.notify();
    }

    /// Puts a colour first among those that were used before.
    fn remember_color(&mut self, c: Rgb, opacity: f32, cx: &mut Context<Self>) {
        let one = (c, (opacity * 100.0).round() as u8);
        if Settings::of(cx).colors.first() == Some(&one) {
            return;
        }
        let kept = Settings::change(cx, |s| {
            s.colors.retain(|c| *c != one);
            s.colors.insert(0, one);
            s.colors.truncate(MOST_COLORS);
        });
        if let Err(e) = kept {
            self.say(e, cx);
        }
    }

    pub(super) fn color_event(&mut self, _: &Entity<Field>, event: &FieldEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            FieldEvent::Tab { .. } => {}
            FieldEvent::Changed => {}
            FieldEvent::Enter { .. } => {
                let Some(c) = from_number(self.color_field.read(cx).text()) else {
                    return self.say("Enter a colour like #1f5fbf or 31, 95, 191", cx);
                };
                if let Some(picker) = self.markup.picker.take() {
                    self.use_color(picker.chosen, c, picker.opacity, cx);
                    self.remember_color(c, picker.opacity, cx);
                }
                self.refocus(window, cx);
            }
            FieldEvent::Escape => {
                self.close_picker(cx);
                self.refocus(window, cx);
            }
        }
    }

    /// A press while a colour is to be taken from the page. Whether it was for that.
    pub(super) fn drop_at(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(chosen) = self.markup.dropper.take() else { return false };
        cx.notify();
        let (page, x, y) = self.point_on_page(at);
        let (w, h) = self.sizes[page];
        let inside = (0.0..w).contains(&x) && (0.0..h).contains(&y);
        // As it is shown, since thin lines are paler in a small picture.
        let scale = self.zoom * self.pixels;
        let area = [((x * scale) as u32).saturating_sub(2), ((y * scale) as u32).saturating_sub(2), 5, 5];
        let seen = self.document.as_ref().filter(|_| inside).and_then(|d| d.render_area(page, scale, area).ok());
        if let Some(c) = seen.and_then(|r| meant(&r.rgba)) {
            self.use_color(chosen, c, 1.0, cx);
            self.remember_color(c, 1.0, cx);
        }
        self.refocus(window, cx);
        true
    }

    fn pick_at(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(picker) = &mut self.markup.picker else { return };
        let share = |from: &Cell<Point<Pixels>>| {
            let p = at - from.get();
            ((f32::from(p.x) / SQUARE.0).clamp(0.0, 1.0), (f32::from(p.y) / SQUARE.1).clamp(0.0, 1.0))
        };
        match picker.held {
            Some(Part::Square) => {
                let (x, y) = share(&picker.square);
                (picker.strength, picker.light) = (x, 1.0 - y);
            }
            Some(Part::Strip) => picker.hue = share(&picker.strip).0,
            Some(Part::Opacity) => {
                // In steps of a hundredth, and never quite invisible.
                picker.opacity = (share(&picker.opacity_strip).0 * 100.0).round().max(5.0) / 100.0;
            }
            None => return,
        }
        picker.changed = true;
        let (chosen, now, opacity) = (picker.chosen, to_rgb(picker.hue, picker.strength, picker.light), picker.opacity);
        self.color_field.update(cx, |f, cx| f.set_text(number(now), cx));
        self.try_color(chosen, now, opacity, cx);
    }

    /// All of the dragging is a single step to undo.
    fn picked(&mut self, cx: &mut Context<Self>) {
        // Text of a page that is being edited goes on being edited.
        if self.markup.picker.as_mut().is_some_and(|p| p.held.take().is_some()) && !self.is_typing_over() && self.repeated.is_none() {
            self.settle(cx);
        }
    }

    /// A colour that is still being dragged does not count.
    pub(super) fn close_picker(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(picker) = self.markup.picker.take() else { return false };
        if picker.held.is_some() {
            if self.is_changing() && !self.is_typing_over() && self.repeated.is_none() {
                self.abandon(cx);
            } else {
                self.use_color(picker.chosen, picker.before, picker.opacity_before, cx);
            }
        } else if picker.changed {
            self.remember_color(to_rgb(picker.hue, picker.strength, picker.light), picker.opacity, cx);
        }
        cx.notify();
        true
    }

    pub(super) fn is_dragging_color(&self) -> bool {
        self.markup.picker.as_ref().is_some_and(|p| p.held.is_some())
    }

    /// Whether the open picker is for the inside of a figure.
    pub(super) fn picks_inside(&self) -> bool {
        self.markup.picker.as_ref().is_some_and(|p| p.inside)
    }

    pub(super) fn is_picking(&self, chosen: bool) -> bool {
        self.markup.picker.as_ref().is_some_and(|p| p.chosen == chosen)
    }

    /// Above or below the button that opened it.
    pub(super) fn color_picker(&self, chosen: bool, opens: markup::Opens, t: Theme, cx: &mut Context<Self>) -> Option<Div> {
        let picker = self.markup.picker.as_ref().filter(|p| p.chosen == chosen)?;
        let is_opaque = if chosen { self.is_typing_over() } else { self.repeated.is_some() };
        let (hue, strength, light, held) = (picker.hue, picker.strength, picker.light, picker.held);
        let area = |part: Part, h: f32, place: Rc<Cell<Point<Pixels>>>, cx: &mut Context<Self>| {
            div()
                .relative()
                .w(px(SQUARE.0))
                .h(px(h))
                .cursor(CursorStyle::Crosshair)
                .child(crate::touch::handle(crate::touch::Hold::Touch, |_, _| true))
                .child(canvas(move |area, _, _| place.set(area.origin), |_, _, _, _| ()).absolute().size_full())
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    if let Some(picker) = &mut this.markup.picker {
                        picker.held = Some(part);
                        picker.before = to_rgb(picker.hue, picker.strength, picker.light);
                        picker.opacity_before = picker.opacity;
                    }
                    this.pick_at(e.position, cx);
                }))
        };
        let knob = |x: f32, y: f32, c: Rgb| {
            let place = div().absolute().left(px(x - 7.0)).top(px(y - 7.0)).size(px(14.0)).rounded_full();
            place.bg(color(c)).border_2().border_color(white()).shadow_md()
        };
        let stop = linear_color_stop;
        let square = area(Part::Square, SQUARE.1, picker.square.clone(), cx)
            .rounded(px(4.0))
            .bg(linear_gradient(90.0, stop(white(), 0.0), stop(color(to_rgb(hue, 1.0, 1.0)), 1.0)))
            .child(div().absolute().size_full().rounded(px(4.0)).bg(linear_gradient(180.0, stop(black().opacity(0.0), 0.0), stop(black(), 1.0))))
            .child(knob(strength * SQUARE.0, (1.0 - light) * SQUARE.1, to_rgb(hue, strength, light)));
        let rainbow = div().absolute().size_full().flex().children((0..6).map(|i| {
            let at = |i: i32| color(to_rgb(i as f32 / 6.0, 1.0, 1.0));
            div().flex_1().h_full().bg(linear_gradient(90.0, stop(at(i), 0.0), stop(at(i + 1), 1.0)))
        }));
        let strip = area(Part::Strip, STRIP, picker.strip.clone(), cx)
            .child(rainbow)
            .child(knob(hue * SQUARE.0, STRIP / 2.0, to_rgb(hue, 1.0, 1.0)));
        let now = color(to_rgb(hue, strength, light));
        let clear = area(Part::Opacity, STRIP, picker.opacity_strip.clone(), cx)
            .child(checks())
            .child(div().absolute().size_full().bg(linear_gradient(90.0, stop(now.opacity(0.0), 0.0), stop(now, 1.0))))
            .child(knob(picker.opacity * SQUARE.0, STRIP / 2.0, to_rgb(hue, strength, light)));
        let percent = format!("{:.0}%", picker.opacity * 100.0);
        let clear = div().flex().flex_col().gap(px(4.0)).text_size(px(12.0)).text_color(t.faint)
            .child(div().flex().justify_between().child("Opacity").child(percent))
            .child(clear);
        let shown = swatch(to_rgb(hue, strength, light), if is_opaque { 1.0 } else { picker.opacity }).size(px(28.0)).flex_none().rounded(px(5.0)).border_1().border_color(t.line);
        let before = Settings::of(cx).colors.clone();
        let before = (!before.is_empty()).then(|| {
            div().flex().gap(px(6.0)).children(before.into_iter().enumerate().map(|(i, (c, percent))| {
                let opacity = percent as f32 / 100.0;
                let hint = if percent < 100 { format!("{} at {percent}%", number(c)) } else { number(c) };
                swatch(c, opacity)
                    .id(("used-color", i))
                    .size(px(22.0))
                    .rounded_full()
                    .border_1()
                    .border_color(t.line)
                    .hover(|s| s.border_color(t.accent))
                    .tooltip(tip(hint))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.markup.picker = None;
                        this.use_color(chosen, c, opacity, cx);
                        this.remember_color(c, opacity, cx);
                    }))
            }))
        });
        let panel = div()
            .p(px(12.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .rounded(px(10.0))
            .bg(t.panel)
            .border_1()
            .border_color(t.line)
            .shadow_lg()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(square)
            .child(strip)
            // Text that is a part of the page is always opaque.
            .when(!is_opaque, |d| d.child(clear))
            .child(
                div().flex().items_center().gap_2().child(shown).child(div().flex_1().min_w_0().child(boxed(&self.color_field, t))).child(
                    icon_button("dropper", "Take a colour from the page", Look::Normal, t).on_click(cx.listener(move |this, _, _, cx| {
                        this.close_picker(cx);
                        this.markup.dropper = Some(chosen);
                        cx.notify();
                    })),
                ),
            )
            .children(before);
        let panel = panel.when(held.is_some(), |d| d.child(follow(cx, |this, e, cx| this.pick_at(e.position, cx), Self::picked)));
        if opens.is_upright() {
            return Some(opens.beside(80.0, panel));
        }
        let up = opens == markup::Opens::Up;
        let corner = if up { Anchor::BottomLeft } else { Anchor::TopLeft };
        let place = div().absolute().left(px(-100.0)).map(|d| if up { d.bottom(px(30.0)) } else { d.top(px(30.0)) });
        Some(place.child(deferred(anchored().anchor(corner).snap_to_window_with_margin(px(8.0)).child(panel))))
    }
}

/// A colour as it looks if something shows through. Without that, it is plain.
pub(super) fn swatch(c: Rgb, opacity: f32) -> Div {
    let half = linear_color_stop;
    if opacity >= 0.995 {
        return div().bg(color(c));
    }
    // One side is opaque, so that the colour can be told as well.
    div().bg(linear_gradient(135.0, half(color(c), 0.5), half(color(c).opacity(opacity), 0.5)))
}

/// Grey and white squares, which stand for nothing being there.
fn checks() -> impl IntoElement {
    let paint = |area: Bounds<Pixels>, _: (), window: &mut Window, _: &mut App| {
        window.paint_quad(fill(area, white()));
        let side = area.size.height / 2.0;
        for column in 0..(f32::from(area.size.width) / f32::from(side)).ceil() as usize {
            let place = area.origin + point(side * column as f32, side * (column % 2) as f32);
            let square = Bounds::new(place, size(side.min(area.right() - place.x), side));
            window.paint_quad(fill(square, rgb(0xc4c4c4)));
        }
    };
    canvas(|_, _, _| (), paint).absolute().size_full()
}

/// Follows the mouse everywhere until its button is let go.
pub(super) fn follow(
    cx: &mut Context<Viewer>,
    moved: fn(&mut Viewer, &MouseMoveEvent, &mut Context<Viewer>),
    released: fn(&mut Viewer, &mut Context<Viewer>),
) -> impl IntoElement {
    let this = cx.entity();
    canvas(
        |_, _, _| (),
        move |_, _, window, _| {
            let other = this.clone();
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    this.update(cx, |this, cx| if e.pressed_button.is_some() { moved(this, e, cx) } else { released(this, cx) });
                }
            });
            window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    other.update(cx, released);
                }
            });
        },
    )
    .absolute()
    .size_0()
}

#[cfg(test)]
mod tests {
    use super::{from_number, from_rgb, meant, number, to_rgb};

    #[test]
    fn takes_the_colour_of_thin_letters() {
        let (paper, edge, ink) = ([255, 255, 255, 255], [160, 200, 250, 255], [20, 115, 232, 255]);
        let column = |x: usize| [paper, paper, edge, ink, paper][x];
        let pixels: Vec<u8> = (0..25).flat_map(|i| column(i % 5)).collect();
        assert_eq!(meant(&pixels), Some([20, 115, 232]));
        let photo: Vec<u8> = (0..25).flat_map(|i| [i * 10, 0, 0, 255]).collect();
        assert_eq!(meant(&photo), Some([120, 0, 0]));
        assert_eq!(meant(&[255; 100]), Some([255; 3]));
    }

    #[test]
    fn converts_colours() {
        assert_eq!(to_rgb(0.0, 1.0, 1.0), [255, 0, 0]);
        assert_eq!(to_rgb(1.0 / 3.0, 1.0, 1.0), [0, 255, 0]);
        assert_eq!(to_rgb(1.0, 1.0, 1.0), [255, 0, 0]);
        for c in [[255, 214, 10], [31, 95, 191], [0, 0, 0], [255; 3], [120, 119, 121], [122, 63, 160]] {
            let (h, s, l) = from_rgb(c);
            assert_eq!(to_rgb(h, s, l), c);
            assert_eq!(from_number(&number(c)), Some(c));
        }
        assert_eq!(from_number(" fa0 "), Some([255, 170, 0]));
        assert_eq!(from_number("31, 95, 191"), Some([31, 95, 191]));
        assert_eq!(from_number("rgb(31 95 191)"), Some([31, 95, 191]));
        assert_eq!((from_number("31, 95"), from_number("31, 95, 256"), from_number("1, 2, 3, 4")), (None, None, None));
        assert_eq!(from_number("#12345"), None);
        assert_eq!(from_number("+12345"), None);
    }
}
