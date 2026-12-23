//! A fingerprint of play across new_game, to show a change to state handling
//! leaves play unchanged: seeded strength levels playing short games (moves
//! depend on the game seed and the tables carried within a game), and
//! depth-limited full-strength searches (moves and node counts).
//!
//!     cargo run --release -p rusty-rival-mobile --example play_fingerprint > before.txt

use rusty_rival::mvm_test_fens::BENCH_FENS;
use rusty_rival_mobile::{Engine, EngineConfig, RivalEngine, SearchLimits};

const START_FEN: &str = RivalEngine::START_FEN;

fn main() {
    let engine = RivalEngine::new().unwrap();
    for seed in [1u64, 2, 3] {
        for elo in [400, 1200, 2000, 2800] {
            engine.new_game().unwrap();
            engine.set_game_seed(seed).unwrap();
            engine.set_strength_elo(elo).unwrap();
            let mut moves: Vec<String> = Vec::new();
            for _ in 0..12 {
                let refs: Vec<&str> = moves.iter().map(String::as_str).collect();
                match engine.start_search(START_FEN, &refs, false, 100).unwrap().wait().unwrap().uci_move {
                    Some(m) => moves.push(m),
                    None => break,
                }
            }
            println!("seed {} elo {}: {}", seed, elo, moves.join(" "));
        }
    }
    let mut low = Engine::new(EngineConfig::default()).unwrap();
    let limits = SearchLimits {
        depth: Some(9),
        ..SearchLimits::default()
    };
    for fen in BENCH_FENS.iter().take(6) {
        low.new_game().unwrap();
        let a = low.search(fen, &[], false, &limits).unwrap();
        let b = low.search(fen, &[], false, &limits).unwrap();
        println!("depth 9: {:?} {} / warm {:?} {}", a.best_move, a.nodes, b.best_move, b.nodes);
    }
}
