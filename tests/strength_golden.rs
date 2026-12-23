//! NET-2200: the strength choices match the recorded golden table, so a level
//! plays the same on every platform (the workflow also runs this table on
//! aarch64 and armv7 under qemu).

#[test]
fn choices_match_the_golden_table() {
    let golden = include_str!("data/strength_golden.txt");
    let want: Vec<&str> = golden.lines().filter(|l| !l.starts_with('#')).collect();
    let got = rusty_rival::strength_golden::table();
    assert_eq!(got.len(), want.len());
    for (g, w) in got.iter().zip(&want) {
        assert_eq!(g, w);
    }
}
