//! Player rating for the Rival Chess apps (NET-2202).
//!
//! A port of the Java engine's `com.netsensia.rivalchess.engine.rating.PlayerRating`
//! (`rivalchess-uci` v41.0.0, NET-2093), so the Android and iOS apps share one
//! implementation. The arithmetic follows the Java code step by step, and the
//! power function is `libm::pow`, a pure-Rust port of the fdlibm `pow` that
//! Java's `StrictMath.pow` also implements. So the results are bit-identical
//! to Java's and the same on every platform (Android, iOS, desktop), whatever
//! the platform's own maths library does. The platform `f64::powf` would differ
//! in the last bit on about 1 update in 1,600. `tests/rating.rs` checks a table
//! of Java outputs that includes such inputs.
//!
//! Ratings belong to the app's player pool, not to the engine. Keep the unrounded
//! rating between games and round only when choosing the next opponent.
//!
//! This module depends on nothing else in the engine (only the `libm` crate).

use std::fmt;

/// The rating a new player starts with.
pub const START: i32 = 600;
/// Games played with the placement K-factor before it drops.
pub const PLACEMENT_GAMES: u32 = 20;
/// K-factor for the first [`PLACEMENT_GAMES`] games.
pub const PLACEMENT_K: i32 = 64;
/// K-factor once placement is over.
pub const SETTLED_K: i32 = 24;
/// The weakest level the engine plays at (Java `StrengthParameters.MIN_ELO`).
pub const MIN_ELO: i32 = 400;
/// The strongest limited level (Java `StrengthParameters.MAX_ELO`).
pub const MAX_ELO: i32 = 2800;

/// The result of a game from the player's side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameResult {
    Loss,
    Draw,
    Win,
}

impl GameResult {
    /// Points scored: 0, 0.5 or 1.
    pub fn points(self) -> f64 {
        match self {
            GameResult::Loss => 0.0,
            GameResult::Draw => 0.5,
            GameResult::Win => 1.0,
        }
    }
}

/// An input the Java code rejects with `IllegalArgumentException`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RatingError {
    /// The player's rating is NaN or infinite.
    NonFiniteRating,
}

impl fmt::Display for RatingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RatingError::NonFiniteRating => write!(f, "player rating must be a finite number"),
        }
    }
}

impl std::error::Error for RatingError {}

/// The player's new rating after a game against an opponent rated `opponent`.
///
/// `games_already_rated` is the number of games rated before this one: K is
/// [`PLACEMENT_K`] while it is below [`PLACEMENT_GAMES`] and [`SETTLED_K`] after.
/// (Java takes a signed count and rejects a negative one; here the type rules it out.)
pub fn update(player: f64, opponent: i32, result: GameResult, games_already_rated: u32) -> Result<f64, RatingError> {
    if !player.is_finite() {
        return Err(RatingError::NonFiniteRating);
    }
    // Java: 1.0 / (1.0 + StrictMath.pow(10.0, (opponent - player) / 400.0)).
    // libm::pow (fdlibm), not f64::powf (platform libm): see the module comment.
    let expected = 1.0 / (1.0 + libm::pow(10.0, (f64::from(opponent) - player) / 400.0));
    let k = if games_already_rated < PLACEMENT_GAMES {
        PLACEMENT_K
    } else {
        SETTLED_K
    };
    Ok(player + f64::from(k) * (result.points() - expected))
}

/// The engine level to offer a player rated `player`, `offset` points above
/// (or, if negative, below) them: rounded once, then clamped to
/// [`MIN_ELO`]..=[`MAX_ELO`].
pub fn opponent_elo(player: f64, offset: i32) -> Result<i32, RatingError> {
    if !player.is_finite() {
        return Err(RatingError::NonFiniteRating);
    }
    let rounded = java_round(player + f64::from(offset));
    Ok(rounded.clamp(f64::from(MIN_ELO), f64::from(MAX_ELO)) as i32)
}

/// Kotlin's `Double.roundToInt()` (Java `Math.round`): halves round up, towards
/// positive infinity, so -0.5 becomes 0 where Rust's `f64::round` gives -1.
/// `x - x.floor()` is exact for every finite double, so this has no
/// double-rounding error near .5.
fn java_round(x: f64) -> f64 {
    let floor = x.floor();
    if x - floor >= 0.5 {
        floor + 1.0
    } else {
        floor
    }
}
