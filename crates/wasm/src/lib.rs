//! Plain C ABI over `pdfrond-pdf` for the web workers. One open document per
//! WASM instance.
//!
//! Functions returning `i32` give 1 on success and 0 on failure, in which case
//! `pdf_error_ptr`/`pdf_error_len` hold a UTF-8 message. The same message
//! buffer is filled in when a panic traps. Result pointers stay valid until
//! the next call that produces the same kind of result.

use pdfrond_pdf::{Document, Rendered};
use std::cell::{Cell, RefCell};

#[derive(Default)]
struct State {
    doc: Option<Document>,
    sizes: Vec<f32>,
    rendered: Option<Rendered>,
    /// x, y, width, height, length in UTF-16 units - for each piece of text.
    text_boxes: Vec<f32>,
    text: String,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
    static ERROR: Cell<&'static str> = const { Cell::new("") };
}

fn set_error(message: String) {
    let new: &'static str = Box::leak(message.into_boxed_str());
    let old = ERROR.replace(new);
    // SAFETY: every value stored in ERROR is a leaked box (or empty, which owns nothing).
    drop(unsafe { Box::from_raw(std::ptr::from_ref(old).cast_mut()) });
}

fn finish(result: Result<(), String>) -> i32 {
    match result {
        Ok(()) => 1,
        Err(message) => {
            set_error(message);
            0
        }
    }
}

fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with_borrow_mut(f)
}

/// Allocates `len` zeroed bytes for the caller to fill.
#[unsafe(no_mangle)]
pub extern "C" fn pdf_alloc(len: usize) -> *mut u8 {
    Box::into_raw(vec![0u8; len].into_boxed_slice()).cast()
}

/// # Safety
/// `ptr` and `len` must come from one `pdf_alloc` call and not be used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pdf_free(ptr: *mut u8, len: usize) {
    drop(unsafe { Vec::from_raw_parts(ptr, len, len) });
}

/// Opens a document, taking ownership of the buffer.
///
/// # Safety
/// `ptr` and `len` must come from one `pdf_alloc` call and not be used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pdf_open(ptr: *mut u8, len: usize) -> i32 {
    let data = unsafe { Vec::from_raw_parts(ptr, len, len) };
    std::panic::set_hook(Box::new(|info| set_error(info.to_string())));
    with(|s| {
        *s = State::default();
        finish(Document::open(data).map_err(|e| e.0).map(|doc| {
            s.sizes = (0..doc.page_count()).flat_map(|i| <[f32; 2]>::from(doc.page_size(i))).collect();
            s.doc = Some(doc);
        }))
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn pdf_page_count() -> usize {
    with(|s| s.sizes.len() / 2)
}

/// Width and height in points of every page, as `f32` pairs.
#[unsafe(no_mangle)]
pub extern "C" fn pdf_page_sizes() -> *const f32 {
    with(|s| s.sizes.as_ptr())
}

/// `scale` is output pixels per point.
#[unsafe(no_mangle)]
pub extern "C" fn pdf_render(index: usize, scale: f32) -> i32 {
    with(|s| {
        s.rendered = None; // free the previous bitmap before allocating the next
        let result = s.page(index).and_then(|doc| doc.render(index, scale).map_err(|e| e.0));
        finish(result.map(|r| s.rendered = Some(r)))
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn pdf_render_ptr() -> *const u8 {
    with(|s| s.rendered.as_ref().map_or(std::ptr::null(), |r| r.rgba.as_ptr()))
}

#[unsafe(no_mangle)]
pub extern "C" fn pdf_render_width() -> u32 {
    with(|s| s.rendered.as_ref().map_or(0, |r| r.width))
}

#[unsafe(no_mangle)]
pub extern "C" fn pdf_render_height() -> u32 {
    with(|s| s.rendered.as_ref().map_or(0, |r| r.height))
}

#[unsafe(no_mangle)]
pub extern "C" fn pdf_text(index: usize) -> i32 {
    with(|s| {
        let result = s.page(index).and_then(|doc| doc.text(index).map_err(|e| e.0));
        finish(result.map(|chars| {
            s.text_boxes = chars
                .iter()
                .flat_map(|c| [c.x, c.y, c.width, c.height, c.text.encode_utf16().count() as f32])
                .collect();
            s.text = chars.into_iter().map(|c| c.text).collect();
        }))
    })
}

/// Number of `f32` values, five for each piece of text.
#[unsafe(no_mangle)]
pub extern "C" fn pdf_text_boxes_len() -> usize {
    with(|s| s.text_boxes.len())
}

#[unsafe(no_mangle)]
pub extern "C" fn pdf_text_boxes_ptr() -> *const f32 {
    with(|s| s.text_boxes.as_ptr())
}

/// All text of the page joined together, UTF-8.
#[unsafe(no_mangle)]
pub extern "C" fn pdf_text_ptr() -> *const u8 {
    with(|s| s.text.as_ptr())
}

#[unsafe(no_mangle)]
pub extern "C" fn pdf_text_len() -> usize {
    with(|s| s.text.len())
}

#[unsafe(no_mangle)]
pub extern "C" fn pdf_error_ptr() -> *const u8 {
    ERROR.get().as_ptr()
}

#[unsafe(no_mangle)]
pub extern "C" fn pdf_error_len() -> usize {
    ERROR.get().len()
}

impl State {
    fn page(&self, index: usize) -> Result<&Document, String> {
        let doc = self.doc.as_ref().ok_or("No document is open")?;
        if index < self.sizes.len() / 2 { Ok(doc) } else { Err(format!("There is no page {}", index + 1)) }
    }
}
