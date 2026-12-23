//! NET-2203: UCI_ShowWDL adds `wdl W D L` to scored info lines; off (the
//! default) the lines are unchanged.

use rusty_rival::search::{MATE_SCORE, MATE_START};
use rusty_rival::utils::wdl_permille;

#[test]
fn the_estimate_matches_the_java_engine() {
    // Java UciSearchInfo.wdl: wins(cp) = round(1000 / (1 + exp((100 - cp) / 110))).
    for (cp, want) in [
        (0, (287, 426, 287)),
        (25, (336, 421, 243)),
        (50, (388, 408, 204)),
        (100, (500, 360, 140)),
        (-100, (140, 360, 500)),
        (300, (860, 114, 26)),
        (-300, (26, 114, 860)),
        (800, (998, 2, 0)),
        (2000, (1000, 0, 0)),
    ] {
        assert_eq!(wdl_permille(cp), want, "cp {cp}");
    }
}

#[test]
fn mates_are_certain_and_every_triple_sums_to_1000() {
    assert_eq!(wdl_permille(MATE_SCORE - 1), (1000, 0, 0));
    assert_eq!(wdl_permille(-(MATE_SCORE - 1)), (0, 0, 1000));
    let mut last_win = 0;
    for cp in (-MATE_START..=MATE_START).step_by(7) {
        let (w, d, l) = wdl_permille(cp);
        assert_eq!(w + d + l, 1000, "cp {cp}");
        assert_eq!(wdl_permille(-cp), (l, d, w), "symmetric at {cp}");
        assert!(w >= last_win, "wins never fall as the score rises ({cp})");
        last_win = w;
    }
}
