//! The engine's deterministic `bench` (16 positions at depth 12) run through
//! the mobile library: a new engine per position, as UCI `bench` clears its
//! tables before each one, and the same 128 MiB hash the UCI engine defaults
//! to. The node total must equal the UCI engine's bench signature on every
//! architecture (it is how an ARM build's NNUE results are checked against
//! x86).
//!
//!     cargo run --release -p rusty-rival-mobile --example bench [depth]

use rusty_rival::move_constants::START_POS;
use rusty_rival::mvm_test_fens::BENCH_FENS;
use rusty_rival_mobile::{Engine, EngineConfig, SearchLimits};
use std::time::Instant;

fn main() {
    let depth = std::env::args().nth(1).map(|d| d.parse::<u8>().expect("depth")).unwrap_or(12);
    let limits = SearchLimits {
        depth: Some(depth),
        ..SearchLimits::default()
    };
    let start = Instant::now();
    let mut total = 0u64;
    for (i, fen) in BENCH_FENS.iter().enumerate() {
        let mut engine = Engine::new(EngineConfig { hash_mb: 128 }).expect("engine");
        // BENCH_FENS[11] has an `E` on its board, so UCI `position` rejects
        // it and the bench searches the start position `ucinewgame` left
        // behind. The signature has always included that; reproduce it.
        let fen = if *fen == BENCH_FENS[11] { START_POS } else { fen };
        let outcome = engine.search(fen, &[], false, &limits).expect("search");
        println!(
            "Position {:2}/{}: {:>10} nodes  {}",
            i + 1,
            BENCH_FENS.len(),
            outcome.nodes,
            outcome.best_move.unwrap_or_default()
        );
        total += outcome.nodes;
    }
    let ms = start.elapsed().as_millis().max(1);
    println!(
        "Engine        : Rusty Rival {} ({})",
        rusty_rival_mobile::ENGINE_VERSION,
        std::env::consts::ARCH
    );
    println!("Depth         : {}", depth);
    println!("Nodes searched: {}", total);
    println!("Time          : {} ms (includes creating 16 engines)", ms);
    println!("NPS           : {}", total as u128 * 1000 / ms);
}
