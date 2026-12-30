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
cp crates/app/assets/app/pdfrond.svg "$out/"
mkdir -p "$out/ocr"
cp crates/app/assets/ocr/*.onnx crates/app/assets/ocr/README.md crates/app/assets/ocr/LICENSE-APACHE "$out/ocr/"
mkdir -p "$out/spelling"
cp crates/app/assets/spelling/* "$out/spelling/"
# Browsers do not share their fonts. TODO: choose a font to ship; until then this uses one from the system.
cp "${FONT:-$(fc-match -f '%{file}' Ubuntu)}" "$out/font.ttf"
# For Word and PowerPoint files, with the widths of the fonts that those use. Fetched when the first one is opened.
rm -rf "$out/fonts" && mkdir "$out/fonts"
for family in LiberationSans LiberationSerif LiberationMono Carlito Caladea; do
    find "${OFFICE_FONTS:-/usr/share/fonts}" -name "$family-*.ttf" -exec cp {} "$out/fonts/" \;
done
for package in fonts-liberation fonts-crosextra-carlito fonts-crosextra-caladea; do
    # Their licences have to come along.
    [ ! -f "/usr/share/doc/$package/copyright" ] || cp "/usr/share/doc/$package/copyright" "$out/fonts/$package.txt"
done
[ -n "$(ls "$out/fonts")" ] || echo "No Liberation, Carlito or Caladea fonts found: Word and PowerPoint files will only have one font." >&2
