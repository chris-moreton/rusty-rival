#!/usr/bin/env bash
# The negative control for aar-consumer (NET-2204): the consumer app compiles
# against SDK 34, which only works because the AAR's metadata says
# minCompileSdk=21. This checks the app build would notice if that regressed.
# It takes the AAR in aar-consumer/libs/ (or the one given), checks it passes
# checkReleaseAarMetadata as it is, then rewrites a copy's metadata to
# minCompileSdk=36 and requires that check to FAIL, for that reason. Restores
# the original AAR afterwards. No emulator needed. Run from anywhere.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
gradlew="$here/../gradlew"
libs_aar="$here/libs/rival-mobile-android.aar"
src="${1:-$libs_aar}"
[ -f "$src" ] || { echo "negative control: no AAR at $src" >&2; exit 1; }
meta=META-INF/com/android/build/gradle/aar-metadata.properties

work="$(mktemp -d)"
saved="$work/original.aar"
cp "$src" "$saved"
had_libs_aar=0; [ -f "$libs_aar" ] && { had_libs_aar=1; cp "$libs_aar" "$work/libs.aar"; }
restore() {
    if [ "$had_libs_aar" = 1 ]; then cp "$work/libs.aar" "$libs_aar"; else rm -f "$libs_aar"; fi
    rm -rf "$work"
}
trap restore EXIT

check() { "$gradlew" --no-daemon -p "$here" checkReleaseAarMetadata --rerun-tasks > "$work/out.txt" 2>&1; }

unzip -p "$saved" "$meta" | grep -qx 'minCompileSdk=21' || {
    echo "negative control: the AAR's metadata does not say minCompileSdk=21:" >&2
    unzip -p "$saved" "$meta" >&2 || true
    exit 1
}

# 1. The AAR as built must pass, or the failure below would prove nothing.
cp "$saved" "$libs_aar"
if ! check; then
    echo "negative control: the unmodified AAR already fails checkReleaseAarMetadata:" >&2
    tail -30 "$work/out.txt" >&2
    exit 1
fi

# 2. The same AAR claiming minCompileSdk=36 must fail that check, for that reason.
mkdir -p "$work/x/$(dirname "$meta")"
unzip -p "$saved" "$meta" | sed 's/^minCompileSdk=.*/minCompileSdk=36/' > "$work/x/$meta"
cp "$saved" "$work/bad.aar"
(cd "$work/x" && zip -q "$work/bad.aar" "$meta")
unzip -p "$work/bad.aar" "$meta" | grep -qx 'minCompileSdk=36'
cp "$work/bad.aar" "$libs_aar"
if check; then
    echo "negative control: FAILED, the app built against an AAR demanding compileSdk 36" >&2
    exit 1
fi
if ! grep -q "compile against version 36 or later" "$work/out.txt"; then
    echo "negative control: failed, but not because of minCompileSdk 36:" >&2
    tail -30 "$work/out.txt" >&2
    exit 1
fi
echo "negative control: ok (minCompileSdk=21 passes; 36 is refused at compileSdk 34)"
