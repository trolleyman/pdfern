<p align="center"><img src="crates/app/assets/app/pdfern.svg" width="112" alt=""></p>
<h1 align="center">PDFern</h1>

A fast PDF editor for the desktop and the browser. It opens, marks up, fills in, signs and changes PDF files, and everything
happens on your own computer: no account, no upload.

It is written in Rust, with its own PDF library, and draws with the graphics card through
[GPUI](https://www.gpui.rs). Pages of a 1,000 page file scroll at a few milliseconds a frame.

![A document with a highlight, a drawing, a text box and a comment](docs/markup.png)

## Features

- **Read**: thumbnails, bookmarks, links, search, selecting and copying text, passwords, printing, light and dark mode
- **Mark up**: highlight, underline, strike out, comments, text boxes in any script, drawing, and pictures that can be pasted,
  cropped, resized and turned
- **Fill in forms**: text, tick boxes, radio buttons and lists, with Tab from field to field
- **Change pages**: drag them to another place, turn, delete, and add those of other PDFs or pictures
- **Move** the text and pictures that are already on a page
- **Recognise text** in scans, so that it can be searched and copied (English for now)
- **Sign**: with a drawn signature or a photo of one, or with a certificate (`.p12` or `.pfx`), and see who signed a file and
  whether it changed since

| | |
| --- | --- |
| ![A form being filled in](docs/form.png) | ![Changing pages, in dark mode](docs/pages.png) |

## Installation

PDFern runs on Linux and in browsers. There are builds for Windows and macOS too, but nobody has tried them much yet.

Installers are on the [releases page](https://github.com/trolleyman/pdfern/releases). To build it yourself, install
[Rust](https://rustup.rs), and on Debian or Ubuntu
`libfontconfig-dev libwayland-dev libx11-xcb-dev libxkbcommon-x11-dev`, then run:

    cargo run --release -p pdfern-app -- file.pdf

For the web version, run `scripts/build-web-app.sh` and serve the folder `dist/web`.

## Development

| Where | What |
| --- | --- |
| `crates/pdf` | The PDF library: reading, drawing, changing and saving |
| `crates/sign` | Certificates and their signatures |
| `crates/app` | The app, for the desktop and the web |
| `crates/bench` | Compares the drawing with other programs |

`cargo test` runs the tests, and `scripts/test-desktop.py` uses the real app in a hidden GNOME session.
[PLAN.md](PLAN.md) has what is planned, what is known to be missing, and why things are the way they are.

## Licence

PDFern is under the [MIT licence](LICENSE). Some things that it contains have their own:

- Text recognition uses [ocrs](https://github.com/robertknight/ocrs), and its models, trained on the HierText dataset by Google
  Research, are under [CC BY-SA 4.0](crates/app/assets/ocr/README.md).
- The fork of GPUI's renderer in `vendor` is under the Apache licence 2.0.
- The PDF library has some tables, fonts and colours from [other projects](crates/pdf/third_party/README.md).
