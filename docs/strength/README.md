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
| `Rival_LimitParams` | auto | Calibration: raw `nodes,temperature_cp,candidates[,margin_cp]` (300–2,000,000, 0–1,000, 1–32, 300–10,000; margin 300 if omitted) instead of `UCI_Elo`; `auto` goes back to `UCI_Elo`. |
| `Rival_LimitSeed` | 0 | The base seed (see below); 0 draws one at random for each game. |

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
- UCI derives it at the **first limited search (or limited book move) after `ucinewgame`**: `game_seed = SplitMix64(base XOR 0x6A4ED0A122000003 XOR key(position))`, where `key` is the 64-bit Zobrist key of that position (the two halves of the 128-bit lock XORed).
- `base` is `Rival_LimitSeed` when that is non-zero. **`Rival_LimitSeed` 0 (the default) draws a fresh base at random for every game**, in 1..2,147,483,647.
- It is printed once per game: `info string strength game seed <game_seed> base <base>`. With a drawn base, a second line follows: `info string strength base seed drawn at random (Rival_LimitSeed 0); set Rival_LimitSeed to <base> to replay`. So every game is reproducible from the printed base and its PGN: replay the moves up to the engine's first move.
- Within a game, the choice in a position is `SplitMix64(game_seed XOR 0x40FED0A122000002 XOR key(position))`, mapped to [0, 1) by its top 53 bits.
- A limited level's book move, with OwnBook on and the level at least 1400, is drawn the same way with domain `0xB00CD0A122000004`.
- Where the noisy and pure regimes meet, `Level::from_elo` picks one endpoint profile for the whole game from `SplitMix64(game_seed XOR 0x5EA4D0A122000001)`, using its top 6 bits as one of 64 slots.
- The app draws the game seed itself at `new_game`.
- A noisy level draws the same number again in a repeated position, so it tends to repeat its move there and can walk into a threefold repetition. That is part of a level's character.

**For matches between levels**, give the two engines **different non-zero base seeds** and do not reuse an opening within a match, or change the base seed per chunk. The game seed depends only on the base seed and the first position searched. So two engines at the same level with the same base seed play a colour-reversed pair as mirror images (a level against itself then scores exactly 50%, whatever it does), and an engine meeting the same opening again with the same colours replays the same game.

With the same position, Hash size and game history, a level makes the same choice on every platform: SplitMix64 and fdlibm's `exp` (`libm`) involve no platform maths. `tests/data/strength_golden.txt` holds the reference table, and the *Strength determinism* workflow checks it on x86_64, aarch64 and armv7. Replay does not survive a takeback or a restored game: the tables start empty, so moves can differ (strength does not).

## Settings to calibrate and ship with

One thread, Hash 16 MB, cleared at a new game and kept across moves.

## The margin control (phase A2)

A noisy level chooses among the best `candidates` moves that score within **`margin_cp`** of the best. Every phase A rung uses 300 cp, so it never gives away a piece the search can see. Phase B placed the weakest phase A rung at about 740–850 on Stockfish's scale, so the public bottom needs weaker play. The rungs in [`rungs-a2.csv`](rungs-a2.csv) stay at the 300-node floor (still a real search) and widen the margin to 500–5,000 cp, so that, like a beginner, they sometimes leave a piece hanging.

## The public scale (Chris, 23 Dec 2026)

The public numbers **follow Rusty Rival's own games**, as the Java engine's did:

- **Spacing.** A level 200 points higher scores about **76%** (75.97%) against the one below, in self-play. Labels are the fitted self-play ratings plus one offset, with no stretching. Phase C verifies every 200-point step with this rule.
- **Offset.** The offset ties the labels to Stockfish 18's limited-strength levels with **zero mean difference over the anchored levels** (1320–2500, 0.1 s per move), as the Java scale's zero offset did. It uses the pooled phase B runs if they agree.
- **Ends.** Self-play spreads levels further apart than Stockfish's scale does (about 200 self-play points per 155 Stockfish points), so the ends drift from Stockfish's numbers, which is accepted. **Low labels play stronger than Stockfish at the same number, and high labels weaker.** In phase B run 1, rung 5, labelled about 1114, played like Stockfish 1254, and rung 13, labelled about 2557, like Stockfish 2366: roughly, our 1300 plays like Stockfish ~1400 and our 2500 like Stockfish ~2400. Below 1320, where Stockfish has no levels, the scale rests on self-play alone.
