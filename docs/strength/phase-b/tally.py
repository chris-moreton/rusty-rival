"""NET-2200 phase B: tally fastchess PGNs into one line per pairing: 'A B games w d l' (w/d/l for player A).
Usage: python3 tally.py games.pgn [more.pgn ...] > results.txt"""
import collections, re, sys

def games(path):
    tags = {}
    for line in open(path, encoding='utf-8', errors='replace'):
        m = re.match(r'\[(\w+) "(.*)"\]', line)
        if m:
            tags[m.group(1)] = m.group(2)
            if m.group(1) == 'Result':  # fastchess writes White and Black before Result
                yield dict(tags)
                tags = {}

cells = collections.defaultdict(lambda: [0, 0, 0])
for path in sys.argv[1:]:
    for t in games(path):
        s = {'1-0': 0, '1/2-1/2': 1, '0-1': 2}.get(t['Result'])
        if s is None:
            continue
        a, b = sorted((t['White'], t['Black']))
        if a == t['White']:
            cells[(a, b)][s] += 1
        else:
            cells[(a, b)][2 - s] += 1
for (a, b), (w, d, l) in sorted(cells.items()):
    print(f"{a} {b} {w + d + l} {w} {d} {l}")
