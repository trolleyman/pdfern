//! Scrolling with the wheel button: after a press, the pages go where the mouse is from there, the faster the further away it is.
//! It ends with another press, the wheel or Esc, or as soon as the button is let go if it was held to scroll.
use super::*;

/// This close to where the button was pressed, nothing moves.
const STILL: f32 = 12.0;
/// How large the mark for that place is.
const MARK: f32 = 30.0;
const FASTEST: f32 = 20_000.0;

pub(super) struct WheelScroll {
    from: Point<Pixels>,
    /// Whether the button is still down, and has scrolled since.
    held: bool,
    moved: bool,
    last: Option<Instant>,
}

/// Window pixels in a second for how far away the mouse is: slow enough to read close by, and many pages a second far off.
fn speed(away: f32) -> f32 {
    let far = (away.abs() - STILL).max(0.0);
    (far.powf(2.2) * 0.01).min(FASTEST).copysign(away)
}

impl Viewer {
    pub(super) fn wheel_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.document.is_none() || self.drag.is_some() || Settings::of(cx).wheel_button == WheelButton::Off {
            return;
        }
        window.prevent_default();
        self.mouse = e.position;
        self.coast.pages = (0.0, 0.0);
        self.wheel_scroll = Some(WheelScroll { from: e.position, held: true, moved: false, last: None });
        cx.notify();
    }

    /// Whether there was something to end.
    pub(super) fn stop_wheel_scroll(&mut self, cx: &mut Context<Self>) -> bool {
        let was = self.wheel_scroll.take().is_some();
        if was {
            cx.notify();
        }
        was
    }

    /// Goes on by as much as fits the time since the last frame.
    pub(super) fn wheel_scroll_on(&mut self, window: &mut Window) {
        if !window.is_window_active() || self.document.is_none() {
            self.wheel_scroll = None;
        }
        let Some(scroll) = &mut self.wheel_scroll else { return };
        let away = self.mouse - scroll.from;
        let (x, y) = (speed(away.x.into()), speed(away.y.into()));
        if (x, y) == (0.0, 0.0) {
            scroll.last = None;
            return;
        }
        scroll.moved = true;
        let now = Instant::now();
        let seconds = scroll.last.replace(now).map_or(0.0, |last| (now - last).as_secs_f32().min(0.1));
        self.scroll_by(x * seconds, y * seconds);
        window.request_animation_frame();
    }

    /// The mark, on something that takes everything the mouse does until it ends.
    pub(super) fn draw_wheel_scroll(&self, t: Theme, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let from = self.wheel_scroll.as_ref()?.from;
        let place = from - point(px(self.corner.0), px(self.corner.1));
        let arrow = |icon: &'static str| svg().path(icon).size(px(11.0)).text_color(t.text);
        let mark = div().absolute().left(place.x - px(MARK / 2.0)).top(place.y - px(MARK / 2.0)).size(px(MARK)).rounded_full();
        let mark = mark.bg(t.panel).border_1().border_color(t.line).shadow_md().flex().flex_col().items_center().justify_center();
        let mark = mark.child(arrow("up")).child(div().size(px(3.0)).rounded_full().bg(t.text)).child(arrow("down"));
        let all = div().id("wheel-scroll").absolute().top_0().left_0().size_full().occlude().cursor(CursorStyle::Arrow);
        let all = all
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                cx.stop_propagation();
                this.mouse = e.position;
                cx.notify();
            }))
            .on_any_mouse_down(cx.listener(|this, _, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
                this.stop_wheel_scroll(cx);
            }))
            // Such as on a tab.
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.stop_wheel_scroll(cx);
            }))
            .on_mouse_up(MouseButton::Middle, cx.listener(|this, _, _, cx| {
                if let Some(scroll) = &mut this.wheel_scroll {
                    scroll.held = false;
                    if scroll.moved {
                        this.stop_wheel_scroll(cx);
                    }
                }
            }))
            .on_scroll(cx.listener(|this, _: &ScrollEvent, _, cx| {
                cx.stop_propagation();
                this.stop_wheel_scroll(cx);
            }));
        Some(deferred(all.child(mark)).with_priority(9))
    }
}

#[cfg(test)]
mod tests {
    use super::speed;

    #[test]
    fn is_slow_close_by_and_fast_far_away() {
        assert_eq!((speed(5.0), speed(-12.0)), (0.0, 0.0));
        assert!(speed(40.0) > 5.0 && speed(40.0) < 60.0, "{}", speed(40.0));
        assert!(speed(-300.0) < -1500.0 && speed(5000.0) == 20_000.0);
    }
}
