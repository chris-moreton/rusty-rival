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
javac -d "$out" $(find "$here/rival/src/main/java" -name '*.java') "$here/examples/RivalAppExample.java"
java -Djava.library.path="$repo/target/release" -cp "$out" RivalAppExample
