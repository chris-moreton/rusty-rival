//! NET-2202: the player rating port. The first four tests are the Java engine's
//! `PlayerRatingTest`; the last one checks bit-identical outputs against a table
//! produced by the Java `PlayerRating` itself (see `tests/data/player_rating_java.tsv`).

use rusty_rival::rating::{opponent_elo, update, GameResult, RatingError, START};

#[test]
fn first_twenty_games_settle_faster_and_then_k_drops() {
    let p = 1000.0;
    assert_eq!(update(p, 1000, GameResult::Win, 0), Ok(1032.0));
    assert_eq!(update(p, 1000, GameResult::Loss, 19), Ok(968.0));
    assert_eq!(update(p, 1000, GameResult::Win, 20), Ok(1012.0));
    assert_eq!(update(p, 1000, GameResult::Draw, 20), Ok(p));
}

#[test]
fn two_hundred_point_gap_and_underdog_draw() {
    let expected = 0.7597469266479578;
    let win = update(1200.0, 1000, GameResult::Win, 30).unwrap();
    assert!((win - (1200.0 + 24.0 * (1.0 - expected))).abs() < 1e-10);
    let draw = update(1000.0, 1200, GameResult::Draw, 30).unwrap();
    assert!((draw - (1000.0 + 24.0 * (expected - 0.5))).abs() < 1e-10);
    assert!(draw > 1000.0);
}

#[test]
fn next_opponent_rounds_once_and_clamps_after_applying_offset() {
    assert_eq!(opponent_elo(f64::from(START), 0), Ok(600));
    assert_eq!(opponent_elo(1200.5, 50), Ok(1251));
    assert_eq!(opponent_elo(410.0, -150), Ok(400));
    assert_eq!(opponent_elo(2800.0, 200), Ok(2800));
}

#[test]
fn rejects_invalid_inputs() {
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(update(bad, 600, GameResult::Draw, 4), Err(RatingError::NonFiniteRating));
        assert_eq!(opponent_elo(bad, 0), Err(RatingError::NonFiniteRating));
    }
    // Java also rejects gamesAlreadyRated = -1; the Rust signature takes a u32.
}

#[test]
fn halves_round_up_like_kotlin_round_to_int() {
    assert_eq!(opponent_elo(1000.5, 0), Ok(1001));
    assert_eq!(opponent_elo(1001.5, 0), Ok(1002));
    assert_eq!(opponent_elo(999.4999999999999, 0), Ok(999));
    assert_eq!(opponent_elo(2799.5, 0), Ok(2800));
    assert_eq!(opponent_elo(399.5, 0), Ok(400));
    assert_eq!(opponent_elo(-1.0e300, 0), Ok(400));
    assert_eq!(opponent_elo(1.0e300, 0), Ok(2800));
}

fn result_from(name: &str) -> GameResult {
    match name {
        "LOSS" => GameResult::Loss,
        "DRAW" => GameResult::Draw,
        "WIN" => GameResult::Win,
        other => panic!("unknown result {other}"),
    }
}

/// Every row of the table was computed by the Java engine's `PlayerRating`
/// (`rivalchess-uci` master aa86c31). Doubles are compared bit for bit. The
/// table ends with 1,224 rows where the platform `pow` (glibc) and Java's
/// `StrictMath.pow` differ in the last bit, so this test fails if `update`
/// stops using an fdlibm-exact `pow`.
#[test]
fn matches_the_java_engine_bit_for_bit() {
    let table = include_str!("data/player_rating_java.tsv");
    let mut updates = 0;
    let mut opponents = 0;
    for line in table.lines().filter(|l| !l.starts_with('#') && !l.is_empty()) {
        let f: Vec<&str> = line.split('\t').collect();
        let player = f64::from_bits(u64::from_str_radix(f[1], 16).unwrap());
        match f[0] {
            "update" => {
                let opponent: i32 = f[2].parse().unwrap();
                let result = result_from(f[3]);
                let games: u32 = f[4].parse().unwrap();
                let want = u64::from_str_radix(f[5], 16).unwrap();
                let got = update(player, opponent, result, games).unwrap();
                assert_eq!(
                    got.to_bits(),
                    want,
                    "update({player}, {opponent}, {result:?}, {games}): got {got}, Java {}",
                    f64::from_bits(want)
                );
                updates += 1;
            }
            "opponent" => {
                let offset: i32 = f[2].parse().unwrap();
                let want: i32 = f[3].parse().unwrap();
                assert_eq!(opponent_elo(player, offset), Ok(want), "opponent_elo({player}, {offset})");
                opponents += 1;
            }
            other => panic!("unknown row kind {other}"),
        }
    }
    assert!(
        updates > 3000 && opponents > 2000,
        "table too small: {updates} updates, {opponents} opponents"
    );
}
