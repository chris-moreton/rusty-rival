# Strength levels (NET-2200)

`rusty_rival::strength` plays at a level set by an Elo number, 400–2800. The app API and UCI call the same
function, `strength::choose_move`, so a level plays the same through either. Design and match plan:
NET-2200 and `~/.local/share/rival-handoffs/rust-mobile/net2200-design.md`.

**The Elo table in `src/strength.rs` is fitted from 43,800 games** (phases A, A2, A3, A4 and B below) and
passed phase C, a held-out check of every 200-point step (run 2, 5,600 games). **Any later change to a table
value needs a new phase C run on new openings.**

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
- **Ends.** Self-play spreads levels further apart than Stockfish's scale does (about 200 self-play points per 160 Stockfish points over rungs 5–13), so the ends drift from Stockfish's numbers, which is accepted. **Low labels play stronger than Stockfish at the same number, and high labels weaker.** In the pooled phase B games, rung 5, labelled 1146, played like Stockfish 1244, and rung 13, labelled 2574, like Stockfish 2407: roughly, our 1300 plays like Stockfish ~1380 and our 2500 like Stockfish ~2365. Below 1320, where Stockfish has no levels, the scale rests on self-play alone.

## The public table (23 Dec 2026)

**Self-play ratings:** one joint Bradley–Terry fit of phases A, A2, A3 and A4 (66 edges, 39,600 games, rung 1 = 0): [`fit-pooled.txt`](fit-pooled.txt), unrounded in [`fit-pooled.json`](fit-pooled.json). `phase-a/fit_ladder.py phase-a/results.txt phase-a2/results.txt phase-a3/results.txt phase-a4/results.txt` reproduces `fit-pooled.txt` byte for byte and `fit-pooled.json` to rounding (the last digit can differ with the numeric library; no label can move). It writes `fit.json` in the working directory.

**Offset:** [`phase-b/`](phase-b/) holds the pooled phase B results (runs 1 and 2, 4,200 games, tallied from the PGNs by `tally.py`) and `anchor_fit.py`, a maximum-likelihood fit with each Stockfish level held at its label. Over the eight anchored rungs, Stockfish-anchored minus self-play rating averages **+630.56** (standard error of that mean 30; the two runs' means differ by 44): [`phase-b/anchor.txt`](phase-b/anchor.txt). Public 400 is then self-play −231 and public 2800 self-play 2169.

**Knots:** `make_table.py fit-pooled.json 630.56 rungs.csv rungs-a2.csv rungs-a3.csv rungs-a4.csv` writes [`table.txt`](table.txt). Each label is `round(unrounded rating + offset)`, so a label can differ by 1 from adding the offset to the one-decimal rating in `fit-pooled.txt`. The table runs from the weakest rung at or below 400 to the first at or above 2800; the others cannot be reached from 400–2800 and are left out (a2–a5, rungs 15–18; their data stay in the fit).

| Label | Rung | nodes,T,K,margin |
|---:|---|---|
| 280 | b1 | 300,375,22,650 |
| 417 | a1 | 300,300,20,500 |
| 631 | 1 | 300,300,16,300 |
| 725 | 2 | 300,220,12,300 |
| 872 | 3 | 400,160,10,300 |
| 999 | 4 | 500,120,8,300 |
| 1146 | 5 | 700,90,7,300 |
| 1300 | 6 | 1000,65,6,300 |
| 1423 | c14 | 1273,53,5,300 |
| 1482 | 7 | 1500,45,5,300 |
| 1584 | c16 | 1798,36,4,300 |
| 1663 | 8 | 2000,30,4,300 |
| 1861 | 9 | 3000,18,3,300 |
| 1955 | 10 | 4000,10,2,300 |
| 2098 | 11 | 1000 nodes, pure |
| 2337 | 12 | 2000 nodes, pure |
| 2574 | 13 | 4000 nodes, pure |
| 2808 | 14 | 8000 nodes, pure |

Between knots, `Level::from_elo` interpolates log₂ nodes, T, K and margin. Between 1955 and 2098 (the noisy/pure seam) each game is one endpoint for the whole game, the pure one in proportion to the distance. Public 400 is 300 nodes, T 309, K 20, margin 519; public 2800 is pure at 7,813 nodes.

**Phase A3** placed b1, added because the pooled offset put 400 below a1 (the agreed rule: offset above about 608): b1 against a1, a2, rung 1 and a3, 300 colour-reversed pairs each, 2,400 games, all residuals within 1.3 se ([`phase-a3/`](phase-a3/)).

**Phase A4 (the retune of 1400–1600).** Phase C run 1 failed the 1400–1600 step; by the phase C rule that step is retuned and re-run with its neighbours. The retune uses ladder games only, not the phase C scores. Public 1400 and 1600 were not measured levels: each was interpolated between two rungs, and K, an integer, is rounded, so it changes in one step halfway between rungs while nodes and T change smoothly. Nothing in phases A–B measured a point between rungs, so the first table assumed strength is linear across that step. A4 measured the two levels of the first table as rungs ([`rungs-a4.csv`](rungs-a4.csv)): c14 = 1273,53,5 (its public 1400) and c16 = 1798,36,4 (its public 1600), each against rungs 6, 7 and 8, 300 colour-reversed pairs each, 3,600 games ([`phase-a4/`](phase-a4/)). They were not played against each other, so phase C's re-run stays the only direct test of the step. Pooled with A–A3, c14 fits at 1423 and c16 at 1584 (residuals within 1.8 se): the old 1400 level was 23 points stronger than its label and the old 1600 level 16 weaker, so on ladder evidence alone that step was about 160 points, not 200. Both are now knots, so public 1400 (1,217 nodes, T 55, K 5) and 1600 (1,837 nodes, T 35, K 4) each sit near a measured point. A4 also moves rungs 8–18 down by about 16 self-play points and rung 7 by 4 (the fit's r7–r8 gap narrows), which raises the offset from +619.75 to +630.56. Below rung 7 the labels rise by 10–12 points and above it they fall by 5–10. The levels at the other phase C grid points move by the same small amounts.

Evidence for A2, A3, A4 and B: `mac-phaseA2-1`, `mac-phaseA3-1`, `mac-phaseA4-1`, `mac-phaseB-1`, `mac-phaseB-2` under `~/.local/share/rival-eval-audit/main-search-gates-18/strength/` on omarchy (SHA256SUMS files `6a2f06a7…`, `e72e0103…`, `57af1625…`, `a7f407ba…`, `8fbe2d16…`).

**Opening book:** limited levels use the book from 1400 (`book::DEFAULT_BOOK_MIN_ELO`), as the Java engine does. On this scale public 1400 lies between rung 6 and c14 (1,217 nodes), and both scales are tied to Stockfish with zero mean offset, so the threshold keeps its meaning: unchanged.

## Phase C grid

`UCI_Elo` on both sides, 200 colour-reversed pairs per edge, fresh openings and base seeds, Threads 1, Hash 16, OwnBook false:

- the 12 public steps 400–600, 600–800, …, 2600–2800;
- two more across the seam: 1900–2100 and 1950–2150.

Pass: each edge scores **75.97% ± 5 percentage points** for the stronger side (point estimate). A failed step is retuned and re-run with its two neighbours on new openings.

## Phase C results

Both runs stay on file in [`phase-c/`](phase-c/) (one line per edge; the second-named, stronger level is scored). The pass band is 70.97–80.97%; with 200 pairs each edge's 95% interval is about ±4 points.

**Run 1** (table at 0342312, openings contcorr-C01..C12 lines 1–200, evidence `mac-phaseC-1`, SHA256SUMS `0f774c06…`): 13 of 14 edges passed. **1400–1600 failed at 70.75%**, 0.2 points below the floor. That led to the phase A4 retune above.

**Run 2** (final table at cbe9d74, the whole grid again on 3,000 unused lines, contcorr-C03..C12 lines 201–500, new base seeds, evidence `mac-phaseC-2`, SHA256SUMS `f01b8700…`): **all 14 edges pass.**

| Edge | Score | 95% CI |
|---|---:|---|
| 400–600 | 73.88% | 69.50–77.88 |
| 600–800 | 74.75% | 70.88–78.38 |
| 800–1000 | 76.88% | 73.12–80.25 |
| 1000–1200 | 77.25% | 73.50–81.00 |
| 1200–1400 | 78.88% | 75.38–82.50 |
| 1400–1600 | 80.25% | 76.50–83.88 |
| 1600–1800 | 72.75% | 68.88–76.88 |
| 1800–2000 | 74.62% | 70.75–78.50 |
| 2000–2200 | 76.12% | 72.12–80.12 |
| 2200–2400 | 77.12% | 73.38–80.75 |
| 2400–2600 | 79.00% | 75.62–82.25 |
| 2600–2800 | 72.25% | 68.50–75.75 |
| 1900–2100 (seam) | 77.12% | 73.38–81.00 |
| 1950–2150 (seam) | 76.00% | 71.88–80.12 |

Three edges sit near an end of the band: 1400–1600 is 0.7 points below the top, and 1600–1800 and 2600–2800 are within 2 points of the floor. A single 200-pair edge can't tell those apart from 76% with confidence (each is about ±4 points).

## Phase D: the beginner floor

How often the 400 level loses material, counted on its own moves by Stockfish 18 at depth 12 ([`phase-d/phase_d.py`](phase-d/phase_d.py)). Moves are excluded when the position is already beyond ±1000 cp or has one legal move, and so are book moves. There is no pass mark: the figures are for Chris. They are compared with the Java engine's 400 level, measured the same way against an opponent about 200 points stronger.

- **Stockfish:** the official Stockfish 18 release, `stockfish-ubuntu-x86-64-avx2` (binary SHA-256 `6b087694…b9f9`). Threads 1, Hash 64, MultiPV 1, depth 12, `ucinewgame` per position. Both engines' games were analysed with the same binary and settings.
- **Rusty Rival 400 (shipped table):** e400 of phase C run 2's 400–600 edge, 400 games, PGN SHA-256 `d43c2a1d…`. Summary: [`phase-d/summary-phaseC2.txt`](phase-d/summary-phaseC2.txt). The per-move CSVs behind the summaries (Rusty runs 1 and 2, and Java) are not in the repository: they are in `~/.local/share/rival-handoffs/rust-mobile/net2200-phase-d/` on omarchy, and `phase_d.py analyse` regenerates them from the PGNs.
- **Java 400:** UCI_Elo 400 against 600, 400 games (`java-400-verify29`), on the Java engine build from calibration report 29 (rivalchess-uci commit `b54c3e4`, the H64 weak-level grid). Its level table (`StrengthParameters.kt`) is unchanged in the v41.0.0 release, so these are the levels v41.0.0 shipped.

| Moves losing | Rusty 400 | Java 400 |
|---|---:|---:|
| ≥ 100 cp | 47.6% (45.7–49.3) | 36.2% (34.6–37.8) |
| ≥ 300 cp | 14.0% (13.2–15.0) | 11.0% (10.2–11.9) |
| ≥ 500 cp | 6.9% (6.3–7.6) | 5.7% (5.2–6.3) |
| ≥ 900 cp | 4.4% (3.9–5.0) | 3.6% (3.1–4.1) |
| ≥ 300 cp per game | 6.8 | 5.3 |
| 400 side's score | 26.1% | 24.4% |

Rusty's 400 makes more mistakes than Java's, not fewer: it is not "too clean". Run 1's 400 (the first table, a few points stronger) gave the same rate at ≥ 300 cp, 14.0% ([`phase-d/summary-phaseC1.txt`](phase-d/summary-phaseC1.txt)).
