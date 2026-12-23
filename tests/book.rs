//! NET-2201: the Polyglot book reader. A port of the Java engine's
//! `PolyglotBookTest`, with the engine's own move generator standing in for
//! `RivalEngine.inspectPosition`.

use std::collections::{HashSet, VecDeque};

use rusty_rival::book::{book_allowed, polyglot_key, BookError, BookSelection, PolyglotBook, DEFAULT_BOOK_MIN_ELO};
use rusty_rival::fen::{get_fen, get_position, uci_move_from_move};
use rusty_rival::make_move::make_move;
use rusty_rival::move_constants::START_POS;
use rusty_rival::moves::{generate_moves, is_check};
use rusty_rival::types::Position;
use rusty_rival::utils::{hydrate_move_from_algebraic_move, is_legal_move};

fn play(fen: &str, moves: &[&str]) -> Position {
    let mut position = get_position(fen);
    for m in moves {
        assert!(is_legal_move(&position, m), "{m} is not legal in {}", get_fen(&position));
        let mv = hydrate_move_from_algebraic_move(&position, m.to_string());
        let mut next = position;
        make_move(&position, mv, &mut next);
        position = next;
    }
    position
}

fn fen_after(moves: &[&str]) -> String {
    get_fen(&play(START_POS, moves))
}

fn split(line: &str) -> Vec<&str> {
    line.split_whitespace().collect()
}

fn legal_uci_moves(fen: &str) -> HashSet<String> {
    let position = get_position(fen);
    generate_moves(&position)
        .into_iter()
        .filter(|&m| {
            let mut after = position;
            make_move(&position, m, &mut after);
            !is_check(&after, position.mover)
        })
        .map(|m| uci_move_from_move(m, &position.castle_rook_squares(), false))
        .collect()
}

/// Raw Polyglot move: castling as king-takes-rook, as Polyglot books store it.
fn raw(uci: &str) -> u16 {
    let m = match uci {
        "e1g1" => "e1h1",
        "e1c1" => "e1a1",
        "e8g8" => "e8h8",
        "e8c8" => "e8a8",
        other => other,
    }
    .as_bytes();
    let sq = |i: usize| u16::from(m[i] - b'a') + 8 * u16::from(m[i + 1] - b'1');
    let promotion = if m.len() > 4 {
        b"nbrq".iter().position(|&p| p == m[4]).unwrap() as u16 + 1
    } else {
        0
    };
    (promotion << 12) | (sq(0) << 6) | sq(2)
}

fn entry(key: u64, mv: u16, weight: u16) -> Vec<u8> {
    let mut out = Vec::with_capacity(16);
    out.extend_from_slice(&key.to_be_bytes());
    out.extend_from_slice(&mv.to_be_bytes());
    out.extend_from_slice(&weight.to_be_bytes());
    out.extend_from_slice(&0u32.to_be_bytes());
    out
}

/// Builds a book from lines of (moves played from the start, book move, weight).
fn book_bytes(lines: &[(&str, &str, u16)]) -> Vec<u8> {
    let mut entries: Vec<(u64, u16, u16)> = lines
        .iter()
        .map(|(moves, book_move, weight)| (polyglot_key(&fen_after(&split(moves))).unwrap(), raw(book_move), *weight))
        .collect();
    entries.sort_by_key(|e| e.0);
    entries.iter().flat_map(|&(k, m, w)| entry(k, m, w)).collect()
}

fn book(lines: &[(&str, &str, u16)]) -> PolyglotBook {
    PolyglotBook::from_bytes(&book_bytes(lines)).unwrap()
}

fn moves_of(book: &PolyglotBook, fen: &str) -> Vec<String> {
    book.moves_for(fen).unwrap().into_iter().map(|e| e.uci_move).collect()
}

#[test]
fn keys_match_the_published_polyglot_test_positions() {
    let cases = [
        ("", 0x463b96181691fc9c),
        ("e2e4", 0x823c9b50fd114196),
        ("e2e4 d7d5", 0x0756b94461c50fb0),
        ("e2e4 d7d5 e4e5", 0x662fafb965db29d4),
        ("e2e4 d7d5 e4e5 f7f5", 0x22a48b5a8e47ff78),
        ("e2e4 d7d5 e4e5 f7f5 e1e2", 0x652a607ca3f242c1),
        ("e2e4 d7d5 e4e5 f7f5 e1e2 e8f7", 0x00fdd303c946bdd9),
        ("a2a4 b7b5 h2h4 b5b4 c2c4", 0x3c8123ea7b067637),
        ("a2a4 b7b5 h2h4 b5b4 c2c4 b4c3 a1a3", 0x5c3f9b829b279560),
    ];
    for (moves, key) in cases {
        let fen = fen_after(&split(moves));
        assert_eq!(polyglot_key(&fen).unwrap(), key, "{moves} ({fen})");
    }
}

#[test]
fn lists_moves_by_weight_and_leaves_out_zero_weights() {
    let b = book(&[("", "e2e4", 10), ("", "d2d4", 30), ("", "g1f3", 0), ("e2e4", "c7c5", 5)]);
    assert_eq!(b.len(), 4);
    let start = fen_after(&[]);
    assert_eq!(moves_of(&b, &start), ["d2d4", "e2e4"]);
    assert_eq!(b.moves_for(&start).unwrap().iter().map(|e| e.weight).collect::<Vec<_>>(), [30, 10]);
    assert_eq!(moves_of(&b, &fen_after(&["e2e4"])), ["c7c5"]);
    assert!(moves_of(&b, &fen_after(&["d2d4"])).is_empty());
}

#[test]
fn converts_castling_and_promotion() {
    let castle = "e2e4 e7e5 g1f3 b8c6 f1c4 f8c5";
    let castling = book(&[(castle, "e1g1", 1), (&castle.replace("g1f3", "g1h3"), "e1g1", 1)]);
    assert_eq!(moves_of(&castling, &fen_after(&split(castle))), ["e1g1"]);

    let black_long = "d2d4 d7d5 c1f4 b8c6 e2e3 c8f5 f1d3 d8d7 g1f3";
    let castling = book(&[(black_long, "e8c8", 1)]);
    assert_eq!(moves_of(&castling, &fen_after(&split(black_long))), ["e8c8"]);

    let promo = "4k3/1P6/8/8/8/8/8/4K3 w - - 0 1";
    let promotion = PolyglotBook::from_bytes(&entry(polyglot_key(promo).unwrap(), raw("b7b8q"), 1)).unwrap();
    assert_eq!(moves_of(&promotion, promo), ["b7b8q"]);
    let under = PolyglotBook::from_bytes(&entry(polyglot_key(promo).unwrap(), raw("b7b8n"), 1)).unwrap();
    assert_eq!(moves_of(&under, promo), ["b7b8n"]);
}

/// A small deterministic generator standing in for java.util.Random(1).
fn uniform(seed: &mut u64) -> f64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    (*seed >> 11) as f64 / (1u64 << 53) as f64
}

#[test]
fn chooses_only_legal_moves_by_weight_or_best() {
    let b = book(&[("", "e2e4", 3), ("", "d2d4", 1), ("", "e2e5", 50)]);
    let fen = fen_after(&[]);
    let legal: HashSet<&str> = ["e2e4", "d2d4"].into_iter().collect();
    let mut seed = 1u64;
    let picks: Vec<String> = (0..400)
        .map(|_| {
            b.choose(&fen, BookSelection::WeightedRandom, uniform(&mut seed), |m| legal.contains(m))
                .unwrap()
        })
        .collect();
    assert!(picks.iter().all(|m| legal.contains(m.as_str())));
    let e4 = picks.iter().filter(|m| *m == "e2e4").count();
    assert!((240..=360).contains(&e4), "e2e4 picked {e4} of 400");
    assert_eq!(
        b.choose(&fen, BookSelection::Best, 0.0, |m| legal.contains(m)).as_deref(),
        Some("e2e4")
    );
    assert_eq!(b.choose(&fen, BookSelection::Best, 0.0, |_| false), None);
    // The random number maps onto the weights in order: 3 of 4 for e2e4, then d2d4.
    assert_eq!(
        b.choose(&fen, BookSelection::WeightedRandom, 0.0, |m| legal.contains(m)).as_deref(),
        Some("e2e4")
    );
    assert_eq!(
        b.choose(&fen, BookSelection::WeightedRandom, 0.74, |m| legal.contains(m))
            .as_deref(),
        Some("e2e4")
    );
    assert_eq!(
        b.choose(&fen, BookSelection::WeightedRandom, 0.75, |m| legal.contains(m))
            .as_deref(),
        Some("d2d4")
    );
    assert_eq!(
        b.choose(&fen, BookSelection::WeightedRandom, 0.9999999, |m| legal.contains(m))
            .as_deref(),
        Some("d2d4")
    );
    assert_eq!(b.choose("not a fen", BookSelection::Best, 0.0, |_| true), None);
}

#[test]
fn weights_beyond_int_range_do_not_overflow() {
    // 40,000 entries of weight 65,535 total about 2.6 billion, more than i32::MAX.
    let fen = fen_after(&[]);
    let one = entry(polyglot_key(&fen).unwrap(), raw("e2e4"), 0xFFFF);
    let data: Vec<u8> = one.iter().copied().cycle().take(one.len() * 40_000).collect();
    let b = PolyglotBook::from_bytes(&data).unwrap();
    let mut seed = 3u64;
    for _ in 0..20 {
        assert_eq!(
            b.choose(&fen, BookSelection::WeightedRandom, uniform(&mut seed), |_| true)
                .as_deref(),
            Some("e2e4")
        );
    }
}

#[test]
fn bundled_book_covers_main_lines_and_is_shared() {
    let b = PolyglotBook::bundled();
    assert!(std::ptr::eq(b, PolyglotBook::bundled()));
    assert_eq!(b.len(), 7354);
    assert_eq!(PolyglotBook::bundled_bytes().len(), 117_664);
    let top: HashSet<String> = moves_of(b, &fen_after(&[])).into_iter().take(2).collect();
    assert_eq!(top, ["e2e4", "d2d4"].iter().map(|s| s.to_string()).collect());
    for line in ["e2e4", "d2d4", "e2e4 c7c5", "e2e4 e7e5 g1f3 b8c6", "d2d4 g8f6 c2c4"] {
        let fen = fen_after(&split(line));
        let legal = legal_uci_moves(&fen);
        let moves = moves_of(b, &fen);
        assert!(!moves.is_empty() && moves.iter().all(|m| legal.contains(m)), "{line}");
    }
}

#[test]
fn every_bundled_entry_is_a_legal_move_reachable_from_the_start() {
    let b = PolyglotBook::bundled();
    let mut seen = HashSet::new();
    let mut queue = VecDeque::from([fen_after(&[])]);
    let mut reached = 0;
    while let Some(fen) = queue.pop_front() {
        if !seen.insert(polyglot_key(&fen).unwrap()) {
            continue;
        }
        let moves = moves_of(b, &fen);
        let legal = legal_uci_moves(&fen);
        for m in &moves {
            assert!(legal.contains(m), "{m} in {fen}");
            queue.push_back(get_fen(&play(&fen, &[m.as_str()])));
        }
        reached += moves.len();
    }
    assert_eq!(reached, b.len(), "entries reachable from the start");
}

#[test]
fn rejects_data_that_is_not_a_polyglot_book() {
    assert!(matches!(PolyglotBook::from_bytes(&[]), Err(BookError::BadSize(0))));
    assert!(matches!(PolyglotBook::from_bytes(&[0; 17]), Err(BookError::BadSize(17))));
    let sorted = book_bytes(&[("", "e2e4", 1), ("e2e4", "e7e5", 1)]);
    let reversed = [&sorted[16..32], &sorted[0..16]].concat();
    assert!(matches!(PolyglotBook::from_bytes(&reversed), Err(BookError::NotSorted(1))));
    assert_eq!(PolyglotBook::from_bytes(&sorted).unwrap().len(), 2);
    assert!(matches!(PolyglotBook::load("/nonexistent/rival-book.bin"), Err(BookError::Io(_))));
}

#[test]
fn keys_sort_unsigned_above_the_sign_bit() {
    // Keys at or above 2^63 must sort after smaller ones, as unsigned numbers.
    let low = entry(0x0000_0000_0000_0001, raw("e2e4"), 1);
    let high = entry(0x8000_0000_0000_0000, raw("e2e4"), 1);
    assert!(PolyglotBook::from_bytes(&[low.clone(), high.clone()].concat()).is_ok());
    assert!(matches!(
        PolyglotBook::from_bytes(&[high, low].concat()),
        Err(BookError::NotSorted(1))
    ));
}

#[test]
fn rejects_malformed_fens() {
    for bad in [
        "44/8/8/8/8/8/8/4K2k w - - 0 1",
        "8/8/8/8/8/8/8/8 w - - 0 1",
        "4k3/8/8/8/8/8/8/8 w - - 0 1",
        "4kk2/8/8/8/8/8/8/4K3 w - - 0 1",
        "",
        "8/8/8 w",
        "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR x KQkq - 0 1",
        "rnbqkbnr/pppppppp/9/8/8/8/PPPPPPPP/RNBQKBNR w",
    ] {
        assert!(matches!(polyglot_key(bad), Err(BookError::InvalidFen)), "{bad:?}");
    }
}

#[test]
fn the_book_is_skipped_in_chess960_and_below_the_minimum_level() {
    assert_eq!(DEFAULT_BOOK_MIN_ELO, 1400);
    assert!(book_allowed(false, None, DEFAULT_BOOK_MIN_ELO));
    assert!(book_allowed(false, Some(1400), DEFAULT_BOOK_MIN_ELO));
    assert!(book_allowed(false, Some(2800), DEFAULT_BOOK_MIN_ELO));
    assert!(!book_allowed(false, Some(1399), DEFAULT_BOOK_MIN_ELO));
    assert!(book_allowed(false, Some(400), 400));
    assert!(!book_allowed(true, None, DEFAULT_BOOK_MIN_ELO));
    assert!(!book_allowed(true, Some(2000), 400));
}
