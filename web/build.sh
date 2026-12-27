#!/bin/sh
# Builds the PDF library to web/pdfern.wasm.
set -eu
cd "$(dirname "$0")/.."
target_dir=${CARGO_TARGET_DIR:-target}
cargo build --release --target wasm32-unknown-unknown -p pdfern-wasm
cp "$target_dir/wasm32-unknown-unknown/release/pdfern_wasm.wasm" web/pdfern.wasm
ls -l web/pdfern.wasm
