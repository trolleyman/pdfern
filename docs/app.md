# The app

`crates/app` is one program for Linux, Windows, macOS and the web, with [GPUI](https://www.gpui.rs) for the interface.

    cargo run --profile fast -p pdfrond-app -- file.pdf

`--profile fast` runs nearly as fast as `--release`, and builds much quicker after a small change.

## What is where

| File | What it is |
| --- | --- |
| `main.rs` | Starting, and what the command line can say |
| `tabs.rs` | A window with its tabs |
| `viewer.rs` | A document in a tab: the pages, the toolbar, scrolling, and asking for pictures of pages |
| `viewer/edit.rs` | Versions of the document, undo, and saving |
| `viewer/markup.rs` | The tools at the bottom, and choosing, moving and changing what was added to a page |
| `viewer/markup/shape_bar.rs` | The fill, outline and line of shapes |
| `viewer/float.rs` | What is chosen, drawn by the app itself |
| `viewer/arrange.rs`, `viewer/edit_text.rs` | Moving and typing in what is part of a page |
| `viewer/menu.rs` | The menus, which Ctrl+K searches too |
| `viewer/*.rs` | One file for each panel and part of the sidebar |
| `platform.rs`, `macos.rs`, `windows_print.rs`, `frame.rs` | What works differently on each system |
| `field.rs`, `style.rs` | The text field; colours, icons and buttons |
| `settings.rs` | The settings, as lines of `name=value` |

## Changing the document

`Viewer` has three ways to show a new version, all in `viewer/edit.rs`:

- `edit(new, "add comment", cx)` for a change that is done. The name shows as "Undo add comment".
- `preview(new, "move picture", cx)` while something still goes on, such as dragging. Each one starts from `base()`, the version before all of it.
- `settle(cx)` keeps what was previewed as one step to undo, and `abandon(cx)` goes back to before it.

While somebody types, there are steps for each word (`viewer/steps.rs`), and all of it becomes one step of the document at the end.

## Adding things

**A setting:** a `choice!` in `settings.rs`, a field in `Settings` with its line in `read` and `text`, and a `row` in `settings_panel` of `viewer.rs`.
The first value is the default. Older settings files without it go on working.

**Something in the menu:** an action in the `actions!` list of `viewer.rs`, an entry in `viewer/menu.rs`, and an `on_action` where the others are.

**An icon:** a file in `assets/icons`, 20 by 20, drawn with lines of 1.4, and its name in the `icons!` list of `style.rs`.

**A tool:** a value of `Tool` in `viewer/markup.rs`, its place in `slots`, and what a press, a movement and letting go do in `markup_down`, `markup_move`
and `markup_up`.

## The web

    scripts/build-web-app.py
    python3 -m http.server 8765 --bind 127.0.0.1 -d dist/web

It needs `wasm-bindgen` in the version that `Cargo.lock` has. The app draws on a canvas. There are no threads, so long work makes room for the
next frame every so often. `Instant` has to come from `web_time` there, which `viewer.rs` sees to.
