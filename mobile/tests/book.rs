//! The opening book through the app API: a port of rivalchess-uci's
//! `RivalEngineBookTest`, plus the bundled book.

use std::sync::Arc;

use rusty_rival::book::polyglot_key;
use rusty_rival_mobile::{BookSelection, EngineError, PolyglotBook, RivalEngine, Status, DEFAULT_OPENING_BOOK_MIN_ELO};

const START: &str = RivalEngine::START_FEN;

/// Raw Polyglot move: castling as king-takes-rook, as Polyglot books store it.
fn raw(uci: &str) -> u16 {
    let m = uci.as_bytes();
    let sq = |i: usize| u16::from(m[i] - b'a') + 8 * u16::from(m[i + 1] - b'1');
    let promotion = if m.len() > 4 {
        b"nbrq".iter().position(|&p| p == m[4]).unwrap() as u16 + 1
    } else {
        0
    };
    (promotion << 12) | (sq(0) << 6) | sq(2)
}

/// A book from lines of (moves played from the start, book move, weight).
fn book(lines: &[(&str, &str, u16)]) -> Arc<PolyglotBook> {
    let probe = RivalEngine::new().unwrap();
    let mut entries: Vec<(u64, u16, u16)> = lines
        .iter()
        .map(|(moves, book_move, weight)| {
            let played: Vec<&str> = moves.split_whitespace().collect();
            let fen = probe.inspect_position(START, &played, false).unwrap().fen;
            (polyglot_key(&fen).unwrap(), raw(book_move), *weight)
        })
        .collect();
    entries.sort_by_key(|e| e.0);
    let bytes: Vec<u8> = entries
        .iter()
        .flat_map(|&(k, m, w)| {
            let mut out = k.to_be_bytes().to_vec();
            out.extend_from_slice(&m.to_be_bytes());
            out.extend_from_slice(&w.to_be_bytes());
            out.extend_from_slice(&0u32.to_be_bytes());
            out
        })
        .collect();
    Arc::new(PolyglotBook::from_bytes(&bytes).unwrap())
}

fn openings() -> Arc<PolyglotBook> {
    book(&[("", "d2d4", 5), ("d2d4", "g8f6", 7), ("d2d4 g8f6", "c2c4", 1), ("e2e4", "e7e6", 9)])
}

fn play(engine: &RivalEngine, moves: &[&str], chess960: bool) -> rusty_rival_mobile::SearchResult {
    engine.start_search(START, moves, chess960, 100).unwrap().wait().unwrap()
}

fn assert_book(expected: &str, r: &rusty_rival_mobile::SearchResult) {
    assert!(r.is_book_move, "expected a book move, got {:?}", r.uci_move);
    assert_eq!(r.uci_move.as_deref(), Some(expected));
}

#[test]
fn no_book_until_one_is_set() {
    let e = RivalEngine::new().unwrap();
    assert!(!e.is_opening_book_active());
    assert!(!play(&e, &[], false).is_book_move);
}

#[test]
fn plays_book_moves_instantly_then_searches_when_out_of_book() {
    let e = RivalEngine::new().unwrap();
    e.set_opening_book(Some(openings())).unwrap();
    assert!(e.is_opening_book_active());
    for (moves, expected) in [
        (&[][..], "d2d4"),
        (&["d2d4"][..], "g8f6"),
        (&["d2d4", "g8f6"][..], "c2c4"),
        (&["e2e4"][..], "e7e6"),
    ] {
        let r = play(&e, moves, false);
        assert_eq!(r.status, Status::Move);
        assert_book(expected, &r);
        assert_eq!((r.nodes, r.depth, r.elapsed_ms), (0, 0, 0));
        assert_eq!(r.score, None);
    }
    let out = play(&e, &["c2c4"], false);
    assert!(!out.is_book_move);
    assert!(out.nodes > 0);
}

#[test]
fn can_be_switched_off_and_on_and_removed() {
    let e = RivalEngine::new().unwrap();
    e.set_opening_book(Some(openings())).unwrap();
    e.set_opening_book_enabled(false).unwrap();
    assert!(!e.is_opening_book_active());
    assert!(!play(&e, &[], false).is_book_move);
    e.set_opening_book_enabled(true).unwrap();
    assert!(play(&e, &[], false).is_book_move);
    e.set_opening_book(None).unwrap();
    assert!(!play(&e, &[], false).is_book_move);
}

#[test]
fn skipped_below_the_minimum_elo_unless_the_threshold_is_lowered() {
    let e = RivalEngine::new().unwrap();
    e.set_opening_book(Some(openings())).unwrap();
    e.set_strength_elo(DEFAULT_OPENING_BOOK_MIN_ELO - 1).unwrap();
    assert!(!play(&e, &[], false).is_book_move);
    e.set_strength_elo(DEFAULT_OPENING_BOOK_MIN_ELO).unwrap();
    assert_book("d2d4", &play(&e, &[], false));
    e.set_strength_elo(400).unwrap();
    assert!(!play(&e, &[], false).is_book_move);
    e.set_opening_book_min_elo(400).unwrap();
    assert_book("d2d4", &play(&e, &[], false));
    e.clear_strength_limit().unwrap();
    e.set_opening_book_min_elo(2800).unwrap();
    assert!(play(&e, &[], false).is_book_move);
    assert!(matches!(e.set_opening_book_min_elo(399), Err(EngineError::InvalidArgument(_))));
    assert!(matches!(e.set_opening_book_min_elo(2801), Err(EngineError::InvalidArgument(_))));
}

#[test]
fn ignored_in_chess960_and_for_illegal_book_moves() {
    let e = RivalEngine::new().unwrap();
    e.set_opening_book(Some(openings())).unwrap();
    assert!(!play(&e, &[], true).is_book_move);
    e.set_opening_book(Some(book(&[("", "e2e5", 9)]))).unwrap();
    let r = play(&e, &[], false);
    assert!(!r.is_book_move);
    assert!(e
        .inspect_position(START, &[], false)
        .unwrap()
        .legal_moves
        .contains(r.uci_move.as_ref().unwrap()));
}

#[test]
fn best_selection_always_picks_the_heaviest_move() {
    let e = RivalEngine::new().unwrap();
    e.set_opening_book(Some(book(&[("", "e2e4", 1), ("", "c2c4", 40), ("", "g1f3", 2)])))
        .unwrap();
    e.set_opening_book_selection(BookSelection::Best).unwrap();
    for _ in 0..20 {
        assert_eq!(play(&e, &[], false).uci_move.as_deref(), Some("c2c4"));
    }
}

#[test]
fn weighted_selection_follows_the_weights() {
    let e = RivalEngine::new().unwrap();
    e.set_opening_book(Some(book(&[("", "e2e4", 1), ("", "c2c4", 40), ("", "g1f3", 2)])))
        .unwrap();
    let mut c4 = 0;
    let mut seen = std::collections::HashSet::new();
    for _ in 0..200 {
        let m = play(&e, &[], false).uci_move.unwrap();
        if m == "c2c4" {
            c4 += 1;
        }
        seen.insert(m);
    }
    // 40 of 43: about 186 of 200.
    assert!((160..=199).contains(&c4), "c2c4 {} times", c4);
    assert!(seen.len() >= 2, "{:?}", seen);
}

/// Either outcome is right here, as in Java's test: the stop may land before
/// or after the book move is published. `app::tests::a_stop_before_publication_beats_a_book_move`
/// pins the stop-first case with a delayed worker.
#[test]
fn a_stopped_book_request_reports_stopped() {
    let e = RivalEngine::new().unwrap();
    e.set_opening_book(Some(openings())).unwrap();
    let request = e.start_search(START, &[], false, 100).unwrap();
    request.stop();
    let r = request.wait().unwrap();
    assert!(r.status == Status::Stopped || r.is_book_move);
    assert_eq!(play(&e, &[], false).status, Status::Move);
}

#[test]
fn settings_cannot_change_during_a_search() {
    let e = RivalEngine::new().unwrap();
    let busy = e.start_search(START, &["c2c4"], false, 30_000).unwrap();
    assert!(matches!(e.set_opening_book(Some(openings())), Err(EngineError::Busy(_))));
    assert!(matches!(e.set_opening_book_enabled(false), Err(EngineError::Busy(_))));
    assert!(matches!(e.set_opening_book_min_elo(1000), Err(EngineError::Busy(_))));
    assert!(matches!(
        e.set_opening_book_selection(BookSelection::Best),
        Err(EngineError::Busy(_))
    ));
    busy.stop();
    busy.wait().unwrap();
}

#[test]
fn the_bundled_book_opens_the_game_and_is_shared() {
    let e = RivalEngine::new().unwrap();
    let bundled = RivalEngine::bundled_book();
    assert!(Arc::ptr_eq(&bundled, &RivalEngine::bundled_book()));
    e.set_opening_book(Some(bundled)).unwrap();
    let legal = e.inspect_position(START, &[], false).unwrap().legal_moves;
    let r = play(&e, &[], false);
    assert!(r.is_book_move);
    assert!(legal.contains(r.uci_move.as_ref().unwrap()));
    // After 1.e4 c5 (Sicilian) the book still has a reply.
    assert!(play(&e, &["e2e4", "c7c5"], false).is_book_move);
}
