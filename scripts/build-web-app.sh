#!/bin/sh
# Builds the web version of the app into dist/web. Needs the wasm-bindgen command, in the version Cargo.lock has.
# With PROFILE=fast it is quicker to build again.
set -eu
cd "$(dirname "$0")/.."
out=dist/web
profile=${PROFILE:-release}
mkdir -p "$out"
# Recognising text is far too slow without SIMD, which every current browser has.
RUSTFLAGS="${RUSTFLAGS:-} -C target-feature=+simd128" cargo build --profile "$profile" --target wasm32-unknown-unknown -p pdfrond-app
"${WASM_BINDGEN:-wasm-bindgen}" --target web --no-typescript --out-dir "$out" \
    "${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/$profile/pdfrond.wasm"
# How large the app is, for the bar that shows while it loads.
sed "s/@SIZE@/$(($(wc -c < "$out/pdfrond_bg.wasm")))/" crates/app/index.html > "$out/index.html"
mkdir -p "$out/ocr"
cp crates/app/assets/ocr/*.onnx crates/app/assets/ocr/README.md "$out/ocr/"
# Browsers do not share their fonts. TODO: choose a font to ship; until then this uses one from the system.
cp "${FONT:-$(fc-match -f '%{file}' Ubuntu)}" "$out/font.ttf"
