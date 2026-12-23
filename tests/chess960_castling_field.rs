//! NET-2203 audit gap 14: the castling field of `position fen`.
//!
//! The Java engine rejects a Chess960 FEN whose castling right names a missing
//! rook. Rusty Rival deliberately accepts it and grants no right for that
//! letter (NET-369), because a FEN the engine rejects in a live game is a lost
//! game. These tests pin the agreed behaviour (claude_rival_coder): reject
//! only fields that cannot be castling rights at all, report the error and
//! stay alive with the previous position; accept everything Lichess sends.
//!
//! Also deliberate: a field naming two rooks on the same side of one king
//! (`rrk5/... b Gqb`, `4rkrr/... b hg`) is accepted and the later letter's
//! rook is used. python-chess keeps the other and the Java engine rejects the
//! field; nobody sends this, no illegal move results, and rejecting it would
//! risk losing a live game on a FEN (review of #139).
#![cfg(feature = "uci")]

use either::{Left, Right};
use rusty_rival::fen::{get_position, uci_move_from_move};
use rusty_rival::make_move::make_move;
use rusty_rival::moves::{generate_moves, is_check};
use rusty_rival::types::{default_search_state, default_uci_state, Position, SearchState, UciState};
use rusty_rival::uci::run_command_test;

fn legal(position: &Position, chess960: bool) -> Vec<String> {
    let mut moves: Vec<String> = generate_moves(position)
        .into_iter()
        .filter(|&m| {
            let mut after = *position;
            make_move(position, m, &mut after);
            !is_check(&after, position.mover)
        })
        .map(|m| uci_move_from_move(m, &position.castle_rook_squares(), chess960))
        .collect();
    moves.sort();
    moves
}

fn engine() -> (UciState, SearchState) {
    let mut uci_state = default_uci_state();
    let mut search_state = default_search_state();
    search_state.show_info = false;
    assert_eq!(
        run_command_test(&mut uci_state, &mut search_state, "setoption name UCI_Chess960 value true"),
        Right(None)
    );
    (uci_state, search_state)
}

#[test]
fn a_field_that_cannot_be_castling_rights_is_rejected_and_the_engine_keeps_its_position() {
    let (mut uci, mut search) = engine();
    let good = "4k3/8/8/8/8/8/8/5K1R w H - 0 1";
    assert_eq!(
        run_command_test(&mut uci, &mut search, &format!("position fen {good}")),
        Right(None)
    );
    let kept = uci.fen.clone();
    for field in ["xyz", "KQkqA", "-K", "K-", "KQkq1", "Kz", "0"] {
        let reply = run_command_test(&mut uci, &mut search, &format!("position fen 4k3/8/8/8/8/8/8/5K1R w {field} - 0 1"));
        assert!(matches!(reply, Left(ref e) if e.starts_with("Invalid FEN")), "{field}: {reply:?}");
        assert_eq!(uci.fen, kept, "{field} replaced the position");
    }
    // Still alive and searching the kept position.
    match run_command_test(&mut uci, &mut search, "go depth 2") {
        Right(Some(line)) => assert!(line.starts_with("bestmove ") && !line.contains("(none)"), "{line}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_file_letter_with_no_rook_behind_it_grants_no_castle() {
    // `A` names an a-file rook that is not there: accepted, no right. `H` names
    // the h1 rook: the king may castle by taking it.
    let (mut uci, mut search) = engine();
    for (field, castles) in [("A", false), ("H", true), ("HA", true), ("-", false)] {
        let fen = format!("4k3/8/8/8/8/8/8/5K1R w {field} - 0 1");
        assert_eq!(
            run_command_test(&mut uci, &mut search, &format!("position fen {fen}")),
            Right(None),
            "{field}"
        );
        let moves = legal(&get_position(&fen), true);
        assert_eq!(moves.contains(&"f1h1".to_string()), castles, "{field}: {moves:?}");
    }
}

#[test]
fn everything_lichess_sends_is_accepted() {
    let (mut uci, mut search) = engine();
    // Chess960 starts as lichess-bot / python-chess send them: Shredder letters,
    // either case mix, and X-FEN KQkq with the outermost-rook rule.
    for fen in [
        "bqnb1rkr/pp3ppp/3ppn2/2p5/5P2/P2P4/NPP1P1PP/BQ1BNRKR w HFhf - 2 9",
        "2nnrbkr/p1qppppp/8/1ppb4/6PP/3PP3/PPP2P2/BQNNRBKR w HEhe - 1 9",
        "b1q1rrkb/pppppppp/3nn3/8/P7/1PPP4/4PPPP/BQNNRKRB w GE - 1 9",
        "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w HAha - 0 1",
        "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
        "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w Kq - 0 1",
        "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w Hq - 0 1",
        "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w Ka - 0 1",
        "nrkbqrbn/pppppppp/8/8/8/8/PPPPPPPP/NRKBQRBN w KQkq - 0 1",
        "nrkbqrbn/pppppppp/8/8/8/8/PPPPPPPP/NRKBQRBN w FBfb - 0 1",
        "nrkbqrbn/pppppppp/8/8/8/8/PPPPPPPP/NRKBQRBN w - - 0 1",
    ] {
        assert_eq!(
            run_command_test(&mut uci, &mut search, &format!("position fen {fen}")),
            Right(None),
            "{fen}"
        );
    }
    // X-FEN KQkq and Shredder FBfb name the same rooks in this start.
    let xfen = get_position("nrkbqrbn/pppppppp/8/8/8/8/PPPPPPPP/NRKBQRBN w KQkq - 0 1");
    let shredder = get_position("nrkbqrbn/pppppppp/8/8/8/8/PPPPPPPP/NRKBQRBN w FBfb - 0 1");
    assert_eq!(xfen.castle_flags, shredder.castle_flags);
    assert_eq!(xfen.castle_rook_squares(), shredder.castle_rook_squares());
}
