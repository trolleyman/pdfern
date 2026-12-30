#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.12"
# ///
"""Builds the web version of the app into dist/web. Needs the wasm-bindgen command, in the version Cargo.lock has.

    scripts/build-web-app.py                 as for a release
    PROFILE=fast scripts/build-web-app.py    quicker to build again

It needs no packages, so `python3 scripts/build-web-app.py` does as well where there is no uv.
"""
import os, shutil, subprocess, sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "dist/web"
ASSETS = ROOT / "crates/app/assets"


def run(*command, **more):
    return subprocess.run([str(c) for c in command], cwd=ROOT, check=True, text=True, **more)


def main():
    profile = os.environ.get("PROFILE", "release")
    target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target"))
    OUT.mkdir(parents=True, exist_ok=True)
    # Recognising text is far too slow without SIMD, which every current browser has.
    flags = os.environ.get("RUSTFLAGS", "") + " -C target-feature=+simd128"
    run("cargo", "build", "--profile", profile, "--target", "wasm32-unknown-unknown", "-p", "pdfrond-app", env={**os.environ, "RUSTFLAGS": flags.strip()})
    run(os.environ.get("WASM_BINDGEN", "wasm-bindgen"), "--target", "web", "--no-typescript", "--out-dir", OUT,
        target / "wasm32-unknown-unknown" / profile / "pdfrond.wasm")

    # How large the app is, for the bar that shows while it loads.
    page = (ROOT / "crates/app/index.html").read_text(encoding="utf-8")
    (OUT / "index.html").write_text(page.replace("@SIZE@", str((OUT / "pdfrond_bg.wasm").stat().st_size)), encoding="utf-8")
    shutil.copy(ASSETS / "app/pdfrond.svg", OUT)
    (OUT / "ocr").mkdir(exist_ok=True)
    for file in [*(ASSETS / "ocr").glob("*.onnx"), ASSETS / "ocr/README.md", ASSETS / "ocr/LICENSE-APACHE"]:
        shutil.copy(file, OUT / "ocr")
    shutil.copytree(ASSETS / "spelling", OUT / "spelling", dirs_exist_ok=True)

    # Browsers do not share their fonts. TODO: choose a font to ship; until then this uses one from the system.
    font = os.environ.get("FONT") or run("fc-match", "-f", "%{file}", "Ubuntu", stdout=subprocess.PIPE).stdout
    shutil.copy(font, OUT / "font.ttf")
    # For Word and PowerPoint files, with the widths of the fonts that those use. Fetched when the first one is opened.
    fonts = OUT / "fonts"
    shutil.rmtree(fonts, ignore_errors=True)
    fonts.mkdir()
    families = ("LiberationSans-", "LiberationSerif-", "LiberationMono-", "Carlito-", "Caladea-")
    for file in Path(os.environ.get("OFFICE_FONTS", "/usr/share/fonts")).rglob("*.ttf"):
        if file.name.startswith(families):
            shutil.copy(file, fonts)
    if not any(fonts.iterdir()):
        print("No Liberation, Carlito or Caladea fonts found: Word and PowerPoint files will only have one font.", file=sys.stderr)
    for package in ["fonts-liberation", "fonts-crosextra-carlito", "fonts-crosextra-caladea"]:
        # Their licences have to come along.
        licence = Path("/usr/share/doc") / package / "copyright"
        if licence.is_file():
            shutil.copy(licence, fonts / f"{package}.txt")


if __name__ == "__main__":
    try:
        main()
    except subprocess.CalledProcessError as error:
        sys.exit(f"{error.cmd[0]} failed")
