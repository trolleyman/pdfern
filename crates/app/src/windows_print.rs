//! Printing on Windows: its own dialog, and each page as a picture in the resolution of the printer.

/// More than this can not be seen on paper, and takes far more memory.
#[cfg(windows)]
const MOST_DOTS: f32 = 300.0;

/// Where a page goes on paper: whether it is turned, and its left, top, width and height in dots from the corner of what can be printed.
/// `paper` is the size of the sheet, `printable` that of what can be printed, and `margin` where this starts, all in dots.
#[cfg(any(windows, test))]
fn place(page: (f32, f32), dpi: (f32, f32), paper: (f32, f32), printable: (f32, f32), margin: (f32, f32)) -> (bool, [i32; 4]) {
    // A wide page on a tall sheet, or the other way round.
    let turned = (page.0 > page.1) != (paper.0 / dpi.0 > paper.1 / dpi.1) && page.0 != page.1;
    let page = if turned { (page.1, page.0) } else { page };
    let size = (page.0 / 72.0 * dpi.0, page.1 / 72.0 * dpi.1);
    // As large as it is, unless some of it would be cut off. A page that is as large as the sheet has its own margins.
    let is_sheet = (size.0 - paper.0).abs() < 0.02 * paper.0 && (size.1 - paper.1).abs() < 0.02 * paper.1;
    let fit = if is_sheet { 1.0 } else { (printable.0 / size.0).min(printable.1 / size.1).min(1.0) };
    let size = (size.0 * fit, size.1 * fit);
    // In the middle of the sheet, but not where nothing can be printed.
    let start = |paper: f32, size: f32, margin: f32, printable: f32| {
        let at = (paper - size) / 2.0 - margin;
        if size <= printable { at.clamp(0.0, printable - size) } else { at }
    };
    let at = (start(paper.0, size.0, margin.0, printable.0), start(paper.1, size.1, margin.1, printable.1));
    (turned, [at.0, at.1, size.0, size.1].map(|v| v.round() as i32))
}

/// A quarter turn clockwise.
#[cfg(any(windows, test))]
fn turn(pixels: &[u8], width: usize, height: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(pixels.len());
    for x in 0..width {
        for y in (0..height).rev() {
            out.extend(&pixels[(y * width + x) * 4..][..4]);
        }
    }
    out
}

#[cfg(windows)]
mod system {
    use super::{MOST_DOTS, place, turn};
    use pdfrond_pdf::Document;
    use std::mem::size_of;
    use windows::Win32::Foundation::{GlobalFree, HWND};
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::Storage::Xps::{AbortDoc, DOCINFOW, EndDoc, EndPage, StartDocW, StartPage};
    use windows::Win32::UI::Controls::Dialogs::*;
    use windows::core::{HSTRING, PCWSTR};

    /// The window in front, for the dialog to belong to. Asked on the thread of the window.
    pub fn owner() -> isize {
        // SAFETY: needs nothing.
        unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow().0 as isize }
    }

    /// Shows the dialog and prints. Blocks until that is done, so it needs a thread of its own.
    pub fn print(name: &str, document: &Document, owner: isize) -> Result<(), String> {
        let count = document.page_count().min(u16::MAX as usize) as u16;
        let mut asked = PRINTDLGW {
            lStructSize: size_of::<PRINTDLGW>() as u32,
            hwndOwner: HWND(owner as *mut _),
            Flags: PD_RETURNDC | PD_NOSELECTION | PD_USEDEVMODECOPIESANDCOLLATE,
            nFromPage: 1,
            nToPage: count,
            nMinPage: 1,
            nMaxPage: count,
            nCopies: 1,
            ..Default::default()
        };
        // SAFETY: the structure is filled in as asked for, and what comes back is freed once.
        unsafe {
            let chosen = PrintDlgW(&mut asked).as_bool();
            for memory in [asked.hDevMode, asked.hDevNames] {
                if !memory.is_invalid() {
                    let _ = GlobalFree(Some(memory));
                }
            }
            if !chosen {
                // Cancelled, unless there is a reason.
                return if CommDlgExtendedError().0 == 0 { Ok(()) } else { Err("Could not show the print dialog".into()) };
            }
            let pages = if asked.Flags.contains(PD_PAGENUMS) { asked.nFromPage.max(1)..=asked.nToPage.min(count) } else { 1..=count };
            let done = print_on(asked.hDC, name, None, document, pages.map(|p| p as usize - 1));
            let _ = DeleteDC(asked.hDC);
            done
        }
    }

    /// Prints pages on a printer, or to a file of its own.
    fn print_on(printer: HDC, name: &str, file: Option<&str>, document: &Document, pages: impl Iterator<Item = usize>) -> Result<(), String> {
        let (name, file) = (HSTRING::from(name), file.map(HSTRING::from));
        let about = DOCINFOW {
            cbSize: size_of::<DOCINFOW>() as i32,
            lpszDocName: PCWSTR(name.as_ptr()),
            lpszOutput: file.as_ref().map_or(PCWSTR::null(), |f| PCWSTR(f.as_ptr())),
            ..Default::default()
        };
        // SAFETY: the printer is there until the end, and so are the names. Pixels have the size that is said.
        unsafe {
            let get = |what| GetDeviceCaps(Some(printer), what) as f32;
            let dpi = (get(LOGPIXELSX).max(1.0), get(LOGPIXELSY).max(1.0));
            let (paper, printable) = ((get(PHYSICALWIDTH), get(PHYSICALHEIGHT)), (get(HORZRES), get(VERTRES)));
            let margin = (get(PHYSICALOFFSETX), get(PHYSICALOFFSETY));
            // Some, such as a fax, do not say how large their paper is.
            let paper = if paper.0 > 0.0 && paper.1 > 0.0 { paper } else { printable };
            if StartDocW(printer, &about) <= 0 {
                // Also if the user does not choose a file for a printer that makes one.
                return Ok(());
            }
            for page in pages {
                let drawn = document.render(page, dpi.0.max(dpi.1).min(MOST_DOTS) / 72.0);
                let result = drawn.map_err(|e| e.0).and_then(|drawn| {
                    let (turned, [x, y, w, h]) = place(document.page_size(page), dpi, paper, printable, margin);
                    let (mut width, mut height, mut pixels) = (drawn.width as usize, drawn.height as usize, drawn.rgba);
                    if turned {
                        pixels = turn(&pixels, width, height);
                        (width, height) = (height, width);
                    }
                    // Windows wants blue first. What is see-through is paper.
                    for p in pixels.chunks_exact_mut(4) {
                        let white = 255 - p[3];
                        (p[0], p[1], p[2]) = (p[2].saturating_add(white), p[1].saturating_add(white), p[0].saturating_add(white));
                    }
                    let mut about = BITMAPINFO::default();
                    about.bmiHeader = BITMAPINFOHEADER {
                        biSize: size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: width as i32,
                        // Less than nothing, as the first row is the top one.
                        biHeight: -(height as i32),
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB.0,
                        ..Default::default()
                    };
                    if StartPage(printer) <= 0 {
                        return Err("the printer is not responding".into());
                    }
                    SetStretchBltMode(printer, HALFTONE);
                    let bits = Some(pixels.as_ptr().cast());
                    let rows = StretchDIBits(printer, x, y, w, h, 0, 0, width as i32, height as i32, bits, &about, DIB_RGB_COLORS, SRCCOPY);
                    if EndPage(printer) <= 0 || rows == 0 { Err("the printer is not responding".to_string()) } else { Ok(()) }
                });
                if let Err(e) = result {
                    AbortDoc(printer);
                    return Err(format!("Could not print page {}: {e}", page + 1));
                }
            }
            if EndDoc(printer) <= 0 { Err("Could not print: the printer is not responding".into()) } else { Ok(()) }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// Prints with the printer of Windows that makes PDFs, which most have.
        #[test]
        fn prints_to_a_file() {
            // SAFETY: the names are there until the end.
            let printer = unsafe { CreateDCW(&HSTRING::from("WINSPOOL"), &HSTRING::from("Microsoft Print to PDF"), PCWSTR::null(), None) };
            if printer.is_invalid() {
                return eprintln!("not tried, as there is no such printer");
            }
            let document = Document::blank(595.0, 842.0).unwrap().insert_pages(&Document::blank(842.0, 595.0).unwrap(), 1).unwrap();
            let file = std::env::temp_dir().join("pdfrond-print-test.pdf");
            let _ = std::fs::remove_file(&file);
            print_on(printer, "Test", file.to_str(), &document, 0..2).unwrap();
            // SAFETY: it is not used any more.
            let _ = unsafe { DeleteDC(printer) };
            // The printer works on it for a while.
            let read = || std::fs::read(&file).ok().and_then(|data| Document::open(data).ok());
            let made = (0..60).find_map(|_| {
                std::thread::sleep(std::time::Duration::from_millis(500));
                read()
            });
            let _ = std::fs::remove_file(&file);
            assert_eq!(made.expect("no file after 30 seconds").page_count(), 2);
        }
    }
}
#[cfg(windows)]
pub use system::{owner, print};

#[cfg(test)]
mod tests {
    use super::{place, turn};

    const A4: (f32, f32) = (595.3, 841.9);

    /// A sheet of A4 with 100 dots per inch, and a margin of a quarter of an inch where nothing can be printed.
    fn on_a4(page: (f32, f32)) -> (bool, [i32; 4]) {
        let paper = (A4.0 / 0.72, A4.1 / 0.72);
        place(page, (100.0, 100.0), paper, (paper.0 - 50.0, paper.1 - 50.0), (25.0, 25.0))
    }

    #[test]
    fn pages_have_their_size_on_paper() {
        // The same size, without making it smaller for the margins.
        assert_eq!(on_a4(A4), (false, [-25, -25, 827, 1169]));
        // A small one is in the middle.
        let (turned, [x, y, w, h]) = on_a4((72.0, 144.0));
        assert_eq!((turned, w, h, x, y), (false, 100, 200, 338, 460));
        // A large one gets smaller, and keeps its shape.
        let (turned, [x, y, w, h]) = on_a4((2.0 * A4.0, 2.0 * A4.1));
        assert!(!turned && x >= 0 && y >= 0 && w <= 777 && h <= 1119 && (w as f32 / h as f32 - A4.0 / A4.1).abs() < 0.01);
    }

    #[test]
    fn wide_pages_are_turned() {
        assert_eq!(on_a4((A4.1, A4.0)), (true, [-25, -25, 827, 1169]));
        assert!(!on_a4((100.0, 100.0)).0);
        // Two pixels next to each other end up one above the other.
        assert_eq!(turn(&[1, 1, 1, 1, 2, 2, 2, 2], 2, 1), [1, 1, 1, 1, 2, 2, 2, 2]);
        assert_eq!(turn(&[1, 1, 1, 1, 2, 2, 2, 2], 1, 2), [2, 2, 2, 2, 1, 1, 1, 1]);
    }
}
