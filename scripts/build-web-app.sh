#!/bin/sh
# Builds the web version of the app into dist/web. Needs the wasm-bindgen command, in the version Cargo.lock has.
set -eu
cd "$(dirname "$0")/.."
out=dist/web
mkdir -p "$out"
cargo build --release --target wasm32-unknown-unknown -p pdfern-app
"${WASM_BINDGEN:-wasm-bindgen}" --target web --no-typescript --out-dir "$out" \
    "${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/release/pdfern-app.wasm"
cp crates/app/index.html "$out/"
# Browsers do not share their fonts. TODO: choose a font to ship; until then this uses one from the system.
cp "${FONT:-$(fc-match -f '%{file}' Ubuntu)}" "$out/font.ttf"
