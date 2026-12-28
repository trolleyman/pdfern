#!/bin/sh
# Builds the PDF library to web/pdfrond.wasm.
set -eu
cd "$(dirname "$0")/.."
target_dir=${CARGO_TARGET_DIR:-target}
cargo build --release --target wasm32-unknown-unknown -p pdfrond-wasm
cp "$target_dir/wasm32-unknown-unknown/release/pdfrond_wasm.wasm" web/pdfrond.wasm
ls -l web/pdfrond.wasm
