# Strength levels (NET-2200)

`rusty_rival::strength` plays at a level set by an Elo number, 400–2800. The app API and UCI call the same
function, `strength::choose_move`, so a level plays the same through either. Design and match plan:
NET-2200 and `~/.local/share/rival-handoffs/rust-mobile/net2200-design.md`.

**The Elo table in `src/strength.rs` is fitted from 40,200 games** (phases A, A2, A3 and B below). Phase C,
a held-out check of every 200-point step, runs before any level is published.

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
- **Ends.** Self-play spreads levels further apart than Stockfish's scale does (about 200 self-play points per 160 Stockfish points over rungs 5–13), so the ends drift from Stockfish's numbers, which is accepted. **Low labels play stronger than Stockfish at the same number, and high labels weaker.** In the pooled phase B games, rung 5, labelled 1136, played like Stockfish 1244, and rung 13, labelled 2579, like Stockfish 2407: roughly, our 1300 plays like Stockfish ~1390 and our 2500 like Stockfish ~2360. Below 1320, where Stockfish has no levels, the scale rests on self-play alone.

## The public table (23 Dec 2026)

**Self-play ratings:** one joint Bradley–Terry fit of phases A, A2 and A3 (60 edges, 36,000 games, rung 1 = 0): [`fit-pooled.txt`](fit-pooled.txt), unrounded in [`fit-pooled.json`](fit-pooled.json). `phase-a/fit_ladder.py phase-a/results.txt phase-a2/results.txt phase-a3/results.txt` reproduces both (it writes `fit.json` in the working directory).

**Offset:** [`phase-b/`](phase-b/) holds the pooled phase B results (runs 1 and 2, 4,200 games, tallied from the PGNs by `tally.py`) and `anchor_fit.py`, a maximum-likelihood fit with each Stockfish level held at its label. Over the eight anchored rungs, Stockfish-anchored minus self-play rating averages **+619.75** (standard error of that mean 32; the two runs' means differ by 44): [`phase-b/anchor.txt`](phase-b/anchor.txt). Public 400 is then self-play −220 and public 2800 self-play 2180.

**Knots:** `make_table.py fit-pooled.json 619.75 rungs.csv rungs-a2.csv rungs-a3.csv` writes [`table.txt`](table.txt). Each label is `round(unrounded rating + offset)`, so a label can differ by 1 from adding the offset to the one-decimal rating in `fit-pooled.txt`. The table runs from the weakest rung at or below 400 to the first at or above 2800; the others cannot be reached from 400–2800 and are left out (a2–a5, rungs 15–18; their data stay in the fit).

| Label | Rung | nodes,T,K,margin |
|---:|---|---|
| 269 | b1 | 300,375,22,650 |
| 406 | a1 | 300,300,20,500 |
| 620 | 1 | 300,300,16,300 |
| 714 | 2 | 300,220,12,300 |
| 861 | 3 | 400,160,10,300 |
| 988 | 4 | 500,120,8,300 |
| 1136 | 5 | 700,90,7,300 |
| 1288 | 6 | 1000,65,6,300 |
| 1476 | 7 | 1500,45,5,300 |
| 1673 | 8 | 2000,30,4,300 |
| 1866 | 9 | 3000,18,3,300 |
| 1961 | 10 | 4000,10,2,300 |
| 2103 | 11 | 1000 nodes, pure |
| 2342 | 12 | 2000 nodes, pure |
| 2579 | 13 | 4000 nodes, pure |
| 2813 | 14 | 8000 nodes, pure |

Between knots, `Level::from_elo` interpolates log₂ nodes, T, K and margin. Between 1961 and 2103 (the noisy/pure seam) each game is one endpoint for the whole game, the pure one in proportion to the distance. Public 400 is 300 nodes, T 303, K 20, margin 507; public 2800 is pure at 7,698 nodes.

**Phase A3** placed b1, added because the pooled offset put 400 below a1 (the agreed rule: offset above about 608): b1 against a1, a2, rung 1 and a3, 300 colour-reversed pairs each, 2,400 games, all residuals within 1.3 se ([`phase-a3/`](phase-a3/)). Evidence for A2, A3 and B: `mac-phaseA2-1`, `mac-phaseA3-1`, `mac-phaseB-1`, `mac-phaseB-2` under `~/.local/share/rival-eval-audit/main-search-gates-18/strength/` on omarchy (SHA256SUMS files `6a2f06a7…`, `e72e0103…`, `a7f407ba…`, `8fbe2d16…`).

**Opening book:** limited levels use the book from 1400 (`book::DEFAULT_BOOK_MIN_ELO`), as the Java engine does. On this scale 1400 lies between rungs 6 and 7 (self-play 780, about 1,200 nodes), and both scales are tied to Stockfish with zero mean offset, so the threshold keeps its meaning: unchanged.

## Phase C grid

`UCI_Elo` on both sides, 200 colour-reversed pairs per edge, fresh openings and base seeds, Threads 1, Hash 16, OwnBook false:

- the 12 public steps 400–600, 600–800, …, 2600–2800;
- two more across the seam: 1900–2100 and 1950–2150.

Pass: each edge scores **75.97% ± 5 percentage points** for the stronger side (point estimate). A failed step is retuned and re-run with its two neighbours on new openings.
