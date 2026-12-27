# PDFern

A fast, local replacement for Adobe Acrobat, for the desktop and the web. Written in Rust, with its own PDF library.

**Status (27 December 2026): step 1 of 9 is finished on Linux and nearly on the web.** See [what is left of step 1](#left-of-step-1);
step 2 comes next.

## Running it

    cargo run --release -p pdfern-app -- file.pdf

For the web, run `scripts/build-web-app.sh` (needs the `wasm-bindgen` command, version 0.2.131), then
`python3 -m http.server 8000 --bind 127.0.0.1 -d dist/web`.

## Plan

| Step | What | State |
| --- | --- | --- |
| 1 | Viewer: open, thumbnails, bookmarks, links, search, select and copy, passwords, printing, settings | Nearly done |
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

Tested on the desktop with real mouse and keyboard input, in a private GNOME session. The most important parts are kept
in `scripts/test-desktop.py`, the others were tried once:

- A title bar of our own where the system draws none (GNOME on Wayland): moving, resizing, minimising, maximising
- Opening with the file chooser or by dropping a file, and unlocking with a password
- Page thumbnails, and bookmarks that fold, with a scroll bar
- Links to web addresses; hovering shows where they lead
- Selecting characters, words (double click) and lines (triple click), all of which extend by dragging, also past the edge
- Choosing the zoom from a list or typing it
- The print dialog opens and can be cancelled. Nothing has been printed on paper.
- Settings (Ctrl+,): light, dark or system appearance, the zoom on opening, and whether the sidebar shows at the start
- High density screens

Tested in Chrome before links, bookmarks and settings were added (`scripts/test-ui.cjs`, needs Playwright): opening, passwords,
scrolling, zooming, thumbnails, selecting, copying and searching. In the current web build, only opening, the zoom
menu, the settings and searching have been tried.

### Left of step 1

- Written but never tried: links to other pages, going back with Alt+Left, folding bookmarks by clicking, the message
  when printing fails, and desktops that draw the title bar themselves (KDE, X11).
- Printing in the browser: PDFern asks the browser to print, but the dialog itself has not been seen, because headless
  Chrome crashes when it prints any PDF.
- Printing a PDF that has a password sends the locked file, which will probably fail. Step 2 solves this by writing an
  unlocked copy.
- Printing does nothing but show a message on macOS and Windows. Neither system has been built or tested at all.
- Not there yet: right-to-left or vertical text selection.
- On the web, characters that arrive within one frame over selected text can get lost. Seen with automated input only.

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
  (`words.rs`), and links and bookmarks (`links.rs`).
- `crates/app`: the app. `viewer.rs` is the window, `field.rs` the text field, `platform.rs` files and printing,
  `style.rs` colours and buttons, `frame.rs` the window's title bar and edges, `settings.rs` the settings, `bench.rs` the `--bench` option.
- `crates/bench`: compares rendering with hayro and Poppler.
- `crates/wasm` and `web`: the earlier plain web viewer, now replaced by `crates/app` and kept only for comparison.
- `scripts/fetch-corpus.sh`: downloads the test PDFs, which are not in git.

## Testing

- `cargo test -p pdfern-pdf` and `cargo test -p pdfern-app`
- `scripts/test-desktop.py` drives the desktop app in a private GNOME session (`scripts/desktop.py`).
- `cargo run --release -p pdfern-bench -- corpus corpus` renders the 2,031 test PDFs and compares them.
- `scripts/bench-desktop.sh <binary> <file.pdf>` measures scrolling. On a 1,000 page file a frame takes about 2 ms
  (RTX 5080), and memory stays below 500 MB.

## Known problems in the PDF library

From the full comparison on 27 December 2026. No crashes or hangs. Of 1,422 files where hayro and Poppler agree, 91 differ
from them and 13 of those differ clearly. Most of the 13 are small differences in sharpness or position. `issue53` is a
damaged file that every viewer guesses at.

- East Asian text is missing if its font is not embedded (24 files)
- Brotli streams (2 files) and public key encryption are not supported
- Out of memory with a 2 GB limit: `issue19517` (one huge image)
- Very slow pages: `bug1721218_reduced` (1 s), `issue16263` (0.8 s), `perf_transparency_group_stacks` (0.3 s)
