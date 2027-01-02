# rusty-rival-wasm

Rusty Rival as a WebAssembly module for web pages. It wraps the app API (`rusty-rival-mobile`'s `RivalEngine`),
so a page gets what the phone apps get: the calibrated strength levels (400 to 2800, `docs/strength/README.md`),
the bundled opening book, the position rules and the player rating (`src/rating.rs`).

- No third-party crates beyond the mobile library's (`arrayvec`, `num-format`, `itoa`, `libm`), and no
  wasm-bindgen: the page talks to the module through three exported functions.
- The engine's network and opening book are inside the module. It fetches nothing.
- The module is GPL-3.0-or-later like the engine. A site that serves it must offer its source: link to this
  repository at the commit it was built from.

## Build

```sh
rustup target add wasm32-wasip1          # once, for the pinned toolchain
wasm/scripts/build.sh                    # target/wasm32-wasip1/release/rusty_rival_wasm.wasm
```

About 8.4 MB, about 1.8 MB with Brotli (the embedded network is 3.2 MB and compresses little). The flags are in `.cargo/config.toml`: a 16 MiB stack (the search is
recursive and runs on the caller's stack) and SIMD128, which lets LLVM vectorise the NNUE loops.

The target is `wasm32-wasip1` rather than `wasm32-unknown-unknown` because the engine reads the clock
(`std::time::Instant`), which only the WASI target has. The module imports six WASI functions (clock, random
bytes, an empty environment, stderr, exit); `js/rusty-rival.mjs` supplies them, in a browser or in Node.

## Use

```js
import { loadRustyRival, START_FEN } from "./rusty-rival.mjs";

const engine = await loadRustyRival(await fetch("/rusty-rival.wasm"));
engine.command("newgame");
engine.command("strength 1200");                              // or "strength full"
const { move } = engine.command("go 1000", START_FEN, ["e2e4"]);
const { legal, state } = engine.command("inspect", START_FEN, ["e2e4", move]);
```

The commands and their answers are listed at the top of `src/lib.rs`.

- **One thread.** A search blocks until it ends and nothing can stop it. At a strength level that is a few
  milliseconds (a level is a node budget of at most 8,000 nodes, not a time), so levels play the same on any
  device. At full strength the search runs for the move time. **In a browser, always run the module in a Web
  Worker, never on the main thread**: the page is frozen for as long as a search runs.
- **One engine per module instance**, with a 16 MiB hash, the size the levels are calibrated at.
- A panic inside the engine traps the module (`wasm32-wasip1` builds with `panic = "abort"`, so the mobile
  crate's `catch_unwind` catches nothing and no `internal` error comes back). Load a new instance to go on.
- For Rust callers of the mobile crate on this target: when `start_search_with_callback` returns `Ok`, it has
  already called `on_done`. When it returns `Err` (a zero move time, an invalid position, a search already
  running) the callback is never called, on any target, and the caller handles the error itself. On native a
  started search calls `on_done` from a worker thread, with no promise about whether that is before or after the
  method returns.
- Pass the game's start FEN and all its moves with every position command, as with the app API: earlier
  positions count for repetition.

## Checks

```sh
RUST_MIN_STACK=67108864 cargo test --release -p rusty-rival-wasm        # the command interface, on the host
node wasm/tests/node/smoke.mjs target/wasm32-wasip1/release/rusty_rival_wasm.wasm
cargo run --release -p rusty-rival-wasm --example level_game            # prints the same `moves:` line
```

CI (`wasm` job in `build.yml`) runs all three and fails unless the module in Node and the native engine play
the same game from the same seed.

## What changed in the mobile crate

WebAssembly has no threads here, so on `target_family = "wasm"` the mobile crate runs a search on the calling
thread instead of a worker thread, and the request it returns is already finished. Nothing changes on any
other target.
