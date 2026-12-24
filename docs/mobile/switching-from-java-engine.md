# Switching the Android app from the Java engine (v41.0.0) to Rusty Rival

This is the short version, for moving an app that uses the Java engine (`rivalchess-uci` v41.0.0, the
`rivalchess-v41.0.0.jar`) onto the Rusty Rival Android library. The full guide is
[android-integration.md](https://github.com/chris-moreton/rusty-rival/blob/main/docs/mobile/android-integration.md)
(in a release, `rival-mobile-X.Y.Z-android-integration.md`); this page lists what you need to do and every
difference you will see.

In one line: **replace the jar with the AAR, raise minSdk to 21 if it is lower, recompile, and add
`engine.close()` where the engine's owner is disposed.** The Java API is the same: the same packages,
classes, method signatures, enums and exception types.

## 1. Download

The library is published on GitHub as a release titled **"Rival mobile library mobile-vX.Y.Z"**:

`https://github.com/chris-moreton/rusty-rival/releases/tag/mobile-vX.Y.Z`

It is never marked "Latest": that badge belongs to the desktop engine (`vX.Y.Z` releases), so look for the
release by its title or tag. From it, take:

| File | What it is |
|---|---|
| `rival-mobile-X.Y.Z-android.aar` | the library: Java classes plus the native engine for `arm64-v8a`, `armeabi-v7a` and `x86_64` |
| `rival-mobile-X.Y.Z-SHA256SUMS.txt` | checksums: `sha256sum -c --ignore-missing rival-mobile-X.Y.Z-SHA256SUMS.txt` (macOS: `shasum -a 256 -c --ignore-missing …`) |
| `rival-mobile-X.Y.Z-examples.zip` | reference code to copy into the app, not programs to run on their own: `RivalAppExample.java`, the Java engine's worked example (unchanged apart from comments), and `LongGameCheck.java`, a 600-ply game. The engine is an Android native library, so they run only inside an Android app, not on a desktop JVM |
| `rival-mobile-X.Y.Z-switching-from-java-engine.md` | this guide |
| `rival-mobile-X.Y.Z-android-integration.md` | the full guide |
| `rival-mobile-X.Y.Z-LICENSE.txt`, `…-third-party-notices-android.txt` | the licence and notices (also inside the AAR) |

## 2. Gradle

1. **Remove the Java engine jar** from `app/libs` and from the build. Both contain
   `com.netsensia.rivalchess.*`, so they cannot be on the classpath together. Check a wildcard such as
   `fileTree(dir: 'libs', include: ['*.jar'])` no longer picks it up.
2. **Put the AAR in `app/libs`** (keeping its file name) **and add it once** in the app module's build
   file. Groovy (`build.gradle`):

   ```groovy
   dependencies {
       implementation files("libs/rival-mobile-X.Y.Z-android.aar")
   }
   ```

   Kotlin DSL (`build.gradle.kts`):

   ```kotlin
   dependencies {
       implementation(files("libs/rival-mobile-X.Y.Z-android.aar"))
   }
   ```

3. **Raise the app's minSdk to 21 (Android 5.0) if it is lower.** Chris has decided the app requires
   Android 5.0 from this release on. Set `minSdk = 21` (or `minSdkVersion 21`) in the app module. The AAR's
   manifest declares minSdk 21, so leaving the app lower fails the manifest merge. What this means for
   users: devices on Android 4.x stop getting app updates from Google Play; the copy already installed on
   them keeps working, at the last version that supported them.
4. **compileSdk 21 or higher.** The classes are Java 8 bytecode, like v41's, and use only `java.*` APIs:
   no Kotlin, no AndroidX, no desugaring needed. (The v41 jar also carried the Kotlin standard library
   inside it; that is gone.)
5. **Android Gradle Plugin: tested with AGP 9.5.3 and Gradle 9.9.4 only.** CI builds a separate app that
   takes the AAR file exactly as above, `implementation(files(...))`, at compileSdk 34 with R8 on, and runs
   it on API 21 and 34 emulators; the release workflow builds it again from the published AAR file. Older
   plugins are untested: below AGP 3.0 there is no `implementation` and no Java 8 class-file support, so an
   app on an old plugin needs upgrading first.
6. **ABIs.** If the app sets `ndk { abiFilters ... }`, include `arm64-v8a` and `armeabi-v7a` for phones,
   and `x86_64` for emulators. There is no 32-bit `x86` library, so use an x86_64 emulator image. An App
   Bundle (or ABI splits) delivers one ABI's library to each device.

Nothing else is needed: no extra dependencies, files, downloads or permissions. The network and the
opening book are inside the native library, so there are no assets or Java resources to keep.

## 3. ProGuard / R8

- **Add nothing for Rusty Rival.** The AAR carries its own consumer keep rules, and CI checks that a
  minified, obfuscated release app works with them (and fails without them).
- **Remove the old engine's rules,** if the app has any: keeps for `com.netsensia.rivalchess`, Kotlin, or
  the jar's resources (`rival-h64-sb0688.bin`, `rival-book.bin`). They are no longer needed.
- **Do not strip the native library** (`librusty_rival_ffi.so`), for example with a packaging exclude.

## 4. The API, call by call

Java source that used v41 compiles unchanged. Code compiled against the old jar must be recompiled:
Kotlin-only members such as `RivalEngine.Companion`, `PolyglotBook.Companion`, `PlayerRating.INSTANCE`
and the enums' `getEntries()` are gone.

| Java engine v41.0.0 | Rusty Rival AAR |
|---|---|
| `new RivalEngine()` | the same; **new:** `close()` (section 5) |
| `START_FEN`, `DEFAULT_OPENING_BOOK_MIN_ELO` (1400) | the same |
| `setStrengthElo(400..2800)`, `clearStrengthLimit()` | the same |
| `newGame()` | the same; call it for every game (section 6) |
| `startSearch(initialFen, moves, chess960, moveTimeMillis)` → `Request` | the same; **new:** an overload with a `SearchCallback` |
| `Request.stop()`, `isDone()`, `await()` | the same |
| `Result`: `getStatus`, `getMove`, `getNodes`, `getDepth`, `getElapsedMillis`, `getScore`, `isBookMove` | the same |
| `inspectPosition(initialFen, moves, chess960)` → `Position`: `getFen`, `getLegalMoves`, `getState` | the same |
| `Status` (`MOVE`, `STOPPED`, `NO_LEGAL_MOVE`), `State` (7 values) | the same |
| `setOpeningBook`, `setOpeningBookEnabled`, `isOpeningBookActive`, `setOpeningBookMinElo`, `setOpeningBookSelection` | the same |
| `PolyglotBook.loadDefault()`, `load(InputStream)`, `load(File)`, `fromBytes(byte[])`, `movesFor(fen)`, `getSize()`, `Selection`, `Entry` | the same; **new:** `close()` |
| `PlayerRating.START`, `PLACEMENT_GAMES`, `update(...)`, `opponentElo(player[, offset])`, `GameResult` | the same |
| none | **new:** `getGameSeed()` / `setGameSeed(long)`, `RivalEngine.engineVersion()` |

## 5. Every difference you will see

**Things to add to the app**

- **`engine.close()`: new, and the app must call it.** v41 had no `close()`; this engine holds native
  memory, so call `close()` on each engine when the app is finished with it, for example when the screen or
  controller that owns it is disposed:

  ```java
  engine.close();   // e.g. in onDestroy(), or wherever the engine's owner is torn down
  ```

  It frees the native engine at once. Closing twice does nothing; any other engine call after it throws
  `IllegalStateException`. A search still running when you close completes with the best move so far
  (`MOVE`), so `stop()` it first if you want `STOPPED`. If that search has a `SearchCallback`, the callback
  still runs once, on the engine's worker thread, after `close()`: ignore a result that arrives once the
  screen or owner is gone (for example, check a `destroyed` flag before touching the UI). An engine you
  never close is freed when it is garbage-collected, but don't rely on that.
- **`PolyglotBook.close()`** frees a book you loaded yourself. Engines already using it keep their own
  reference, so closing it never breaks a running game. `loadDefault()`'s shared book ignores `close()`.

**Behaviour that changed**

- **Playing strength.** Full strength is a different engine. Its moves will not match v41's, and its
  strength is not the same.
- **Elo levels.** The same 400 to 2800 range and the same calls, but the levels are this engine's own
  calibration: a level's node budget and move choices differ from v41's, so a level may feel stronger or
  weaker than the same number did. The table is final for this release: 200 points apart means the stronger
  level scores about 76% against the weaker, measured in this engine's own games. The labels are tied to
  Stockfish 18's limited-strength levels with zero average difference over 1320 to 2500; low labels play
  stronger than Stockfish's same number and high labels weaker, more so towards the ends: 1300 plays like
  Stockfish 1380 (80 points stronger) and 2500 like Stockfish 2365 (135 weaker), and below 1320 the scale
  rests on this engine's own games. The table and how it was fitted are in `docs/strength/README.md` in the
  repository. A level is bound by its node budget, not the move time, as in v41, so it plays the same on any
  phone.
- **Memory.** Each engine has a 16 MiB hash (v41: 8 MiB), the size the levels are calibrated at. It is
  native memory, not Java heap, so look at "Native" in the Android Studio memory profiler, not "Java". On
  an API 21 emulator, one engine added about 25 MB to the process's peak. Measure on a real phone.
- **App size.** The v41 jar is 4.0 MB. The AAR adds about 1.2 MB to the download and about 7.5 MB
  installed, per ABI (the installed figure is for an app with minSdk below 23, where the library is stored
  compressed in the APK and also extracted on install).
- **Score.** For a `MOVE` result, `getScore()` is now present whenever the search completed at least one
  iteration, including when its time ran out part-way through an iteration; v41 returned null then. It is
  still null for a `STOPPED` result and for a book move, so treat it as optional.
- **Castling spellings.** Both spellings are accepted in both modes: `e1h1` for an orthodox castle with
  `chess960` false, and `e1g1` with `chess960` true where that can only be the castle. v41 rejected these.
  The moves the engine returns are written exactly as in v41.
- **Error messages.** Descriptive (`Illegal move at ply 5: a1a8`) where v41 often said
  `Failed requirement.` The exception types are the same, so match on the type, not the text.
- **Levels now vary from game to game.** v41 at a level played the same move in the same position in
  every game, with or without `newGame()`: its move-error seed was a constant. Now a level's choices come
  from a game seed that `newGame()` draws, so games differ. Without `newGame()` per game this engine
  repeats too. A search whose start FEN or first move differs from the previous search's also gets a new
  seed, as a safety net (section 6).

**The same as v41**

These were cross-checked against the v41 jar. The fixture CI checks is 1,084 lines
(`mobile/tests/crosscheck.rs`), including Chess960 and castling-rights edge cases. A larger local run of
26,980 lines from 3,000 random games also matched.

- the FENs `inspectPosition` returns;
- the legal-move lists;
- the game states: checkmate, stalemate, insufficient material, fifty-move, threefold and check;
- which FENs and moves are refused.

**Also unchanged:**

- the threading model: one search at a time, on its own worker thread. While it runs, every other engine
  call except `close()` throws `IllegalStateException`; the `Request`'s own methods work as usual;
- the move-time range (25 ms to one hour) and its safety margin;
- the opening book file, byte for byte;
- the book rules;
- the rating maths.

## 6. `newGame()` for every game

Call `engine.newGame()` once at the start of every game, after any previous request has finished. It clears
the search tables and draws the new game's seed, and it keeps the level and book settings. Without it, a
level makes the same choices game after game, as every v41 game did.

As a safety net, a search is also treated as a new game if its start FEN differs from the previous
search's, or its first move does. Takebacks keep the seed, with one exception: with the engine Black, taking
back the first move and playing a different one counts as a new game. Don't rely on the safety net: a new
game that opens with the same first move as the last one only gets a new seed from `newGame()`.

To replay a game exactly, log `getGameSeed()` with it and call `setGameSeed(seed)` before replaying the
moves. The seed is 64 bits in a signed `long`, so it may be negative. Store it as a `long`, or as text with
`Long.toString` / `Long.parseLong`.

## 7. Opening book and levels, in brief

```java
RivalEngine engine = new RivalEngine();                // off the main thread
List<String> moves = new ArrayList<>();                // the game so far, e.g. moves.add("e2e4")
engine.setOpeningBook(PolyglotBook.loadDefault());     // Rival's Lichess book, as in v41
engine.newGame();
engine.setStrengthElo(1200);                           // or clearStrengthLimit() for full strength
RivalEngine.Result r = engine.startSearch(RivalEngine.START_FEN, moves, false, 500).await();
// ...
engine.close();                                        // when the owner is disposed
```

- **When the book is used:** full strength and levels from 1400 up; `setOpeningBookMinElo` changes the
  threshold. Never in Chess960.
- **A book move** returns at once, with `isBookMove()` true, zero nodes, depth and time, and a null score.
  Add any "thinking" pause in the UI.
- **Settings across games:** the level and the book settings stay across `newGame()`, as in v41. Change
  them only while no search is running.
- **The player's rating:** `PlayerRating` is unchanged. Start at 600; pick the opponent with
  `opponentElo(rating)` at the start of a game; `update(...)` at the end. K is 64 for the first 20 rated
  games, then 24.

## 8. Checking the switch

1. Build the app's release variant (minified) and play a game at full strength and at a level, with the book
   on.
2. For a known-good reference for the main calls (a level, a search, the book, a position check and the
   rating), compare the app's code with `RivalAppExample.java` from the examples zip. It does not call
   `close()`, which the app must add (section 5). To run it, copy its body into the app (off the main
   thread); it cannot run on a desktop JVM.
3. Watch the log for `UnsatisfiedLinkError`. It means the device's ABI was filtered out (section 2, step 6)
   or the native library was stripped (section 3).

Questions go to Chris.
