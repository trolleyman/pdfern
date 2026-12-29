//! Dragging a file out of a window. GPUI can only do that for its own kind of drags, and shows no more than an icon.
use super::string;
use gpui::Window;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool};
use objc2::{class, msg_send};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use std::ffi::{CString, c_char};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// What the names of our folders start with. Each has one file, so that this can have any name.
const FOLDER: &str = "pdfrond-drag-";
/// Programs may still read a file long after it was dropped, for example to upload it.
const KEEP: Duration = Duration::from_secs(24 * 60 * 60);

/// Writes a file to drag, into a new folder that only this user can read.
pub fn write(name: &str, data: &[u8]) -> std::io::Result<PathBuf> {
    let folder = tempfile::Builder::new().prefix(FOLDER).tempdir()?;
    let path = folder.path().join(name);
    std::fs::write(&path, data)?;
    let _ = folder.keep();
    Ok(path)
}

/// Whether a file was written for dragging, and so will be deleted.
pub fn is_ours(path: &Path) -> bool {
    let folder = path.parent().and_then(|f| f.file_name());
    folder.is_some_and(|f| f.to_string_lossy().starts_with(FOLDER))
}

/// Deletes the files of drags that are long over.
pub fn clear() {
    clear_in(&std::env::temp_dir(), KEEP);
}

fn clear_in(folder: &Path, keep: Duration) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        // Links are not followed.
        let Ok(about) = entry.metadata() else { continue };
        let old = about.modified().ok().and_then(|m| m.elapsed().ok()).is_some_and(|age| age >= keep);
        if old && about.is_dir() && entry.file_name().to_string_lossy().starts_with(FOLDER) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// What shows at the mouse: a page with twice as many pixels as points.
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// The view that GPUI draws a window in.
pub fn view(window: &Window) -> Option<Retained<AnyObject>> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let RawWindowHandle::AppKit(handle) = HasWindowHandle::window_handle(window).ok()?.as_raw() else { return None };
    // SAFETY: the window is there, and so is its view.
    unsafe { Retained::retain(handle.ns_view.as_ptr().cast()) }
}

/// Lets the system drag a file from the mouse, which has to be pressed. On the main thread, and not within an event of GPUI.
pub fn start(view: &AnyObject, path: &Path, picture: &Picture, count: usize) -> bool {
    const DRAGGED: usize = 6;
    const UP: usize = 2;
    let Ok(path) = CString::new(path.as_os_str().as_bytes()) else { return false };
    // SAFETY: on the main thread, with objects that are checked or never null. The window of GPUI is a source for dragging:
    // it only allows copying in other programs.
    unsafe {
        let buttons: usize = msg_send![class!(NSEvent), pressedMouseButtons];
        let window: Option<Retained<AnyObject>> = msg_send![view, window];
        let Some(window) = window.filter(|_| buttons & 1 != 0) else { return false };
        let at: CGPoint = msg_send![&*window, mouseLocationOutsideOfEventStream];
        let number: isize = msg_send![&*window, windowNumber];
        let event = |kind: usize| -> Option<Retained<AnyObject>> {
            let about: *mut AnyObject = msg_send![class!(NSProcessInfo), processInfo];
            let time: f64 = msg_send![about, systemUptime];
            msg_send![
                class!(NSEvent),
                mouseEventWithType: kind,
                location: at,
                modifierFlags: 0usize,
                timestamp: time,
                windowNumber: number,
                context: std::ptr::null_mut::<AnyObject>(),
                eventNumber: 0isize,
                clickCount: 1isize,
                pressure: 1f32
            ]
        };
        let (Some(dragged), Some(up)) = (event(DRAGGED), event(UP)) else { return false };
        let url: Option<Retained<AnyObject>> = msg_send![
            class!(NSURL),
            fileURLWithFileSystemRepresentation: path.as_ptr().cast::<c_char>(),
            isDirectory: Bool::NO,
            relativeToURL: std::ptr::null_mut::<AnyObject>()
        ];
        let Some(url) = url else { return false };
        let item: *mut AnyObject = msg_send![class!(NSDraggingItem), alloc];
        let item: *mut AnyObject = msg_send![item, initWithPasteboardWriter: &*url];
        let Some(item) = Retained::from_raw(item) else { return false };
        // The mouse holds it where it held the pages in the sidebar.
        let (w, h) = (picture.width as f64 / 2.0, picture.height as f64 / 2.0);
        let image = draw(picture, count);
        let size: CGSize = image.as_ref().map_or(CGSize { width: w, height: h }, |image| msg_send![&**image, size]);
        let frame = CGRect { origin: CGPoint { x: at.x - w / 3.0, y: at.y - h * 0.75 }, size };
        let _: () = msg_send![&*item, setDraggingFrame: frame, contents: image.as_deref()];
        let items: Retained<AnyObject> = msg_send![class!(NSArray), arrayWithObject: &*item];
        let session: *mut AnyObject =
            msg_send![view, beginDraggingSessionWithItems: &*items, event: &*dragged, source: &*window];
        // The system keeps the real one to itself. Without it GPUI would repeat the last movement for as long as the button is down.
        let _: () = msg_send![view, mouseUp: &*up];
        !session.is_null()
    }
}

/// The page as an image of the system, with how many pages there are if there are several.
fn draw(picture: &Picture, count: usize) -> Option<Retained<AnyObject>> {
    /// How large the badge is, half of which sticks out at the corner.
    const BADGE: f64 = 22.0;
    let (width, height) = (picture.width as usize, picture.height as usize);
    if width == 0 || height == 0 || picture.rgba.len() != width * height * 4 {
        return None;
    }
    let (w, h) = (width as f64 / 2.0, height as f64 / 2.0);
    let rect = |x: f64, y: f64, width: f64, height: f64| CGRect { origin: CGPoint { x, y }, size: CGSize { width, height } };
    // SAFETY: the bitmap has as many bytes as are copied, as it is made with rows of this length. All objects are checked or never null.
    unsafe {
        let color_space = string("NSDeviceRGBColorSpace");
        let bitmap: *mut AnyObject = msg_send![class!(NSBitmapImageRep), alloc];
        let bitmap: *mut AnyObject = msg_send![
            bitmap,
            initWithBitmapDataPlanes: std::ptr::null_mut::<*mut u8>(),
            pixelsWide: width as isize,
            pixelsHigh: height as isize,
            bitsPerSample: 8isize,
            samplesPerPixel: 4isize,
            hasAlpha: Bool::YES,
            isPlanar: Bool::NO,
            colorSpaceName: &*color_space,
            bytesPerRow: (width * 4) as isize,
            bitsPerPixel: 32isize
        ];
        let bitmap = Retained::from_raw(bitmap)?;
        let pixels: *mut u8 = msg_send![&*bitmap, bitmapData];
        if pixels.is_null() {
            return None;
        }
        std::ptr::copy_nonoverlapping(picture.rgba.as_ptr(), pixels, picture.rgba.len());

        let more = if count > 1 { BADGE / 2.0 } else { 0.0 };
        let image: *mut AnyObject = msg_send![class!(NSImage), alloc];
        let image: *mut AnyObject = msg_send![image, initWithSize: CGSize { width: w + more, height: h + more }];
        let image = Retained::from_raw(image)?;
        let _: () = msg_send![&*image, lockFocus];
        let _: Bool = msg_send![&*bitmap, drawInRect: rect(0.0, 0.0, w, h)];
        // Without a line around it, a white page can not be seen on white.
        let gray: Retained<AnyObject> = msg_send![class!(NSColor), colorWithWhite: 0.0f64, alpha: 0.25f64];
        let _: () = msg_send![&*gray, set];
        let _: () = msg_send![class!(NSBezierPath), strokeRect: rect(0.5, 0.5, w - 1.0, h - 1.0)];
        if count > 1 {
            // The same green as in the window.
            let green: Retained<AnyObject> =
                msg_send![class!(NSColor), colorWithSRGBRed: 0.184f64, green: 0.451f64, blue: 0.314f64, alpha: 1.0f64];
            let font: Retained<AnyObject> = msg_send![class!(NSFont), boldSystemFontOfSize: 12.0f64];
            let white: Retained<AnyObject> = msg_send![class!(NSColor), whiteColor];
            let style: Retained<AnyObject> = msg_send![class!(NSMutableDictionary), dictionary];
            let _: () = msg_send![&*style, setObject: &*font, forKey: &*string("NSFont")];
            let _: () = msg_send![&*style, setObject: &*white, forKey: &*string("NSColor")];
            let text = string(&count.to_string());
            let size: CGSize = msg_send![&*text, sizeWithAttributes: &*style];
            let wide = (size.width + 10.0).max(BADGE);
            let (x, y) = (w + more - wide, h + more - BADGE);
            let _: () = msg_send![&*green, set];
            let around: Retained<AnyObject> = msg_send![
                class!(NSBezierPath),
                bezierPathWithRoundedRect: rect(x, y, wide, BADGE),
                xRadius: BADGE / 2.0,
                yRadius: BADGE / 2.0
            ];
            let _: () = msg_send![&*around, fill];
            let at = CGPoint { x: x + (wide - size.width) / 2.0, y: y + (BADGE - size.height) / 2.0 };
            let _: () = msg_send![&*text, drawAtPoint: at, withAttributes: &*style];
        }
        let _: () = msg_send![&*image, unlockFocus];
        Some(image)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_cleared_when_they_are_old() {
        let all = tempfile::tempdir().unwrap();
        let (ours, other) = (all.path().join("pdfrond-drag-x"), all.path().join("other"));
        for folder in [&ours, &other] {
            std::fs::create_dir(folder).unwrap();
            std::fs::write(folder.join("a.pdf"), "a").unwrap();
        }
        assert!(is_ours(&ours.join("a.pdf")) && !is_ours(&other.join("a.pdf")));
        clear_in(all.path(), KEEP);
        assert!(ours.join("a.pdf").exists());
        clear_in(all.path(), Duration::ZERO);
        assert!(!ours.exists() && other.join("a.pdf").exists());
    }

    #[test]
    fn a_file_keeps_its_name() {
        let path = write("Bird - pages 2-5.pdf", b"%PDF").unwrap();
        assert!(is_ours(&path) && path.ends_with("Bird - pages 2-5.pdf"));
        assert_eq!(std::fs::read(&path).unwrap(), b"%PDF");
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}
