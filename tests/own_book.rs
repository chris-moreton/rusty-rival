//! NET-2201 part 2: the UCI options OwnBook (default false), BookFile and
//! UCI_AnalyseMode, with the Java engine's skip rules. A book reply searches
//! no nodes, which is how these tests tell it from a search.
#![cfg(feature = "uci")]

use either::{Left, Right};
use rusty_rival::book::PolyglotBook;
use rusty_rival::move_constants::START_POS;
use rusty_rival::types::{default_search_state, default_uci_state, SearchState, UciState};
use rusty_rival::uci::run_command_test;
use std::collections::HashSet;

fn engine(options: &[&str]) -> (UciState, SearchState) {
    let mut uci = default_uci_state();
    let mut search = default_search_state();
    search.show_info = false;
    for option in options {
        assert_eq!(
            run_command_test(&mut uci, &mut search, &format!("setoption name {option}")),
            Right(None),
            "{option}"
        );
    }
    (uci, search)
}

/// The move played and whether it came from the book (no nodes searched).
fn go(uci: &mut UciState, search: &mut SearchState, position: &str, go: &str) -> (String, bool) {
    assert_eq!(run_command_test(uci, search, position), Right(None));
    match run_command_test(uci, search, go) {
        Right(Some(line)) => (line.split_whitespace().nth(1).unwrap().to_string(), search.nodes == 0),
        other => panic!("{go}: {other:?}"),
    }
}

fn start_book_moves() -> HashSet<String> {
    PolyglotBook::bundled()
        .moves_for(START_POS)
        .unwrap()
        .into_iter()
        .map(|e| e.uci_move)
        .collect()
}

#[test]
fn the_options_are_advertised_and_own_book_is_off_by_default() {
    let (mut uci, mut search) = engine(&[]);
    let Right(Some(text)) = run_command_test(&mut uci, &mut search, "uci") else {
        panic!()
    };
    assert!(text.contains("option name OwnBook type check default false"));
    assert!(text.contains("option name BookFile type string default <empty>"));
    assert!(text.contains("option name UCI_AnalyseMode type check default false"));
    // Off: every move is searched, as before (Lichess is unchanged).
    for _ in 0..3 {
        assert!(!go(&mut uci, &mut search, "position startpos", "go depth 3").1);
    }
}

#[test]
fn own_book_plays_weighted_legal_book_moves() {
    let (mut uci, mut search) = engine(&["OwnBook value true"]);
    let book = start_book_moves();
    let mut seen = HashSet::new();
    for _ in 0..40 {
        let (mv, from_book) = go(&mut uci, &mut search, "position startpos", "go depth 6");
        assert!(from_book && book.contains(&mv), "{mv}");
        seen.insert(mv);
    }
    assert!(seen.len() > 1, "weighted random, not always the same move: {seen:?}");
    // A clocked go uses the book too (as a Lichess game would with the option on).
    let (mv, from_book) = go(
        &mut uci,
        &mut search,
        "position startpos moves e2e4 c7c5",
        "go wtime 60000 btime 60000",
    );
    assert!(from_book, "{mv}");
}

#[test]
fn the_book_is_skipped_where_the_java_engine_skips_it() {
    let cases: [(&[&str], &str, &str); 7] = [
        (&["UCI_AnalyseMode value true"], "position startpos", "go depth 3"),
        (&["MultiPV value 2"], "position startpos", "go depth 3"),
        (&["UCI_Chess960 value true"], "position startpos", "go depth 3"),
        (&[], "position startpos", "go depth 3 searchmoves h2h3"),
        (&[], "position startpos", "go mate 2"),
        // `go infinite` is covered by the protocol suite: the sync test path
        // ignores its depth and would search for a day.
        (&[], "position startpos", "go ponder depth 2"),
        // Out of book: searched.
        (&[], "position fen 8/8/8/4k3/8/8/8/4K2R w K - 0 1", "go depth 3"),
    ];
    for (options, position, command) in cases {
        let mut all = vec!["OwnBook value true"];
        all.extend_from_slice(options);
        let (mut uci, mut search) = engine(&all);
        let (mv, from_book) = go(&mut uci, &mut search, position, command);
        assert!(!from_book, "{options:?} {position} {command}: book move {mv}");
    }
}

#[test]
fn book_file_replaces_the_bundled_book_and_bad_files_are_refused() {
    // A one-entry book: from the start, always a2a3.
    let key = rusty_rival::book::polyglot_key(START_POS).unwrap();
    let a2a3: u16 = (8 << 6) | 16;
    let mut bytes = key.to_be_bytes().to_vec();
    bytes.extend_from_slice(&a2a3.to_be_bytes());
    bytes.extend_from_slice(&1u16.to_be_bytes());
    bytes.extend_from_slice(&0u32.to_be_bytes());
    let dir = std::env::temp_dir().join(format!("own-book-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("one move.bin");
    std::fs::write(&path, &bytes).unwrap();

    let (mut uci, mut search) = engine(&["OwnBook value true"]);
    let set = format!("setoption name BookFile value {}", path.display());
    assert_eq!(run_command_test(&mut uci, &mut search, &set), Right(None));
    assert_eq!(
        go(&mut uci, &mut search, "position startpos", "go depth 3"),
        ("a2a3".to_string(), true)
    );

    // A missing file or one that is not a book is refused; the loaded book stays.
    let reply = run_command_test(&mut uci, &mut search, "setoption name BookFile value /nonexistent/book.bin");
    assert!(
        matches!(reply, Left(ref e) if e.starts_with("Failed to load opening book")),
        "{reply:?}"
    );
    std::fs::write(&path, [0u8; 17]).unwrap();
    assert!(matches!(run_command_test(&mut uci, &mut search, &set), Left(_)));
    assert_eq!(go(&mut uci, &mut search, "position startpos", "go depth 3").0, "a2a3");

    // <empty> goes back to the bundled book.
    assert_eq!(
        run_command_test(&mut uci, &mut search, "setoption name BookFile value <empty>"),
        Right(None)
    );
    let (mv, from_book) = go(&mut uci, &mut search, "position startpos", "go depth 3");
    assert!(from_book && start_book_moves().contains(&mv), "{mv}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn no_book_move_is_ever_played_unless_own_book_is_true() {
    // Positions the bundled book covers, so a book could answer in each.
    let positions = [
        ("position startpos", START_POS.to_string()),
        (
            "position startpos moves e2e4",
            "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq e3 0 1".to_string(),
        ),
        (
            "position startpos moves d2d4 g8f6 c2c4",
            "rnbqkb1r/pppppppp/5n2/8/2PP4/8/PP2PPPP/RNBQKBNR b KQkq c3 0 2".to_string(),
        ),
        (
            "position startpos moves e2e4 e7e5 g1f3 b8c6",
            "r1bqkbnr/pppp1ppp/2n5/4p3/4P3/5N2/PPPP1PPP/RNBQKB1R w KQkq - 2 3".to_string(),
        ),
    ];
    for (_, fen) in &positions {
        assert!(
            !PolyglotBook::bundled().moves_for(fen).unwrap().is_empty(),
            "{fen} is not in the book"
        );
    }
    let gos = [
        "go depth 3",
        "go nodes 2000",
        "go movetime 30",
        "go wtime 60000 btime 60000 winc 100 binc 100",
    ];
    // Default (never set), explicitly false, and switched on then off again.
    let setups: [&[&str]; 3] = [&[], &["OwnBook value false"], &["OwnBook value true", "OwnBook value false"]];
    for options in setups {
        let (mut uci, mut search) = engine(options);
        for (position, _) in &positions {
            for command in gos {
                let (mv, from_book) = go(&mut uci, &mut search, position, command);
                assert!(!from_book, "{options:?} {position} {command}: book reply {mv}");
            }
        }
    }
}
