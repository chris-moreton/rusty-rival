#!/usr/bin/env bash
# The negative control for run-check.sh (NET-2204): with the AAR's consumer
# rules emptied, the R8-minified app must FAIL, and fail for the right reason:
# R8 stripped what JNI calls, so the native library cannot call
# RivalEngine$Job.complete (a NoSuchMethodError, logged once by the JNI layer
# when the first search ends). If the app passes, or fails for another reason,
# or that error never appears, this fails. Restores the rules afterwards. Run
# from android/ with an emulator or device connected.
#
# The evidence is read while the app runs, from its own process's log lines,
# with a large log buffer: on the API 34 emulator the single NoSuchMethodError
# line could be pushed out of the default buffer by system chatter before a
# later read (rusty-rival CI run 51352273946).
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
adb="${ANDROID_HOME:?}/platform-tools/adb"
pkg=com.netsensia.rivalchess.r8check
rules="$here/../rival/consumer-rules.pro"
saved="$(mktemp)"
cp "$rules" "$saved"
trap 'cp "$saved" "$rules"; rm -f "$saved"' EXIT
: > "$rules"
"$here/../gradlew" --no-daemon -p "$here/.." :minified-app:assembleRelease -PrivalAbis=x86_64 -PskipCargo

"$adb" install -r "$here/build/outputs/apk/release/minified-app-release.apk"
"$adb" logcat -G 16M > /dev/null 2>&1 || true
run="run$(date +%s%N)"
"$adb" shell am force-stop "$pkg"
"$adb" shell am start -n "$pkg/.CheckActivity" -e run "$run"
sleep 2
pid="$("$adb" shell pidof "$pkg" 2>/dev/null | tr -d '\r' || true)"
if ! [[ "$pid" =~ ^[0-9]+$ ]]; then
    pid="$("$adb" shell ps | tr -d '\r' | awk -v p="$pkg" '$NF == p { print $2; exit }')"
fi
if ! [[ "$pid" =~ ^[0-9]+$ ]]; then
    echo "negative control: the app is not running" >&2
    exit 1
fi

fail() {
    echo "$log" | tail -60
    echo "negative control: $1" >&2
    exit 1
}
log=""
for _ in $(seq 1 90); do
    # This process's lines only (threadtime: date time pid tid level tag: message).
    log="$("$adb" logcat -d -v threadtime | tr -d '\r' | awk -v p="$pid" '$3 == p' || true)"
    if grep -qF "$run RESULT ok" <<<"$log"; then
        fail "the app passed without the AAR's keep rules; the check has no teeth"
    fi
    if grep -q 'NoSuchMethodError.*RivalEngine\$Job' <<<"$log"; then
        grep -m1 'NoSuchMethodError' <<<"$log"
        echo "negative control: failed without the keep rules, as it must"
        exit 0
    fi
    if grep -qF "$run RESULT FAILED" <<<"$log"; then
        fail "the app failed, but not with NoSuchMethodError for RivalEngine\$Job"
    fi
    sleep 1
done
fail "no NoSuchMethodError for RivalEngine\$Job from the app within 90 s"
