# pdfrond

PDF library behind [PDFrond](../../README.md): rendering, text, editing, forms and saving. No C dependencies.

The features `office` (Word, PowerPoint and Markdown files) and `sign` (certificates) are on by default. More about them, and about what is in
which file, is in [the docs](../../docs/pdf-library.md).

```rust
use pdfrond::Document;

let document = Document::open(std::fs::read("in.pdf")?)?;
let page = document.render(0, 2.0)?; // RGBA, 2 pixels per point
println!("{} x {}, {} pages", page.width, page.height, document.page_count());

// Every edit makes a new version. The old one stays usable, for undo.
let rotated = document.rotate_page(0, 1)?;
std::fs::write("out.pdf", rotated.save())?;
```

Not published on crates.io, and the API can still change. Borrowed code: [third_party](third_party/README.md).
