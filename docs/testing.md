# Testing

The scripts are in Python and run with [uv](https://docs.astral.sh/uv/), which gets the version and the packages that the top of each names.
So `scripts/test-web.py` is enough, with nothing to install before.

    cargo test -p pdfrond -p pdfrond-sign -p pdfrond-office -p pdfrond-app
    cargo test -p pdfrond --no-default-features
    cargo check --target wasm32-unknown-unknown -p pdfrond-app

GitHub runs these on Linux, Windows and macOS with each push, and starts the app there.

## The app, with a real mouse and keyboard

    scripts/test-desktop.py [folder for screenshots]

This starts the release build in a private GNOME session that nobody sees, clicks through the most important parts, and reads back what it saved. It needs
GNOME Shell. `scripts/desktop.py` is what controls the session, and is good for trying something once too:

```python
#!/usr/bin/env -S uv run --script
# /// script
# dependencies = ["jeepney"]
# ///
from desktop import Desktop, isolate

isolate()  # Otherwise a PDFrond that you have open would get the file.
d = Desktop("1400x900")
try:
    d.start("../target/release/pdfrond", "file.pdf")
    d.click(700, 500)
    d.shot("/tmp/picture.png")
finally:
    d.close()
```

Put it into `scripts` to run it. The places to click are in pixels, so the test needs new ones when the toolbar changes.

- `scripts/test-macos.swift` does the same on macOS. It types into whatever is in front, so it is made for GitHub's machines.
- `scripts/test-web.py` does the same for the web version, in Chrome.

## Test files

    scripts/fetch-corpus.py

downloads about 2,000 PDFs of other projects into `corpus`, which is not in git. [CORPUS.md](../scripts/CORPUS.md) says where they are from. They are not
trusted: only open them with the tools here.

Some tests go through all of them, and are left out otherwise: `cargo test --release -p pdfrond --test sweep -- --ignored`

## Comparing with other renderers

    cargo run --release -p pdfrond-bench -- corpus corpus

draws every file here, with hayro and with Poppler, and lists the largest differences and the slowest pages. It takes about half a minute.

    cargo run --release -p pdfrond-bench -- png file.pdf 1 2 out.png

puts one page from all three side by side. The other commands are listed without arguments.

A change that should only make things faster should not change a pixel, or say why it does.

## Speed

`scripts/bench-desktop.py <pdfrond> <file.pdf>` scrolls and zooms for 20 seconds and prints how long the frames took. In a file of 1,000 pages, a frame takes
about 2 ms (RTX 5080), and memory stays below 500 MB.

The slowest pages of the test files take about 0.4 seconds.
