#!/usr/bin/env bash
# Installs the R8-minified release build of minified-app on the connected
# emulator or device, launches it and waits for its RIVAL_R8_CHECK result.
# An APK path as the argument checks that APK instead (aar-consumer's, which
# has the same code and package).
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
adb="${ANDROID_HOME:?}/platform-tools/adb"
apk="${1:-$here/build/outputs/apk/release/minified-app-release.apk}"
"$adb" install -r "$apk"
# A large log buffer, so the lines we look for are not pushed out by the
# emulator's own chatter (the API 34 Google APIs image logs heavily).
"$adb" logcat -G 16M > /dev/null 2>&1 || true
run="run$(date +%s%N)"
"$adb" shell am force-stop com.netsensia.rivalchess.r8check
"$adb" shell am start -n com.netsensia.rivalchess.r8check/.CheckActivity -e run "$run"
# R8_CHECK_TIMEOUT: seconds to wait (default 120; the CI negative control uses less).
timeout="${R8_CHECK_TIMEOUT:-120}"
for _ in $(seq 1 "$timeout"); do
    log="$("$adb" logcat -d -s RIVAL_R8_CHECK:* | grep -F "$run" || true)"
    if grep -q "RESULT ok" <<<"$log"; then
        echo "$log"
        exit 0
    fi
    if grep -q "RESULT FAILED" <<<"$log"; then
        echo "$log"
        "$adb" logcat -d | grep -A20 "RIVAL_R8_CHECK" | head -60
        exit 1
    fi
    sleep 1
done
echo "minified-app: no result after $timeout s" >&2
# The cause, if the app's process logged one (negative-control.sh looks for it).
"$adb" logcat -d | grep -E "NoSuchMethodError|NoSuchFieldError|ClassNotFoundException|UnsatisfiedLinkError|FATAL" | tail -20 || true
"$adb" logcat -d | tail -100
exit 1
