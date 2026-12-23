# rusty-rival-mobile

Rusty Rival as a library inside an app (NET-2197): `RivalEngine`, the API the apps call (NET-2199), on top of
`Engine`, one engine instance. The Android and iOS packages (NET-2204, NET-2205) wrap `RivalEngine`.

## Layout

The repository is a Cargo workspace:

| Member | What |
|---|---|
| `.` (`rusty-rival`) | The engine library (`src/lib.rs`) and the UCI binary (`src/main.rs`, `target/release/rusty-rival`). The release profile lives here. |
| `mobile` (`rusty-rival-mobile`) | This crate: engine instances for an app. |
| `tools/epd-runner` | EPD test-suite runner. |

The engine's features (root `Cargo.toml`):

- `desktop` (default): `uci`, `tablebase`, the `rustyline` line editor and the `mimalloc` allocator, which the
  UCI binary alone installs.
- `uci`: the UCI command layer, `bench`, and data generation.
- `tablebase`: Syzygy through the GPL `shakmaty` crates. Without it `src/tablebase_stub.rs` stands in and the
  root tablebase shortcut compiles away.

This crate depends on the engine with `default-features = false`, so a mobile build has none of the above. Its
whole dependency tree is `rusty-rival`, `arrayvec`, `num-format`, `itoa` and `libm` (CI checks that no desktop-only or
GPL third-party crate is in it).

## What an `Engine` guarantees

- It owns its transposition table, pawn hash and search tables. Engines in one process share only read-only
  data: the move tables and the NNUE network, which is embedded and parsed once per process.
- Hash size is set per engine, allocated at that size directly. `RivalEngine` uses 16 MiB, the Hash the
  strength levels are calibrated at (the Java facade used 8 MiB).
- A search runs on its own thread with a 16 MiB stack (app threads have far less) and one search thread.
  `StopHandle::stop` ends it from any thread; the outcome says whether it completed, was stopped, ran out of
  time or hit the node limit. A stop while idle never reaches a later search.
- Nothing is written to stdout. A panic inside the engine comes back as `EngineError::Internal`, and the engine
  starts again from a clean state; the panic message still goes through the process's panic hook (stderr by
  default) first.
- A move time is the search's hard deadline, with no margin, and a node limit is checked every 1,000 nodes. A
  search stopped before depth 1 completes reports depth 0 and a meaningless score. NET-2199's app API handles
  all three as the Java facade does.
- The Chess960 move notation (a thread-local in `fen.rs`) is set on the search thread for each search.

## Checks

```sh
RUSTUP_TOOLCHAIN=1.98.1 RUST_MIN_STACK=67108864 cargo test --release -p rusty-rival-mobile

# The engine's bench through this crate. Must equal `bench` in the UCI binary on every architecture.
cargo run --release -p rusty-rival-mobile --example bench

# The same on ARM, under qemu-user (binfmt or qemu-aarch64 / qemu-arm):
CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld \
  cargo build --release -p rusty-rival-mobile --example bench --target aarch64-unknown-linux-musl
CARGO_TARGET_ARMV7_UNKNOWN_LINUX_MUSLEABIHF_LINKER=rust-lld \
  cargo build --release -p rusty-rival-mobile --example bench --target armv7-unknown-linux-musleabihf
```

NNUE on ARM: there is no hand-written NEON. On aarch64 LLVM vectorises the scalar evaluation loop to NEON
itself (`src/nnue.rs`, NET-320). Rust's `armv7-linux-androideabi` target leaves NEON off by default; whether to
build armeabi-v7a with `+neon` is decided with measurements in NET-2204.

## The app API: `RivalEngine` (NET-2199)

The same behaviour as the Java engine's `RivalEngine` facade (rivalchess-uci v41.0.0), which the Android app
uses today:

| Java | Rust |
|---|---|
| `new RivalEngine()` | `RivalEngine::new()` (16 MiB hash) or `with_config` |
| `startSearch(fen, moves, chess960, ms)` | `start_search(fen, &moves, chess960, ms)`, or `start_search_with_callback(..., on_done)` |
| `Request.stop() / isDone() / await()` | `Request::stop() / is_done() / wait()` |
| `Result` (status, move, nodes, depth, elapsed, score, isBookMove) | `SearchResult` (same fields; `Status::{Move, Stopped, NoLegalMove}`) |
| `inspectPosition(fen, moves, chess960)` | `inspect_position(...)` -> `PositionInfo { fen, legal_moves, state: GameState }` |
| `newGame()`, `setStrengthElo(elo)`, `clearStrengthLimit()` | `new_game()`, `set_strength_elo(elo)`, `clear_strength_limit()` |
| `setOpeningBook(PolyglotBook.loadDefault())`, `setOpeningBookEnabled`, `isOpeningBookActive`, `setOpeningBookMinElo`, `setOpeningBookSelection` | `set_opening_book(Some(RivalEngine::bundled_book()))`, `set_opening_book_enabled`, `is_opening_book_active`, `set_opening_book_min_elo`, `set_opening_book_selection` |
| `PolyglotBook.load / fromBytes / movesFor` | `PolyglotBook::load / from_bytes / moves_for` (NET-2201) |
| `IllegalArgumentException` / `IllegalStateException` / `ExecutionException` | `EngineError::{InvalidFen, IllegalMove, InvalidArgument}` / `Busy` / `Internal` |

The details match Java:
- One search at a time. Every other call needs the engine to be idle.
- `start_search` checks the line before it returns, and searches on a worker thread (16 MiB stack) that ends
  with the request.
- A stop reaches only its own request. A stop sent before the result is published gives `Stopped` with no move.
- Move times run from 25 ms to one hour. The search keeps back min(50 ms, half the move time).
- FEN rules, move-token rules, game-state precedence, insufficient material, repetition (with en passant
  rights) and the FEN written by `inspect_position` all follow Java.

The opening book behaves as in Java:
- It is off until a book is set, and stays set and enabled across `new_game`.
- A book move comes back at once, with `is_book_move`, zero nodes, depth and time, and no score.
- Only legal book moves are played.
- The book is never used in Chess960, and never at levels below the minimum Elo (1400 unless changed).
- Selection is weighted random by default, or `Best`.

`tests/crosscheck.rs` compares `inspect_position` with the Java engine on 1,084 lines. See
`tools/java-crosscheck/`.

Differences from Java:
- Both castling spellings are accepted in both modes, as NET-2199 asks:
  - an orthodox castle written king-takes-rook (`e1h1`) with `chess960` off, which Java rejects;
  - with `chess960` on, an orthodox spelling that cannot be a king step (`e1g1` with the rook on h1 and
    nothing between, `e1c1` castling with a b1 rook). Java rejects these too.
  Where the two spellings could mean different moves (`f1g1` beside a rook on h1), the king step wins, as in Java.
- The score is given whenever an iteration completed. Java leaves it out when its search was aborted.
- Strength levels (NET-2200): a level searches through `rusty_rival::strength::choose_move`, the same function
  UCI's `UCI_LimitStrength` uses for calibration. It is bound by its node budget, not the move time (as Java's
  limited mode), and a stop still ends it. The game's seed is a base seed drawn at `new_game` mixed with the
  line's start position, like UCI's base seed after `ucinewgame` (UCI mixes it with the first position it searches; they agree when
  the engine moves first). `game_seed()` / `set_game_seed()` read and set it, to replay a game. Call
  `new_game()` for each game; as a safety net, a search with a different start FEN or a different first move from the previous search's
  also gets a fresh seed (takebacks keep it, except a different first move after taking back the first, with
  the engine Black). The level also decides book use, as in Java.

