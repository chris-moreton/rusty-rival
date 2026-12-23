//! The engine as a library: instances own their state, searches stop from
//! another thread and report how they ended, failures are errors.

use rusty_rival_mobile::{Engine, EngineConfig, EngineError, Finish, SearchLimits};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

const START: &str = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";
const KIWIPETE: &str = "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1";
const ENDGAME: &str = "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1";

fn depth(d: u8) -> SearchLimits {
    SearchLimits {
        depth: Some(d),
        ..SearchLimits::default()
    }
}

fn engine() -> Engine {
    Engine::new(EngineConfig::default()).unwrap()
}

#[test]
fn engine_is_send() {
    fn assert_send<T: Send>() {}
    assert_send::<Engine>();
    assert_send::<rusty_rival_mobile::StopHandle>();
}

#[test]
fn depth_search_completes_with_a_legal_move() {
    let mut e = engine();
    let out = e.search(START, &[], false, &depth(8)).unwrap();
    assert_eq!(out.finish, Finish::Completed);
    assert_eq!(out.depth, 8);
    assert!(out.nodes > 0);
    let mv = out.best_move.unwrap();
    assert_eq!(mv.len(), 4, "{}", mv);
}

#[test]
fn a_fresh_engine_is_deterministic_and_instances_do_not_interfere() {
    // Each position searched alone by a fresh engine...
    let alone: Vec<_> = [START, KIWIPETE, ENDGAME]
        .iter()
        .map(|fen| engine().search(fen, &[], false, &depth(9)).unwrap())
        .collect();

    // ...gives the same move, score and node count when three engines search
    // at the same time in one process, twice over.
    for _ in 0..2 {
        let handles: Vec<_> = [START, KIWIPETE, ENDGAME]
            .iter()
            .map(|fen| {
                let fen = fen.to_string();
                thread::spawn(move || engine().search(&fen, &[], false, &depth(9)).unwrap())
            })
            .collect();
        for (h, expected) in handles.into_iter().zip(alone.iter()) {
            let out = h.join().unwrap();
            assert_eq!(
                (&out.best_move, out.score, out.nodes, out.depth),
                (&expected.best_move, expected.score, expected.nodes, expected.depth)
            );
        }
    }
}

#[test]
fn new_game_forgets_what_was_learned() {
    let mut e = engine();
    let first = e.search(KIWIPETE, &[], false, &depth(8)).unwrap();
    // A second search reuses the transposition table: fewer nodes.
    let warm = e.search(KIWIPETE, &[], false, &depth(8)).unwrap();
    assert!(warm.nodes < first.nodes, "{} vs {}", warm.nodes, first.nodes);
    e.new_game().unwrap();
    let cold = e.search(KIWIPETE, &[], false, &depth(8)).unwrap();
    assert_eq!((cold.nodes, cold.best_move), (first.nodes, first.best_move));
}

#[test]
fn engines_can_be_created_and_dropped_repeatedly() {
    for _ in 0..25 {
        let mut e = engine();
        assert!(e.search(START, &[], false, &depth(3)).unwrap().best_move.is_some());
    }
}

#[test]
fn stop_from_another_thread_ends_an_unlimited_search() {
    let mut e = engine();
    let stop = e.stop_handle();
    let (tx, rx) = mpsc::channel();
    let searcher = thread::spawn(move || {
        tx.send(()).unwrap();
        e.search(START, &[], false, &SearchLimits::default()).unwrap()
    });
    rx.recv().unwrap();
    thread::sleep(Duration::from_millis(300));
    let asked = Instant::now();
    stop.stop();
    let out = searcher.join().unwrap();
    assert!(asked.elapsed() < Duration::from_secs(2), "stop took {:?}", asked.elapsed());
    assert_eq!(out.finish, Finish::Stopped);
    assert!(out.best_move.is_some());
}

#[test]
fn a_stop_while_idle_does_not_reach_the_next_search() {
    let mut e = engine();
    let stop = e.stop_handle();
    stop.stop();
    let out = e.search(START, &[], false, &depth(6)).unwrap();
    assert_eq!(out.finish, Finish::Completed);
    // And a stop after a search has finished is ignored too.
    stop.stop();
    assert_eq!(e.search(START, &["e2e4"], false, &depth(6)).unwrap().finish, Finish::Completed);
}

#[test]
fn move_time_and_node_limits_end_the_search() {
    let mut e = engine();
    let timed = e
        .search(
            KIWIPETE,
            &[],
            false,
            &SearchLimits {
                move_time_ms: Some(200),
                ..SearchLimits::default()
            },
        )
        .unwrap();
    assert_eq!(timed.finish, Finish::TimeUp);
    assert!(timed.elapsed_ms >= 150 && timed.elapsed_ms < 1000, "{} ms", timed.elapsed_ms);

    e.new_game().unwrap();
    let limited = e
        .search(
            KIWIPETE,
            &[],
            false,
            &SearchLimits {
                nodes: Some(20_000),
                ..SearchLimits::default()
            },
        )
        .unwrap();
    assert_eq!(limited.finish, Finish::NodeLimit);
    assert!(limited.best_move.is_some());
}

#[test]
fn moves_are_played_from_the_fen_and_both_castling_spellings_are_accepted() {
    let mut e = engine();
    let italian = ["e2e4", "e7e5", "g1f3", "b8c6", "f1c4", "f8c5"];
    let mut castle_short = italian.to_vec();
    castle_short.push("e1g1");
    let mut castle_960 = italian.to_vec();
    castle_960.push("e1h1");
    let a = e.search(START, &castle_short, false, &depth(5)).unwrap();
    e.new_game().unwrap();
    let b = e.search(START, &castle_960, false, &depth(5)).unwrap();
    assert_eq!((a.best_move, a.nodes), (b.best_move, b.nodes));
}

#[test]
fn chess960_writes_castling_as_king_takes_rook() {
    // Castling is mate in one (the rook lands on f1 and the king on f8 is
    // walled in by its own rooks and pawns). The notation is set on the
    // search thread from the `chess960` argument, never inherited from the
    // caller's thread.
    let fen = "4rkr1/4p1p1/8/8/8/8/8/4K2R w K - 0 1";
    let mut e = engine();
    let standard = e.search(fen, &[], false, &depth(3)).unwrap();
    e.new_game().unwrap();
    let c960 = e.search(fen, &[], true, &depth(3)).unwrap();
    assert_eq!(standard.best_move.as_deref(), Some("e1g1"));
    assert_eq!(c960.best_move.as_deref(), Some("e1h1"));
}

#[test]
fn no_legal_move_is_reported_without_searching() {
    let mut e = engine();
    // Fool's mate: white is checkmated.
    let mated = e.search(START, &["f2f3", "e7e5", "g2g4", "d8h4"], false, &depth(5)).unwrap();
    assert_eq!(mated.finish, Finish::NoLegalMove);
    assert_eq!(mated.best_move, None);
    // Stalemate: black to move.
    let stalemate = e.search("7k/5Q2/6K1/8/8/8/8/8 b - - 0 1", &[], false, &depth(5)).unwrap();
    assert_eq!(stalemate.finish, Finish::NoLegalMove);
}

#[test]
fn bad_input_is_an_error_not_a_panic() {
    let mut e = engine();
    for fen in [
        "",
        "not a fen",
        "8/8/8/8/8/8/8/8 w - - 0 1",
        "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR x KQkq - 0 1",
        // White to move with black in check: impossible
        "4k3/4R3/8/8/8/8/8/4K3 w - - 0 1",
    ] {
        assert!(
            matches!(e.search(fen, &[], false, &depth(3)), Err(EngineError::InvalidFen(_))),
            "{:?}",
            fen
        );
    }
    for mv in ["e2e5", "e7e5", "e2e4q", "e1g1", "zz", "e2e4junk", ""] {
        assert!(
            matches!(e.search(START, &[mv], false, &depth(3)), Err(EngineError::IllegalMove(_))),
            "{:?}",
            mv
        );
    }
    for limits in [
        depth(0),
        SearchLimits {
            move_time_ms: Some(0),
            ..SearchLimits::default()
        },
        SearchLimits {
            nodes: Some(0),
            ..SearchLimits::default()
        },
    ] {
        assert!(matches!(e.search(START, &[], false, &limits), Err(EngineError::InvalidArgument(_))));
    }
    assert!(matches!(
        Engine::new(EngineConfig { hash_mb: 0 }),
        Err(EngineError::InvalidArgument(_))
    ));
    // The engine still works after all that.
    assert!(e.search(START, &[], false, &depth(4)).unwrap().best_move.is_some());
}
