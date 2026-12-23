"""NET-2200 phase A joint fit: Bradley-Terry (Elo logistic) maximum likelihood over every edge's game points.

Input: claude_rival_coder's results.txt (one line per edge: 'rAvB ... {json}' where json scores the higher rung B).
Output: fitted self-play Elo per rung (r1 = 0), standard errors, and per-edge residuals.
"""
import json, math, re, sys
import numpy as np

def load(path):
    edges = []
    for line in open(path):
        m = re.match(r'r(\d+)v(\d+) .*?(\{.*\})', line)
        if not m: continue
        a, b, js = int(m.group(1)), int(m.group(2)), json.loads(m.group(3))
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

if __name__ == '__main__':
    edges = load(sys.argv[1]); k = max(max(e['a'], e['b']) for e in edges)
    r, se, cov = fit(edges, k)
    print("rung  rating(r1=0)  se   gap-to-previous")
    for i in range(k):
        print(f"r{i+1:<3} {r[i]:8.1f}  {se[i]:5.1f}  {'' if i == 0 else f'{r[i]-r[i-1]:+7.1f}'}")
    print(f"\nspan r1..r{k}: {r[-1]-r[0]:.1f}")
    print("\nedge     n   observed  predicted  resid(pp)  pair-se(pp)  z")
    chi = 0
    for e in edges:
        p = expected(r[e['b']-1] - r[e['a']-1])
        se_pair = (e['ci'][1] - e['ci'][0]) / 3.92
        z = (e['score'] - p) / se_pair if se_pair > 0 else float('nan')
        chi += z * z if se_pair > 0 else 0
        print(f"r{e['a']}v{e['b']:<4} {e['n']}  {e['score']*100:7.2f}  {p*100:8.2f}  {(e['score']-p)*100:+8.2f}  {se_pair*100:9.2f}  {z:+5.2f}")
    print(f"\nsum z^2 = {chi:.1f} over {len(edges)} edges, {len(edges)-(k-1)} degrees of freedom")
    json.dump({'ratings': list(r), 'se': list(se)}, open('fit.json', 'w'), indent=1)
