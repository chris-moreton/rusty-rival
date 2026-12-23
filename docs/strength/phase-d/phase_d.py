#!/usr/bin/env python3
"""NET-2200 phase D: how often a 400 level loses material, by Stockfish depth-12 analysis of its own moves.

Usage: phase_d.py analyse PGN PLAYER STOCKFISH OUT.csv [--workers N]
       phase_d.py summary OUT.csv [OTHER.csv]

For every move by PLAYER: best = depth-12 score before the move (mover's view), after = depth-12 score of the position
after it, negated to the mover's view; loss = best - after. Mate in N maps to +-(2000 - 10N) cp; losses are capped at
2000. Exclusions (stated in the summary): moves marked {book} in the PGN (not the engine's choice), |best| > 1000 cp,
and positions with one legal move. Each position is
analysed after its own ucinewgame, so results do not depend on the order of analysis. Stockfish runs with Threads 1,
Hash 64, MultiPV 1, under nice 19.
"""
import csv, io, os, random, sys
from multiprocessing import Pool
import chess, chess.engine, chess.pgn

DEPTH = 12
CAP = 2000

def cp(score, colour):
    s = score.pov(colour)
    if s.is_mate():
        m = s.mate()
        return (2000 - 10 * abs(m)) if m > 0 else -(2000 - 10 * abs(m))
    return max(-CAP, min(CAP, s.score()))

def games(path, player):
    with open(path, errors='replace') as f:
        gid = 0
        while True:
            g = chess.pgn.read_game(f)
            if g is None: break
            gid += 1
            h = g.headers
            if player not in (h.get('White'), h.get('Black')): continue
            colour = chess.WHITE if h.get('White') == player else chess.BLACK
            board = g.board()
            moves, book = [], 0
            for ply, node in enumerate(g.mainline()):
                mv = node.move
                # Opening moves from the book are marked {book}: not the engine's choice.
                is_book = ' '.join(node.comments).strip().startswith('book')
                if board.turn == colour:
                    if is_book:
                        book += 1
                    else:
                        moves.append((ply, board.fen(), mv.uci(), board.fullmove_number))
                board.push(mv)
            yield gid, colour, moves, h.get('Result'), h.get('White'), h.get('Black'), book

_engine = None
def init(sf):
    global _engine
    os.nice(19)
    _engine = chess.engine.SimpleEngine.popen_uci(sf)
    _engine.configure({'Threads': 1, 'Hash': 64})

def analyse_one(job):
    gid, colour, ply, fen, mv, moveno = job
    board = chess.Board(fen)
    legal = board.legal_moves.count()
    best = cp(_engine.analyse(board, chess.engine.Limit(depth=DEPTH), game=object())['score'], colour)
    board.push(chess.Move.from_uci(mv))
    after = cp(_engine.analyse(board, chess.engine.Limit(depth=DEPTH), game=object())['score'], colour)
    excluded = 'decided' if abs(best) > 1000 else ('forced' if legal == 1 else '')
    return dict(game=gid, ply=ply, moveno=moveno, fen=fen, move=mv, legal=legal, best=best, after=after,
                loss=min(CAP, max(0, best - after)), excluded=excluded)

def analyse(pgn, player, sf, out, workers):
    jobs, results_by_game, book_moves = [], {}, 0
    for gid, colour, moves, result, white, black, book in games(pgn, player):
        book_moves += book
        score = {'1-0': 1.0, '0-1': 0.0, '1/2-1/2': 0.5}.get(result)
        if score is not None and colour == chess.BLACK: score = 1 - score
        results_by_game[gid] = score
        jobs += [(gid, colour, ply, fen, mv, moveno) for ply, fen, mv, moveno in moves]
    with Pool(workers, initializer=init, initargs=(sf,)) as pool:
        rows = pool.map(analyse_one, jobs, chunksize=16)
    with open(out, 'w', newline='') as f:
        w = csv.DictWriter(f, fieldnames=list(rows[0].keys()) + ['game_score'])
        w.writeheader()
        for r in rows:
            r['game_score'] = results_by_game[r['game']]; w.writerow(r)
    print(f"{out}: {len(rows)} engine moves from {len(results_by_game)} games; {book_moves} book moves skipped")

THRESHOLDS = [100, 300, 500, 900]
BINS = [(0, 50), (50, 100), (100, 200), (200, 300), (300, 500), (500, 900), (900, CAP + 1)]

def summarise(path):
    rows = list(csv.DictReader(open(path)))
    games = {}
    for r in rows: games.setdefault(r['game'], []).append(r)
    kept = [r for r in rows if not r['excluded']]
    def rate(sample_games, t, filt=lambda r: True):
        n = k = 0
        for g in sample_games:
            for r in games[g]:
                if r['excluded'] or not filt(r): continue
                n += 1; k += int(r['loss']) >= t
        return k / n if n else float('nan')
    ids = list(games); rnd = random.Random(2200)
    def ci(t, filt=lambda r: True):
        bs = sorted(rate([rnd.choice(ids) for _ in ids], t, filt) for _ in range(1000))
        return bs[24], bs[974]
    scores = [float(g[0]['game_score']) for g in games.values() if g[0]['game_score'] not in ('', 'None')]
    out = {'file': os.path.basename(path), 'games': len(games), 'moves': len(rows), 'kept': len(kept),
           'excluded_decided': sum(r['excluded'] == 'decided' for r in rows),
           'excluded_forced': sum(r['excluded'] == 'forced' for r in rows),
           'score': sum(scores) / len(scores) if scores else float('nan')}
    for t in THRESHOLDS:
        out[f'rate>={t}'] = (rate(ids, t), ci(t))
    out['per_game>=300'] = sum(int(r['loss']) >= 300 for r in kept) / len(games)
    early = lambda r: int(r['moveno']) <= 20
    late = lambda r: int(r['moveno']) > 20
    out['rate>=300 moves 1-20'] = (rate(ids, 300, early), ci(300, early))
    out['rate>=300 moves 21+'] = (rate(ids, 300, late), ci(300, late))
    out['histogram'] = {f'{a}-{b - 1 if b <= CAP else "+"}': sum(a <= int(r['loss']) < b for r in kept) for a, b in BINS}
    return out

def show(s):
    print(f"== {s['file']}: {s['games']} games, {s['moves']} moves, {s['kept']} kept "
          f"(excluded: {s['excluded_decided']} with |eval| > 1000, {s['excluded_forced']} forced); 400-side score {s['score']:.3f}")
    for k, v in s.items():
        if k.startswith('rate'):
            print(f"  {k:<22} {v[0]*100:6.2f}%  95% CI {v[1][0]*100:.2f}-{v[1][1]*100:.2f}")
    print(f"  losses >= 300 per game {s['per_game>=300']:.2f}")
    print("  histogram (kept moves):", s['histogram'])

if __name__ == '__main__':
    if sys.argv[1] == 'analyse':
        workers = int(sys.argv[sys.argv.index('--workers') + 1]) if '--workers' in sys.argv else 6
        analyse(sys.argv[2], sys.argv[3], sys.argv[4], sys.argv[5], workers)
    elif sys.argv[1] == 'summary':
        summaries = [summarise(p) for p in sys.argv[2:]]
        for s in summaries: show(s)
        if len(summaries) == 2:
            a, b = summaries
            ra, rb = a['rate>=300'], b['rate>=300']
            overlap = not (ra[1][1] < rb[1][0] or rb[1][1] < ra[1][0])
            print(f"\nflag rule (>=300 rate): {a['file']} {ra[0]*100:.2f}% v {b['file']} {rb[0]*100:.2f}%, intervals "
                  f"{'overlap' if overlap else 'do NOT overlap'}")
