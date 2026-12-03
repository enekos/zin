#!/bin/sh
# Builds the guard's WebAssembly module and copies it next to the JS binding.
set -eu
cd "$(dirname "$0")"
rustup target add wasm32-unknown-unknown >/dev/null 2>&1 || true
CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}" cargo build --release --locked --target wasm32-unknown-unknown
cp "${CARGO_TARGET_DIR:-$PWD/target}/wasm32-unknown-unknown/release/zin_guard.wasm" ../js/zin_guard.wasm
