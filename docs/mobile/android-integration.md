# Using Rusty Rival from the Android app

Moving from the Java engine (v41.0.0)? Start with the short checklist,
[switching-from-java-engine.md](https://github.com/chris-moreton/rusty-rival/blob/main/docs/mobile/switching-from-java-engine.md)
(in a release, `rival-mobile-<version>-switching-from-java-engine.md`).

Rusty Rival replaces the Java engine (`rivalchess-uci`, `rival.jar`). It comes as one AAR,
`rival-mobile-<version>-android.aar`. The AAR has the **same Java API** as the Java engine:

- the same packages, classes and method signatures;
- `com.netsensia.rivalchess.api.RivalEngine`, `com.netsensia.rivalchess.book.PolyglotBook`;
- `com.netsensia.rivalchess.engine.rating.PlayerRating` and `GameResult`.

So the app's engine code compiles unchanged. Underneath, the classes call the Rust engine, a native library
(`librusty_rival_ffi.so`) inside the AAR.

## 1. Adding the library

1. Take `rival-mobile-<version>-android.aar` from the release, along with
   `rival-mobile-<version>-SHA256SUMS.txt` to check it.
2. Remove the Java engine's jar from `app/libs` and from the build. The two contain the same class names.
3. Put the AAR in `app/libs` and depend on it once:

   ```groovy
   dependencies {
       implementation files("libs/rival-mobile-<version>-android.aar")      // build.gradle
   }
   ```

   ```kotlin
   dependencies {
       implementation(files("libs/rival-mobile-<version>-android.aar"))     // build.gradle.kts
   }
   ```

What the AAR needs and brings:

- **minSdk 21** (Android 5.0) or higher, and compileSdk 21 or higher. The classes are Java 8 bytecode.
  Tested with Android Gradle Plugin 9.5.3 and Gradle 9.9.4: CI builds a separate app from the AAR file with
  `implementation(files(...))` at compileSdk 34 and runs it on API 21 and 34 emulators.
- **No other dependencies:** no Kotlin standard library, no JNA, no coroutines.
- **Native libraries** for `arm64-v8a` and `armeabi-v7a` (phones) and `x86_64` (emulators). Google Play
  installs only the one a device needs.
- **R8:** the AAR carries its own consumer keep rules, so minified release builds work with nothing added
  (CI proves this with a minified app). Do not add `-keep` rules for it, and do not strip its native
  library.

## 2. Moving from the Java engine

The calls are the same; only the dependency changes. This is the mapping, for review:

| Java engine (rival.jar) | Rusty Rival AAR |
|---|---|
| `new RivalEngine()` | the same. Add `engine.close()` when the screen or controller that owns it is disposed (see section 5) |
| `RivalEngine.START_FEN`, `DEFAULT_OPENING_BOOK_MIN_ELO` | the same |
| `setStrengthElo(elo)`, `clearStrengthLimit()`, `newGame()` | the same; call `newGame()` for every game (section 6) |
| `startSearch(initialFen, moves, chess960, moveTimeMillis)` → `Request` | the same |
| `Request.stop()`, `isDone()`, `await()` | the same |
| `Result.getStatus/getMove/getNodes/getDepth/getElapsedMillis/getScore/isBookMove` | the same |
| `inspectPosition(initialFen, moves, chess960)` → `Position` (`getFen/getLegalMoves/getState`) | the same |
| `Status` (`MOVE`, `STOPPED`, `NO_LEGAL_MOVE`), `State` (7 values) | the same |
| `setOpeningBook`, `setOpeningBookEnabled`, `isOpeningBookActive`, `setOpeningBookMinElo`, `setOpeningBookSelection` | the same |
| `PolyglotBook.loadDefault/load(InputStream)/load(File)/fromBytes/movesFor`, `getSize`, `Selection`, `Entry` | the same; a book also has `close()` |
| `PlayerRating.START`, `PLACEMENT_GAMES`, `update(...)`, `opponentElo(player[, offset])`, `GameResult` | the same |
| — | new: `startSearch(..., SearchCallback)`, `getGameSeed()` / `setGameSeed(long)`, `RivalEngine.engineVersion()` |

What can behave differently:

- **Score:** `getScore()` is present whenever the search completed at least one iteration (`cp 38`,
  `mate 2`). The Java engine left it out after a timed-out search. Treat it as optional either way.
- **Error messages:** descriptive, for example `Illegal move at ply 5: a1a8`. The exception **types** are
  the Java engine's (`IllegalArgumentException`, `IllegalStateException`, `ExecutionException`).
- **Castling:** both castling spellings are accepted in both modes. Java took king-takes-rook only with
  `chess960`. What the engine returns is unchanged.
- **Already-compiled code:** Kotlin-only members of the Java engine (`Companion`, `INSTANCE`) do not exist,
  so code compiled against the old jar must be recompiled. Java source compiles as it is.
- **Strength levels (Elo 400 to 2800):** the same 400 to 2800 range. A level is a node budget plus a seeded
  error model, not a time. The table is this engine's own calibration, final for this release: 200 points
  apart means the stronger level scores about 76% against the weaker, measured in this engine's own games.
  The labels are tied to Stockfish 18's limited-strength levels with zero average difference over 1320 to
  2500; low labels play stronger than Stockfish's same number and high labels weaker, more so towards the
  ends: 1300 plays like Stockfish 1380 (80 points stronger) and 2500 like Stockfish 2365 (135 weaker), and
  below 1320 the scale rests on this engine's own games. The table and how it was fitted are in
  `docs/strength/README.md` in the repository.
- **Hash:** 16 MiB per engine, the Hash the levels are calibrated at. The Java engine used 8 MiB.

## 3. A move

```java
RivalEngine engine = new RivalEngine();          // off the main thread
engine.newGame();
engine.setStrengthElo(1200);
RivalEngine.Request request = engine.startSearch(RivalEngine.START_FEN,
        Arrays.asList("e2e4", "c7c5"), false, 250);
RivalEngine.Result result = request.await();     // blocks: off the main thread
if (result.getStatus() == RivalEngine.Status.MOVE) {
    String uciMove = result.getMove();           // check the game revision, then post to the UI
}
```

Or, without a waiting thread, use a callback, which runs on the engine's worker thread:

```java
engine.startSearch(fen, moves, false, 250, new RivalEngine.SearchCallback() {
    @Override public void onResult(RivalEngine.Result result) { handler.post(() -> show(result)); }
    @Override public void onError(RuntimeException error) { handler.post(() -> report(error)); }
});
```

Always pass the game's **start FEN and every move**, not only the current FEN, so that repetitions count.
Moves are lower-case UCI coordinates (`e2e4`, `a7a8q`).

For Chess960, pass the start FEN (Shredder-FEN or X-FEN castling rights) and `chess960 = true`. Castles are
then written king-takes-rook (`f1h1`), and `inspectPosition(...).getFen()` gives the real king and rook
squares for drawing.

## 4. Game state and legal moves

`inspectPosition(fen, moves, chess960)` returns three things:

- **The FEN**, with the full-move number counted from the start FEN.
- **Every legal move.** Filter by the two-character source square to highlight a piece's moves, and keep the
  promotion suffix when applying one.
- **The state:** `PLAYING`, `CHECK`, `CHECKMATE`, `STALEMATE`, `THREEFOLD`, `FIFTY_MOVE` or
  `INSUFFICIENT_MATERIAL`.
  - `THREEFOLD` and `FIFTY_MOVE` mean a draw *can be claimed*; the app decides whether to claim it.
  - A search in a mate or stalemate returns `NO_LEGAL_MOVE`.

Call it while the engine is idle, and cache the result for the displayed position.

## 5. Threads, lifecycle and errors

- **One search at a time.** While a search runs, every other method throws `IllegalStateException`,
  including setters, `newGame`, `inspectPosition` and a second `startSearch`. Finish or `stop()` the request
  and `await()` it first.
- **Run engine calls off the main thread.** `startSearch` checks the whole line before it returns. Each
  search runs on its own worker thread, which ends with the search: no engine thread stays running.
- **Stopping.** `request.stop()` stops only that request. If the stop lands before the result is
  published, `await()` returns `STOPPED` with a null move; after that, a stop does nothing. On rotation,
  takeback or a new game, mark the old game revision stale, stop the request, and check the revision again
  in the code that shows the result.
- **Closing.** `engine.close()` frees the native engine at once. A search still running then completes with
  the best move found so far, so stop it first if you need `STOPPED`. Close again does nothing; any other
  call after close throws `IllegalStateException`. An engine that is never closed is freed when it is
  garbage-collected, but close it when its owner is disposed.
- **Errors.**
  - Bad input throws `IllegalArgumentException`: a malformed FEN, an illegal or malformed move, an Elo
    outside 400 to 2800, or a move time outside 25 ms to one hour.
  - A null argument throws `NullPointerException`.
  - An internal engine failure reaches `await()` as `ExecutionException`, and `SearchCallback.onError` as a
    `RuntimeException`. The engine stays usable.
  - An exception thrown by your callback is caught and ignored.

## 6. Time and strength

- **Full strength.** The move time (25 ms to one hour) is the search budget, less a margin of 50 ms or half
  the move time, whichever is smaller. So 25 ms searches about 13 ms, and 1,000 ms about 950 ms.
- **Limited strength.** `setStrengthElo(400..2800)`. A level is bound by its node budget, not the move time,
  so it plays the same on every phone; `stop()` still ends it. The level stays across `newGame()`.
- **Call `newGame()` for every game.** A level's seeded choices come from the game seed, which `newGame()`
  draws afresh. Without it, every game repeats the same choices. As a safety net, a search with a
  different start FEN, or a different first move from the previous search's, also gets a new seed. Takebacks
  keep it, except that with the engine Black a different first move after taking back the first counts as a
  new game. A game that starts with the same first move as the last one is only new after `newGame()`.
- **Replaying a game.** `getGameSeed()` returns the game's seed: log it with the game. It is 64 bits in a
  signed `long`, so it may read as negative; store it as a `long`, or as text with `Long.toString` /
  `Long.parseLong`. `setGameSeed(seed)`
  before replaying the same moves gives the same choices. A replay starts with empty search tables, so a
  long game may part from the original after a few moves; its strength is the same.

## 7. Opening book

The AAR contains Rival's own book, built from 2300+ players' games in the Lichess database (CC0). It covers
the first 8 moves for each side.

```java
engine.setOpeningBook(PolyglotBook.loadDefault());   // on from now on
engine.setOpeningBookEnabled(false);                 // settings switch, keeps it loaded
boolean usingBook = engine.isOpeningBookActive();
```

- **A book move:** comes back at once, with `isBookMove()` true, zero nodes, depth and time, and a null
  score.
- **When the book is used:** full strength, and levels from 1400 up (`setOpeningBookMinElo` changes that).
  Never in Chess960.
- **Choosing:** weighted random by default; `setOpeningBookSelection(Selection.BEST)` always plays the
  heaviest move.
- **Other books:** `PolyglotBook.load(InputStream)`, `load(File)` or `fromBytes(byte[])` load another
  Polyglot book. A book is immutable and can be shared by several engines. `close()` frees one you no
  longer need; engines already using it keep their own reference.
- **Listing moves:** `book.movesFor(fen)` lists a position's book moves by weight, for an opening explorer
  or hints.

## 8. Player rating

- **A new player:** start at `PlayerRating.START` (600) with zero rated games.
- **Choosing the opponent:** at the start of a game, `PlayerRating.opponentElo(rating)` or
  `opponentElo(rating, offset)` picks it, rounded and clamped to 400 to 2800. Save it with the game.
- **After the result:** call `PlayerRating.update(oldRating, opponentElo, result, gamesAlreadyRated)` with
  `WIN`, `DRAW` or `LOSS` from the human's side.
  - The first 20 rated games use K=64, then K=24.
  - Store the returned unrounded rating together with the incremented count, keyed to the game, so a
    recreated Activity cannot apply it twice.
  - A negative `gamesAlreadyRated` throws.

## 9. Memory, size and start-up

- **Memory:** each engine uses a 16 MiB hash plus search tables. The network and the bundled book are
  inside the native library, loaded once per process. There are no files, downloads or extra processes.
- **Start-up:** create the engine outside the first move's clock, for example while the game screen loads.
  The first `RivalEngine` load also loads the native library.
- **Size:** the AAR is about 3.6 MB. Each device installs one ABI's native library, about 6 MB
  uncompressed, mostly the engine's move tables and network.

Measure cold start, first-search time and memory on the lowest phone you support before choosing UI
timeouts.

## 10. Checking an integration

`rival-mobile-<version>-examples.zip` holds reference code to copy into the app: `RivalAppExample.java`,
the Java engine's worked example (unchanged apart from comments), which uses the main calls in order
(it does not call `close()`; see section 5), and
`LongGameCheck.java`, a 600-ply game. They compile against the AAR's API, but the engine is an Android
native library, so they run only inside an Android app (off the main thread), not on a desktop JVM.

## 11. Licence

The library is built from the Rusty Rival repository, which is under the GNU General Public License v3.0 or
later. The release includes the licence (`rival-mobile-<version>-LICENSE.txt`) and the notices for the
third-party code the library contains (`rival-mobile-<version>-third-party-notices-android.txt`). Both files
are also inside the AAR, as `LICENSE.txt` and `THIRD-PARTY-NOTICES.txt`.
