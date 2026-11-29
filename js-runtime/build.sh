#!/bin/sh
# Builds the JavaScript sandbox module into ../bundled/js-runtime.wasm.
# Needs Rust and `rustup target add wasm32-wasip1`; rquickjs fetches its own WASI clang for QuickJS.
# The build folder lives outside the repository because that clang can't handle spaces in paths.
set -e
cd "$(dirname "$0")"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-${HOME}/.cache/rp-js-runtime-target}"
cargo build --release --locked --target wasm32-wasip1
cp "$CARGO_TARGET_DIR/wasm32-wasip1/release/rp_js_runtime.wasm" ../bundled/js-runtime.wasm
ls -l ../bundled/js-runtime.wasm
