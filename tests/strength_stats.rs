//! NET-2200 measurements, not assertions: run with
//! `cargo test --release --test strength_stats -- --ignored --nocapture`.
//! Over the EPD suites in epd/suites, how often each rung's choice was made by
//! the root scan alone (no completed depth).

use std::time::{Duration, Instant};

use rusty_rival::fen::get_position;
use rusty_rival::strength::{choose_move, splitmix64, Level};
use rusty_rival::types::default_search_state;

const RUNGS: [(u64, u32, u8); 18] = [
    (300, 300, 16),
    (300, 220, 12),
    (400, 160, 10),
    (500, 120, 8),
    (700, 90, 7),
    (1000, 65, 6),
    (1500, 45, 5),
    (2000, 30, 4),
    (3000, 18, 3),
    (4000, 10, 2),
    (1000, 0, 1),
    (2000, 0, 1),
    (4000, 0, 1),
    (8000, 0, 1),
    (16000, 0, 1),
    (32000, 0, 1),
    (64000, 0, 1),
    (128000, 0, 1),
];

fn positions() -> Vec<String> {
    let mut fens = Vec::new();
    for file in ["sts", "wac", "arasan18", "eet", "bratko-kopec"] {
        let bytes = std::fs::read(format!("epd/suites/{file}.epd")).unwrap();
        let text = String::from_utf8_lossy(&bytes);
        for line in text.lines().filter(|l| !l.trim().is_empty()) {
            let fields: Vec<&str> = line.split_whitespace().take(4).collect();
            fens.push(format!("{} 0 1", fields.join(" ")));
        }
    }
    fens
}

#[test]
#[ignore]
fn scan_only_share_per_rung() {
    let fens = positions();
    println!("positions: {}", fens.len());
    println!("rung (nodes,T,K) | scan-only | mean completed depth");
    for (n, t, k) in RUNGS {
        let level = Level::raw(n, t, k).unwrap();
        let (mut scan_only, mut depth_sum) = (0usize, 0usize);
        for (i, fen) in fens.iter().enumerate() {
            let mut s = default_search_state();
            s.show_info = false;
            s.end_time = Instant::now() + Duration::from_secs(3600);
            let r = choose_move(&mut get_position(fen), &mut s, &level, splitmix64(i as u64));
            scan_only += usize::from(r.scan_only);
            depth_sum += usize::from(r.depth);
        }
        println!(
            "{n},{t},{k} | {scan_only} / {} ({:.2}%) | {:.2}",
            fens.len(),
            100.0 * scan_only as f64 / fens.len() as f64,
            depth_sum as f64 / fens.len() as f64
        );
    }
}
