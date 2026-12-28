//! Fingers. GPUI makes a click of a tap and scrolls with a finger that moves. This is for dragging things with one.
//!
//! What can be dragged takes the finger with `handle`, and from then on gets the events of a mouse.
use gpui::*;

/// Passes an event on as one of the mouse, once the one at hand is dealt with.
fn send(event: impl InputEvent, window: &Window, cx: &mut App) {
    let event = event.to_platform_input();
    window.defer(cx, move |window, cx| {
        window.dispatch_event(event, cx);
    });
}

fn press(at: Point<Pixels>, window: &mut Window, cx: &mut App) {
    // Which takes the finger.
    window.prevent_default();
    send(MouseDownEvent { button: MouseButton::Left, position: at, click_count: 1, ..Default::default() }, window, cx);
}

/// How a finger takes hold of something.
#[derive(Clone, Copy, PartialEq)]
pub enum Hold {
    /// At once.
    Touch,
    /// After staying on it for half a second, so that moving at once still scrolls.
    Long,
}

/// Goes into what can be dragged, as its last child. `wanted` tells whether it can be from a place.
pub fn handle(hold: Hold, wanted: impl Fn(Point<Pixels>, &mut App) -> bool + 'static) -> impl IntoElement {
    let paint = move |_: Bounds<Pixels>, area: Hitbox, window: &mut Window, _: &mut App| {
        let start = move |phase: TouchPhase, at: Point<Pixels>, pass: DispatchPhase, window: &mut Window, cx: &mut App| {
            let free = phase == TouchPhase::Started && pass == DispatchPhase::Bubble && !window.default_prevented();
            if free && area.is_hovered(window) && wanted(at, cx) {
                press(at, window, cx);
            }
        };
        match hold {
            Hold::Touch => window.on_mouse_event(move |e: &TouchDragEvent, pass, window, cx| start(e.phase, e.start_position, pass, window, cx)),
            Hold::Long => window.on_mouse_event(move |e: &LongPressEvent, pass, window, cx| start(e.phase, e.start_position, pass, window, cx)),
        }
    };
    canvas(|area, window, _| window.insert_hitbox(area, HitboxBehavior::Normal), paint).absolute().top_0().left_0().size_full()
}

/// Passes on what fingers that were taken do. Once in the window. `cancelled` is for when a second finger comes, which is no longer dragging.
pub fn follow(cancelled: impl Fn(&mut App) + 'static) -> impl IntoElement {
    let paint = move |_: Bounds<Pixels>, _: (), window: &mut Window, _: &mut App| {
        let follow = std::rc::Rc::new(move |phase: TouchPhase, at: Point<Pixels>, pass: DispatchPhase, window: &mut Window, cx: &mut App| {
            if pass != DispatchPhase::Capture {
                return;
            }
            match phase {
                TouchPhase::Started => {}
                TouchPhase::Moved => send(MouseMoveEvent { position: at, pressed_button: Some(MouseButton::Left), ..Default::default() }, window, cx),
                TouchPhase::Ended | TouchPhase::Cancelled => {
                    if phase == TouchPhase::Cancelled {
                        cancelled(cx);
                    }
                    send(MouseUpEvent { button: MouseButton::Left, position: at, click_count: 1, ..Default::default() }, window, cx);
                }
            }
        });
        let other = follow.clone();
        window.on_mouse_event(move |e: &TouchDragEvent, pass, window, cx| follow(e.phase, e.position, pass, window, cx));
        window.on_mouse_event(move |e: &LongPressEvent, pass, window, cx| other(e.phase, e.position, pass, window, cx));
    };
    canvas(|_, _, _| (), paint).absolute().size_0()
}
