//! Prints NET-2200's golden-choice table (src/strength_golden.rs). The
//! strength-determinism workflow runs this on x86_64, aarch64 and armv7 and
//! compares each output with tests/data/strength_golden.txt.
fn main() {
    for line in rusty_rival::strength_golden::table() {
        println!("{line}");
    }
}
