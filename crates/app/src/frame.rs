//! The window's own title bar buttons, border and shadow, for desktops that leave them to the app, such as GNOME.
use crate::style::{Look, Theme, icon_button};
use gpui::{prelude::FluentBuilder, *};

/// The width of the shadow, which is also where the window can be resized.
const SHADOW: Pixels = px(12.0);
const ROUNDING: Pixels = px(10.0);
const BORDER: Pixels = px(1.0);

/// Space taken around the content.
fn insets(window: &Window) -> Edges<Pixels> {
    let Some(t) = tiling(window) else { return Edges::default() };
    let side = |tiled: bool| if tiled { px(0.0) } else { SHADOW };
    Edges { top: side(t.top), right: side(t.right), bottom: side(t.bottom), left: side(t.left) }
}

/// Which sides touch the screen edge or another window, or nothing if the system draws the frame.
fn tiling(window: &Window) -> Option<Tiling> {
    match window.window_decorations() {
        Decorations::Server => None,
        Decorations::Client { .. } if window.is_maximized() || window.is_fullscreen() => Some(Tiling::tiled()),
        Decorations::Client { tiling } => Some(tiling),
    }
}

/// Where the content of the window is.
pub fn content(window: &Window) -> Bounds<Pixels> {
    let (i, size) = (insets(window), window.viewport_size());
    let line = |inset: Pixels| if inset > px(0.0) { inset + BORDER } else { inset };
    let (left, top) = (line(i.left), line(i.top));
    Bounds::new(point(left, top), gpui::size(size.width - left - line(i.right), size.height - top - line(i.bottom)))
}

/// Rounds the top corners of whatever is at the top of the window.
pub fn round_top<E: Styled>(element: E, window: &Window) -> E {
    let Some(t) = tiling(window) else { return element };
    let inner = ROUNDING - BORDER;
    let element = if t.top || t.left { element } else { element.rounded_tl(inner) };
    if t.top || t.right { element } else { element.rounded_tr(inner) }
}

fn edge_at(p: Point<Pixels>, window: &Window) -> Option<ResizeEdge> {
    let (i, size) = (insets(window), window.viewport_size());
    // Corners are larger than the shadow is wide, or they would be hard to hit.
    let corner = SHADOW * 2.0;
    let (left, right) = (p.x < i.left, p.x > size.width - i.right);
    let (top, bottom) = (p.y < i.top, p.y > size.height - i.bottom);
    if !(left || right || top || bottom) {
        return None;
    }
    let near_left = i.left > px(0.0) && p.x < corner;
    let near_right = i.right > px(0.0) && p.x > size.width - corner;
    let near_top = i.top > px(0.0) && p.y < corner;
    let near_bottom = i.bottom > px(0.0) && p.y > size.height - corner;
    Some(match () {
        _ if near_top && near_left => ResizeEdge::TopLeft,
        _ if near_top && near_right => ResizeEdge::TopRight,
        _ if near_bottom && near_left => ResizeEdge::BottomLeft,
        _ if near_bottom && near_right => ResizeEdge::BottomRight,
        _ if top => ResizeEdge::Top,
        _ if bottom => ResizeEdge::Bottom,
        _ if left => ResizeEdge::Left,
        _ => ResizeEdge::Right,
    })
}

/// Puts the frame around the content of the window.
pub fn around(inner: Div, window: &mut Window, t: Theme) -> Div {
    let Some(tiling) = tiling(window) else { return inner };
    window.set_client_inset(SHADOW);
    let i = insets(window);
    let on_edge = edge_at(window.mouse_position(), window).is_some();
    let cursor = canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        |_, hitbox, window, _| {
            let style = match edge_at(window.mouse_position(), window) {
                Some(ResizeEdge::Top | ResizeEdge::Bottom) => CursorStyle::ResizeUpDown,
                Some(ResizeEdge::Left | ResizeEdge::Right) => CursorStyle::ResizeLeftRight,
                Some(ResizeEdge::TopLeft | ResizeEdge::BottomRight) => CursorStyle::ResizeUpLeftDownRight,
                Some(ResizeEdge::TopRight | ResizeEdge::BottomLeft) => CursorStyle::ResizeUpRightDownLeft,
                None => return,
            };
            window.set_cursor_style(style, &hitbox);
        },
    );
    let shadow = |alpha: f32, y: f32, blur: f32| BoxShadow {
        color: black().opacity(alpha),
        offset: point(px(0.0), px(y)),
        blur_radius: px(blur),
        spread_radius: px(0.0),
        inset: false,
    };
    let framed = div()
        .size_full()
        .when(i.top > px(0.0), |d| d.border_t(BORDER))
        .when(i.bottom > px(0.0), |d| d.border_b(BORDER))
        .when(i.left > px(0.0), |d| d.border_l(BORDER))
        .when(i.right > px(0.0), |d| d.border_r(BORDER))
        .border_color(t.line)
        .when(!(tiling.top || tiling.left), |d| d.rounded_tl(ROUNDING))
        .when(!(tiling.top || tiling.right), |d| d.rounded_tr(ROUNDING))
        .when(!tiling.is_tiled(), |d| d.shadow(vec![shadow(0.22, 2.0, 8.0), shadow(0.12, 0.0, 3.0)]))
        .bg(t.panel)
        .child(inner);
    div()
        .size_full()
        .pt(i.top)
        .pr(i.right)
        .pb(i.bottom)
        .pl(i.left)
        .child(cursor.absolute().top_0().left_0().size_full())
        .on_mouse_move(move |e, window, _| {
            // Also when leaving the edge, or its cursor would stay.
            if on_edge || edge_at(e.position, window).is_some() {
                window.refresh();
            }
        })
        .on_mouse_down(MouseButton::Left, |e, window, _| {
            if let Some(edge) = edge_at(e.position, window) {
                window.start_window_resize(edge);
            }
        })
        .child(framed)
}

/// The minimise, maximise and close buttons for one side of the title bar, as set in the desktop's settings.
pub fn buttons(
    left: bool,
    window: &Window,
    t: Theme,
    cx: &App,
    close: impl Fn(&mut Window, &mut App) + Clone + 'static,
) -> Option<Div> {
    tiling(window)?;
    let layout = cx.button_layout();
    let side = match &layout {
        Some(layout) if left => layout.left.to_vec(),
        Some(layout) => layout.right.to_vec(),
        None if left => vec![],
        None => vec![Some(WindowButton::Minimize), Some(WindowButton::Maximize), Some(WindowButton::Close)],
    };
    let can = window.window_controls();
    let buttons: Vec<_> = side
        .into_iter()
        .flatten()
        .filter_map(|button| match button {
            WindowButton::Minimize => {
                can.minimize.then(|| icon_button("minimize", "Minimise", Look::Normal, t).on_click(|_, w, _| w.minimize_window()))
            }
            WindowButton::Maximize => can.maximize.then(|| {
                let (icon, tip) = if window.is_maximized() { ("restore", "Restore") } else { ("maximize", "Maximise") };
                icon_button(icon, tip, Look::Normal, t).on_click(|_, w, _| w.zoom_window())
            }),
            WindowButton::Close => {
                let close = close.clone();
                Some(icon_button("close", "Close", Look::Normal, t).on_click(move |_, w, cx| close(w, cx)))
            }
        })
        .collect();
    let row = div().flex_none().flex().items_center().gap_1().when(!window.is_window_active(), |d| d.opacity(0.55));
    (!buttons.is_empty()).then(|| if left { row.pr_2() } else { row.pl_2() }.children(buttons))
}

/// The same buttons on Windows, where the system does what they say when they are under the mouse, and shows ways to tile the window.
pub fn caption_buttons(wide: f32, window: &Window, t: Theme) -> Option<Div> {
    if !cfg!(windows) || window.is_fullscreen() {
        return None;
    }
    let button = |icon: &'static str, area: WindowControlArea| {
        let close = matches!(area, WindowControlArea::Close);
        let button = div().id(icon).w(px(wide)).h_full().flex().items_center().justify_center().occlude().window_control_area(area);
        button
            .hover(|s| s.bg(if close { rgb(0xc42b1c).into() } else { t.hover }))
            .child(svg().path(icon).size(px(18.0)).text_color(t.text))
    };
    let most = if window.is_maximized() { "restore" } else { "maximize" };
    let all = div().flex_none().h_full().flex().when(!window.is_window_active(), |d| d.opacity(0.55));
    let all = all.child(button("minimize", WindowControlArea::Min)).child(button(most, WindowControlArea::Max));
    Some(all.child(button("close", WindowControlArea::Close)))
}
