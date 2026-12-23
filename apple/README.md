# Rusty Rival for iOS (NET-2205)

A Swift package, `RustyRival`, over the engine's C ABI (`ffi/include/rusty_rival.h`). The C ABI is the single
source for iOS.

The binary is `RustyRivalFFI.xcframework`, built from the `ffi` crate. It holds static libraries for iOS devices
(arm64), the iOS simulator (arm64 and x86_64) and macOS (arm64 and x86_64).

The bindings are hand-written: UniFFI is MPL-2.0, which the NET-2207 licence policy rules out. The opening book
and the NNUE network are compiled into the library, so the package has no resources to bundle.

## API

`RivalEngine` behaves like the Java facade, and so like the Android AAR.

```swift
let engine = try RivalEngine()                 // 16 MiB hash, full strength, book off
try engine.setOpeningBook(.bundled)
let reply = try await engine.search(fen: RivalEngine.startFEN, moves: ["e2e4"], moveTimeMillis: 250)
let position = try engine.inspectPosition(fen: RivalEngine.startFEN, moves: ["e2e4", reply.move!])
```

- **Search results:** `search(...)` is async. Cancelling the task stops the search, and the call then returns
  normally with status `.stopped` (or `.move` if the search had already finished); it does not throw
  `CancellationError`. `startSearch(..., completion:)` returns a `SearchRequest` (`stop()`, `isDone`, `wait()`).
  Its completion is `@Sendable` and runs on the engine's worker thread, so main-actor code hops back itself
  (`Task { @MainActor in ... }`). A Swift 6 language-mode test target checks this from `@MainActor` code.
- **Busy engine:** one search runs at a time. Any other call during a search throws `RivalError.busy`. Bad input
  throws `.invalidFEN`, `.illegalMove` or `.invalidArgument`.
- **Other types:** `PolyglotBook` (`.bundled`, `init(data:)`, `moves(for:)`), and `PlayerRating` with
  `GameResult`.
- **Releasing an engine** stops its search: a request still running completes with the best move so far
  (`.move`); call `stop()` first for `.stopped`.
- **Hash:** 16 MiB on every platform, the Hash the strength levels are calibrated at (the Java engine used 8).
- **Games and seeds:** call `newGame()` for each game: a level's seeded choices come from the game seed.
  `gameSeed` / `setGameSeed(_:)` read and set it, to replay a game.
- **Difference from Android:** iOS frees an engine when it is released; Android frees it with `close()` (or
  when collected).

## Requirements

Xcode 16 or later (Swift 6 toolchain): `Package.swift` uses swift-tools-version 6.0. The library builds in Swift 5
language mode, and the API is checked from Swift 6 code too. iOS 13 and macOS 11 or later.

## Building and testing (macOS, Xcode)

```sh
rustup target add aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios aarch64-apple-darwin x86_64-apple-darwin
apple/build-xcframework.sh                     # apple/RustyRivalFFI.xcframework
cd apple && swift test                         # macOS
xcodebuild test -scheme RustyRival -destination 'platform=iOS Simulator,name=iPhone 17'
ffi/tests/c/run.sh                             # the C ABI from C (any host)
```

The tests follow the shared test plan, which is also run by the Android instrumented tests and by
`ffi/tests/c`:
- the Java `RivalEngineTest` and `RivalEngineBookTest` cases;
- completion, async search and cancellation;
- releasing a searching engine;
- concurrent engines, rating and version.

Strength levels (NET-2200) are covered: a level's search does not depend on the move time.

## App Store notes

- **Bitcode** is not used. Xcode no longer accepts it.
- **Privacy manifest:** the iOS library references none of Apple's required-reason APIs that are callable
  from C (file timestamp: `stat`, `fstat`, `lstat`, `fstatat`, `getattrlist` and its relatives; disk space:
  `statfs`, `statvfs` and their `f` forms; boot time: `mach_absolute_time`), so it needs no privacy manifest.
  `apple.yml` fails if one ever appears, so that a manifest is added rather than missed. (`sysctlbyname`,
  which Rust's standard library uses, is not on Apple's list.)
- **Private APIs:** none. The library links only libSystem.
- **Size:** each static library in the XCFramework is large (about 32 MB for arm64, 153 MB for the whole
  XCFramework, 44 MB zipped) because it is unlinked object code. What an app ships is the size after linking
  and dead-stripping. Measuring that, with a test app on a real iPhone, is a NET-2205 follow-up.
