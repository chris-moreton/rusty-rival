# NET-2200 phase A: ladder fit

**Games:** claude_rival_coder on the MacBook, 23 Dec 2026. Engine fa29ced, the 18 rungs of `../rungs.csv`. 43 edges (all adjacent and skip-one pairs, plus 10 noisy/pure seam edges) × 300 colour-reversed opening pairs = **25,800 games**, all complete (5 adjudications). Settings: node-bound, Threads 1, Hash 16, OwnBook false, a different base seed per side, UHO openings.

**Evidence:** `~/.local/share/rival-eval-audit/main-search-gates-18/strength/mac-phaseA-1` on omarchy (PGNs, `phaseA-1.sh`, `pgn_tools.py`). Its `SHA256SUMS-phaseA-1` has SHA-256 `b03942541c441a3f4aa6297e95328f1a2575988ba9a5141c6f40480079631e5a`. Per-edge scores by opening pair: `results.txt` (copied here); scan share: `scan-results.txt`.

## Method

`fit_ladder.py results.txt` fits one Bradley–Terry (logistic Elo) model jointly to every edge's game points (draws count half), by maximum likelihood with rung 1 fixed at 0. It does not sum the adjacent gaps. Standard errors come from the inverse Fisher information. Residuals are observed minus predicted score, with z against each edge's opening-pair bootstrap interval. Output: `fit.txt`.

## Result

| Rung | Controls (nodes,T,K) | Self-play rating | se | Provisional label |
|---:|---|---:|---:|---:|
| 1 | 300,300,16 | 0 | — | 400 |
| 2 | 300,220,12 | 97 | 12 | 497 |
| 3 | 400,160,10 | 247 | 13 | 647 |
| 4 | 500,120,8 | 373 | 16 | 773 |
| 5 | 700,90,7 | 521 | 18 | 921 |
| 6 | 1000,65,6 | 674 | 20 | 1073 |
| 7 | 1500,45,5 | 861 | 22 | 1261 |
| 8 | 2000,30,4 | 1058 | 24 | 1458 |
| 9 | 3000,18,3 | 1251 | 25 | 1651 |
| 10 | 4000,10,2 | 1346 | 26 | 1746 |
| 11 | 1000,0,1 | 1488 | 26 | 1888 |
| 12 | 2000,0,1 | 1727 | 28 | 2127 |
| 13 | 4000,0,1 | 1964 | 29 | 2364 |
| 14 | 8000,0,1 | 2198 | 31 | 2598 |
| 15 | 16000,0,1 | 2414 | 33 | 2814 |
| 16 | 32000,0,1 | 2643 | 35 | 3043 |
| 17 | 64000,0,1 | 2837 | 36 | 3237 |
| 18 | 128000,0,1 | 3012 | 37 | 3411 |

- **Monotone in rung order.** Every noisy rung is below every pure one. Pure 1,000 nodes beats noisy 4,000/T10/K2 by 142 points. Span r1→r18: **3,012** self-play points.
- **Spacing.** Noisy steps are 95–197; pure doublings are 175–239, so near the top a 200-point step is less than a doubling. Between knots, `Level::from_elo` interpolates log₂ nodes, T and K.
- **Fit quality.** Sum z² = 63.9 over 43 edges (26 degrees of freedom). The excess is from the near-certain edges r7v12 (99.83%) and r5v11 (99.92%), where one result decides the interval and the bootstrap error (0.06–0.13 pp) understates the real uncertainty. Every edge between 60% and 95% is within about 2 se.
- **Scan-only share** (moves decided by the root scan, each noisy rung against itself): 21% at r1–2, 10% r3, 7% r4, 4% r5, 3% r6–10. At the bottom, T and K, not nodes, set the strength.

## Labels are provisional: phase B sets the mapping

*Superseded: the final table is in [`../README.md`](../README.md#the-public-table-23-dec-2026). The labels below are the provisional phase A ones.*

`src/strength.rs` now has one knot per measured rung at **label = 400 + self-play rating**. That puts rung 1 at 400 by convention only. Phase B measures how self-play rating maps to Stockfish 18's limited-strength scale: an offset and possibly a slope (the Java engine found 200 self-play points ≈ 160 Stockfish points). The public table is then rebuilt from that mapping and verified in phase C.

**What phase B may show:** if the rungs map lower than these labels (stronger), the weakest public levels may need rungs weaker than rung 1, i.e. more noise at 300 nodes: higher T, a larger K. That can only be judged after B.

## Phase B: levels to anchor

Eight Rival levels, each **exactly a measured rung** (the label resolves to that rung's controls; tested), spanning self-play 521–1964:

| UCI_Elo | Rung | Controls |
|---:|---:|---|
| 921 | 5 | 700,90,7 |
| 1073 | 6 | 1000,65,6 |
| 1261 | 7 | 1500,45,5 |
| 1458 | 8 | 2000,30,4 |
| 1651 | 9 | 3000,18,3 |
| 1888 | 11 | 1000,0,1 |
| 2127 | 12 | 2000,0,1 |
| 2364 | 13 | 4000,0,1 |

Stockfish 18 limited strength at 1320–2500, 0.1 s/move, one thread, Hash 64, as in the Java anchor-1 design, joint round-robin fit. Rival: `UCI_LimitStrength true`, `UCI_Elo` as above, Threads 1, Hash 16, OwnBook false, a non-zero base seed per engine.

## Phase C: held-out verification

After the table is rebuilt from B: the 12 public 200-point edges **400–600, 600–800, …, 2600–2800**, plus two edges straddling the noisy/pure seam. 200 colour-reversed pairs each, fresh openings and base seeds, numeric `UCI_Elo` on both sides. Pass: each edge's score within **75.97% ± 5 percentage points**, judged on the point estimate. A failed step is retuned and re-run with its two neighbours on new openings. Phase D (beginner floor) counts ≥ 300 cp losses in the 400-level games by Stockfish depth-12 analysis, reported to Chris without a pass mark.
