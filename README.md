<p align="center"><img src="crates/app/assets/app/pdfrond.svg" width="112" alt=""></p>
<h1 align="center">PDFrond</h1>

Fast, open source, local-first PDF editor for desktop and web.

![Marking up a document](docs/markup.png)

## Features

- Opens PDFs, pictures, and Word, PowerPoint and Markdown files
- Viewer with thumbnails, bookmarks, search and printing
- Highlights, comments with replies, drawing with an eraser, shapes, text boxes, pictures and your own stamps
- Edit the text of a page, bookmarks and links
- Fill in forms, make them, and flatten them
- Reorder, rotate, crop, delete and add pages
- Page numbers, headers, footers and watermarks
- Move and turn text, pictures and shapes, also to other pages
- Show and hide layers
- OCR for scans, in languages with Latin letters
- Signatures: drawn, from a photo, or with a certificate
- Redact text and images, so that they are really gone
- Export as a Word document or as images
- Compress files, and protect them with a password
- Dark mode

| | |
| --- | --- |
| ![Filling in a form](docs/form.png) | ![Dark mode](docs/pages.png) |

How to use it is described [here](docs/using.md), and [what does not work](docs/limits.md) too.

## Installation

Installers for Linux, Windows and macOS are on the [releases page](https://github.com/trolleyman/pdfrond/releases). The one
for Windows has only been tried on GitHub's machines.

With [mise](https://mise.jdx.dev): `mise use -g github:trolleyman/pdfrond`

To build from source, install [Rust](https://rustup.rs) and run:

    cargo run --release -p pdfrond-app -- file.pdf

Debian and Ubuntu also need `libfontconfig-dev libwayland-dev libx11-xcb-dev libxkbcommon-x11-dev`. macOS needs Xcode.

For the web version, run `scripts/build-web-app.py` and serve `dist/web`.

## Development

| Folder | Contents |
| --- | --- |
| [`crates/pdfrond`](docs/pdf-library.md) | PDF library, for other programs too. The next two are features of it. |
| `crates/sign` | Certificate signatures |
| `crates/office` | Word, PowerPoint and Markdown files as PDFs |
| `crates/app` | Desktop and web app, using [GPUI](https://www.gpui.rs) |
| `crates/bench` | Rendering comparisons |

How it is built, tested and released is in [docs](docs/README.md), and what comes next in [PLAN.md](PLAN.md).

## Privacy

PDFrond does not collect any data. See the [privacy statement](PRIVACY.md).

## Licence

[MIT](LICENSE), except:

- OCR models from [ocrs](https://github.com/robertknight/ocrs), [CC BY-SA 4.0](crates/app/assets/ocr/README.md), and
  [PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR), [Apache 2.0](crates/app/assets/ocr/LICENSE-APACHE)
- `vendor`: Apache 2.0
- Fonts and tables in the PDF library: [see here](crates/pdfrond/third_party/README.md)
