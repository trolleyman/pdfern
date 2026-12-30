# The plan

What is done, what comes next, and why things are the way they are. For what PDFrond is, see [README.md](README.md).

**Status (30 December 2026): v0.1.6. Steps 1 to 9 are finished on Linux, and most of them were tried on macOS.** What comes next is in the list below.

## Next

The aim is that nobody has to go back to Acrobat, without what most people never use. Agreed on 29 December 2026, in this order.
Finished ones are ticked, and removed with the next release.

It has to be safe to rely on:

- [ ] Windows: printing is written, and GitHub starts the app there with each change. Needs somebody with Windows to try both.
- [ ] Signing the installers, see "Plan: signing and package managers" below.

To be tried by a person: moving a tab to another window, the title bar of Windows, spelling on Windows and Linux, text recognition with
real scans, bookmarks, links, comments, forms, headers and watermarks in Acrobat, both ways, a few exports in Word, and forms on turned pages in Preview. Known limits: Preview does not open files whose password
has accented letters, and redaction can not make some fonts anew, mostly those that forms are filled in with, which the app then says.

Expected, but few would leave over them:

To be tried by hand:

- [ ] A tab that is dragged out of its window follows the mouse as a small picture (macOS and Windows), and other bars make room
  for it
- [ ] The crash on a Mac with a Touch Bar when a window closes, fixed in `vendor/accesskit_macos`
- [ ] "Open with" for Markdown files on Windows and macOS. The app is only offered there, and does not become what opens them, so they are
  not in `file-associations` in `crates/app/Cargo.toml`. On Windows, uninstalling leaves the entry in the registry.

Known limits:

- Layers: what a file says about showing a layer only on screen or only in print is ignored. Printing shows what the screen does.
- Markdown has no colours for code and no formulas. Pictures from the web are not fetched, and show as a link.
- Text can be turned with the Move tool, but not made larger or smaller.

For the next release:

- [x] Bookmarks at the left edge of the pages that they lead to, with letters and lines that show their level. A setting, off at first.
  Titles only show with room beside the page, otherwise there are only lines on the page itself.
- [x] Highlights, underlines and strikethroughs move, turn and go with what they are on: text boxes, pictures, and text within forms. With the
  Move tool they can be moved by themselves too, and one more click on one chooses what is below.
- [x] Text that was added with "Fill & Sign" of Acrobat can be moved, changed and deleted piece by piece. Acrobat takes it for a part of the
  page after that, but only on pages where the tools for moving or editing were used.
- [x] Undo and redo while typing, word by word
- [x] Editing text of a page: a frame around it, letters past the edge of a form show, the custom colour, marks for spelling, and a note about
  another font only if that looks different
- [x] A click right at the start of a text box is for the cursor, not for the handle
- [x] Spelling no longer gives up on a text with many mistakes
- [x] Sidebar tabs show icons if there is room, or only icons if there is not. "..." always has all of the others.
- [x] A setting for the tools: at the bottom, on the left or on the right
- [x] Colours as `31, 95, 191` too, and taking one from the page
- [x] The icon while the web version loads

Left as it is, but open: the order of the sidebar tabs is fixed, and none can be hidden.

### Plan: the bar for shapes

Asked for on 30 December 2026, to be agreed on before it is built. Now there is a switch between outline and fill, a dot for the thickness, and a
list for dashes, and it is not clear what belongs together. Proposed, after PowerPoint, which has one menu for the fill and one for the outline:

- [ ] Two rows with a name in front, and no switch. "Fill" has "None" and the colours. "Outline" has "None", the colours, and the line.
- [ ] The line is one button, which shows it as it is: its colour, thickness and dashes. The dot, the numbers with plus and minus, and the
  list for dashes go. It opens a panel with thicknesses to choose from and a field for any other, and solid, dashed and dotted lines.
- [ ] Lines and arrows have no fill, so only the second row. The two ends are in the same panel, each with its shapes in a row.
- [ ] "Corners", order and delete are at the end of the first row, or of the only one, and always in the same place.
- [ ] The tool for drawing gets the same button for its line, without dashes.

To decide: whether an outline can be "None", as a shape without fill and outline can not be seen. Proposed: choosing "None" for one is not
possible while the other has none.

Decided while building v0.1.6, and open to change:

- Printing is in the menu and on Ctrl+P, and not in the toolbar. Undo and redo stay on the right, away from back and forward.
- A press on a drawing with the tool for drawing goes on drawing, rather than choosing it. Otherwise writing over a stroke would not work.
- What a tool uses is only remembered until the tab is closed. Only the custom colours are kept.
- While a line is dragged out, it shows without its ends and dashes.

Only if people ask: Bates numbering, PDF/A, comparing two PDFs, and checking whether a certificate can be trusted.

Left out: measuring, what print shops need, 3D and video, portfolios, accounts, a cloud and AI.

### Plan: signing and package managers

Proposed on 30 December 2026, with the rules and prices as they were that day. Nothing is applied for or submitted yet. The project is three days
old and has no stars, which rules out several of these for now.

Done, from the release after v0.1.6:

- [x] `SHA256SUMS` on each release, and an attestation of GitHub that its files were made by our workflow from that commit. That needs no key of
  ours, so there is none to lose. `gh attestation verify` checks it, and mise does by itself.

What to pay for, so that systems do not warn:

- [ ] **macOS: the Apple Developer Program, 99 USD a year.** The warning goes away for everybody at once, and Homebrew needs it too. Callum makes the
  account, a "Developer ID Application" certificate and a key for notarising. Those go in the secrets of the repository, and `cargo packager`
  signs and notarises with them.
- [ ] **Windows**, any one of these. None removes the warning of SmartScreen at once, not even the expensive EV certificates any more. It goes
  once enough people have downloaded the app, but with a signature that carries over to the next version, and the name of the publisher shows.
  - Artifact Signing of Microsoft: 9.99 USD a month, and made for GitHub Actions. For people only in the US and Canada, and for companies also in
    the EU, the UK and some other countries.
  - Otherwise a certificate for a person, whose key is in the cloud: about 209 EUR a year at Certum, or 129 USD at SSL.com and from 20 USD a month
    for signing. To ask before buying: whether it signs on GitHub without somebody typing a code.
  - The cheaper one of Certum for open source, about 50 EUR. The same question goes for that.
  - SignPath is free, but only for what has "a certain verifiable reputation", so it will likely refuse for now. It also wants a section "Code
    signing policy" in the README and on the releases, with who reviews and approves. The privacy statement that it asks for is `PRIVACY.md`.
  - The Microsoft Store: it signs by itself, and there is no warning at all. Needs a package in another format (MSIX), and Callum's account.
- [ ] **Linux: nothing to pay.** Packages are not signed one by one. Only a list of our own for `apt` would need a key (GPG), whose private half would be
  a secret of the repository. It is the way to get updates on Debian and Ubuntu.

Recommended: Apple first, as it helps the most. For Windows the Store, as it is the only way without a warning, and beside it a certificate for the
installer on GitHub.

Package managers that nothing stands in the way of:

- [x] mise: `mise use -g github:trolleyman/pdfrond` works since v0.1.5, straight from the releases. Tried on Linux only.
- [ ] winget (Windows). It takes installers that are not signed if they install silently and pass its virus scans, and has no rule about how
  known an app is. Callum has to agree to Microsoft's contributor licence and open the pull request. Files can be prepared here.
- [ ] AUR (Arch Linux), as `pdfrond-bin`, made of the `.tar.gz`. Needs an account there with an SSH key, which is Callum's.

Once the app is better known:

- [ ] Homebrew (macOS): signed and notarised, a repository of at least 30 days, and 225 stars, 90 forks or 90 watchers if we submit it
  ourselves (a third of that if somebody else does). A list of our own (a "tap") is possible before that, but does not remove the warning.
- [ ] Scoop (Windows), in its list "Extras": 100 stars or 50 forks. It would use the portable version.
- [ ] Flathub (Linux): not for apps that have "only existed for a very short period". Everything is built from source without a network.
  **Its files must not be written with AI, nor the pull request and the replies in it, so Callum has to do that alone.** How much of the
  app was written with AI has to be said, and they may refuse it for that. The ID would be `org.trolleyman.pdfrond`.

After that, a release can update winget and the AUR by itself, with a token for each on GitHub. The app does not look for updates, so
package managers are how people get new versions.

Rules: [mise](https://mise.jdx.dev/dev-tools/backends/github.html), [SmartScreen](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/smartscreen-reputation),
[Artifact Signing](https://learn.microsoft.com/en-us/azure/artifact-signing/quickstart), [SignPath](https://signpath.org/terms), [winget](https://github.com/microsoft/winget-pkgs/blob/master/doc/Validation.md),
[AUR](https://wiki.archlinux.org/title/AUR_submission_guidelines), [Homebrew](https://docs.brew.sh/Package-Acceptance-Policy),
[its apps](https://docs.brew.sh/Acceptable-Casks), [Scoop](https://github.com/ScoopInstaller/Extras),
[Flathub](https://docs.flathub.org/docs/for-app-authors/requirements).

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
  click a line. Pictures can also be resized and turned, and Delete removes either. Text and pictures can be turned. A double click, or the tool
  for editing text, types in it. What is inside of a form (a drawing within the page, as some programs make) only moves as a whole.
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

- KDE and Windows. On Windows, only GitHub has started the app.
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
- `crates/office`: Word, PowerPoint and Markdown files as PDFs, with krilla for writing and parley for laying out text. Apart from the PDF library.
- `crates/bench`: compares rendering with hayro and Poppler.
- `crates/wasm` and `web`: the earlier plain web viewer, now replaced by `crates/app` and kept only for comparison.
- `scripts/fetch-corpus.sh`: downloads the test PDFs, which are not in git.

## Releasing

See [README.md](README.md#releasing). The web version goes to GitHub Pages, which trolleyman.org shows at `/pdfrond/`.

## Testing

- `python3 scripts/licences.py` writes the licences that the About panel shows. To be run when dependencies change.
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
