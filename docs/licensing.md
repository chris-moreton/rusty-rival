# Licence policy for the mobile library (NET-2207)

Rusty Rival is licensed under GPL-3.0-or-later (`LICENSE`). This document describes what third-party
code the mobile library may contain, how CI enforces that, and how to produce the licence notice that
goes with the library.

## What the mobile library may contain

- The engine's own crates.
- Third-party crates under a permissive licence only: MIT, Apache-2.0 (with or without the LLVM
  exception), BSD-2-Clause, BSD-3-Clause, BSL-1.0, ISC, Unicode-3.0, Unlicense or Zlib. A crate offered
  under a choice of licences qualifies if one of the choices is on this list.
- No copyleft crates (GPL, LGPL, AGPL, MPL and the like). In particular, not `shakmaty` or
  `shakmaty-syzygy` (GPL-3.0+): the desktop engine uses them for Syzygy tablebases (`src/tablebase.rs`
  only), and the mobile build leaves tablebases out.

The desktop engine may also use `shakmaty` and `shakmaty-syzygy`. Dev-dependencies are not built into
anything that ships, so they are not checked.

## How it is enforced

[cargo-deny](https://github.com/EmbarkStudios/cargo-deny) checks the licences of the resolved
dependency tree, with optional features included (`all-features = true`), so a crate behind a feature
is seen too.

| Config | Checks | GPL allowed for |
|---|---|---|
| `deny.toml` | the whole workspace | the engine's own crates, `shakmaty`, `shakmaty-syzygy` |
| `deny-mobile.toml` | the mobile crate | the engine's own crates only |

```sh
cargo deny --workspace check licenses
cargo deny --manifest-path mobile/Cargo.toml --config deny-mobile.toml check licenses
cargo deny --manifest-path ffi/Cargo.toml --config deny-mobile.toml --all-features check licenses
```

The `Licences` workflow (`.github/workflows/licences.yml`) runs the first command on every push and pull
request, and the second on the mobile crate (`mobile/Cargo.toml`, NET-2198), which builds the engine
with its default features off and so without `shakmaty`.

Use a separate config, not `--exclude`: `cargo deny --exclude shakmaty` removes the crate from the
graph being checked instead of failing when it is there.

Keep the `allow` lists of `deny.toml` and `deny-mobile.toml` and the `accepted` list of `about.toml`
the same.

## The licence notice

[cargo-about](https://github.com/EmbarkStudios/cargo-about) (`about.toml`, template `about.hbs`) writes
a plain-text notice with the licence text of every third-party crate in a build:

```sh
cargo install --locked cargo-about --features cli
cargo about generate --manifest-path mobile/Cargo.toml about.hbs > THIRD-PARTY-NOTICES.txt
```

The engine's own crates are accepted under GPL-3.0-or-later and left out of the notice, which lists
third-party code only. Build and dev dependencies are not listed, because they are not in the built
library. Generating a notice for the whole workspace fails on purpose, because the `shakmaty` crates
are not accepted.

cargo-about reads the licence of each Rust crate, not of C code bundled inside one. `zstd` (bundles
the zstd C library, BSD-3-Clause) and `mimalloc` (bundles mimalloc, MIT) are desktop-only today. If
either reaches the mobile library, add the bundled library's notice by hand.

## Dependencies on 23 Dec 2026 (`f569a22`)

`Cargo.lock` resolves 209 third-party packages. 207 are permissive: MIT, Apache-2.0, BSL-1.0,
Unlicense, Zlib or Unicode-3.0, alone or as a choice. None is BSD-licensed today. The other two are
`shakmaty` 0.27.3 and `shakmaty-syzygy` 0.25.3 (GPL-3.0+). `cargo-husky`, a dev-dependency that
installs git hooks, has no licence field in its manifest but ships a `LICENSE.txt`; it is not built into
the engine.

The engine core uses `arrayvec`, `either`, `regex` and `rand`, all MIT OR Apache-2.0. The command-line
front end also uses `rustyline`, `ansi_term`, `rayon`, `mimalloc`, `num-format`, `zstd`, `md5` and
`fs`; these are not meant for the mobile library.

## Bundled data

- **NNUE network.** `nets/rival-kb4-512x2-ob8-qb256-net2213.bin` (SHA-256 `2ba3514a…c8a8`), embedded
  by `src/nnue_kb4.rs` and checked by `build.rs`. It was trained in NET-2213 (`docs/net2213-kb4.md`)
  with the trainer bullet (MIT, not part of the engine) on Rival's own NET-1445 corpus (the run's
  manifest records 512M records; `docs/net1445-v1.0.70.md` gives 512,363,260 for that corpus). Those
  positions come from games Stockfish 17.1 played against itself after 8 random opening plies, each labelled with Stockfish 17.1's depth-9 score and the game
  result. Generator: `scripts/launch-datagen-sf.sh` in `chess-compete`. The other files in `nets/`
  are not embedded.
- **Opening book** (added by NET-2201). `rival-book.bin` (SHA-256 `b2b54e77…de3fa`), built from the
  Lichess open database, which Lichess publishes under CC0. Build details are in `tools/book/README.md`.
