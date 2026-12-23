#!/usr/bin/env bash
# Builds RustyRivalFFI.xcframework (NET-2205) from the `ffi` crate: static
# libraries for iOS devices (arm64), the iOS simulator (arm64 + x86_64) and
# macOS (arm64 + x86_64), with the C header and module map. Run on macOS with
# Xcode and the Rust targets installed.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
repo="$(dirname "$here")"
targets=(aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios aarch64-apple-darwin x86_64-apple-darwin)
for t in "${targets[@]}"; do
    cargo build --release --manifest-path "$repo/Cargo.toml" -p rusty-rival-ffi --target "$t"
done
lib() { echo "$repo/target/$1/release/librusty_rival_ffi.a"; }
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/ios-sim" "$work/macos" "$work/headers"
lipo -create "$(lib aarch64-apple-ios-sim)" "$(lib x86_64-apple-ios)" -output "$work/ios-sim/librusty_rival_ffi.a"
lipo -create "$(lib aarch64-apple-darwin)" "$(lib x86_64-apple-darwin)" -output "$work/macos/librusty_rival_ffi.a"
cp "$repo/ffi/include/rusty_rival.h" "$repo/ffi/include/module.modulemap" "$work/headers/"
rm -rf "$here/RustyRivalFFI.xcframework"
xcodebuild -create-xcframework \
    -library "$(lib aarch64-apple-ios)" -headers "$work/headers" \
    -library "$work/ios-sim/librusty_rival_ffi.a" -headers "$work/headers" \
    -library "$work/macos/librusty_rival_ffi.a" -headers "$work/headers" \
    -output "$here/RustyRivalFFI.xcframework"
du -sh "$here/RustyRivalFFI.xcframework"
