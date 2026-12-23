//! The golden-choice table for NET-2200's cross-platform determinism check:
//! for fixed positions, rungs and seeds, the move each level chooses. Every
//! platform must print the same table (x86_64, aarch64, armv7; see
//! `examples/strength_golden.rs` and the strength-determinism workflow).

use std::time::{Duration, Instant};

use crate::fen::algebraic_move_from_move;
use crate::fen::get_position;
use crate::strength::{choose_move, splitmix64, Level};
use crate::types::default_search_state;

pub const POSITIONS: [&str; 6] = [
    "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
    "r1bqkb1r/pp2pppp/2np1n2/8/3NP3/2N5/PPP2PPP/R1BQKB1R w KQkq - 2 6",
    "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
    "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1",
    "r4rk1/1pp1qppp/p1np1n2/2b1p1B1/2B1P1b1/P1NP1N2/1PP1QPPP/R4RK1 w - - 0 10",
    "2r3k1/pp3ppp/4p3/3pP3/3P4/P1R5/1P3PPP/6K1 b - - 0 1",
];

pub const RUNGS: [(u64, u32, u8, u32); 7] = [
    (300, 300, 16, 300),
    (500, 120, 8, 300),
    (1000, 65, 6, 300),
    (3000, 18, 3, 300),
    (1000, 0, 1, 300),
    (16000, 0, 1, 300),
    (300, 1000, 32, 5000),
];

pub const SEEDS: [u64; 4] = [0, 1, 17, 0xDEAD_BEEF];

/// One line per (position, rung, seed): `index move nodes depth score`.
pub fn table() -> Vec<String> {
    let mut lines = Vec::new();
    for (p, fen) in POSITIONS.iter().enumerate() {
        for (n, t, k, m) in RUNGS {
            let level = Level::raw_with_margin(n, t, k, m).unwrap();
            for seed in SEEDS {
                let mut state = default_search_state();
                state.show_info = false;
                state.end_time = Instant::now() + Duration::from_secs(3600);
                let mut position = get_position(fen);
                let r = choose_move(&mut position, &mut state, &level, splitmix64(seed));
                let controls = if m == 300 {
                    format!("{n},{t},{k}")
                } else {
                    format!("{n},{t},{k},{m}")
                };
                lines.push(format!(
                    "{p} {controls} {seed} {} {} {} {}",
                    algebraic_move_from_move(r.mv),
                    r.nodes,
                    r.depth,
                    r.score
                ));
            }
        }
    }
    lines
}
