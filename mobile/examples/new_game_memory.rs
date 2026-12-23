//! Peak memory across new_game (Linux: the process's VmHWM). Each engine's
//! state holds a 16 MiB hash table; new_game must not hold two at once.
//!
//!     cargo run --release -p rusty-rival-mobile --example new_game_memory

use rusty_rival_mobile::RivalEngine;

const START_FEN: &str = RivalEngine::START_FEN;

fn peak_kb() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("VmHWM:"))
                .map(|l| l.chars().filter(char::is_ascii_digit).collect::<String>())
        })
        .and_then(|d| d.parse().ok())
        .unwrap_or(0)
}

fn main() {
    let engine = RivalEngine::new().unwrap();
    engine.start_search(START_FEN, &[], false, 300).unwrap().wait().unwrap();
    let one_engine = peak_kb();
    println!("peak after one engine and a search: {} kB", one_engine);
    for i in 1..=5 {
        engine.new_game().unwrap();
        engine.start_search(START_FEN, &["e2e4"], false, 100).unwrap().wait().unwrap();
        let peak = peak_kb();
        println!("peak after new_game {}: {} kB ({:+} kB)", i, peak, peak as i64 - one_engine as i64);
    }
}
