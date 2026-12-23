#!/usr/bin/env bash
# What the engine adds to an iOS app (NET-2205). Links two minimal arm64
# release executables for iOS devices: one with the Swift wrapper and the
# engine's static library, one without. Both are dead-stripped (-dead_strip)
# and fully stripped, as an App Store build is. Prints a Markdown table (also
# appended to $GITHUB_STEP_SUMMARY in CI). Run on macOS with Xcode, after
# apple/build-xcframework.sh (or with target/aarch64-apple-ios built).
#
# The App Store's own "thinned" size needs an archived .ipa and App Store
# Connect. The compressed size below (zip deflate) is only a lower bound for the
# download: the App Store encrypts the executable, which then hardly compresses.
# The stripped binary size is what the app takes on the device.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
lib="$repo/target/aarch64-apple-ios/release"
sdk="$(xcrun --sdk iphoneos --show-sdk-path)"
out="$(mktemp -d)"
trap 'rm -rf "$out"' EXIT
common=(-O -target arm64-apple-ios15.0 -sdk "$sdk" -Xlinker -dead_strip)

# Top-level code is allowed only in main.swift when a module has several files.
cp "$here/with-engine.swift" "$out/main.swift"
xcrun swiftc "${common[@]}" -module-name WithoutEngine "$here/without-engine.swift" -o "$out/without"
xcrun swiftc "${common[@]}" -module-name WithEngine \
    -Xcc -fmodule-map-file="$repo/ffi/include/module.modulemap" -I "$repo/ffi/include" \
    "$repo"/apple/Sources/RustyRival/*.swift "$out/main.swift" \
    "$lib/librusty_rival_ffi.a" -o "$out/with"
# The static archive, never the dylib cargo also builds beside it: the engine
# must be inside the app binary, as in an app built from the XCFramework.
if otool -L "$out/with" | grep -q rusty_rival; then
    echo "size check: the app links the engine dynamically; the numbers would be wrong" >&2
    exit 1
fi
for b in with without; do
    xcrun strip "$out/$b"
    (cd "$out" && zip -q -9 "$b.zip" "$b")
done
size() { stat -f %z "$1"; }
mb() { awk -v b="$1" 'BEGIN { printf "%.2f MB", b / 1000000 }'; }
w=$(size "$out/with"); wo=$(size "$out/without")
wz=$(size "$out/with.zip"); woz=$(size "$out/without.zip")
{
    echo "### Rusty Rival: what the engine adds to an iOS app (arm64, release, dead-stripped, stripped)"
    echo
    echo "| | Without engine | With engine | Engine adds |"
    echo "|---|---|---|---|"
    echo "| App binary on the device | $(mb "$wo") | $(mb "$w") | $(mb $((w - wo))) |"
    echo "| Compressed (lower bound of the download) | $(mb "$woz") | $(mb "$wz") | $(mb $((wz - woz))) |"
    echo
    echo "The App Store encrypts the executable, and an encrypted executable hardly compresses: most of the"
    echo "engine is constant data (move tables, network), so the real download increase can be up to the binary"
    echo "figure. The compressed figure is only a lower bound; the real one comes from App Store Connect /"
    echo "TestFlight at the device step."
    echo
    echo "Static library before linking: $(mb "$(size "$lib/librusty_rival_ffi.a")") (unlinked object code; not what ships)."
} | tee -a "${GITHUB_STEP_SUMMARY:-/dev/null}"
