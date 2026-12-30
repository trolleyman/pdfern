# The plan

What is done, what comes next, and why things are the way they are. For what PDFrond is, see [README.md](README.md).

**Status (29 December 2026): steps 1 to 9 are finished on Linux, and most of them were tried on macOS.** What comes next is in the list below.

## Next

The aim is that nobody has to go back to Acrobat, without what most people never use. Agreed on 29 December 2026, in this order.
Finished ones are ticked, and removed with the next release.

It has to be safe to rely on:

- [ ] Windows: printing is written, and GitHub starts the app there with each change. Needs somebody with Windows to try both.
- [ ] Signing the installers: SignPath for Windows and an Apple developer account, both of which need the owner of the project

To be tried by a person: moving a tab to another window, the title bars of Windows and GNOME (`scripts/test-desktop.py` was changed for tabs
but not run), spelling on Windows and Linux, text recognition with real scans, bookmarks, links, comments, forms, headers and watermarks in
Acrobat, both ways, a few exports in Word, and forms on turned pages in Preview. Known limits: Preview does not open files whose password
has accented letters, and redaction can not make some fonts anew, mostly those that forms are filled in with, which the app then says.

Expected, but few would leave over them:

- [x] Watermarks are exported to Word as watermarks of its own, also those of other programs, instead of a line for each letter
- [x] Adding the pages of a PDF with a password asks for it
- [x] Compressing keeps headers, footers and watermarks changeable
- [ ] Text boxes and the like that were added in PDFrond or another program and then saved by Acrobat can not be changed here. **Waiting for
  a sample: ask Callum for a PDF that shows it.** Either Acrobat kept them as annotations, and PDFrond has to recognise them, or they are part
  of the page by then. Editing the text of a page helps with that, but a box that moves as one would be better.

Agreed on 30 December 2026, in this order:

- [x] Document details: author, subject and keywords can be changed next to the title. When and with what the file was made is shown. A
  button removes personal information.
- [x] Tabs glide to their new places while one is dragged, as pages do in the sidebar
- [x] Undo and redo say what they are about, such as "Undo move pages"
- [x] Flatten: forms, drawings, highlights and signatures become part of the page. Notes, links and attached files stay.
- [x] Split into several files: "Split..." in the menu asks for every few pages, bookmarks of the first level, or the largest size of a file,
  and says how many files that makes. Then it asks for a folder, and saves "Report 1.pdf" and so on there. On the web they come as one zip.
  The open document stays as it is.
- [x] Attachments: "Add attachment..." in the menu, and a tab in the sidebar once the file has one. Open, save, rename and delete. PDFs open
  in a tab of PDFrond, and programs and scripts can only be saved.
- [x] Find and replace, from the menu and not the toolbar
- [x] Stamps: "Approved", "Paid", "Draft" and the like with name and date, and own pictures
- [ ] Layers: a tab in the sidebar, only if the file has some. Showing and hiding them changes the view and what is printed, not the file.
- [ ] An eraser for drawings
- [ ] Markdown files: open them, "Open with" from the system, and add them as pages. No export to Markdown yet.
- [ ] Publish v0.1.5 once layers, the eraser and Markdown are in. On hold since 30 December 2026.

Small things, asked for on 30 December 2026:

- [x] The plus for a new tab is in line with the crosses of the tabs
- [x] The tab of a Word file or picture shows its full path
- [x] Messages are in the bottom right corner, without a full stop
- [x] The dot before "Edited" is in the middle
- [x] No rotate button in the toolbar, and a clearer icon in the menus
- [x] Pages that fly to their place go below the header of the sidebar
- [x] No copy button below text chosen with the Move tool. The keys still copy it.
- [x] The progress of exporting images and recognising text is in the bottom right corner
- [x] Crash on a Mac with a Touch Bar when a window closes, such as when its only tab moves to another one. Fixed in
  `vendor/accesskit_macos`, still to be tried by hand.
- [x] Copy copies whatever is selected, also several things on a page, and paste adds them as what they are
- [x] Cmd+K (Ctrl+K elsewhere) searches everything in the menu and does it. Adding a link moves to Cmd+Shift+K.
- [x] The button for the sidebar is left of back and forward, and not lit up. Cmd+B toggles it, except for bold in a text box.
- [x] A blue line at the edge of the sidebar while the mouse is over it, as it can be dragged
- [x] Messages stay in the corner while a tool is chosen, if there is room beside it
- [x] Messages slide in, and fade away by themselves after some seconds, but not while the mouse is over them
- [x] The sidebar slides in and out
- [x] What is in a tab stays in place when it comes to the front
- [x] What lies below a drawing can be clicked between its lines
- [x] Plainer words in the password dialogs, and an eye in the field that shows or hides the password
- [ ] A tab that is dragged out of its window follows the mouse as a small picture (macOS and Windows), and other bars make room
  for it. Written, still to be tried by hand.

With four or more tabs, the sidebar always shows icons.

Only if people ask: Bates numbering, PDF/A, comparing two PDFs, and checking whether a certificate can be trusted.

Left out: measuring, what print shops need, 3D and video, portfolios, accounts, a cloud and AI.

### Plan: tabs

Agreed on 29 December 2026: files open in tabs, and Ctrl+T makes a new one.

How it looks:

- [ ] The only tab of a window takes the window along, as in Chrome (macOS), and no small pictures are left behind. Still to be tried by
  hand.
- The tabs are in the title bar, as in Acrobat and browsers, so they take no room from the page. On macOS they start right of the three
  buttons, on Windows and Linux they end left of them. The rest of the bar still moves the window, and a double click maximises it.
- A tab shows the name of the file, a dot if it has unsaved changes, and a cross. Long names are cut in the middle, so that "report v2" and
  "report v3" can be told apart, and the full path shows on hovering. Two files of the same name also show their folder.
- The name of the file leaves the toolbar, where the title of the document stays as it is, and can be changed as now.
- With one file open there is still a tab. The bar is there anyway, and nothing jumps when a second one comes.
- With more tabs than fit, they get narrower down to about 120 pixels, and then scroll. A button at the end lists all of them.
- On the web there are none, as the browser has its own. On narrow windows there is only the name of the file and a button with the list.

How it behaves:

- Opening a file, from the app or the system, makes a new tab in the window used last. An empty tab is used instead of making another. A file
  that is open already comes to the front.
- A plus after the last tab and Ctrl+T open an empty one, with the recent files. That key adds a text box now, which moves to plain T.
  Ctrl+W closes a tab, and the window with the last one. Ctrl+Tab and Ctrl+Shift+Tab go through them, Ctrl+1 to 9 stay with the zoom.
  Ctrl+Shift+T opens the last closed one again.
- Tabs are dragged to change their order, out of the bar for a window of their own, and into the bar of another window.
- Dragging pages over a tab brings it to the front, so that they can be dropped into the other file.
- Closing a window with unsaved files asks once, with a list of them: save all, discard all, or cancel.
- A right click has: close, close others, close to the right, copy path, show in folder, move to new window.
- Tabs come back on the next start only after a crash, as now. A setting could do it always, if somebody asks.

How it is built, in this order, each of which works by itself:

1. The window gets a new root that holds the tabs, each with a `Viewer` as it is now, and draws the one in front. `Viewer` already keeps
   everything about its document. What it takes from the window has to move: its title, closing, keys, menus and files from the system.
2. Drawing the title bar: `appears_transparent` on macOS and Windows, with `WindowControlArea` for the buttons on Windows. On Linux `frame`
   already draws one where the system does not, and has to do it always.
3. Tabs that are not in front drop their page pictures after a while, and keep the document, undo and place. Text recognition goes on.
4. Changing the order, then dragging between windows, then pages onto tabs.

The largest risk is step 2 on Windows and Linux, as snapping, resizing and the buttons then depend on GPUI. If that goes badly, the same tabs
can sit in a row of their own below the title bar.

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
| 6 | OCR | Done, for languages with Latin letters |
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
  belong together change together, on every page. Scripts run if they are the usual ones, such as sums. Poppler shows the saved forms alike.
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
  `style.rs` colours and buttons, `frame.rs` the window's title bar and edges, `touch.rs` dragging with a finger, `viewer/group.rs` several chosen things, `settings.rs` the settings, `bench.rs` the `--bench` option.
- `crates/office`: Word and PowerPoint files as PDFs, with krilla for writing and parley for laying out text. Apart from the PDF library.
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
