#!/usr/bin/env bash
# Builds size-check's release APKs (with and without the engine, per ABI) and
# prints what the engine adds, as a Markdown table (also appended to
# $GITHUB_STEP_SUMMARY in CI). Run from android/ with the native libraries built
# (or without -PskipCargo to build them).
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
"$here/../gradlew" --no-daemon -p "$here/.." :size-check:assembleWithEngineRelease :size-check:assembleWithoutEngineRelease "$@"
apks="$here/build/outputs/apk"
size() { stat -c %s "$1" 2>/dev/null || stat -f %z "$1"; }
so_size() { unzip -l "$1" | awk '/librusty_rival_ffi.so/ {print $1}'; }
mb() { awk -v b="$1" 'BEGIN { printf "%.2f MB", b / 1000000 }'; }
{
    echo "### Rusty Rival: what the engine adds to a release APK (R8 on, per-ABI split)"
    echo
    echo "| ABI | APK without engine | APK with engine | Engine adds (download) | Native library (installed, uncompressed) |"
    echo "|---|---|---|---|---|"
    for abi in arm64-v8a armeabi-v7a x86_64; do
        with=$(ls "$apks"/withEngine/release/*-"$abi"-release.apk)
        without=$(ls "$apks"/withoutEngine/release/*-"$abi"-release.apk)
        w=$(size "$with"); wo=$(size "$without"); so=$(so_size "$with")
        echo "| $abi | $(mb "$wo") | $(mb "$w") | $(mb $((w - wo))) | $(mb "$so") |"
    done
    echo
    echo "Download size is the APK file (compressed), as Google Play serves one ABI's split to a device."
} | tee -a "${GITHUB_STEP_SUMMARY:-/dev/null}"
