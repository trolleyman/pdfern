# pdfrond-pdf

PDF library behind [PDFrond](../../README.md): rendering, text, editing, forms and saving. No C dependencies.

```rust
use pdfrond_pdf::Document;

let document = Document::open(std::fs::read("in.pdf")?)?;
let page = document.render(0, 2.0)?; // RGBA, 2 pixels per point
println!("{} x {}, {} pages", page.width, page.height, document.page_count());

// Every edit makes a new version. The old one stays usable, for undo.
let rotated = document.rotate_page(0, 1)?;
std::fs::write("out.pdf", rotated.save())?;
```

| Module | Contents |
| --- | --- |
| `parser`, `document`, `crypt`, `filter` | Reading files, including damaged and encrypted ones |
| `interpret`, `font`, `color`, `image`, `shading` | Rendering |
| `words`, `links` | Text, links and bookmarks |
| `annotate`, `forms`, `pages`, `content`, `layer`, `sign` | Editing |
| `save` | Saving |

Not published on crates.io, and the API can still change. Borrowed code: [third_party](third_party/README.md).
