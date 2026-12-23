# Using Rusty Rival from an iOS app

Rusty Rival comes as a Swift package, `RustyRival`, with the engine in a binary XCFramework. The API behaves
like the Android library's and the Java engine's `RivalEngine`, written as Swift: errors are Swift errors, and
searches are async or use completion handlers.

## 1. Adding the package

Requirements: **Xcode 16** or later, **iOS 13** or later (the package also builds for macOS 11 and later).

1. Take `RustyRival-swift-package-<tag>.zip` from the release and check it against `SHA256SUMS`.
2. Unzip it into the project, for example as `Vendor/RustyRival`.
3. In Xcode, choose **File > Add Package Dependencies… > Add Local…**, select that folder, and add the
   `RustyRival` library to the app target.

The package is the Swift sources, `Package.swift` and `RustyRivalFFI.xcframework`, which holds:

- iOS devices (arm64);
- the simulator (arm64 and x86_64);
- macOS.

The network and the opening book are compiled into the library, so there are no resources to bundle.

If you would rather depend on the XCFramework alone, use `RustyRivalFFI-<tag>.xcframework.zip`. Its SwiftPM
checksum is in the `.swiftpm-checksum` file, for a `binaryTarget(url:checksum:)`.

App Store:

- **Bitcode:** none. It is no longer used.
- **Private APIs:** none.
- **Privacy manifest:** the library uses none of Apple's required-reason APIs, so it needs no privacy
  manifest. CI checks this on every build.

## 2. A move

```swift
import RustyRival

let engine = try RivalEngine()                       // 8 MiB hash, full strength, book off
try engine.newGame()
try engine.setStrengthElo(1200)
let reply = try await engine.search(fen: RivalEngine.startFEN,
                                    moves: ["e2e4", "c7c5"],
                                    moveTimeMillis: 250)
if reply.status == .move, let move = reply.move {
    // check the game revision, then show it
}
```

- **Cancelling:** cancelling the task stops the search. The call then returns normally, with status
  `.stopped` (or `.move` if it had already finished); it does not throw `CancellationError`.
- **Without async:** `startSearch(...)` returns a `SearchRequest` with `stop()`, `isDone` and `wait()`, and
  can take a completion handler.
  - The completion is `@Sendable` and runs on the engine's worker thread. From main-actor code, hop back
    yourself:

    ```swift
    try engine.startSearch(fen: fen, moves: moves, moveTimeMillis: 250) { result in
        Task { @MainActor in self.show(result) }
    }
    ```
  - `wait()` blocks the calling thread, so never call it on the main thread.

Pass the game's **start FEN and every move**, so that repetitions count. Moves are lower-case UCI
coordinates (`e2e4`, `a7a8q`). For Chess960, pass the start FEN (Shredder-FEN or X-FEN rights) and
`chess960: true`. Castles are then written king-takes-rook.

## 3. Game state and legal moves

`try engine.inspectPosition(fen:moves:chess960:)` returns a `Position` with three parts:

- `fen`, with the full-move number counted from the start FEN;
- `legalMoves`;
- `state`: `.playing`, `.check`, `.checkmate`, `.stalemate`, `.threefold`, `.fiftyMove` or
  `.insufficientMaterial`.

`.threefold` and `.fiftyMove` mean a draw can be claimed; the app decides whether to claim it. A search in a
mate or stalemate returns `.noLegalMove`.

## 4. Threads, lifecycle and errors

- **One search at a time.** While a search runs, every other call throws `RivalError.busy`. Stop the request
  and wait for it first.
- **Workers.** Each search runs on its own worker thread, which ends with the search.
- **Stopping.** `stop()` reaches only its own request. A stop before the result is published gives
  `.stopped` with no move.
- **Releasing.** Releasing the last reference to an engine frees it and stops its search. A request does not
  keep its engine alive.
- **Errors.** Bad input throws one of:
  - `RivalError.invalidFEN`;
  - `.illegalMove`, for example `Illegal move at ply 5: a1a8`;
  - `.invalidArgument`: an Elo outside 400 to 2800, or a move time outside 25 ms to one hour.

  An internal failure is `.internalError`, and the engine stays usable.
- **Thread safety.** `RivalEngine`, `SearchRequest` and `PolyglotBook` can be used from any thread.

## 5. Time, strength, book and rating

- **Time:** a move time is the search budget, less 50 ms or half the move time, whichever is smaller.
- **Strength levels** (`setStrengthElo(400...2800)`, kept across `newGame()`): calibrated by NET-2200. Until
  a release says it includes them, the level is checked and stored, and decides book use, but the engine
  plays at full strength.
- **Book:** `try engine.setOpeningBook(.bundled)` turns on Rival's own book.
  - Its moves come back at once with `isBookMove` true and no score.
  - It is used at full strength and from 1400 up (`setOpeningBookMinElo`), and never in Chess960.
  - `setOpeningBookSelection(.best)` always plays the heaviest move; the default is weighted random.
  - Other books: `PolyglotBook(data:)` or `PolyglotBook(contentsOf:)`. `book.moves(for:)` lists a position's
    moves.
- **Rating:** `PlayerRating.start` (600). Choose the opponent with
  `PlayerRating.opponentElo(player:offset:)`, then after the game call
  `PlayerRating.update(player:opponent:result:gamesAlreadyRated:)`. K is 64 for the first 20 games, then 24.
  Store the unrounded rating with the game count.

## 6. Differences from Android

- **Hash size:** iOS chooses it (`RivalEngine(hashMB:)`, default 8 MiB). Android is fixed at 8 MiB.
- **Freeing:** iOS frees an engine when it is released. Android frees it with `close()`.

Otherwise the two behave the same: they share one engine library and one test plan.
