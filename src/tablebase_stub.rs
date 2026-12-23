//! Stand-in for `tablebase.rs` in builds without the `tablebase` feature
//! (the mobile library). It has the interface the search uses and no tables:
//! `tablebase_available()` is a constant `false`, so the compiler drops the
//! root tablebase shortcut altogether, and nothing process-wide is left.

use crate::types::{Position, Score};
use std::time::Instant;

/// Maximum number of pieces for tablebase probe (6-man tables)
pub const TB_MAX_PIECES: u32 = 6;

/// Score for tablebase wins, as in the real module.
pub const TB_WIN_SCORE: Score = 8999;

/// Score for tablebase losses
pub const TB_LOSS_SCORE: Score = -TB_WIN_SCORE;

/// Outcome of a root lookup that has a deadline.
#[derive(Debug, PartialEq, Eq)]
pub enum RootProbe {
    /// The tables answered in time: the move and its score.
    Move(String, Score),
    /// The tables answered in time and have no move for this position.
    NoMove,
    /// The lookup was still reading the tables at the deadline.
    TimedOut,
    /// No lookup was made: too many earlier lookups are still running.
    Busy,
}

/// Always fails: this build has no tablebase support.
pub fn init_tablebase(_path: &str) -> Result<usize, String> {
    Err("this build has no tablebase support".to_string())
}

/// Always `false`: there are never tables to probe.
#[inline(always)]
pub const fn tablebase_available() -> bool {
    false
}

/// Always `false`: there are never tables to probe.
#[inline(always)]
pub fn can_probe(_pos: &Position) -> bool {
    false
}

/// Never finds a move.
pub fn probe_root_move_until(_pos: &Position, _deadline: Instant) -> RootProbe {
    RootProbe::NoMove
}
