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
if R8_CHECK_TIMEOUT=30 "$here/run-check.sh"; then
    echo "negative control: the app passed without the AAR's keep rules; the check has no teeth" >&2
    exit 1
fi
echo "negative control: failed without the keep rules, as it must"
