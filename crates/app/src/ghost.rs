//! A small picture of a tab in a window of its own, which follows the mouse while the tab is dragged out of its window.
use crate::style::Theme;
use gpui::{prelude::FluentBuilder, *};
use std::sync::Arc;

const WIDE: f32 = 220.0;
const HIGH: f32 = 170.0;
/// Where the mouse holds it.
const GRIP: (f32, f32) = (60.0, 16.0);

pub struct Ghost {
    name: String,
    page: Option<Arc<RenderImage>>,
}

impl Render for Ghost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::of(window, cx);
        let title = div().h(px(32.0)).flex_none().px_3().flex().items_center().child(div().truncate().child(self.name.clone()));
        let page = div().flex_1().min_h_0().bg(t.desk).flex().justify_center().overflow_hidden().pt_2();
        div()
            .size_full()
            .flex()
            .flex_col()
            .rounded(px(8.0))
            .overflow_hidden()
            .bg(t.panel)
            .border_1()
            .border_color(t.line)
            .text_size(px(13.0))
            .text_color(t.text)
            .opacity(0.92)
            .child(title)
            .child(page.when_some(self.page.clone(), |d, page| d.child(img(ImageSource::Render(page)).w(px(150.0)).object_fit(ObjectFit::ScaleDown))))
    }
}

/// Whether windows can be moved here. Wayland does not let programs do that, and X11 has no code for it yet.
pub const WORKS: bool = cfg!(any(target_os = "macos", windows));

/// Opens one at the mouse, whose place in the coordinates of windows is `at`.
pub fn open(name: String, page: Option<Arc<RenderImage>>, at: Point<Pixels>, cx: &mut App) -> Task<gpui::Result<WindowHandle<Ghost>>> {
    let bounds = Bounds::new(at - point(px(GRIP.0), px(GRIP.1)), size(px(WIDE), px(HIGH)));
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: None,
        focus: false,
        kind: WindowKind::PopUp,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        window_background: WindowBackgroundAppearance::Transparent,
        ..Default::default()
    };
    cx.open_window(options, move |window, cx| {
        prepare(window);
        cx.new(|cx: &mut Context<Ghost>| {
            // It never outlives the drag, whatever happens to the window that the tab is from.
            cx.spawn_in(window, async move |this, cx| {
                loop {
                    cx.background_executor().timer(CHECK).await;
                    let there = this.update_in(cx, |_, window, _| {
                        if !is_pressed() {
                            window.remove_window();
                        }
                    });
                    if there.is_err() {
                        return;
                    }
                }
            })
            .detach();
            Ghost { name, page }
        })
    })
}

/// How often to look whether the mouse is still held.
const CHECK: std::time::Duration = std::time::Duration::from_millis(250);

/// Closes all that are open. There should only be one.
pub fn close_all(cx: &mut App) {
    for ghost in cx.windows().into_iter().filter_map(|w| w.downcast::<Ghost>()) {
        let _ = ghost.update(cx, |_, window, _| window.remove_window());
    }
}

/// Whether the left mouse button is down, in whatever program.
#[cfg(target_os = "macos")]
fn is_pressed() -> bool {
    use objc2::{class, msg_send};
    // SAFETY: a plain question to the system.
    let buttons: usize = unsafe { msg_send![class!(NSEvent), pressedMouseButtons] };
    buttons & 1 != 0
}

#[cfg(windows)]
fn is_pressed() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
    // SAFETY: plain questions to the system. It means the buttons themselves, which can be swapped.
    unsafe { [VK_LBUTTON, VK_RBUTTON].iter().any(|key| GetAsyncKeyState(key.0 as i32) < 0) }
}

#[cfg(not(any(target_os = "macos", windows)))]
fn is_pressed() -> bool {
    true
}

/// The mouse goes through it, to whatever is below.
#[cfg(target_os = "macos")]
fn prepare(window: &Window) {
    use objc2::{msg_send, rc::Retained, runtime::AnyObject};
    let Some(view) = crate::macos::drag::view(window) else { return };
    // SAFETY: on the main thread, with the view of a window that is open.
    unsafe {
        let window: Option<Retained<AnyObject>> = msg_send![&*view, window];
        if let Some(window) = window {
            let _: () = msg_send![&*window, setIgnoresMouseEvents: true];
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn prepare(_: &Window) {}

/// Moves a whole window with the mouse, which holds it at a point of it. It can not be seen while it is `hidden`, but still
/// gets what the mouse does.
#[cfg(target_os = "macos")]
pub fn carry(window: &Window, grip: Point<Pixels>, hidden: bool, cx: &mut App) {
    use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};
    use objc2_core_foundation::CGPoint;
    let Some(view) = crate::macos::drag::view(window) else { return };
    let (x, y) = (f32::from(grip.x) as f64, f32::from(grip.y) as f64);
    cx.spawn(async move |_| {
        // SAFETY: on the main thread. The view is kept, and has no window any more once that is closed.
        unsafe {
            let window: Option<Retained<AnyObject>> = msg_send![&*view, window];
            let mouse: CGPoint = msg_send![class!(NSEvent), mouseLocation];
            if let Some(window) = window {
                let _: () = msg_send![&*window, setFrameTopLeftPoint: CGPoint { x: mouse.x - x, y: mouse.y + y }];
                let _: () = msg_send![&*window, setAlphaValue: if hidden { 0.0f64 } else { 1.0 }];
            }
        }
    })
    .detach();
}

/// It stays where it is, and the tab only goes to other windows.
#[cfg(not(target_os = "macos"))]
pub fn carry(_: &Window, _: Point<Pixels>, _: bool, _: &mut App) {}

/// Puts it where the mouse is now. Not while GPUI handles an event, which moving a window makes more of.
#[cfg(target_os = "macos")]
pub fn follow(ghost: WindowHandle<Ghost>, cx: &mut App) {
    use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};
    use objc2_core_foundation::CGPoint;
    let Ok(Some(view)) = ghost.update(cx, |_, window, _| crate::macos::drag::view(window)) else { return };
    cx.spawn(async move |_| {
        // SAFETY: on the main thread. The view is kept, and has no window any more once that is closed.
        unsafe {
            let window: Option<Retained<AnyObject>> = msg_send![&*view, window];
            let mouse: CGPoint = msg_send![class!(NSEvent), mouseLocation];
            if let Some(window) = window {
                let corner = CGPoint { x: mouse.x - GRIP.0 as f64, y: mouse.y + GRIP.1 as f64 };
                let _: () = msg_send![&*window, setFrameTopLeftPoint: corner];
            }
        }
    })
    .detach();
}

#[cfg(windows)]
pub fn follow(ghost: WindowHandle<Ghost>, cx: &mut App) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::Foundation::{HWND, POINT};
    use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos};
    let handle = ghost.update(cx, |_, window, _| {
        let RawWindowHandle::Win32(handle) = HasWindowHandle::window_handle(window).ok()?.as_raw() else { return None };
        Some((handle.hwnd.get(), window.scale_factor()))
    });
    let Ok(Some((handle, scale))) = handle else { return };
    cx.spawn(async move |_| {
        let mut mouse = POINT::default();
        // SAFETY: a handle of a window that is closed by now is refused.
        unsafe {
            if GetCursorPos(&mut mouse).is_ok() {
                let (x, y) = (mouse.x - (GRIP.0 * scale) as i32, mouse.y - (GRIP.1 * scale) as i32);
                let _ = SetWindowPos(HWND(handle as *mut _), None, x, y, 0, 0, SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOZORDER);
            }
        }
    })
    .detach();
}

#[cfg(not(any(target_os = "macos", windows)))]
pub fn follow(_: WindowHandle<Ghost>, _: &mut App) {}
