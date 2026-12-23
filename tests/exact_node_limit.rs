//! NET-2203: `go nodes N` stops at exactly N nodes with one thread, not at the
//! next multiple of 1,000 (the strength levels of NET-2200 are node budgets).

use rusty_rival::fen::get_position;
use rusty_rival::make_move::make_move;
use rusty_rival::moves::{generate_moves, is_check};
use rusty_rival::search::iterative_deepening;
use rusty_rival::types::{default_search_state, Move, Position};
use std::time::{Duration, Instant};

const FENS: [&str; 3] = [
    "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
    "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
    "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1",
];

fn legal_moves(position: &Position) -> Vec<Move> {
    generate_moves(position)
        .into_iter()
        .filter(|&m| {
            let mut after = *position;
            make_move(position, m, &mut after);
            !is_check(&after, position.mover)
        })
        .collect()
}

fn search(fen: &str, limit: u64) -> (Move, u64) {
    let mut state = default_search_state();
    state.show_info = false;
    state.nodes_limit = limit;
    state.end_time = Instant::now() + Duration::from_secs(120);
    let mv = iterative_deepening(&mut get_position(fen), 100, &mut state, 1);
    (mv, state.nodes)
}

#[test]
fn a_node_limit_stops_the_search_at_exactly_that_many_nodes() {
    for fen in FENS {
        for limit in [1, 2, 3, 17, 32, 256, 512, 999, 1001, 1065, 1999, 2155, 12_345, 48_120] {
            let (mv, nodes) = search(fen, limit);
            assert_eq!(nodes, limit, "{fen} limit {limit}");
            assert!(
                legal_moves(&get_position(fen)).contains(&mv),
                "{fen} limit {limit}: illegal move {mv}"
            );
        }
    }
}

#[test]
fn limits_at_multiples_of_1000_still_stop_there() {
    for fen in FENS {
        for limit in [1_000, 5_000, 230_000] {
            assert_eq!(search(fen, limit).1, limit, "{fen} limit {limit}");
        }
    }
}
