//! The `tune` feature: search parameters as UCI spin options.
//!
//! The tunables are process-wide globals, so everything lives in ONE test in
//! its own test binary: no other test can observe a perturbed value.
#![cfg(feature = "tune")]

use either::{Left, Right};
use rusty_rival::engine_constants::{
    lmr_reduction, ALPHA_PRUNE_MARGINS, BETA_PRUNE_MARGIN_PER_DEPTH, DELTA_MARGIN, LMP_MOVE_THRESHOLDS, LMR_BASE_X1000, LMR_DIVISOR_X1000,
    LMR_TABLE,
};
use rusty_rival::tune;
use rusty_rival::types::{default_search_state, default_uci_state};
use rusty_rival::uci::run_command_test;

fn assert_lmr_table_is_default() {
    for depth in 0..64u8 {
        for move_count in 0..64u8 {
            assert_eq!(lmr_reduction(depth, move_count), LMR_TABLE[depth as usize][move_count as usize]);
        }
    }
}

#[test]
fn it_sets_tunables_over_uci() {
    let mut uci_state = default_uci_state();
    let mut search_state = default_search_state();
    let mut send = |command: &str| run_command_test(&mut uci_state, &mut search_state, command);

    // Defaults equal the compiled constants
    for param in tune::params() {
        assert_eq!(param.get(), param.default, "{}", param.name);
        assert!(param.min <= param.default && param.default <= param.max, "{}", param.name);
        assert!(param.min < param.max, "{}", param.name);
    }
    assert_eq!(tune::BETA_PRUNE_MARGIN_PER_DEPTH(), BETA_PRUNE_MARGIN_PER_DEPTH);
    assert_lmr_table_is_default();

    // Advertised in the uci response, before uciok
    let uci = match send("uci") {
        Right(Some(text)) => text,
        other => panic!("unexpected uci response: {other:?}"),
    };
    assert!(uci.ends_with("uciok"));
    for param in tune::params() {
        let line = format!(
            "option name {} type spin default {} min {} max {}\n",
            param.name, param.default, param.min, param.max
        );
        assert!(uci.contains(&line), "missing: {line}");
    }
    // Defaults follow the compiled constants, so a retune does not stale these lines
    assert!(uci.contains(&format!(
        "option name T_BETA_PRUNE_MARGIN_PER_DEPTH type spin default {BETA_PRUNE_MARGIN_PER_DEPTH} min 38 max 339\n"
    )));
    assert!(uci.contains(&format!(
        "option name T_LMP_MOVE_THRESHOLDS_8 type spin default {} min 22 max 201\n",
        LMP_MOVE_THRESHOLDS[8]
    )));
    assert!(!uci.contains("T_LMP_MOVE_THRESHOLDS_0 "));

    // A scalar
    assert_eq!(send("setoption name T_BETA_PRUNE_MARGIN_PER_DEPTH value 150"), Right(None));
    assert_eq!(tune::BETA_PRUNE_MARGIN_PER_DEPTH(), 150);

    // Clamped to the advertised range
    assert_eq!(send("setoption name T_BETA_PRUNE_MARGIN_PER_DEPTH value 100000"), Right(None));
    assert_eq!(tune::BETA_PRUNE_MARGIN_PER_DEPTH(), 339);
    assert_eq!(send("setoption name T_BETA_PRUNE_MARGIN_PER_DEPTH value -5"), Right(None));
    assert_eq!(tune::BETA_PRUNE_MARGIN_PER_DEPTH(), 38);
    assert_eq!(send("setoption name T_HISTORY_DIVISOR value 0"), Right(None));
    assert_eq!(tune::HISTORY_DIVISOR(), 7);

    // Array elements: only the addressed element moves
    assert_eq!(send("setoption name T_LMP_MOVE_THRESHOLDS_3 value 12"), Right(None));
    assert_eq!(tune::LMP_MOVE_THRESHOLDS(3), 12);
    assert_eq!(tune::LMP_MOVE_THRESHOLDS(2), LMP_MOVE_THRESHOLDS[2]);
    assert_eq!(tune::LMP_MOVE_THRESHOLDS(4), LMP_MOVE_THRESHOLDS[4]);
    assert_eq!(send("setoption name T_ALPHA_PRUNE_MARGINS_0 value 90"), Right(None));
    assert_eq!(tune::ALPHA_PRUNE_MARGINS(0), 90);
    assert_eq!(tune::ALPHA_PRUNE_MARGINS(1), ALPHA_PRUNE_MARGINS[1]);

    // The LMR table is rebuilt from its two inputs
    assert_eq!(lmr_reduction(20, 20), LMR_TABLE[20][20]);
    // Both schedule inputs are set explicitly, so the arithmetic below does not
    // depend on the compiled defaults
    assert_eq!(send("setoption name T_LMR_BASE_X1000 value 750"), Right(None));
    assert_eq!(send("setoption name T_LMR_DIVISOR_X1000 value 1250"), Right(None));
    assert_eq!(tune::LMR_DIVISOR_X1000(), 1250);
    // floor(0.75 + ln(20) * ln(20) / 1.25) = floor(0.75 + 2.996 * 2.996 / 1.25) = 7
    assert_eq!(lmr_reduction(20, 20), 7);
    assert_eq!(send("setoption name T_LMR_BASE_X1000 value 1750"), Right(None));
    assert_eq!(lmr_reduction(20, 20), 8);
    // The table's own gates are not tunable
    assert_eq!(lmr_reduction(2, 20), 0);
    assert_eq!(lmr_reduction(20, 1), 0);

    // Errors
    assert!(matches!(send("setoption name T_NO_SUCH_PARAMETER value 1"), Left(_)));
    assert!(matches!(send("setoption name T_DELTA_MARGIN value abc"), Left(_)));
    assert!(matches!(send("setoption name T_DELTA_MARGIN"), Left(_)));
    assert_eq!(tune::DELTA_MARGIN(), DELTA_MARGIN);

    // Setting everything back restores the defaults, including the table
    assert_eq!(
        send(&format!(
            "setoption name T_BETA_PRUNE_MARGIN_PER_DEPTH value {BETA_PRUNE_MARGIN_PER_DEPTH}"
        )),
        Right(None)
    );
    assert_eq!(tune::BETA_PRUNE_MARGIN_PER_DEPTH(), BETA_PRUNE_MARGIN_PER_DEPTH);
    assert_eq!(
        send(&format!("setoption name T_LMR_BASE_X1000 value {LMR_BASE_X1000}")),
        Right(None)
    );
    assert_eq!(
        send(&format!("setoption name T_LMR_DIVISOR_X1000 value {LMR_DIVISOR_X1000}")),
        Right(None)
    );
    assert_lmr_table_is_default();
    tune::reset_all();
    for param in tune::params() {
        assert_eq!(param.get(), param.default, "{}", param.name);
    }
}
