"""NET-2200 phase B anchor: maximum-likelihood Elo fit of every game in results.txt (from tally.py), with each
Stockfish level held at its label and every Rusty rung free (Rusty v Rusty games included, as in the round robin).
Then the public-scale offset (Chris, 23 Dec 2026): offset = mean over the anchored rungs of
(Stockfish-anchored rating - self-play rating), so the labels (self-play rating + offset) have zero mean
difference from Stockfish over those rungs.
Usage: python3 anchor_fit.py results.txt FIT_TXT
FIT_TXT is fit_ladder.py's output for the pooled ladder (self-play ratings, rung 1 = 0)."""
import math, re, sys
import numpy as np

C = math.log(10) / 400.0

def expected(d):
    return 1.0 / (1.0 + 10 ** (-d / 400.0))

rows = [l.split() for l in open(sys.argv[1]) if l.strip()]
pairs = [(a, b, int(n), int(w) + 0.5 * int(d)) for a, b, n, w, d, l in rows]  # points of a
players = sorted({p for r in pairs for p in r[:2]})
free = [p for p in players if not p.startswith('SF')]
fixed = {p: float(p[2:]) for p in players if p.startswith('SF')}
idx = {p: i for i, p in enumerate(free)}
r = np.full(len(free), 1800.0)

def rating(p):
    return fixed[p] if p in fixed else r[idx[p]]

for _ in range(200):
    g = np.zeros(len(free)); H = np.zeros((len(free), len(free)))
    for a, b, n, pts in pairs:
        p = expected(rating(a) - rating(b)); resid = pts - n * p; w = n * p * (1 - p) * C * C
        if a in idx: g[idx[a]] += C * resid; H[idx[a], idx[a]] -= w
        if b in idx: g[idx[b]] -= C * resid; H[idx[b], idx[b]] -= w
        if a in idx and b in idx: H[idx[a], idx[b]] += w; H[idx[b], idx[a]] += w
    step = np.linalg.solve(H, -g); r += step
    if np.max(np.abs(step)) < 1e-9: break
se = np.sqrt(np.diag(np.linalg.inv(-H)))

selfplay = {}
for line in open(sys.argv[2]):
    m = re.match(r'(r\d+|[a-z]\d+)\s+(-?\d+\.\d+)\s', line)
    if m: selfplay[m.group(1)] = float(m.group(2))

print("rung  SF-anchored   se   self-play  SF - self-play")
diffs = []
for p in free:
    sp = selfplay[f"r{int(p[1:])}"]
    diffs.append(r[idx[p]] - sp)
    print(f"{p:<4} {r[idx[p]]:10.1f}  {se[idx[p]]:5.1f}  {sp:9.1f}  {diffs[-1]:+9.1f}")
offset = sum(diffs) / len(diffs)
spread = np.std(diffs, ddof=1) / math.sqrt(len(diffs))
print(f"\nmean SF-anchored {np.mean(r):.2f}; mean self-play {np.mean([selfplay[f'r{int(p[1:])}'] for p in free]):.2f}")
print(f"offset = {offset:.2f}  (se of the mean of the {len(diffs)} differences: {spread:.1f})")
print(f"public 400 = self-play {400 - offset:.1f}; public 2800 = self-play {2800 - offset:.1f}")
