# Strength levels (NET-2200)

`rusty_rival::strength` plays at a level set by an Elo number, 400–2800. The app API and UCI call the same
function, `strength::choose_move`, so a level plays the same through either. Design and match plan:
NET-2200 and `~/.local/share/rival-handoffs/rust-mobile/net2200-design.md`.

**The Elo table in `src/strength.rs` is provisional.** No game has measured it. Calibration measures the raw
rungs in [`rungs.csv`](rungs.csv), and the fitted labels replace the table before any level is published.

## UCI

| Option | Default | Meaning |
|---|---|---|
| `UCI_LimitStrength` | false | Play at a level. Off: full strength, unchanged. |
| `UCI_Elo` | 1600 | The level, 400–2800. |
| `Rival_LimitParams` | auto | Calibration: raw `nodes,temperature_cp,candidates` (300–2,000,000, 0–1,000, 1–32) instead of `UCI_Elo`; `auto` goes back to `UCI_Elo`. |
| `Rival_LimitSeed` | 0 | The base seed (see below). |

With the limit on:

- **A level is a node budget, not a time.** It searches on one thread whatever `Threads` says. Clock values, `go depth` and `go mate` are ignored. `go nodes N` lowers the budget, but never below 300 nodes. `stop` always answers.
- **`go ponder`** runs the level's search and holds `bestmove` until `ponderhit` or `stop`, with or without a clock. **`go infinite`** (and a bare `go`) holds it until `stop`.
- **`searchmoves`** restricts the choice to the listed legal moves (an all-illegal list is ignored, as at full strength). **MultiPV** is ignored: one line.
- No legal move: `bestmove (none)`.
- **Output per move:**
  - one line `info depth D seldepth D multipv 1 score ... nodes N ... pv M`, where D is the deepest completed depth and 0 means the root scan alone decided;
  - then `info string strength move scan|depth D game scan S searched T`, the game's running totals so far.
- `ucinewgame` and `quit` print `info string strength game summary scan S searched T` for the finished game.

## Seed rule

- One **game seed** decides every random choice in a game.
- UCI derives it at the **first limited search after `ucinewgame`**: `game_seed = SplitMix64(base_seed XOR 0x6A4ED0A122000003 XOR key(position))`. Here `base_seed` is `Rival_LimitSeed`, and `key` is the 64-bit Zobrist key of the first position searched (the two halves of the 128-bit lock XORed).
- It is printed once: `info string strength game seed <game_seed> base <base_seed>`. So a game is reproducible from the base seed and its PGN: replay the moves up to the engine's first move.
- Within a game, the choice in a position is `SplitMix64(game_seed XOR 0x40FED0A122000002 XOR key(position))`, mapped to [0, 1) by its top 53 bits.
- Where the noisy and pure regimes meet, `Level::from_elo` picks one endpoint profile for the whole game from `SplitMix64(game_seed XOR 0x5EA4D0A122000001)`, using its top 6 bits as one of 64 slots.
- The app draws the game seed itself at `new_game`.

With the same position, Hash size and game history, a level makes the same choice on every platform: SplitMix64 and fdlibm's `exp` (`libm`) involve no platform maths. `tests/data/strength_golden.txt` holds the reference table, and the *Strength determinism* workflow checks it on x86_64, aarch64 and armv7. Replay does not survive a takeback or a restored game: the tables start empty, so moves can differ (strength does not).

## Settings to calibrate and ship with

One thread, Hash 16 MB, cleared at a new game and kept across moves.
