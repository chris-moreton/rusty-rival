#!/usr/bin/env bash
# Installs the measure app's release build on the connected phone or emulator,
# runs a measurement without a tap, and prints the results (also saved on the
# device). Run from android/ after ./gradlew :measure-app:assembleRelease.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
adb="${ANDROID_HOME:?}/platform-tools/adb"
pkg=com.netsensia.rivalchess.measure
"$adb" install -r "$here/build/outputs/apk/release/measure-app-release.apk"
"$adb" shell am start -S -n "$pkg/.MeasureActivity" --ez autorun true
sleep 2
# pidof (Android 7+); before that, toolbox ps lists every process. On Android
# 8+ plain ps lists only the shell's own, so pidof comes first.
pid="$("$adb" shell pidof "$pkg" 2>/dev/null | tr -d '\r' || true)"
if ! [[ "$pid" =~ ^[0-9]+$ ]]; then
    pid="$("$adb" shell ps | tr -d '\r' | awk -v p="$pkg" '$NF == p { print $2; exit }')"
fi
if ! [[ "$pid" =~ ^[0-9]+$ ]]; then
    echo "measure-app: the app is not running" >&2
    exit 1
fi
for _ in $(seq 1 300); do
    # This process's RIVAL_MEASURE lines, by the pid field of threadtime
    # (date time pid tid level tag: message), which every Android version prints.
    log="$("$adb" logcat -d -v threadtime -s RIVAL_MEASURE:* | tr -d '\r' | awk -v p="$pid" '$3 == p' | sed 's/^.*RIVAL_MEASURE[^:]*: //' || true)"
    if grep -q "^saved " <<<"$log"; then
        echo "$log"
        exit 0
    fi
    if grep -q "^FAILED" <<<"$log"; then
        echo "$log"
        exit 1
    fi
    sleep 1
done
echo "measure-app: no result after 300 s" >&2
exit 1
