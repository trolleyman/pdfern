# pdfrond-app

The [PDFrond](../../README.md) app for desktop and web, using [GPUI](https://www.gpui.rs).

    cargo run --release -p pdfrond-app -- file.pdf

| File | Contents |
| --- | --- |
| `viewer.rs`, `viewer/` | Main window, with a file for each feature |
| `platform.rs` | Files, printing and fonts, for each system |
| `open.rs` | Making documents of files, also of pictures, office and Markdown files |
| `field.rs` | Text field |
| `frame.rs`, `style.rs` | Title bar, colours and buttons |
| `ocr.rs` | Text recognition |
| `settings.rs` | Settings |

Web version: `scripts/build-web-app.py`. Installers: `cargo packager --release -p pdfrond-app`.
