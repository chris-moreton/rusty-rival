//! NET-2203: `bestmove (none)` only when the root has no legal move, and a
//! `searchmoves` list with no legal move is ignored rather than leaving the
//! engine without a move (it printed `bestmove h1h1` for both).
#![cfg(feature = "uci")]

use either::Right;
use rusty_rival::types::{default_search_state, default_uci_state};
use rusty_rival::uci::run_command_test;

fn bestmove(fen: &str, go: &str) -> String {
    let mut uci_state = default_uci_state();
    let mut search_state = default_search_state();
    search_state.show_info = false;
    run_command_test(&mut uci_state, &mut search_state, &format!("position fen {fen}"));
    match run_command_test(&mut uci_state, &mut search_state, go) {
        Right(Some(line)) => line,
        other => panic!("{go} in {fen}: {other:?}"),
    }
}

#[test]
fn checkmate_and_stalemate_answer_bestmove_none() {
    for fen in ["7k/6Q1/5K2/8/8/8/8/8 b - - 0 1", "7k/5Q2/6K1/8/8/8/8/8 b - - 0 1"] {
        for go in ["go depth 3", "go nodes 500", "go movetime 50"] {
            assert_eq!(bestmove(fen, go), "bestmove (none)", "{go} in {fen}");
        }
    }
}

#[test]
fn a_position_with_a_legal_move_never_answers_none() {
    // One legal move, from check; a lone king with few moves; two busy
    // positions. Including searches cut off before depth 1 completes, the
    // likeliest way to break "move 0 only without a legal move" (review of #135).
    for fen in [
        "7k/8/5K2/8/8/8/8/6Q1 b - - 0 1",
        "k7/8/8/8/8/8/8/7K w - - 0 1",
        "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
        "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
    ] {
        for go in ["go depth 3", "go nodes 1", "go nodes 2", "go movetime 1"] {
            let line = bestmove(fen, go);
            assert!(
                line.starts_with("bestmove ") && !line.contains("(none)") && !line.contains("h1h1"),
                "{fen} {go}: {line}"
            );
        }
    }
}

#[test]
fn searchmoves_with_no_legal_move_searches_every_move() {
    let start = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";
    let line = bestmove(start, "go depth 2 searchmoves a1a8 e2e5");
    let mv = line.split_whitespace().nth(1).unwrap();
    assert!(!["(none)", "h1h1", "a1a8", "e2e5"].contains(&mv), "{line}");
}

#[test]
fn illegal_entries_are_dropped_and_legal_ones_kept() {
    let start = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";
    for _ in 0..3 {
        let line = bestmove(start, "go depth 3 searchmoves a1a8 h2h3 e2e5");
        assert_eq!(line.split_whitespace().nth(1), Some("h2h3"), "{line}");
    }
}
