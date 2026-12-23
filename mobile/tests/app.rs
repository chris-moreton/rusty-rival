//! The app API against the Java facade's behaviour: a port of rivalchess-uci's
//! `RivalEngineTest` (the strength levels are NET-2200's, with their own node budgets),
//! plus the callback form, busy errors and dropping a searching engine.

use rusty_rival_mobile::{EngineError, GameState, RivalEngine, Status};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const START: &str = RivalEngine::START_FEN;

fn engine() -> RivalEngine {
    RivalEngine::new().unwrap()
}

#[test]
fn a_timed_full_strength_search_goes_deep() {
    let e = engine();
    e.set_strength_elo(1200).unwrap();
    assert_eq!(e.strength_elo(), Some(1200));
    e.clear_strength_limit().unwrap();
    let timed = e.start_search(START, &[], false, 800).unwrap().wait().unwrap();
    assert_eq!(timed.status, Status::Move);
    assert!(timed.depth > 1 && timed.nodes > 256, "depth={}, nodes={}", timed.depth, timed.nodes);
    assert!(timed.score.as_deref().is_some_and(|s| s.starts_with("cp ")), "{:?}", timed.score);
    assert!(!timed.is_book_move);
    assert!(e
        .inspect_position(START, &[], false)
        .unwrap()
        .legal_moves
        .contains(timed.uci_move.as_ref().unwrap()));
}

#[test]
fn the_shortest_move_times_still_search() {
    let e = engine();
    e.start_search(START, &["a2a3"], false, 250).unwrap().wait().unwrap();
    for millis in [25, 50, 60] {
        let r = e.start_search(START, &["a2a3"], false, millis).unwrap().wait().unwrap();
        assert_eq!(r.status, Status::Move);
        assert!(r.depth > 1 && r.nodes > 100, "{} ms: depth={}, nodes={}", millis, r.depth, r.nodes);
        // The margin: 25 ms searches about 13 ms.
        assert!(r.elapsed_ms < millis, "{} ms searched {} ms", millis, r.elapsed_ms);
    }
}

#[test]
fn stop_is_bound_to_one_request_and_does_not_leak_into_the_next() {
    let e = engine();
    for _ in 0..8 {
        let old = e.start_search(START, &[], false, 30_000).unwrap();
        assert!(matches!(e.start_search(START, &[], false, 250), Err(EngineError::Busy(_))));
        assert!(matches!(e.new_game(), Err(EngineError::Busy(_))));
        assert!(matches!(e.set_strength_elo(1500), Err(EngineError::Busy(_))));
        assert!(matches!(e.clear_strength_limit(), Err(EngineError::Busy(_))));
        assert!(matches!(e.inspect_position(START, &[], false), Err(EngineError::Busy(_))));
        old.stop();
        let stopped = old.wait().unwrap();
        assert_eq!(stopped.status, Status::Stopped);
        assert_eq!(stopped.uci_move, None);
        assert!(old.is_done());
        let next = e.start_search(START, &["e2e4"], false, 60).unwrap();
        old.stop();
        let result = next.wait().unwrap();
        assert_eq!(result.status, Status::Move);
        assert!(e
            .inspect_position(START, &["e2e4"], false)
            .unwrap()
            .legal_moves
            .contains(result.uci_move.as_ref().unwrap()));
    }
}

#[test]
fn an_immediate_stop_is_not_lost() {
    let e = engine();
    for _ in 0..50 {
        let r = e.start_search(START, &[], false, 30_000).unwrap();
        r.stop();
        let started = Instant::now();
        assert_eq!(r.wait().unwrap().status, Status::Stopped);
        assert!(started.elapsed() < Duration::from_secs(2));
    }
}

#[test]
fn accepts_history_for_repetition_and_rejects_an_illegal_ply() {
    let e = engine();
    let cycle = ["g1f3", "g8f6", "f3g1", "f6g8"];
    let twice: Vec<&str> = cycle.iter().chain(cycle.iter()).copied().collect();
    let state = e.inspect_position(START, &twice, false).unwrap();
    assert_eq!(state.state, GameState::Threefold);
    assert!(state.fen.ends_with(" 8 5"), "{}", state.fen);
    assert_eq!(e.inspect_position(&state.fen, &[], false).unwrap().state, GameState::Playing);
    let mut illegal: Vec<&str> = cycle.to_vec();
    illegal.push("a1a8");
    assert!(matches!(e.start_search(START, &illegal, false, 100), Err(EngineError::IllegalMove(m)) if m == "Illegal move at ply 5: a1a8"));
    assert!(matches!(e.inspect_position("bad fen", &[], false), Err(EngineError::InvalidFen(_))));
    assert!(matches!(e.set_strength_elo(2801), Err(EngineError::InvalidArgument(_))));
    assert!(matches!(e.set_strength_elo(399), Err(EngineError::InvalidArgument(_))));
    for millis in [0, 24, 3_600_001] {
        assert!(matches!(
            e.start_search(START, &[], false, millis),
            Err(EngineError::InvalidArgument(_))
        ));
    }
    assert!(
        matches!(e.start_search(START, &["e2e4x"], false, 100), Err(EngineError::IllegalMove(m)) if m == "Invalid move at ply 1: e2e4x")
    );
    assert_eq!(e.inspect_position(START, &[], false).unwrap().legal_moves.len(), 20);
    // The engine is still usable after every rejection.
    assert_eq!(e.start_search(START, &[], false, 50).unwrap().wait().unwrap().status, Status::Move);
}

#[test]
fn terminal_positions_and_claimable_draws() {
    let e = engine();
    for (fen, state) in [
        ("7k/6Q1/5K2/8/8/8/8/8 b - - 0 1", GameState::Checkmate),
        ("7k/5Q2/6K1/8/8/8/8/8 b - - 0 1", GameState::Stalemate),
    ] {
        assert_eq!(e.inspect_position(fen, &[], false).unwrap().state, state);
        let result = e.start_search(fen, &[], false, 100).unwrap().wait().unwrap();
        assert_eq!(result.status, Status::NoLegalMove);
        assert_eq!(result.uci_move, None);
    }
    assert_eq!(
        e.inspect_position("6k1/8/8/8/8/8/8/4K3 w - - 0 9", &[], false).unwrap().state,
        GameState::InsufficientMaterial
    );
    let late = e.inspect_position("6k1/8/8/8/8/8/8/4K2R b - - 99 42", &["g8f7"], false).unwrap();
    assert_eq!(late.state, GameState::FiftyMove);
    assert!(late.fen.ends_with(" 100 43"), "{}", late.fen);
    assert_eq!(
        e.inspect_position("4k3/4Q3/4K3/8/8/8/8/8 b - - 0 1", &[], false).unwrap().state,
        GameState::Checkmate
    );
    assert_eq!(
        e.inspect_position("R3k3/8/8/4K3/8/8/8/8 b - - 0 1", &[], false).unwrap().state,
        GameState::Check
    );
}

#[test]
fn insufficient_material_follows_the_java_rule() {
    let e = engine();
    let state = |fen: &str| e.inspect_position(fen, &[], false).unwrap().state;
    // One minor piece, or bishops all on one colour: insufficient.
    assert_eq!(state("6k1/8/8/8/8/8/8/1N2K3 w - - 0 1"), GameState::InsufficientMaterial);
    assert_eq!(state("6k1/8/8/8/8/8/8/2B1K3 w - - 0 1"), GameState::InsufficientMaterial);
    assert_eq!(state("6k1/8/8/8/8/8/8/2B1K1b1 w - - 0 1"), GameState::InsufficientMaterial);
    // Bishops on both colours, two knights, knight and bishop, a pawn: not.
    assert_eq!(state("6k1/8/8/8/8/8/8/2BBK3 w - - 0 1"), GameState::Playing);
    assert_eq!(state("6k1/8/8/8/8/8/8/1NN1K3 w - - 0 1"), GameState::Playing);
    assert_eq!(state("6k1/8/8/8/8/8/8/1NB1K3 w - - 0 1"), GameState::Playing);
    assert_eq!(state("6k1/8/8/8/8/8/P7/4K3 w - - 0 1"), GameState::Playing);
}

#[test]
fn same_board_supports_both_castling_spellings_and_promotion_choices() {
    let e = engine();
    let frc = "4k3/8/8/8/8/8/8/5K1R w H - 0 1";
    let moves = e.inspect_position(frc, &[], true).unwrap().legal_moves;
    assert!(
        moves.contains(&"f1g1".to_string()) && moves.contains(&"f1h1".to_string()),
        "{:?}",
        moves
    );
    let after = e.inspect_position(frc, &["f1h1"], true).unwrap();
    assert_eq!(after.fen, "4k3/8/8/8/8/8/8/5RK1 b - - 1 1");
    let reply = e.start_search(frc, &["f1h1"], true, 100).unwrap().wait().unwrap();
    assert!(after.legal_moves.contains(reply.uci_move.as_ref().unwrap()));
    let ortho = "4k3/8/8/8/8/8/8/4K2R w K - 0 1";
    assert!(e
        .inspect_position(ortho, &[], false)
        .unwrap()
        .legal_moves
        .contains(&"e1g1".to_string()));
    let promoted = e.inspect_position("7k/P7/8/8/8/8/8/4K3 w - - 0 1", &[], false).unwrap();
    let mut promotions: Vec<&String> = promoted.legal_moves.iter().filter(|m| m.starts_with("a7a8")).collect();
    promotions.sort();
    assert_eq!(promotions, ["a7a8b", "a7a8n", "a7a8q", "a7a8r"]);
}

#[test]
fn the_callback_gets_the_result_on_the_worker_thread() {
    let e = engine();
    let (tx, rx) = mpsc::channel();
    let caller = std::thread::current().id();
    let request = e
        .start_search_with_callback(START, &["e2e4", "e7e5"], false, 100, move |result| {
            tx.send((result, std::thread::current().id())).unwrap();
        })
        .unwrap();
    let (result, thread) = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_ne!(thread, caller);
    let result = result.unwrap();
    assert_eq!(result.status, Status::Move);
    assert_eq!(request.wait().unwrap(), result);
    // The engine is idle again by the time the callback runs.
    assert!(e.new_game().is_ok());
}

#[test]
fn a_stop_after_completion_changes_nothing() {
    let e = engine();
    let r = e.start_search(START, &[], false, 50).unwrap();
    let first = r.wait().unwrap();
    r.stop();
    assert_eq!(r.wait().unwrap(), first);
    assert_eq!(first.status, Status::Move);
}

#[test]
fn new_game_keeps_the_level() {
    let e = engine();
    e.set_strength_elo(1600).unwrap();
    e.new_game().unwrap();
    assert_eq!(e.strength_elo(), Some(1600));
}

#[test]
fn dropping_a_searching_engine_stops_its_search() {
    let e = engine();
    let r = e.start_search(START, &[], false, 3_600_000).unwrap();
    drop(e);
    let started = Instant::now();
    assert_eq!(r.wait().unwrap().status, Status::Move);
    assert!(started.elapsed() < Duration::from_secs(2));
}

#[test]
fn the_engine_and_its_requests_cross_threads() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<RivalEngine>();
    assert_send_sync::<rusty_rival_mobile::Request>();
}
