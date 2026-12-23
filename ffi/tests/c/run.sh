#!/usr/bin/env bash
# Builds the library for this machine and runs the C ABI test (NET-2205).
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/../../.." && pwd)"
cargo build --release --manifest-path "$repo/Cargo.toml" -p rusty-rival-ffi
out="$(mktemp -d)"
trap 'rm -rf "$out"' EXIT
cc -std=gnu11 -Wall -Wextra -Werror -I "$repo/ffi/include" "$here/test_c_api.c" -L "$repo/target/release" -lrusty_rival_ffi -lpthread -o "$out/test_c_api"
LD_LIBRARY_PATH="$repo/target/release" DYLD_LIBRARY_PATH="$repo/target/release" "$out/test_c_api"
