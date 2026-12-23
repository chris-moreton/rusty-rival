//! `RivalEngine::inspect_position` against the Java engine (NET-2199): FEN,
//! game state and legal moves for 1,084 lines (random games from orthodox,
//! tactical and Chess960 starts, and one line per rule), as the Java facade
//! (rivalchess-uci v41.0.0, master a0c2360) answered them. See
//! `examples/crosscheck.rs` and `tools/java-crosscheck/` to regenerate.

#[allow(dead_code)]
#[path = "../examples/crosscheck.rs"]
mod crosscheck;

use rusty_rival_mobile::RivalEngine;

/// Where this engine deliberately differs from Java: an orthodox castle written
/// king-takes-rook is accepted (NET-2199 asks for both spellings; Java takes
/// it only with chess960 on).
const ACCEPTED_DIFFERENCES: [&str; 1] = ["r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1|0|e1h1"];

#[test]
fn inspect_position_matches_the_java_engine() {
    let engine = RivalEngine::new().unwrap();
    let expected = include_str!("data/java_inspect.txt");
    let mut checked = 0;
    let mut mismatches = Vec::new();
    for java in expected.lines().filter(|l| !l.is_empty()) {
        let input = java.splitn(4, '|').take(3).collect::<Vec<_>>().join("|");
        let rust = crosscheck::inspect_line(&engine, &input);
        if rust != java {
            if ACCEPTED_DIFFERENCES.contains(&input.as_str()) && java.ends_with("|ERROR") {
                continue;
            }
            mismatches.push(format!("java {}\nrust {}", java, rust));
        }
        checked += 1;
    }
    assert!(checked > 1000, "only {} lines", checked);
    assert!(
        mismatches.is_empty(),
        "{} of {} differ:\n{}",
        mismatches.len(),
        checked,
        mismatches[..mismatches.len().min(5)].join("\n")
    );
}
