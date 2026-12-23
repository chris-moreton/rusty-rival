#!/usr/bin/env python3
"""Builds Rival's Polyglot opening book from Lichess games (CC0, https://database.lichess.org).

Two steps, so the book can be re-tuned without downloading again:

  collect: read PGN on stdin and count, for every position in the opening, how often each move was
           played and how it scored for the side that played it. Writes a gzipped file: one JSON metadata line,
           then one space-separated "key move wins draws losses" row per position and move
           (the .jsonl.gz name is kept for compatibility). In bash:
      set -o pipefail
      curl -sSf -r 0-11999999999 https://database.lichess.org/standard/lichess_db_standard_rated_2026-11.pgn.zst \
        | { zstdcat 2> zstd.err; true; } | python3 rival_book.py collect counts.jsonl.gz
           A byte range cuts the last zstd frame, so zstd.err reporting a "premature end" is expected
           with -r; any other error there, or a non-zero exit, means the counts are incomplete.

  write:   turn the counts into a sorted Polyglot .bin, keeping only well-trodden moves that score
           reasonably, and only positions reachable from the start through kept moves.
      python3 rival_book.py write counts.jsonl.gz rival-book.bin

Needs python-chess (pip install chess==2.0.0).
"""
import argparse
import collections
import gzip
import json
import re
import struct
import sys
import time

import chess
import chess.polyglot

COMMENT = re.compile(r"\{[^}]*\}")
MOVE_NUMBER = re.compile(r"^\d+\.+$")


def polyglot_move(board, move):
    """Polyglot move bits; castling is written as the king taking its own rook."""
    to = move.to_square
    if board.is_kingside_castling(move):
        to = chess.square(7, chess.square_rank(move.from_square))
    elif board.is_queenside_castling(move):
        to = chess.square(0, chess.square_rank(move.from_square))
    promotion = (move.promotion - 1) if move.promotion else 0
    return (promotion << 12) | (move.from_square << 6) | to


def estimated_seconds(time_control):
    if "+" not in time_control:
        return -1
    base, increment = time_control.split("+", 1)
    try:
        return int(base) + 40 * int(increment)
    except ValueError:
        return -1


def collect(args):
    counts = collections.defaultdict(lambda: [0, 0, 0])  # (key, move) -> wins, draws, losses for the mover
    headers = {}
    seen = used = 0
    started = time.time()
    for line in sys.stdin:
        if line.startswith("["):
            if line.startswith(("[WhiteElo ", "[BlackElo ", "[TimeControl ", "[Result ", "[Variant ")):
                name, _, value = line[1:].partition(" ")
                headers[name] = value.strip().rstrip("]").strip('"')
            continue
        if not line.strip() or "WhiteElo" not in headers:
            continue
        seen += 1
        h, headers = headers, {}
        result = h.get("Result")
        try:
            ok = (result in ("1-0", "0-1", "1/2-1/2") and h.get("Variant", "Standard") == "Standard"
                  and int(h["WhiteElo"]) >= args.min_elo and int(h["BlackElo"]) >= args.min_elo
                  and estimated_seconds(h.get("TimeControl", "-")) >= args.min_seconds)
        except (KeyError, ValueError):
            ok = False
        if ok:
            used += 1
            white_score = {"1-0": 0, "1/2-1/2": 1, "0-1": 2}[result]  # index into wins, draws, losses
            board = chess.Board()
            tokens = [t for t in COMMENT.sub(" ", line).split() if not MOVE_NUMBER.match(t)]
            for token in tokens[:args.plies]:
                if token in ("1-0", "0-1", "1/2-1/2", "*"):
                    break
                try:
                    move = board.parse_san(token.rstrip("?!"))
                except ValueError:
                    break
                outcome = white_score if board.turn == chess.WHITE else 2 - white_score
                counts[(chess.polyglot.zobrist_hash(board), polyglot_move(board, move))][outcome] += 1
                board.push(move)
        if seen % 1_000_000 == 0:
            print(f"{seen:,} games read, {used:,} used, {len(counts):,} moves, {time.time() - started:.0f}s",
                  file=sys.stderr, flush=True)
    with gzip.open(args.counts, "wt") as out:
        out.write(json.dumps({"games_read": seen, "games_used": used, "min_elo": args.min_elo,
                              "min_seconds": args.min_seconds, "plies": args.plies}) + "\n")
        for (key, move), (w, d, l) in counts.items():
            out.write(f"{key:016x} {move} {w} {d} {l}\n")
    print(f"done: {seen:,} games read, {used:,} used, {len(counts):,} position-moves", file=sys.stderr)


def write(args):
    by_key = collections.defaultdict(list)
    with gzip.open(args.counts, "rt") as f:
        meta = json.loads(f.readline())
        for line in f:
            key, move, w, d, l = line.split()
            by_key[int(key, 16)].append((int(move), int(w), int(d), int(l)))

    def kept(key):
        moves = by_key.get(key, [])
        total = sum(w + d + l for _, w, d, l in moves)
        if total < args.min_position_games:
            return []
        out = []
        for move, w, d, l in moves:
            n = w + d + l
            if n >= args.min_move_games and n >= args.min_share * total and (w + d / 2) / n >= args.min_score:
                out.append((move, 2 * w + d))
        return out

    def uci(board, raw):
        to, frm, promo = raw & 63, (raw >> 6) & 63, (raw >> 12) & 7
        if board.piece_type_at(frm) == chess.KING and board.color_at(to) == board.turn:  # castling
            to = chess.square(6 if chess.square_file(to) == 7 else 2, chess.square_rank(frm))
        return chess.Move(frm, to, promo + 1 if promo else None)

    entries = {}
    queue = [chess.Board()]
    seen = set()
    while queue:
        board = queue.pop()
        key = chess.polyglot.zobrist_hash(board)
        if key in seen:
            continue
        seen.add(key)
        moves = [(m, wt) for m, wt in kept(key) if uci(board, m) in board.legal_moves]
        if not moves:
            continue
        top = max(wt for _, wt in moves)
        scale = min(1.0, 65535 / top) if top > 0 else 1.0
        entries[key] = [(m, max(1, round(wt * scale))) for m, wt in moves]
        for m, _ in moves:
            child = board.copy(stack=False)
            child.push(uci(board, m))
            queue.append(child)

    if not entries:
        sys.exit("no book moves pass these thresholds; %s left unchanged" % args.book)
    with open(args.book, "wb") as out:
        count = 0
        for key in sorted(entries):
            for move, weight in sorted(entries[key], key=lambda e: -e[1]):
                out.write(struct.pack(">QHHI", key, move, weight, 0))
                count += 1
    print(json.dumps({**meta, "positions": len(entries), "entries": count,
                      "min_position_games": args.min_position_games, "min_move_games": args.min_move_games,
                      "min_share": args.min_share, "min_score": args.min_score}))


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="command", required=True)
    c = sub.add_parser("collect")
    c.add_argument("counts")
    c.add_argument("--min-elo", type=int, default=2300)
    c.add_argument("--min-seconds", type=int, default=180, help="estimated game length: base + 40 * increment")
    c.add_argument("--plies", type=int, default=16)
    w = sub.add_parser("write")
    w.add_argument("counts")
    w.add_argument("book")
    w.add_argument("--min-position-games", type=int, default=100)
    w.add_argument("--min-move-games", type=int, default=20)
    w.add_argument("--min-share", type=float, default=0.03, help="share of the position's games")
    w.add_argument("--min-score", type=float, default=0.40, help="score for the side playing the move")
    args = parser.parse_args()
    collect(args) if args.command == "collect" else write(args)


if __name__ == "__main__":
    main()
