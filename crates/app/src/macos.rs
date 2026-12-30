//! What GPUI leaves out on macOS: files opened from the Finder, asking before the system quits the app, and printing.
pub mod drag;

use block2::RcBlock;
use futures_channel::oneshot;
use futures_channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use gpui::Application;
use objc2::ffi::class_addMethod;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, Sel};
use objc2::{class, msg_send, sel};
use std::cell::Cell;
use std::ffi::{CStr, CString, c_char, c_void};
use std::path::PathBuf;
use std::collections::BTreeSet;
use std::sync::{Mutex, OnceLock};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

#[link(name = "PDFKit", kind = "framework")]
unsafe extern "C" {}

/// What the system asks of the app.
pub enum Asked {
    Open(PathBuf),
    /// Quitting was put off, as there are unsaved changes.
    Quit,
}

/// The windows with unsaved changes.
static UNSAVED: Mutex<BTreeSet<u64>> = Mutex::new(BTreeSet::new());
/// Whether the app quits once there are none.
static QUITTING: AtomicBool = AtomicBool::new(false);
static ASKED: OnceLock<UnboundedSender<Asked>> = OnceLock::new();

/// Whether quitting has to wait for an answer.
pub fn set_unsaved(window: u64, unsaved: bool) {
    if let Ok(mut all) = UNSAVED.lock() {
        if unsaved { all.insert(window) } else { all.remove(&window) };
    }
}

pub fn has_unsaved() -> bool {
    UNSAVED.lock().is_ok_and(|all| !all.is_empty())
}

/// Gives a file what another has besides its content, such as the tags of the Finder.
pub fn copy_attributes(from: &std::path::Path, to: &std::path::Path) {
    use std::os::unix::ffi::OsStrExt;
    unsafe extern "C" {
        fn copyfile(from: *const c_char, to: *const c_char, state: *mut c_void, flags: u32) -> i32;
    }
    // COPYFILE_ACL and COPYFILE_XATTR.
    const FLAGS: u32 = 1 | 1 << 2;
    let path = |p: &std::path::Path| std::ffi::CString::new(p.as_os_str().as_bytes()).ok();
    if let (Some(from), Some(to)) = (path(from), path(to)) {
        // SAFETY: both are strings that end with a zero, and no state is allowed. It is no loss if there is nothing to copy.
        unsafe { copyfile(from.as_ptr(), to.as_ptr(), std::ptr::null_mut(), FLAGS) };
    }
}

pub fn set_quitting(quitting: bool) {
    QUITTING.store(quitting, Relaxed);
}

/// Whether nothing keeps the app from quitting any more, after that was asked for.
pub fn can_quit_now() -> bool {
    QUITTING.load(Relaxed) && !has_unsaved()
}

/// Starts to listen. Files that the app is started with arrive before it has a window, so this comes before `run`.
pub fn listen(app: &Application) -> UnboundedReceiver<Asked> {
    let (send, receive) = unbounded();
    let _ = ASKED.set(send.clone());
    app.on_open_urls(move |urls| {
        for path in urls.iter().filter_map(|u| file_path(u)) {
            let _ = send.unbounded_send(Asked::Open(path));
        }
    });
    receive
}

/// The path in a `file:` address.
fn file_path(url: &str) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    let rest = url.strip_prefix("file://")?;
    let bytes = rest[rest.find('/')?..].as_bytes();
    let mut path = vec![];
    let mut at = 0;
    while at < bytes.len() {
        let code = (bytes[at] == b'%').then(|| std::str::from_utf8(bytes.get(at + 1..at + 3)?).ok()).flatten();
        match code.and_then(|c| u8::from_str_radix(c, 16).ok()) {
            Some(byte) => {
                path.push(byte);
                at += 3;
            }
            None => {
                path.push(bytes[at]);
                at += 1;
            }
        }
    }
    Some(std::ffi::OsString::from_vec(path).into())
}

/// Lets the app ask about unsaved changes when it is quit from the Dock, or by logging out. GPUI would quit at once.
pub fn ask_before_quitting() {
    extern "C-unwind" fn should_terminate(_: &AnyObject, _: Sel, _: *mut AnyObject) -> usize {
        // NSTerminateCancel and NSTerminateNow.
        if !has_unsaved() {
            return 1;
        }
        if let Some(asked) = ASKED.get() {
            set_quitting(true);
            let _ = asked.unbounded_send(Asked::Quit);
        }
        0
    }
    // SAFETY: the method has the signature that is given, and the class is there once the app runs.
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let delegate: *mut AnyObject = msg_send![app, delegate];
        let Some(delegate) = delegate.as_ref() else { return };
        let method = should_terminate as extern "C-unwind" fn(&'static AnyObject, Sel, *mut AnyObject) -> usize;
        let method = std::mem::transmute::<extern "C-unwind" fn(&'static AnyObject, Sel, *mut AnyObject) -> usize, Imp>(method);
        let class: *const AnyClass = delegate.class();
        class_addMethod(class.cast_mut(), sel!(applicationShouldTerminate:), method, c"Q@:@".as_ptr());
        // The app looks up what its delegate can do when it gets one.
        let _: () = msg_send![app, setDelegate: std::ptr::null_mut::<AnyObject>()];
        let _: () = msg_send![app, setDelegate: delegate];
    }
}

pub fn string(text: &str) -> Retained<AnyObject> {
    let text = CString::new(text.replace('\0', "")).unwrap_or_default();
    // SAFETY: the text ends with a zero, and is copied.
    unsafe { msg_send![class!(NSString), stringWithUTF8String: text.as_ptr()] }
}

/// Shows the file chooser for files with these endings. GPUI's own shows all of them.
pub fn choose(types: &[&'static str], several: bool) -> oneshot::Receiver<Vec<PathBuf>> {
    let (send, receive) = oneshot::channel();
    let (types, none) = (types.to_vec(), types.is_empty());
    dispatch2::DispatchQueue::main().exec_async(move || {
        // SAFETY: on the main thread. The panel can be missing, and so can the address.
        unsafe {
            let panel: Option<Retained<AnyObject>> = msg_send![class!(NSOpenPanel), openPanel];
            let Some(panel) = panel else { return };
            let all: Retained<AnyObject> = msg_send![class!(NSMutableArray), array];
            for name in types {
                let _: () = msg_send![&*all, addObject: &*string(name)];
            }
            // Without any, all can be chosen.
            if !none {
                let _: () = msg_send![&*panel, setAllowedFileTypes: &*all];
            }
            let _: () = msg_send![&*panel, setAllowsMultipleSelection: several];
            let send = Cell::new(Some(send));
            let shown = panel.clone();
            let done = RcBlock::new(move |answer: isize| {
                let paths = || {
                    let urls: Retained<AnyObject> = msg_send![&*shown, URLs];
                    let count: usize = msg_send![&*urls, count];
                    let path = |i: usize| {
                        let url: Retained<AnyObject> = msg_send![&*urls, objectAtIndex: i];
                        let path: *const c_char = msg_send![&*url, fileSystemRepresentation];
                        use std::os::unix::ffi::OsStrExt;
                        PathBuf::from(std::ffi::OsStr::from_bytes(CStr::from_ptr(path).to_bytes()))
                    };
                    (0..count).map(path).collect()
                };
                if let Some(send) = send.take() {
                    // NSModalResponseOK.
                    let _ = send.send(if answer == 1 { paths() } else { vec![] });
                }
            });
            let _: () = msg_send![&*panel, beginWithCompletionHandler: &*done];
        }
    });
    receive
}

/// Shows the print dialog on the window in front, for a PDF.
pub fn print(name: String, pdf: Vec<u8>) {
    // Not from within an event of GPUI, which the dialog would cause more of.
    dispatch2::DispatchQueue::main().exec_async(move || {
        // SAFETY: on the main thread, with objects that are checked or never null.
        unsafe {
            let data: Retained<AnyObject> =
                msg_send![class!(NSData), dataWithBytes: pdf.as_ptr().cast::<c_void>(), length: pdf.len()];
            let document: *mut AnyObject = msg_send![class!(PDFDocument), alloc];
            let document: *mut AnyObject = msg_send![document, initWithData: &*data];
            let Some(document) = Retained::from_raw(document) else { return };
            let info: Retained<AnyObject> = msg_send![class!(NSPrintInfo), sharedPrintInfo];
            let info: Retained<AnyObject> = msg_send![&*info, copy];
            // PDFPrintPageScaleDownToFit.
            let operation: *mut AnyObject =
                msg_send![&*document, printOperationForPrintInfo: &*info, scalingMode: 2isize, autoRotate: Bool::YES];
            let Some(operation) = operation.as_ref() else { return };
            let title = string(&name);
            let _: () = msg_send![operation, setJobTitle: &*title];
            let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
            let window: *mut AnyObject = msg_send![app, mainWindow];
            if window.is_null() {
                let _: Bool = msg_send![operation, runOperation];
            } else {
                let _: () = msg_send![
                    operation,
                    runOperationModalForWindow: window,
                    delegate: std::ptr::null_mut::<AnyObject>(),
                    didRunSelector: None::<Sel>,
                    contextInfo: std::ptr::null_mut::<c_void>()
                ];
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::file_path;

    #[test]
    fn paths_of_files() {
        assert_eq!(file_path("file:///Users/a/My%20file%20%C3%A9.pdf"), Some("/Users/a/My file \u{e9}.pdf".into()));
        assert_eq!(file_path("file:///100%25.pdf"), Some("/100%.pdf".into()));
        assert_eq!(file_path("file:///odd%zz%2"), Some("/odd%zz%2".into()));
        assert_eq!(file_path("https://example.org/a.pdf"), None);
    }
}
