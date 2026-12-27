# PDFern

A fast, local replacement for Adobe Acrobat, for the desktop and the web. Written in Rust, with its own PDF library.

**Status (27 December 2026): step 1 of 9 is nearly finished, then work was paused.** The next thing to do is
[what is left of step 1](#left-of-step-1).

## Running it

    cargo run --release -p pdfern-app -- file.pdf

For the web, run `scripts/build-web-app.sh` (needs the `wasm-bindgen` command, version 0.2.131), then
`python3 -m http.server 8000 --bind 127.0.0.1 -d dist/web`.

## Plan

| Step | What | State |
| --- | --- | --- |
| 1 | Viewer: open, thumbnails, search, select and copy, passwords, printing | Nearly done |
| 2 | Saving PDFs, with undo | Not started |
| 3 | Comments, highlighting, drawing, drawn or image signatures | Not started |
| 4 | Filling in forms (AcroForm; the older XFA format is left out) | Not started |
| 5 | Moving, deleting and rotating pages, appending other PDFs | Not started |
| 6 | OCR, as an optional download | Not started |
| 7 | Moving text and images around on a page | Not started |
| 8 | Certificate signatures | Not started; not yet confirmed that this is wanted |
| 9 | Installers and the web release | Not started |

A phone version may come later.

### Step 1 so far

Tested in Chrome with real mouse and keyboard input (`scripts/test-ui.cjs`):

- Opening with the file chooser or an address, and unlocking with a password
- Scrolling, zooming at the pointer, fitting the width, typing a page number; seen sharp at 680% (the limit is 1600%)
- Page thumbnails
- Selecting by dragging, words by double click, everything with Ctrl+A, and copying
- Search with a count, next and previous

On the desktop, displaying, scrolling and zooming are tested, not mouse or keyboard input.

### Left of step 1

- Written but never tried: the print dialog and file chooser on Linux, dropping a file on the window, triple click for
  a line, scrolling while selecting past the edge, dark mode, high density screens.
- Printing in the browser: PDFern asks the browser to print, but the dialog itself has not been seen, because headless
  Chrome crashes when it prints any PDF.
- Printing a PDF that has a password sends the locked file, which will probably fail. Step 2 solves this by writing an
  unlocked copy.
- Printing does nothing but show a message on macOS and Windows. Neither system has been built or tested at all.
- Not there yet: links, bookmarks, and right-to-left or vertical text selection.

### How the next steps are meant to work

- **Saving and undo:** every edit makes a new `Document` that shares the file data and holds only its changed objects,
  so undo is a list of documents. New objects never reuse a number, and changed fonts and images always get a new one,
  so caches by number stay correct. `document.rs` has to put its data and caches behind an `Arc` for this.
- **OCR:** try the Rust engine `ocrs` first, then Tesseract. Recognised text goes invisibly over the scan.

## Decisions

- The PDF library is our own, not PDFium. Code may be taken from other libraries with their licence notices kept, but
  not from MuPDF, because of the AGPL. Copied parts are listed in `crates/pdf/third_party`.
- The interface uses GPUI, so that one source covers desktop and web. If it needs changes, fork it into this repository.
- Everything happens on the user's computer. No Electron.
- Design: nothing that looks generated, no titles in capitals, nothing moves while loading, neighbouring text shares a
  baseline. Soft shadows are good, subtle gradients are acceptable.

## What is where

- `crates/pdf`: the library. Parsing, decryption, fonts, colour, rendering, and text for selecting and searching
  (`words.rs`).
- `crates/app`: the app. `viewer.rs` is the window, `field.rs` the text field, `platform.rs` files and printing,
  `style.rs` colours and buttons, `bench.rs` the `--bench` option.
- `crates/bench`: compares rendering with hayro and Poppler.
- `crates/wasm` and `web`: the earlier plain web viewer, now replaced by `crates/app` and kept only for comparison.
- `scripts/fetch-corpus.sh`: downloads the test PDFs, which are not in git.

## Testing

- `cargo test -p pdfern-pdf`
- `cargo run --release -p pdfern-bench -- corpus corpus` renders the 2,031 test PDFs and compares them.
- `scripts/bench-desktop.sh <binary> <file.pdf>` measures scrolling. On a 1,000 page file a frame takes about 2 ms
  (RTX 5080), and memory stays below 500 MB.

## Known problems in the PDF library

From the last full comparison, made before step 1. No crashes or hangs. Of 1,423 files where hayro and Poppler agree,
104 differ from them and 25 of those differ clearly.

- Black gradients: `axial_shading_many_inputs`, `bug2086012`
- Blank page: `bug1065245` (inline JPEG images)
- Transfer functions are not supported: `shading_pattern_cache_key`, `issue6931_reduced`
- Other wrong pages: `image_cmyk_icc_jpg`, `issue14200`, `bug1151216`, `font_standard_widths_array`
- East Asian text is missing if its font is not embedded (24 files)
- Brotli streams (2 files) and public key encryption are not supported
- Out of memory with a 2 GB limit: `issue19517` (one huge image)
- Very slow pages: `bug1721218_reduced` (1.8 s), `issue16263`, `perf_transparency_group_stacks` (0.7 s each)
