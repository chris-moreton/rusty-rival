"""NET-2200 joint ladder fit: Bradley-Terry (Elo logistic) maximum likelihood over every edge's game points.

Input: one or more results files (one line per edge: 'rAvB ... {json}' where json scores rung B). Rung ids are
the phase A numbers (1..18) or phase A2 names (a1..a5), with an optional leading 'r' ('r1v2', 'a2va1', 'ra1v1').
Several files are pooled into one fit, so phase A2 edges place their rungs on the phase A scale.
Output: fitted self-play Elo per rung (r1 = 0), standard errors, and per-edge residuals.
"""
import json, math, re, sys
import numpy as np

def rung_id(text):
    return int(text) if text.isdigit() else text

def load(path):
    edges = []
    for line in open(path):
        m = re.match(r'r?([a-z]?\d+)v([a-z]?\d+) .*?(\{.*\})', line)
        if not m: continue
        a, b, js = rung_id(m.group(1)), rung_id(m.group(2)), json.loads(m.group(3))
        n = js['games']; pts = js['w'] + 0.5 * js['d']  # points of rung b
        lo, hi = js['ci95']
        edges.append(dict(a=a, b=b, n=n, pts=pts, score=pts / n, ci=(lo, hi)))
    return edges

def expected(d):  # d = rating(b) - rating(a)
    return 1.0 / (1.0 + 10 ** (-d / 400.0))

def fit(edges, k):
    # parameters r2..rk (r1 fixed 0); Newton-Raphson on the binomial log-likelihood with points as successes
    r = np.zeros(k)
    for _ in range(200):
        g = np.zeros(k); H = np.zeros((k, k))
        for e in edges:
            i, j = e['a'] - 1, e['b'] - 1
            p = expected(r[j] - r[i])
            c = math.log(10) / 400.0
            resid = e['pts'] - e['n'] * p
            w = e['n'] * p * (1 - p) * c * c
            g[j] += c * resid; g[i] -= c * resid
            H[j, j] -= w; H[i, i] -= w; H[i, j] += w; H[j, i] += w
        g, H = g[1:], H[1:, 1:]
        step = np.linalg.solve(H, -g)
        r[1:] += step
        if np.max(np.abs(step)) < 1e-9: break
    cov = np.linalg.inv(-H)
    se = np.concatenate([[0.0], np.sqrt(np.diag(cov))])
    return r, se, cov

def order(ids):
    # Phase A2 rungs (a5 weakest .. a1) first, then phase A rungs 1..18.
    named = sorted((i for i in ids if isinstance(i, str)), key=lambda x: -int(x[1:]))
    return named + sorted(i for i in ids if isinstance(i, int))

def name(i):
    return f"r{i}" if isinstance(i, int) else i

if __name__ == '__main__':
    edges = [e for path in sys.argv[1:] for e in load(path)]
    ids = order({e['a'] for e in edges} | {e['b'] for e in edges})
    index = {r: n for n, r in enumerate(ids)}
    # fit() fixes the first parameter; put r1 there, then shift nothing (r1 = 0 by construction).
    fixed = 1 if 1 in index else ids[0]
    perm = [fixed] + [r for r in ids if r != fixed]
    pos = {r: n for n, r in enumerate(perm)}
    for e in edges:
        e['a'], e['b'] = pos[e['a']] + 1, pos[e['b']] + 1
    k = len(perm)
    r, se, cov = fit(edges, k)
    rating = {perm[n]: (r[n], se[n]) for n in range(k)}
    ids = sorted(ids, key=lambda rid: rating[rid][0])  # weakest first (rung order wherever the ladder is monotone)
    print("rung  rating(r1=0)  se   gap-to-previous")
    prev = None
    for rid in ids:
        v, s_ = rating[rid]
        print(f"{name(rid):<4} {v:8.1f}  {s_:5.1f}  {'' if prev is None else f'{v-prev:+7.1f}'}")
        prev = v
    print(f"\nspan {name(ids[0])}..{name(ids[-1])}: {rating[ids[-1]][0]-rating[ids[0]][0]:.1f}")
    print("\nedge     n   observed  predicted  resid(pp)  pair-se(pp)  z")
    chi = 0
    for e in edges:
        ra, rb = perm[e['a']-1], perm[e['b']-1]
        p = expected(rating[rb][0] - rating[ra][0])
        se_pair = (e['ci'][1] - e['ci'][0]) / 3.92
        z = (e['score'] - p) / se_pair if se_pair > 0 else float('nan')
        chi += z * z if se_pair > 0 else 0
        print(f"{name(ra)}v{name(rb)[1:] if isinstance(rb, int) else rb:<4} {e['n']}  {e['score']*100:7.2f}  {p*100:8.2f}  {(e['score']-p)*100:+8.2f}  {se_pair*100:9.2f}  {z:+5.2f}")
    print(f"\nsum z^2 = {chi:.1f} over {len(edges)} edges, {len(edges)-(k-1)} degrees of freedom")
    json.dump({name(i): rating[i][0] for i in ids}, open('fit.json', 'w'), indent=1)
