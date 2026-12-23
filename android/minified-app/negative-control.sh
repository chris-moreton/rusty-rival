#!/usr/bin/env bash
# The negative control for run-check.sh (NET-2204): with the AAR's consumer
# rules emptied, the R8-minified app must FAIL. If it passes, the check could
# not catch a missing keep rule. Restores the rules afterwards. Run from android/.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
rules="$here/../rival/consumer-rules.pro"
saved="$(mktemp)"
cp "$rules" "$saved"
trap 'cp "$saved" "$rules"; rm -f "$saved"' EXIT
: > "$rules"
"$here/../gradlew" --no-daemon -p "$here/.." :minified-app:assembleRelease -PrivalAbis=x86_64 -PskipCargo
out="$(mktemp)"
if R8_CHECK_TIMEOUT=30 "$here/run-check.sh" > "$out" 2>&1; then
    cat "$out"
    echo "negative control: the app passed without the AAR's keep rules; the check has no teeth" >&2
    exit 1
fi
# It must fail for the right reason: R8 stripped what JNI calls, not a timeout
# for some other cause.
if ! grep -q 'NoSuchMethodError.*RivalEngine\$Job' "$out"; then
    tail -40 "$out"
    echo "negative control: failed, but not with NoSuchMethodError for RivalEngine\$Job" >&2
    exit 1
fi
grep -m1 'NoSuchMethodError' "$out"
echo "negative control: failed without the keep rules, as it must"
