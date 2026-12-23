#!/usr/bin/env bash
# Builds the JNI library for this machine and runs the Java API against it on a
# desktop JVM: examples/RivalAppExample.java, unchanged from the Java engine.
# A fast check of the bindings without an emulator (NET-2204). Needs a JDK.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
repo="$(dirname "$here")"
cargo build --release --manifest-path "$repo/Cargo.toml" -p rusty-rival-ffi --features jni
out="$(mktemp -d)"
trap 'rm -rf "$out"' EXIT
javac -d "$out" $(find "$here/rival/src/main/java" -name '*.java') "$here/examples/RivalAppExample.java" "$here/examples/LongGameCheck.java"
java -Djava.library.path="$repo/target/release" -cp "$out" RivalAppExample
# -Xcheck:jni reports JNI misuse, such as a native call holding too many local
# references; any such warning fails the check.
java -Xcheck:jni -Djava.library.path="$repo/target/release" -cp "$out" LongGameCheck 2>&1 | tee "$out/jni.txt"
if grep -q "WARNING in native method\|FATAL ERROR in native method\|JNI local refs" "$out/jni.txt"; then
    echo "check-host: -Xcheck:jni reported a problem" >&2
    exit 1
fi
