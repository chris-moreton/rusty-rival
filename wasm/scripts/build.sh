#!/bin/sh
# Builds the WebAssembly module: target/wasm32-wasip1/release/rusty_rival_wasm.wasm
# (or under CARGO_TARGET_DIR). Needs the target once:
#   rustup target add wasm32-wasip1
# The stack size and SIMD flags come from .cargo/config.toml.
set -eu
cd "$(dirname "$0")/../.."
cargo build --release -p rusty-rival-wasm --target wasm32-wasip1
out="${CARGO_TARGET_DIR:-target}/wasm32-wasip1/release/rusty_rival_wasm.wasm"
ls -l "$out"
sha256sum "$out" 2>/dev/null || shasum -a 256 "$out"
