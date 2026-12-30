# The PDF library

`crates/pdfrond` reads, draws, changes and writes PDFs, and depends on nothing of the app. `cargo doc -p pdfrond --open` lists everything in it.

```rust
use pdfrond::{Document, Mark, New};

let document = Document::open(std::fs::read("file.pdf")?)?;
let picture = document.render(0, 2.0)?; // The first page, with 2 pixels per point.
let text = document.page_text(0);
println!("{}", text.slice(0..text.len()));

// A change returns a new version, and what was added.
let part = [72.0, 72.0, 200.0, 90.0];
let new = New::Mark { mark: Mark::Highlight, parts: &[part], turn: 0, color: [255, 214, 10] };
let (changed, id) = document.annotate(0, new)?;
std::fs::write("changed.pdf", changed.save())?;
```

## Features

Both are on unless switched off, and then their crates are not built either:

| Feature | What it adds | Crates in all |
| --- | --- | --- |
| none, with `default-features = false` | Everything about PDFs | about 120 |
| `sign` | `Document::sign`, `check_signature` and `open_as`, with `pdfrond::certificate::Identity` for a `.p12` or `.pfx` file | about 240 |
| `office` | `Document::open_any`, `from_office`, `from_markdown` and `to_docx`, and the rest of `pdfrond::office` | about 320 with both |

```rust
use pdfrond::{Document, NewSignature, certificate::Identity};

let document = Document::open_any(std::fs::read("letter.docx")?, "")?;
std::fs::write("letter.pdf", document.save())?;

let identity = Identity::open(&std::fs::read("me.p12")?, "password")?;
let lines = ["Signed by Ada".to_string()];
let new = NewSignature { page: 0, rect: [72.0, 700.0, 252.0, 744.0], name: "Ada", lines: &lines, mark: None, time: "D:20261230120000Z" };
std::fs::write("signed.pdf", document.sign(&new, &identity)?)?;
```

## What is where

| Files | What they do |
| --- | --- |
| `document`, `object`, `parser`, `filter`, `crypt` | The structure of a file: objects, streams, passwords, and repairing |
| `save`, `shrink`, `password`, `collect` | Writing: changes at the end, anew, smaller, with a password |
| `interpret`, `color`, `shading`, `image`, `jpx`, `font`, `optional` | Drawing pages |
| `words`, `layout`, `tables` | Text for selecting and searching, and as paragraphs for Word files |
| `annotate`, `erase`, `flatten`, `clip` | What is added to a page: marks, text boxes, drawings, shapes, pictures, comments |
| `content`, `edit_text`, `stand_in`, `replace`, `fill_sign` | Changing what a page itself draws |
| `redact`, `traces` | Taking things out of a file so that nothing of them is left |
| `pages`, `crop`, `page_size`, `running` | Whole pages, and their headers, footers and watermarks |
| `with_sign`, `with_office`, `write_docx` | What the features add |
| `forms`, `fields`, `find_fields`, `scripts` | Filling in forms and making them |
| `links`, `outline`, `attachments`, `details`, `layer`, `sign` | Links, bookmarks, files within the file, its details, text over scans, signatures |

Each file begins with a comment that says more.

## Rules

- **Files are not trusted.** Many are damaged, and some are made to do harm. Nothing may crash, go on forever or take all the memory. Sizes that a file
  names are checked before anything is made of that size, and nesting has a limit.
- **Read what others read.** If a file is wrong but other viewers show it, it should show here too, in the same way.
- **Leave the rest alone.** A change writes only what it has to. What the library does not know stays as it was.
- **Restrictions in a file are ignored on purpose.** Every file that can be opened can be changed.
- **No code from MuPDF**, because of its licence (AGPL). What was taken from elsewhere is listed in `crates/pdfrond/third_party`.

## Standards beyond the usual

- Brotli streams (`BrotliDecode`), which newer versions of the format allow
- JPEG 2000, JBIG2 and fax pictures, by the crates of [hayro](https://github.com/LaurenzV/hayro)
- Encryption with RC4 and AES up to 256 bits, for passwords and for certificates
