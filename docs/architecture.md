# How it is built

| Crate | What it is | Depends on |
| --- | --- | --- |
| [`crates/pdfrond`](pdf-library.md) | The PDF library: reading, drawing, text, changing and saving, and PDFs as Word files | `sign` and `office`, as features that can be switched off |
| `crates/sign` | Certificates, and making and checking their signatures. Knows nothing about PDF. | |
| `crates/office` | Word, PowerPoint and Markdown files as PDFs. Knows nothing about reading PDFs. | |
| [`crates/app`](app.md) | The app for the desktop and the web | `pdfrond` |
| `crates/bench` | Compares drawing with other renderers, and measures it | `pdfrond` |

Everybody uses only `pdfrond`. The other two are crates of their own so that they build beside it, and not again with each change of it. Their tests
look at what they made with `pdfrond`, without its features, as a crate can not be a part of itself.

`vendor` has two crates with a fix of ours, which `Cargo.toml` puts in place of the originals. Each has a README that says what was changed.

## A document never changes

This is the idea that the rest follows from. `Document` is one version of a file. A change returns a new version, which shares the bytes of the file
and everything that did not change, and holds only the objects that did.

- **Undo** is a list of versions. Going back shows an older one.
- **Trying something out**, such as dragging a picture, makes a new version from the same starting point for each movement of the mouse. Only the last
  one is kept.
- **Work in the background** has a version of its own, so nothing can change under it. If the result comes too late, it is dropped.
- **Caches** go by the number of an object. New objects never reuse a number, and changed fonts and pictures always get a new one, so a cache is
  never wrong.

Saving writes the changes after the original bytes, which stay as they are. So nothing that PDFrond does not understand is lost, and certificate
signatures stay valid. Only damaged files, files that get another password and compressed copies are written anew.

## From a file to the screen

1. `document.rs` finds the objects of the file and the list of its pages. If the table of objects is damaged, it searches the whole file for them.
2. `interpret.rs` runs the drawing commands of a page, and paints them with `tiny-skia`. The same run can collect the characters with their places,
   which is where selecting, searching and editing text come from.
3. The app asks for pages in the background, first those in view: a picture of the whole page, and when zoomed in far a sharper one of the part in view.
   Until these are there, the thumbnail shows.
4. What is chosen on a page is drawn by the app itself, above a picture of the page without it (`viewer/float.rs`). So it follows the mouse in the
   same frame, however long the page takes.

## Coordinates

The library counts in points (1/72 inch) from the top left of the page as it is shown, also if the page is turned. PDF itself counts from the
bottom left of the unturned page, which only the code that reads and writes objects has to know about.
