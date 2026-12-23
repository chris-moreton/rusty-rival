"""NET-2200: build the public Elo table (Level::from_elo knots) from the ladder fit and the phase B offset.
label = round(self-play rating + offset), from the unrounded rating in FIT_TXT (fit_ladder.py output).
Knots: the weakest rung whose label is at or below 400 and every stronger rung up to the first label at or
above 2800 (rungs outside that range cannot be reached from 400..2800 and are left out).
Usage: python3 make_table.py FIT_TXT OFFSET RUNGS_CSV [RUNGS_CSV ...]"""
import csv, re, sys

fit_txt, offset, csvs = sys.argv[1], float(sys.argv[2]), sys.argv[3:]
rating = {}
for line in open(fit_txt):
    m = re.match(r'(r\d+|[a-z]\d+)\s+(-?\d+\.\d+)\s', line)
    if m: rating[m.group(1)] = float(m.group(2))
controls = {}
for path in csvs:
    for row in csv.DictReader(l for l in open(path) if not l.startswith('#')):
        rid = row['rung'] if row['rung'][0].isalpha() and row['rung'][0] != 'r' else f"r{row['rung'].lstrip('r')}"
        controls[rid] = (int(row['nodes']), int(row['temperature_cp']), int(row['candidates']), int(row.get('margin_cp') or 300))
ladder = sorted((v, k) for k, v in rating.items() if k in controls)
labels = [(round(v + offset), k, v) for v, k in ladder]
lo = max(i for i, (lab, _, _) in enumerate(labels) if lab <= 400)
hi = min(i for i, (lab, _, _) in enumerate(labels) if lab >= 2800)
print(f"offset {offset:+.2f}; knots {labels[lo][1]}..{labels[hi][1]}\n")
print("| Rung | nodes,T,K,margin | Self-play rating | Label |\n|---|---|---:|---:|")
for lab, k, v in labels[lo:hi + 1]:
    n, t, c, m = controls[k]
    print(f"| {k} | {n},{t},{c},{m} | {v:.1f} | {lab} |")
print()
for lab, k, v in labels[lo:hi + 1]:
    n, t, c, m = controls[k]
    pure = t == 0 or c == 1
    if m != 300: print(f"    knot_with_margin({lab}, {n}, {t}, {c}, {m}),  // {k}")
    else: print(f"    knot({lab}, {n}, {t}, {c}),  // {k}{' (pure)' if pure else ''}")
