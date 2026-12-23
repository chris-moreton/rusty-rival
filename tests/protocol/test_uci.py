#!/usr/bin/env python3
"""Black-box UCI protocol suite for the Rusty Rival binary (NET-2203).

Adapted from the Java engine's suite (rivalchess-uci `src/test/protocol/test_uci.py`, master aa86c31). Every
PV, ponder move and best move the engine prints is replayed on python-chess's own board, so an illegal or
malformed move fails the run.

Usage: python3 tests/protocol/test_uci.py target/release/rusty-rival
Requires python-chess (`pip install chess==2.0.0`).

Covered by Rust tests rather than here: exact `go nodes N` (tests/exact_node_limit.rs) and the castling field
of a Chess960 FEN (tests/chess960_castling_field.rs). Still to come: UCI_LimitStrength / UCI_Elo (NET-2200).
"""
import argparse
import queue
import re
import subprocess
import sys
import threading
import time
from pathlib import Path

import chess

PERFT_FILE = Path(__file__).with_name("perft.txt")
BOOK_FILE = Path(__file__).resolve().parents[2] / "books" / "rival-book.bin"


class Driver:
    def __init__(self, binary):
        self.p = subprocess.Popen([binary], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, bufsize=1)
        self.q = queue.Queue()
        self.board = chess.Board()
        self.bounds = set()

        def reader():
            for line in self.p.stdout:
                self.q.put(line.rstrip())
            self.q.put(None)

        threading.Thread(target=reader, daemon=True).start()

    def send(self, text):
        print(">", text, flush=True)
        self.p.stdin.write(text + "\n")
        self.p.stdin.flush()

    def read(self, seconds):
        line = self.q.get(timeout=seconds)
        assert line is not None, "unexpected EOF"
        print("<", line, flush=True)
        if "bound " in line:
            assert re.search(r" score (?:cp|mate) -?\d+ (?:upper|lower)bound ", line), "malformed bound: " + line
            self.bounds.update(re.findall(r"\b(?:upper|lower)bound\b", line))
        if " wdl " in line:
            triple = list(map(int, re.search(r" wdl (\d+) (\d+) (\d+)", line).groups()))
            assert sum(triple) == 1000, line
        if " pv " in line:
            board = self.board.copy()
            for token in line.split(" pv ")[1].split():
                board.push_uci(token)
        return line

    def until(self, prefix, seconds=12):
        result = []
        end = time.monotonic() + seconds
        while True:
            result.append(self.read(max(0.001, end - time.monotonic())))
            if result[-1].startswith(prefix):
                return result

    def held(self, seconds):
        """Reads for `seconds`; fails if a bestmove arrives."""
        end = time.monotonic() + seconds
        while end > time.monotonic():
            try:
                line = self.read(end - time.monotonic())
            except queue.Empty:
                break
            assert not line.startswith("bestmove"), "early bestmove"

    def pos(self, fen=None, moves=(), chess960=False):
        self.board = chess.Board(fen, chess960=chess960) if fen else chess.Board(chess960=chess960)
        for token in moves:
            self.board.push_uci(token)
        suffix = " moves " + " ".join(moves) if moves else ""
        self.send(("position fen " + fen if fen else "position startpos") + suffix)

    def finish(self, allowed=None):
        """Reads to the bestmove and replays it (and the ponder move) on the board."""
        lines = self.until("bestmove ")
        tokens = lines[-1].split()
        board = self.board.copy()
        board.push_uci(tokens[1])
        if allowed:
            assert tokens[1] in allowed, (tokens[1], allowed)
        if len(tokens) > 2:
            assert len(tokens) == 4 and tokens[2] == "ponder", tokens
            board.push_uci(tokens[3])
        return lines

    def option(self, name, value=""):
        self.send(f"setoption name {name}" + (f" value {value}" if value else ""))

    def ready(self):
        self.send("isready")
        assert self.until("readyok")[-1] == "readyok"


def last_info(lines):
    return [x for x in lines if x.startswith("info ") and " pv " in x][-1]


def handshake(d):
    d.send("uci")
    ids = d.until("uciok")
    assert any(x.startswith("id name ") for x in ids) and any(x.startswith("id author ") for x in ids)
    opts = {line[12:].split(" type ")[0] for line in ids if line.startswith("option name ")}
    # The options Lichess and the tooling rely on, plus the standard ones shared with the Java engine.
    required = {"Hash", "Clear Hash", "MultiPV", "Ponder", "Move Overhead", "UCI_ShowWDL", "UCI_Chess960",
                "Threads", "SyzygyPath", "Contempt", "EvalNoise", "UseNNUE"}
    assert required <= opts, required - opts
    assert not any(o.startswith("T_") for o in opts), "tuning options in a release build"
    d.send("debug on")
    d.send("register later")
    d.send("debug off")
    d.ready()
    for name, value in (("Hash", "1"), ("Clear Hash", ""), ("Ponder", "true"), ("Move Overhead", "0")):
        d.option(name, value)
    d.ready()


def searches(d):
    d.send("ucinewgame")
    d.pos(moves=["e2e4", "e7e5"])
    # Invalid positions are rejected and the previous one is kept.
    for bad in ("position fen x", "position fen 8/8/8/8/8/8/8/8 w - - 0 1",
                "position startpos moves d2d4 a9a1", "position startpos moves d2d4 e2e4"):
        d.send(bad)
    d.send("go depth 4 searchmoves g1f3 f1c4")
    first = d.finish({"g1f3", "f1c4"})
    assert " ponder " in first[-1]
    assert all(k in last_info(first) for k in ("seldepth", "time", "nodes", "nps", "hashfull", "score", "pv"))
    d.send("go nodes 1 searchmoves b1c3")
    d.finish({"b1c3"})
    d.pos()
    d.send("go movetime 100")
    d.finish()
    d.pos(moves=["g1f3"])
    d.send("go btime 1000 wtime 1000 binc 5 winc 5 movestogo 3")
    d.finish()


def multipv(d):
    d.option("MultiPV", "3")
    d.pos()
    d.send("go depth 3 searchmoves e2e4 d2d4 g1f3 c2c4")
    lines = d.finish()
    last = lines[-4:-1]
    assert [int(re.search(r"multipv (\d+)", x)[1]) for x in last] == [1, 2, 3]
    scores = [int(re.search(r"score cp (-?\d+)", x)[1]) for x in last]
    moves = [x.split(" pv ")[1].split()[0] for x in last]
    assert scores == sorted(scores, reverse=True) and len(set(moves)) == 3
    assert set(moves) <= {"e2e4", "d2d4", "g1f3", "c2c4"} and moves[0] == lines[-1].split()[1]
    d.send("go depth 2 searchmoves h2h4")
    assert len([x for x in d.finish({"h2h4"})[-2:] if " multipv 1 " in x]) == 1
    d.option("MultiPV", "1")


def mates(d):
    d.pos("7k/8/5KQ1/8/8/8/8/8 w - - 0 1")
    d.send("go mate 1")
    line = d.finish()
    b = d.board.copy()
    b.push_uci(line[-1].split()[1])
    assert b.is_checkmate() and "score mate 1" in last_info(line)
    d.send("go searchmoves g6g1 mate 1")
    assert "score mate 1 " not in last_info(d.finish({"g6g1"}))
    d.pos("7k/8/5K2/8/8/8/3Q4/8 w - - 0 1")
    d.send("go mate 2")
    solved = d.finish()
    info = [x for x in solved if "score mate 2 " in x][-1]
    b = d.board.copy()
    for move in info.split(" pv ")[1].split():
        b.push_uci(move)
    assert b.is_checkmate() and len(b.move_stack) == 3


def pondering(d):
    d.pos()
    d.send("go ponder movetime 120")
    d.held(0.28)
    d.send("isready")
    assert "bestmove" not in " ".join(d.until("readyok"))
    t = time.monotonic()
    d.send("ponderhit")
    hit = d.finish()
    assert 0.055 < time.monotonic() - t < 2.0 and int(re.search(r" nodes (\d+)", last_info(hit))[1]) > 100
    d.send("go infinite depth 1")
    d.held(0.12)
    d.send("stop")
    d.finish()
    d.send("go infinite")
    d.until("info depth", seconds=8)
    d.held(0.3)
    d.send("stop")
    d.finish()
    # A new go during an infinite search answers the first search, then runs the second.
    d.send("go infinite")
    d.send("go depth 1 searchmoves a2a3")
    d.finish()
    d.finish({"a2a3"})


def ponder_waits(d):
    """While pondering, bestmove waits for ponderhit or stop even when a clockless ponder search (depth,
    nodes) finishes first; a ponder search with no legal move answers `bestmove (none)` at ponderhit."""
    for go, release in (("go ponder depth 2", "ponderhit"), ("go ponder depth 2", "stop"),
                        ("go ponder nodes 3000", "ponderhit")):
        d.pos(moves=["e2e4"])
        d.send(go)
        d.held(0.3)
        d.send("isready")
        assert "bestmove" not in " ".join(d.until("readyok"))
        d.send(release)
        d.finish()
    for fen in ("7k/6Q1/5K2/8/8/8/8/8 b - - 0 1", "7k/5Q2/6K1/8/8/8/8/8 b - - 0 1"):
        d.pos(fen)
        d.send("go ponder depth 1")
        d.held(0.12)
        d.send("ponderhit")
        assert d.until("bestmove ")[-1] == "bestmove (none)"


def move_overhead(d):
    d.option("Move Overhead", "500")
    d.pos()
    d.send("go movetime 200")
    assert int(re.search(r" time (\d+)", last_info(d.finish()))[1]) < 110
    d.option("Move Overhead", "0")
    d.send("go movetime 200")
    assert 150 <= int(re.search(r" time (\d+)", last_info(d.finish()))[1]) < 1500
    d.option("Move Overhead", "10")


def bounds(d):
    """Bound lines must be well-formed wherever they appear (checked in Driver.read). Unlike the Java suite,
    this does not require both kinds: Rusty Rival prints them only when an aspiration window fails, which
    with Threads 1 and fixed depth is rare and depends on earlier timed searches."""
    d.send("ucinewgame")
    d.pos("5k2/5p1p/p3B1p1/P5P1/3K1P1P/8/8/8 b - - 0 1")
    d.send("go depth 5")
    d.finish()
    print("bound kinds seen in this run:", sorted(d.bounds), flush=True)


def chess960(d):
    d.option("UCI_Chess960", "true")
    d.send("ucinewgame")
    for fen, castle in [
        ("4k3/8/8/8/8/8/8/6KR w K - 0 1", "g1h1"),  # stationary king
        ("4k3/8/8/8/8/8/8/4KR2 w F - 0 1", "e1f1"),  # stationary rook
        ("4k3/8/8/8/8/8/8/2RK4 w C - 0 1", "d1c1"),  # swap
        ("1rk5/8/8/8/8/8/8/4K3 b q - 0 14", "c8b8"),
    ]:
        d.pos(fen, chess960=True)
        d.send("go depth 3 searchmoves " + castle)
        lines = d.finish({castle})
        assert last_info(lines).split(" pv ")[1].split()[0] == castle
        d.pos(fen, [castle], chess960=True)
        d.send("go depth 3")
        d.finish()
    d.pos("4k3/8/8/8/8/8/8/5K1R w H - 0 1", chess960=True)
    d.option("MultiPV", "2")
    d.send("go depth 3 searchmoves f1g1 f1h1")
    lines = d.finish({"f1g1", "f1h1"})
    assert {s.split(" pv ")[1].split()[0] for s in lines[-3:-1]} == {"f1g1", "f1h1"}
    d.option("UCI_Chess960", "false")
    d.option("MultiPV", "1")
    d.pos("4k3/8/8/8/8/8/8/4K2R w K - 0 1")
    d.send("go depth 2 searchmoves e1g1")
    d.finish({"e1g1"})


def show_wdl(d):
    """UCI_ShowWDL on: every scored line carries `wdl W D L` summing to 1000 (checked in Driver.read),
    a mate is 1000 0 0, MultiPV runner-up lines too; off again: no wdl at all."""
    d.option("UCI_ShowWDL", "true")
    d.pos()
    d.send("go depth 4")
    lines = d.finish()
    assert all(" wdl " in x for x in lines if " score " in x), lines
    d.pos("7k/8/5KQ1/8/8/8/8/8 w - - 0 1")
    d.send("go mate 1")
    assert " wdl 1000 0 0 " in last_info(d.finish())
    d.option("MultiPV", "2")
    d.pos()
    d.send("go depth 3")
    assert all(" wdl " in x for x in d.finish() if " score " in x)
    d.option("MultiPV", "1")
    d.option("UCI_ShowWDL", "false")
    d.pos()
    d.send("go depth 4")
    assert not any(" wdl " in x for x in d.finish())


def no_legal_move(d):
    """`bestmove (none)` only when the root has no legal move; a searchmoves list with no legal move is
    ignored, so a position with a move always gets one (both used to answer `bestmove h1h1`)."""
    for fen in ("7k/6Q1/5K2/8/8/8/8/8 b - - 0 1", "7k/5Q2/6K1/8/8/8/8/8 b - - 0 1"):
        d.pos(fen)
        d.send("go depth 2")
        assert d.until("bestmove ")[-1] == "bestmove (none)"
        assert not any(chess.Board(fen).legal_moves)
    d.pos()
    d.send("go depth 2 searchmoves a1a8")
    lines = d.finish()
    assert any(x.startswith("info string searchmoves") for x in lines)
    d.send("go depth 2 searchmoves a1a8 h2h3")
    d.finish({"h2h3"})


def own_book(d):
    """OwnBook (off by default): a book reply is one score-less `info depth 0 nodes 0` line and a legal move
    that python-chess's own Polyglot reader finds in the bundled book; skipped for infinite, ponder and
    UCI_AnalyseMode (the rest of the skip rules are in tests/own_book.rs)."""
    import chess.polyglot
    d.pos()
    d.send("go depth 3")
    assert " depth 0 " not in " ".join(d.finish()), "OwnBook must be off by default"
    d.option("OwnBook", "true")
    with chess.polyglot.open_reader(str(BOOK_FILE)) as reader:
        book = {e.move.uci() for e in reader.find_all(chess.Board())}
    for _ in range(5):
        d.pos()
        d.send("go depth 8")
        lines = d.finish()
        assert lines[-2].startswith("info depth 0 nodes 0 ") and " score " not in lines[-2], lines
        assert lines[-1].split()[1] in book, (lines[-1], book)
    d.send("go infinite")
    d.until("info depth 1 ", seconds=8)
    d.send("stop")
    assert not any(" depth 0 " in x for x in d.finish())
    d.send("go ponder movetime 200")
    d.held(0.1)
    d.send("stop")
    assert not any(" depth 0 " in x for x in d.finish())
    d.option("UCI_AnalyseMode", "true")
    d.send("go depth 2")
    assert not any(" depth 0 " in x for x in d.finish())
    d.option("UCI_AnalyseMode", "false")
    d.option("OwnBook", "false")
def limit_strength(d):
    """UCI_LimitStrength (NET-2200): the game seed is announced once per game; a limited move is one
    search line plus a running count; ponder and infinite hold the bestmove until ponderhit / stop;
    MultiPV is ignored (one line); ucinewgame prints the finished game's summary."""
    d.option("UCI_LimitStrength", "true")
    d.option("Rival_LimitParams", "500,120,8")
    d.option("Rival_LimitSeed", "17")
    d.send("ucinewgame")
    d.pos()
    d.send("go wtime 1000 btime 1000")
    lines = d.finish()
    assert sum(x.startswith("info string strength game seed ") for x in lines) == 1, lines
    assert any(x.startswith("info string strength move ") for x in lines)
    d.pos(moves=["e2e4", "e7e5"])
    d.send("go depth 3")
    assert not any("game seed" in x for x in d.finish())
    d.pos(moves=["e2e4"])
    d.send("go ponder")
    d.held(0.3)
    d.send("ponderhit")
    d.finish()
    d.send("go infinite")
    d.held(0.3)
    d.send("stop")
    d.finish()
    d.option("MultiPV", "3")
    d.send("go depth 3")
    assert not any(" multipv 2 " in x for x in d.finish())
    d.option("MultiPV", "1")
    d.option("UCI_Elo", "2400")
    d.option("Rival_LimitParams", "auto")
    d.send("go wtime 1000 btime 1000")
    d.finish()
    d.send("ucinewgame")
    assert d.until("info string strength game summary ")[-1].startswith("info string strength game summary scan ")
    d.option("UCI_LimitStrength", "false")
    d.ready()


def perft(d):
    """Every row of perft.txt (copied from the Java engine's ci/perft.txt)."""
    for row in PERFT_FILE.read_text().splitlines():
        if not row or row.startswith("#"):
            continue
        variant, depth, expected, fen = row.split("|")
        d.option("UCI_Chess960", "true" if variant == "perft960" else "false")
        d.send("position fen " + fen)
        d.send("go perft " + depth)
        line = d.until("", seconds=120)[-1]
        while not re.match(r"^\d+ nodes", line):
            line = d.read(120)
        assert int(line.split()[0]) == int(expected), (fen, depth, line, expected)
    d.option("UCI_Chess960", "false")


SECTIONS = [handshake, searches, multipv, mates, show_wdl, no_legal_move, pondering, ponder_waits, move_overhead, bounds,
            chess960, own_book, limit_strength, perft]


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("binary")
    args = parser.parse_args()
    d = Driver(args.binary)
    try:
        for section in SECTIONS:
            print(f"--- {section.__name__}", flush=True)
            section(d)
        d.send("quit")
        assert d.p.wait(timeout=5) == 0
    finally:
        if d.p.poll() is None:
            d.p.kill()
        d.p.wait()
    print(f"PASS {len(SECTIONS)} sections; every PV, ponder and best move replayed by python-chess.")


if __name__ == "__main__":
    sys.exit(main())
