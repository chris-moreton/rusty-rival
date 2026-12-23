# Rusty Rival for Android (NET-2204)

An AAR with the Java API the Android app already uses. The classes, packages and methods match the Java
engine's (rivalchess-uci v41.0.0):

- `com.netsensia.rivalchess.api.RivalEngine`;
- `com.netsensia.rivalchess.book.PolyglotBook`;
- `com.netsensia.rivalchess.engine.rating.PlayerRating` and `GameResult`.

Underneath, the Java classes call the Rust engine through JNI. The library is `librusty_rival_ffi.so`,
built from the `ffi` crate for `arm64-v8a`, `armeabi-v7a` and `x86_64`.

The bindings are hand-written over the MIT/Apache `jni` crate. UniFFI is MPL-2.0, which the NET-2207
licence policy rules out. So the AAR needs no Kotlin stdlib and no JNA: it is plain Java, plus the native
library.

## Building

Needs the Android SDK and NDK r28c, `cargo-ndk`, the Android Rust targets and JDK 17.

```sh
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
cargo install cargo-ndk --locked
cd android
./gradlew :rival:assembleRelease                  # rival/build/outputs/aar/rival-release.aar
./gradlew :rival:connectedDebugAndroidTest -PrivalAbis=x86_64   # on a running emulator or device
./check-host.sh                                   # the Java API on a desktop JVM, no emulator
```

`minified-app/` is a consumer app whose release build is shrunk and obfuscated by R8. Build it with
`./gradlew :minified-app:assembleRelease`, then run `minified-app/run-check.sh`. It installs the app on the
running emulator or device, launches it, and reads its `RIVAL_R8_CHECK` result from the log. The app runs a
search, a stop, a callback, the book, a refused FEN and a rating. It passes only if the AAR's consumer rules
keep everything the native library calls through JNI. With the rules removed it fails with a
`NoSuchMethodError` for `RivalEngine$Job.complete`.

`aar-consumer/` is a separate Gradle build that takes the AAR **file** with `implementation(files(...))`,
as an app does, at compileSdk 34. Its code is minified-app's, so the same check runs on it:

```sh
./gradlew :rival:assembleRelease
cp rival/build/outputs/aar/rival-release.aar aar-consumer/libs/rival-mobile-android.aar
./gradlew -p aar-consumer assembleRelease
minified-app/run-check.sh aar-consumer/build/outputs/apk/release/aar-consumer-release.apk
```

Its negative control needs no emulator: `aar-consumer/negative-control.sh [path/to.aar]` checks the AAR
passes the app's `checkReleaseAarMetadata` at compileSdk 34, then that a copy whose metadata says
`minCompileSdk=36` is refused for that reason. CI runs it on the API 34 job.

`check-host.sh` runs `examples/RivalAppExample.java`, the Java engine's worked example, unchanged.

## Differences from the Java engine

An app switches by replacing the jar and recompiling (Kotlin-only members such as `Companion` are not there,
so already-compiled code does not link). What it can see change:

- **`close()`:** frees the native engine at once and stops a running search. A collected engine is freed
  too.
- **Callback overload:** `startSearch(..., SearchCallback)` delivers the result on the worker thread.
  Exceptions thrown by the callback are caught.
- **Castling spellings:** both spellings are accepted in both modes. See `mobile/README.md`.
- **Score:** present whenever an iteration completed, where Java leaves it out after an aborted (timed-out)
  search.
- **Error messages:** descriptive (`Illegal move at ply 5: a1a8`). The exception types match, but where Java
  says `Failed requirement.` the messages differ.
- **Book lifetime:** `PolyglotBook.close()` frees a book; engines already using it keep their own reference.
- **Hash:** 16 MiB, the Hash the strength levels are calibrated at (the Java engine used 8 MiB), so a little
  more memory per engine.
- **Game seed:** call `newGame()` for each game, since a level's seeded choices come from the game seed.
  `getGameSeed()` / `setGameSeed(long)` are new, for replaying a game.
- **iOS differs:** the Swift API frees an engine when it is released; here `close()` frees it.
- **Strength levels:** NET-2200's calibration of the same 400 to 2800 scale. A level is bound by its node
  budget, not the move time, as in the Java engine.

## Size

The AAR is about 3.6 MB. Each ABI's library is about 6 MB before compression. Most of that is the engine's
precomputed move tables, about 4 MB, and the 0.8 MB network. An app ships one ABI per device: Google Play
splits by ABI, and so does an App Bundle. The R8 keep rules are in `rival/consumer-rules.pro`.
