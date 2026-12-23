# Rival's opening book

`books/rival-book.bin` is a Polyglot book built by `rival_book.py` from the
[Lichess open database](https://database.lichess.org/), which Lichess releases under
[CC0](https://creativecommons.org/publicdomain/zero/1.0/): it can be redistributed and used
commercially without permission or credit. The book is therefore free of third-party licence terms.

## How it was built

`books/rival-book.bin` was built on 23 Dec 2026 from the first 12 GB
(bytes 0–11,999,999,999) of the Lichess rated standard games for November 2026,
`https://database.lichess.org/standard/lichess_db_standard_rated_2026-11.pgn.zst` (CC0).

| | |
|---|---|
| Games read | 36,819,030 |
| Games used (both players 2300+, blitz or slower) | 313,211 |
| Plies counted per game | 16 |
| Positions in the book | 3,333 |
| Entries (moves) | 7,354 |
| File size | 117,664 bytes |
| SHA-256 | `b2b54e77adef58d44ce752a2e9f609425e5c81537d6e7a48b06b06997b5de3fa` |

Thresholds: a position needs 100 games, a move needs 20 games, at least 3% of the
position's games and a score of at least 40% for the side that plays it.

## Rebuilding

```sh
pip install chess==2.0.0
set -o pipefail
curl -sSf -r 0-11999999999 https://database.lichess.org/standard/lichess_db_standard_rated_2026-11.pgn.zst \
  | { zstdcat 2> zstd.err; true; } | python3 tools/book/rival_book.py collect counts.jsonl.gz \
  && python3 tools/book/rival_book.py write counts.jsonl.gz books/rival-book.bin
```

`pipefail` stops the build if the download or `collect` fails, so a failed download never replaces the
book. Because `-r` cuts the file mid-frame, `zstd.err` reporting a "premature end" is expected; any other
error there means the counts are incomplete. Before committing a rebuilt book, check that `collect`'s
"games read" matches the table above (36,819,030 for this range). `write` refuses to replace the book if
no moves pass the thresholds.

`-r` reads only the first part of the month's file; drop it to use the whole month (about 31 GB).
`collect` takes about an hour for 12 GB, limited by download speed. `write` takes seconds and can be
re-run with other thresholds (`--help` lists them) without downloading again.

What `write` keeps:

- positions reached in at least 100 of the selected games;
- in each, moves played at least 20 times, in at least 3% of that position's games, and scoring at least
  40% for the side that played them;
- only positions reachable from the start through kept moves.

Each move's weight is 2 × wins + draws for the side playing it, scaled into Polyglot's 16-bit range,
so the engine prefers moves that are both popular and successful.

## Origin

The book, `rival_book.py` and this README were copied unchanged (apart from the file paths) from the Java
engine, `chris-moreton/rivalchess-uci` master `aa86c31` (NET-2201). The book's SHA-256 is the same in
both repositories. `src/book.rs` embeds it with `include_bytes!`, and `tests/book.rs` checks that every
entry is a legal move reachable from the start.
