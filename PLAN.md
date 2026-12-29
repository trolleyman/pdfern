# The plan

What is done, what comes next, and why things are the way they are. For what PDFrond is, see [README.md](README.md).

**Status (28 December 2026): steps 1 to 9 are finished on Linux, and most of them were tried on macOS.** What comes next is in the two lists below.

## Being worked on

In this order. Finished ones are ticked, and removed with the next release.

- [x] Text boxes: one way of editing, in the box itself at its angle and size, with the handles and the bar there while typing
- [x] What is dragged and its frame move together
- [x] The bar beside something stays still while it is used, and has a list of sizes that also takes any number
- [x] The colour picker opens at its bar, and colours change while dragging in it, as one step to undo
- [x] Colours and sizes show above the tools, only for tools that have them. Pen size.
- [x] The comment tool stays on. Ctrl+Z in the signature box takes back a line.
- [x] The message and the page controls are in the middle of the pages. The picture chooser starts with pictures only.
- [x] About: licence below the version, back at the top left, scroll bars. A document panel for the title, file, pages and scans.
- [x] Save as in the toolbar, and lines between groups of tools
- [x] A burger button with File, Edit, View, Go and Help, also opened by Alt; the same as a real menu bar on macOS
- [x] The logo at the top left, which opens About. A cog for the settings.
- [x] Icons in the menu of a page
- [x] Text recognition out of the toolbar, and greyed out when no page is a scan
- [x] The title after the name of the file, and a click on it to change it. The tools are always there; F6 hides them.
- [x] A review of all of this
- [x] Dragging several pages, as [planned](#plan-dragging-several-pages)
- [x] The signature box, as [planned](#plan-signatures)
- [x] Smooth scrolling with a mouse wheel, on by default on Linux, with a setting to switch it off
- [x] macOS: opening files from the Finder, printing, asking about changes when it is quit from the Dock, a file chooser that knows what it is for, and the keys and menus of a Mac
- [ ] macOS on GitHub: the unit tests, and `scripts/test-macos.swift`, which tries the app itself
- [x] Web: a loading screen with a bar while the app is fetched, rather than a blank page
- [x] Narrow windows and phones: the toolbar must not overlap (page number over the buttons at about 400 pixels), and what does not fit goes in the menu
- [x] Phones: no sidebar at first, and over the pages when opened. Touch: one finger scrolls, two zoom. A finger also draws, marks and
  moves what is chosen, and selects text after staying on it.
- [x] The toolbar without the logo, with a line between the page and the zoom. A dot beside the size of the pen, as thick as the line.
- [ ] v0.1.1 with everything above (the version is set; new screenshots are in `docs`, and have to go to the website too)
- [x] Text boxes: other fonts, bold and italic, also for only the selected part. The fonts are those that every PDF viewer has.
- [x] The sidebar glides to the page in view. The title is edited in place. No page number or zoom without a document.
- [x] Huge images: read a strip at a time and shrunk on the way, so that hardly more than what is shown is in memory. `issue19517`
  takes 0.2 GB rather than 9 when its page fits the window. Not JPEGs, whose decoder can not do that.
- [x] Alt+Left also goes back after Home, End, a page number and a click on a thumbnail, not only after links and bookmarks. Alt+Right
  goes forward again. Buttons for both, which a setting hides.
- [ ] Signing the installers: SignPath for Windows and an Apple developer account, both of which need the owner of the project
- [ ] Rename the local folder to `pdfrond`

## Next

Asked for on 28 December 2026. Finished ones are ticked.

- [x] Opacity in the colour picker, everywhere that has it, such as for drawing
- [x] The text tool stays on after adding a text box
- [x] Text in several colours: for the selected part, or else for all of the text box
- [x] The highlighter where there is no text: draws freely, as wide and see-through as a highlight
- [x] Deleting all annotations at once (highlights, comments, text boxes, drawings and so on), from a menu
- [ ] Choosing several things, to delete them or change their colour together
- [ ] A tool to choose things with a rectangle, next to the one for moving. Together with that one, it also chooses what is part of the page.
- [ ] Moving text of a page takes its highlights, underlines and strike outs along. Otherwise they would mark the wrong words. To be
  confirmed: the other way would be to choose and move those by themselves.
- [x] Ctrl+A chooses all pages when one is chosen in the sidebar
- [x] A setting so that Home and End do not go to the start and end of the document
- [x] Go > To page, as another way to the number in the toolbar
- [x] Keys in tooltips look like keys, rather than `(Cmd+F)` as text
- [x] Deleting all pages before or after one, from its menu in the sidebar
- [x] White as one of the colours for text and lines
- [x] What lies above a picture stays there while the picture is held, rather than vanishing until the page is drawn again
- [x] Moving things from one page to another
- [x] The order of what lies on top of each other: to the front, forward, backward and to the back, in the bar beside what is chosen. Text and
  pictures that are part of the page always stay below what was added.
- [x] A bar beside what is chosen with the tool for moving, at least to delete it
- [x] Shapes: boxes, also with round corners, and ovals, with a colour and width for the line and a colour for the inside. Lines and arrows
  could come later.
- [ ] PowerPoint and Word files: open them as a PDF, drop them in as pages, and add them to the end of one, all as with pictures. By far
  the largest of these, as nothing here can lay out such files yet.

### Plan: signatures

Agreed on 28 December 2026.

- The box starts with the saved signatures as cards, and a card for a new one. A click on one puts it on the page.
- A new one is drawn or taken from a picture, as two tabs. It is saved with the others, and each can be removed.
- Signing with a certificate gets a panel and a menu entry of its own, as it signs the whole file: first the file and its password, then
  how it looks (name and date, or one of the saved signatures), then its place on the page. One line says what it is for.

### Plan: dragging several pages

Agreed on 28 December 2026. Until now, the chosen pages stay in the list, only paler, and the line for the new place can be between them.

- When the dragging starts, the chosen pages slide to the mouse and leave the list, which closes up
- At the mouse there is a stack of up to three of them, with their number
- The pages in the list make room where the stack would go, instead of a line
- Let go, they slide out of the stack into the room. Escape, or letting go outside of the sidebar, puts them back.
- A single page moves in the same way

## Steps

| Step | What | State |
| --- | --- | --- |
| 1 | Viewer: open, thumbnails, bookmarks, links, search, select and copy, passwords, printing, settings | Done on Linux |
| 2 | Saving PDFs, with undo | Done on Linux |
| 3 | Marking up: see [below](#step-3-in-parts) | Done on Linux |
| 4 | Filling in forms (AcroForm; the older XFA format is left out) | Done on Linux |
| 5 | Moving, deleting and rotating pages, appending other PDFs | Done on Linux |
| 6 | OCR | Done on Linux and the web, for English |
| 7 | Moving text and images around on a page | Done on Linux |
| 8 | Certificate signatures | Done on Linux |
| 9 | Installers and the web release, with GitHub Actions making the releases, and screenshots in the README | Done. The ones for Windows and macOS are not signed, and nobody has tried them. |
| 10 | A writeup for trolleyman.org/projects, with the features and screenshots, and the web version on a sub page of that site | Published |

A phone version may come later.

### Step 3 in parts

| Part | State |
| --- | --- |
| Highlighting (also underline and strike out) | Done on Linux |
| Comments. The box to type in starts empty, with nothing filled in or suggested. | Done on Linux |
| Text boxes on the page, in any script that the system has a font for | Done on Linux |
| Drawing by hand | Done on Linux |
| Pasting and inserting pictures, such as screenshots, then moving, resizing, rotating and cropping them | Done on Linux |
| Signatures, drawn or from a picture without its paper, kept for the next time | Done on Linux |
| Opening a picture in the viewer, and saving it as a PDF | Done on Linux |

### What works

Tested on the desktop with real mouse and keyboard input, in a private GNOME session. The most important parts are kept
in `scripts/test-desktop.py`, the others were tried once:

- A title bar of our own where the system draws none (GNOME on Wayland), and the system's elsewhere (tried with GNOME on X11)
- Opening with the file chooser, which starts in the folder of the last file, or by dropping a file; unlocking with a password
- Page thumbnails, and bookmarks that fold. The sidebar can be resized.
- Links to web addresses and to other pages, and going back with Alt+Left
- Selecting characters, words (double click) and lines (triple click), all of which extend by dragging, also past the edge
- Choosing the zoom from a list or typing it
- Printing to a file with the print dialog, also of a PDF with a password. Nothing has been printed on paper.
- Rotating pages (Ctrl+] and Ctrl+[), undo, redo, saving and saving as. Closing or opening something else asks about changes first.
- Marking up (F6): highlights, comments, text boxes, drawings and pictures, changing and removing them, and undoing that.
  Any colour can be chosen. A signature is kept on the computer, in a file that only its user can read.
  A picture that is opened by itself is saved as a PDF. Poppler draws a cropped and turned picture in the same way.
- Filling in forms: typing (Tab goes to the next field), ticking boxes, choosing from lists, and undoing that. Fields that
  belong together change together, on every page. Scripts in forms, such as sums, do not run. Poppler shows the saved forms alike.
- Changing the pages in the sidebar: dragging them to another place, where the others make room, choosing several with Ctrl or Shift, and turning, deleting
  or adding pages with the right mouse button or the plus below the last page. A PDF or picture dropped on the sidebar should be
  added there too, but that was not tried. Pages that are deleted no longer show, but what they contained can stay in the file.
- Moving the text and pictures that are part of a page, with the last tool for marking up: a click takes a paragraph, a double
  click a line. Pictures can also be resized and turned, and Delete removes either. Text can not be typed over yet, and what is
  inside of a form (a drawing within the page, as some programs make) only moves as a whole.
- Signing with a certificate from a `.p12` or `.pfx` file (RSA, or P-256 and P-384), and saying about signed files who signed
  them and whether they changed since. Poppler and OpenSSL accept the signatures. Whether a certificate can be trusted is not
  checked, and the message says so. There are no time stamps from a server.
- Recognising the text of scans with a button in the document panel, so that it can be selected, copied and searched. The models of
  `ocrs` (12 MB) are part of the app, and on the web they are fetched from the same site when they are needed. A page takes about
  a second on the desktop. Only English letters are right; Tesseract would know more languages.
- The title of a document, which shows with its path over the file name, and can be changed in the document panel
- Settings (Ctrl+,): light, dark or system appearance, the zoom on opening, whether the sidebar shows at the start,
  whether a mouse wheel scrolls smoothly, and whether the graphics card is used (Linux)
- High density screens
- A full graphics card: PDFrond goes on drawing with the processor. Tried on a card that was full.

Saving was tried on the 1,967 test PDFs whose last page can be rotated: all but one read back the same, and Poppler reads them.

Tested in Chrome before links, bookmarks and settings were added (`scripts/test-ui.cjs`, needs Playwright): opening, passwords,
scrolling, zooming, thumbnails, selecting, copying and searching. Later only opening, the zoom menu, the settings and
searching have been tried.

### Not tried or missing

- KDE and Windows. The installer for Windows builds, but nobody has started it, and printing only shows a message there.
- On macOS, tried by hand on an Intel Mac with macOS 15: opening from the Finder, the choosers for files, saving, the print dialog,
  marking up, text boxes, forms, the menu bar and quitting. Not tried: a trackpad, dropping files, pasting pictures, the `.dmg` itself.
- Touch was only tried with made-up events in Chrome, not on a phone. Text boxes and comments can not be typed in there yet for all we know.
- In the browser: the print dialog (headless Chrome crashes when it prints any PDF), saving, and the warning about unsaved changes.
- East Asian text without its own font uses the system's fonts, which the web build can not do.
- On the web, text boxes and forms only show the letters of Western European languages, as browsers do not share their fonts.
- Right-to-left or vertical text selection.
- On the web, characters that arrive within one frame over selected text can get lost. Seen with automated input only.

### How the next steps are meant to work

- **Saving and undo:** every edit makes a new `Document` that shares the file data and holds only its changed objects,
  so undo is a list of documents. New objects never reuse a number, and changed fonts and images always get a new one,
  so caches by number stay correct. Saving adds the changes to the end of the file, or writes it anew if its table of
  objects is damaged (`save.rs`).

## Decisions

- The PDF library is our own, not PDFium. Code may be taken from other libraries with their licence notices kept, but
  not from MuPDF, because of the AGPL. Copied parts are listed in `crates/pdf/third_party`.
- The interface uses GPUI, so that one source covers desktop and web. If it needs changes, fork it into this repository. So far that is
  its renderer, in `vendor/gpui_renderer_wgpu`.
- Everything happens on the user's computer. No Electron.
- The models for OCR are part of the app rather than a separate download, as they are small.
- Every PDF that can be opened can be edited. Restrictions that a file asks for in its permissions are ignored on purpose.
- Design: nothing that looks generated, no titles in capitals, nothing moves while loading, neighbouring text shares a
  baseline. Soft shadows are good, subtle gradients are acceptable.

## What is where

- `crates/pdf`: the library. Parsing, decryption, fonts, colour, rendering, and text for selecting and searching
  (`words.rs`), links and bookmarks (`links.rs`), and saving (`save.rs`).
- `crates/sign`: certificates and their signatures, apart from PDF.
- `crates/app`: the app. `viewer.rs` is the window, `viewer/edit.rs` undo and saving, `viewer/forms.rs` forms, `viewer/pages.rs` changing pages, `viewer/arrange.rs` moving what is on them, `viewer/float.rs` what is chosen and drawn by the app itself, `viewer/menu.rs` the menus, `viewer/certificate.rs` signing, `ocr.rs` recognising text, `field.rs` the text field, `platform.rs` files and printing, `macos.rs` what GPUI leaves out there,
  `style.rs` colours and buttons, `frame.rs` the window's title bar and edges, `touch.rs` dragging with a finger, `settings.rs` the settings, `bench.rs` the `--bench` option.
- `crates/bench`: compares rendering with hayro and Poppler.
- `crates/wasm` and `web`: the earlier plain web viewer, now replaced by `crates/app` and kept only for comparison.
- `scripts/fetch-corpus.sh`: downloads the test PDFs, which are not in git.

## Releasing

See [README.md](README.md#releasing). The web version goes to GitHub Pages, which trolleyman.org shows at `/pdfrond/`.

## Testing

- `scripts/licences.py` writes the licences that the About panel shows. To be run when dependencies change.
- `--profile fast` builds much quicker after small changes than `--release`, and runs nearly as fast.
- `cargo test -p pdfrond-pdf` and `cargo test -p pdfrond-app`
- `scripts/test-macos.swift` tries the app on macOS with real keys. It is made for GitHub Actions, as it types into whatever is in front.
- `scripts/test-desktop.py` drives the desktop app in a private GNOME session (`scripts/desktop.py`).
- `cargo run --release -p pdfrond-bench -- corpus corpus` renders the 2,031 test PDFs and compares them.
- `scripts/bench-desktop.sh <binary> <file.pdf>` measures scrolling. On a 1,000 page file a frame takes about 2 ms
  (RTX 5080), and memory stays below 500 MB.

## Known problems in the PDF library

From the full comparison on 27 December 2026. No crashes or hangs. Of 1,422 files where hayro and Poppler agree, 91 differ
from them and 13 of those differ clearly. Most of the 13 are small differences in sharpness or position. `issue53` is a
damaged file that every viewer guesses at.

- Brotli streams (2 files) and public key encryption are not supported
- Zoomed in far, `issue19517` (one huge image) still takes 3 GB, and is not as sharp as it could be
- Very slow pages: `bug1721218_reduced` (1 s), `issue16263` (0.8 s), `perf_transparency_group_stacks` (0.3 s)
