# rusty-rival-mobile

Rusty Rival as a library inside an app (NET-2197). This crate is the base for the app API (NET-2199) and the
Android and iOS packages (NET-2204, NET-2205); it is not yet the API the apps call.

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
- Hash size is set per engine (default 8 MiB, as the Java facade), allocated at that size directly.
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
