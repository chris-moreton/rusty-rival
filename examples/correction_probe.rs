//! Fixed diagnostic roster, never a playing binary. See frozen handoff 08.
#[cfg(feature = "correction-diagnostics")]
fn main() {
    use rusty_rival::mvm_test_fens::BENCH_FENS;
    use rusty_rival::types::{default_search_state, default_uci_state};
    use rusty_rival::uci::run_command_sync;
    for mode in ["pawn", "all"] {
        for q in [false, true] {
            for (i, fen) in BENCH_FENS.iter().take(8).enumerate() {
                let mut s = default_search_state();
                let mut u = default_uci_state();
                for cmd in [
                    String::from("setoption name Hash value 16"),
                    format!("setoption name CorrectionMode value {mode}"),
                    format!("setoption name CorrectionQsearch value {q}"),
                    "ucinewgame".into(),
                    format!("position fen {fen}"),
                ] {
                    assert!(!run_command_sync(&mut u, &mut s, &cmd).is_left());
                }
                s.show_info = false;
                assert!(!run_command_sync(&mut u, &mut s, "go nodes 250000").is_left());
                println!(
                    "CORRECTION_DIAG {{\"mode\":\"{mode}\",\"qsearch\":{q},\"root\":{i},\"nodes\":{},\"data\":{}}}",
                    s.nodes,
                    s.correction.diagnostic_json()
                );
            }
        }
    }
}
#[cfg(not(feature = "correction-diagnostics"))]
fn main() {
    panic!("requires --features correction-diagnostics");
}
