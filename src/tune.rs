//! Runtime-tunable search and move-ordering parameters (cargo feature `tune`).
//!
//! Every tunable is read through an accessor in this module, e.g.
//! `tune::BETA_PRUNE_MARGIN_PER_DEPTH()` or `tune::LMP_MOVE_THRESHOLDS(depth)`.
//!
//! * Feature OFF (production): each accessor is an `#[inline(always)]` function
//!   returning the plain `const` from `engine_constants`, so the compiled code
//!   is the same as reading the constant directly.
//! * Feature ON: each accessor loads a relaxed `AtomicI32` from a global that
//!   starts at the constant's value and is settable over UCI as the spin option
//!   `T_<CONST_NAME>` (array elements `T_<CONST_NAME>_<index>`). The LMR table
//!   is rebuilt from `LMR_BASE_X1000` / `LMR_DIVISOR_X1000` on every set.
//!
//! The globals are process-wide. Set them before `go`; they are not meant to
//! change while a search is running.

use crate::engine_constants;
use crate::types::Score;

#[cfg(feature = "tune")]
use std::sync::atomic::{AtomicI32, AtomicU8, Ordering::Relaxed};

/// One tunable, as advertised over UCI.
#[cfg(feature = "tune")]
pub struct Param {
    /// UCI option name, `T_<CONST_NAME>` or `T_<CONST_NAME>_<index>`
    pub name: &'static str,
    pub default: i32,
    pub min: i32,
    pub max: i32,
    /// Rust type of the underlying constant (or array element)
    pub ty: &'static str,
    cell: &'static AtomicI32,
}

#[cfg(feature = "tune")]
impl Param {
    pub fn get(&self) -> i32 {
        self.cell.load(Relaxed)
    }
}

macro_rules! tunable_scalars {
    ($( $name:ident : $ty:ty = [$min:expr, $max:expr] ),* $(,)?) => {
        #[cfg(feature = "tune")]
        mod scalar_cells {
            use super::*;
            $( pub static $name: AtomicI32 = AtomicI32::new(engine_constants::$name as i32); )*
        }

        $(
            #[allow(non_snake_case)]
            #[inline(always)]
            pub fn $name() -> $ty {
                #[cfg(feature = "tune")]
                {
                    scalar_cells::$name.load(Relaxed) as $ty
                }
                #[cfg(not(feature = "tune"))]
                {
                    engine_constants::$name
                }
            }
        )*

        #[cfg(feature = "tune")]
        static SCALAR_PARAMS: &[Param] = &[
            $( Param {
                name: concat!("T_", stringify!($name)),
                default: engine_constants::$name as i32,
                min: $min,
                max: $max,
                ty: stringify!($ty),
                cell: &scalar_cells::$name,
            }, )*
        ];
    };
}

macro_rules! tunable_arrays {
    ($( $name:ident : [$ty:ty; $n:expr] { $( $idx:literal = [$min:expr, $max:expr] ),* $(,)? } )*) => {
        #[cfg(feature = "tune")]
        mod array_cells {
            use super::*;
            $(
                // Every element gets a cell (so the accessor indexes exactly as
                // the constant array does); only the listed indices are options.
                pub static $name: [AtomicI32; $n] = {
                    let mut cells = [const { AtomicI32::new(0) }; $n];
                    let mut i = 0;
                    while i < $n {
                        cells[i] = AtomicI32::new(engine_constants::$name[i] as i32);
                        i += 1;
                    }
                    cells
                };
            )*
        }

        $(
            #[allow(non_snake_case)]
            #[inline(always)]
            pub fn $name(index: usize) -> $ty {
                #[cfg(feature = "tune")]
                {
                    array_cells::$name[index].load(Relaxed) as $ty
                }
                #[cfg(not(feature = "tune"))]
                {
                    engine_constants::$name[index]
                }
            }
        )*

        #[cfg(feature = "tune")]
        static ARRAY_PARAMS: &[Param] = &[
            $( $( Param {
                name: concat!("T_", stringify!($name), "_", stringify!($idx)),
                default: engine_constants::$name[$idx] as i32,
                min: $min,
                max: $max,
                ty: stringify!($ty),
                cell: &array_cells::$name[$idx],
            }, )* )*
        ];
    };
}

// Ranges are roughly default/3 ..= default*3, tightened where a value would be
// unsafe: divisors never reach 0, u8 values stay within u8, and depth gates
// keep every `depth - reduction` subtraction in range (see the notes inline).
tunable_scalars! {
    BETA_PRUNE_MARGIN_PER_DEPTH: Score = [38, 339],
    BETA_PRUNE_MAX_DEPTH: u8 = [4, 36],
    NULL_MOVE_MIN_DEPTH: u8 = [2, 12],
    // null_move_reduced_depth() uses saturating_sub and .max(1)
    NULL_MOVE_REDUCE_DEPTH_BASE: u8 = [1, 9],
    // Inert while LMR_THREAT_TERM is false
    THREAT_EXTENSION_MARGIN: Score = [135, 1218],
    SEE_PRUNE_MAX_DEPTH: u8 = [2, 15],
    SEE_PRUNE_MARGIN: Score = [8, 69],
    // probcut_depth = depth - PROBCUT_DEPTH_REDUCTION with depth >=
    // PROBCUT_MIN_DEPTH: min(MIN_DEPTH) - max(REDUCTION) = 8 - 7 = 1
    PROBCUT_MIN_DEPTH: u8 = [8, 33],
    PROBCUT_MARGIN: Score = [17, 156],
    PROBCUT_DEPTH_REDUCTION: u8 = [2, 7],
    SINGULAR_EXTENSION_MIN_DEPTH: u8 = [4, 24],
    SINGULAR_EXTENSION_DEPTH_MARGIN: u8 = [1, 9],
    SINGULAR_EXTENSION_MARGIN_MULTIPLIER: Score = [1, 6],
    DELTA_MARGIN: Score = [67, 600],
    MOVE_SCORE_MATE_KILLER: Score = [612, 5508],
    MOVE_SCORE_KILLER_1: Score = [399, 3588],
    MOVE_SCORE_KILLER_2: Score = [204, 1833],
    MOVE_SCORE_DISTANT_KILLER_1: Score = [90, 813],
    MOVE_SCORE_DISTANT_KILLER_2: Score = [68, 615],
    MOVE_SCORE_COUNTERMOVE: Score = [77, 693],
    MOVE_SCORE_PAWN_PUSH_7TH: Score = [86, 771],
    MOVE_SCORE_PAWN_PUSH_6TH: Score = [17, 150],
    COUNTERMOVE_HISTORY_DIVISOR: i32 = [86, 771],
    FOLLOWUP_HISTORY_DIVISOR: i32 = [208, 1875],
    CAPTURE_HISTORY_DIVISOR: i32 = [315, 2835],
    // (score - static_eval) * GRAIN stays far inside i32 at 633
    CORRECTION_HISTORY_GRAIN: i32 = [70, 633],
    // EMA weight out of 256
    CORRECTION_HISTORY_WEIGHT_MAX: i32 = [6, 57],
    HISTORY_DIVISOR: i32 = [7, 63],
    // LMR clamps r to [1, depth - 1] for depth > LMR_MIN_DEPTH, so 0 would
    // reach clamp(1, 0) at depth 1 and panic, and 1 is the same engine as 2
    // (at depth 2 the clamp is [1, 1], no reduction): the minimum is 2
    LMR_MIN_DEPTH: u8 = [2, 6],
    LMR_QUIET_HISTORY_DIVISOR: i32 = [2056, 18501],
    // The next two are inert while LMR_TACTICAL is false
    LMR_CAPTURE_HISTORY_DIVISOR: i32 = [1651, 14856],
    LMR_CAPTURE_BASE: i32 = [1, 9],
    // Inputs of the LMR table; the largest entry at the extremes is 22
    LMR_BASE_X1000: u32 = [250, 2250],
    LMR_DIVISOR_X1000: u32 = [833, 7500],
}

tunable_arrays! {
    // Indexed by depth 1..=LMP_MAX_DEPTH; index 0 is unused
    LMP_MOVE_THRESHOLDS: [u8; 9] {
        1 = [3, 27],
        2 = [2, 18],
        3 = [3, 27],
        4 = [6, 57],
        5 = [9, 84],
        6 = [13, 117],
        7 = [17, 156],
        8 = [22, 201],
    }
    // Only depth 1 is reachable (RAZOR_MAX_DEPTH = 1)
    RAZOR_MARGINS: [Score; 4] {
        1 = [77, 690],
    }
    // Indexed by depth - 1
    ALPHA_PRUNE_MARGINS: [Score; 8] {
        0 = [27, 243],
        1 = [42, 375],
        2 = [56, 507],
        3 = [71, 639],
        4 = [86, 771],
        5 = [100, 903],
        6 = [115, 1035],
        7 = [130, 1167],
    }
    // Only the first rung (the initial window) is tunable
    ASPIRATION_RADIUS: [Score; 6] {
        0 = [8, 75],
    }
}

/// The LMR table at run time. Starts as the compile-time table and is rebuilt
/// whenever a tunable is set.
#[cfg(feature = "tune")]
static LMR_CELLS: [[AtomicU8; 64]; 64] = {
    let mut cells = [const { [const { AtomicU8::new(0) }; 64] }; 64];
    let mut depth = 0;
    while depth < 64 {
        let mut move_count = 0;
        while move_count < 64 {
            cells[depth][move_count] = AtomicU8::new(engine_constants::LMR_TABLE[depth][move_count]);
            move_count += 1;
        }
        depth += 1;
    }
    cells
};

/// LMR table lookup for the tune build; `depth` and `move_count` are already
/// clamped to 0..=63 by `engine_constants::lmr_reduction`.
#[cfg(feature = "tune")]
#[inline(always)]
pub fn lmr_table_entry(depth: usize, move_count: usize) -> u8 {
    LMR_CELLS[depth][move_count].load(Relaxed)
}

#[cfg(feature = "tune")]
fn rebuild_lmr_table() {
    let table = engine_constants::generate_lmr_table(LMR_BASE_X1000(), LMR_DIVISOR_X1000());
    for (cells, row) in LMR_CELLS.iter().zip(table.iter()) {
        for (cell, value) in cells.iter().zip(row.iter()) {
            cell.store(*value, Relaxed);
        }
    }
}

/// Every tunable, scalars first, in declaration order.
#[cfg(feature = "tune")]
pub fn params() -> impl Iterator<Item = &'static Param> {
    SCALAR_PARAMS.iter().chain(ARRAY_PARAMS.iter())
}

/// Set a tunable by UCI option name (case-insensitive). The value is clamped
/// to the option's range. Returns the value stored, or `None` when there is no
/// tunable of that name.
#[cfg(feature = "tune")]
pub fn set(name: &str, value: i64) -> Option<i32> {
    let param = params().find(|p| p.name.eq_ignore_ascii_case(name))?;
    let clamped = value.clamp(param.min as i64, param.max as i64) as i32;
    param.cell.store(clamped, Relaxed);
    rebuild_lmr_table();
    Some(clamped)
}

/// Restore every tunable to its compiled default.
#[cfg(feature = "tune")]
pub fn reset_all() {
    for param in params() {
        param.cell.store(param.default, Relaxed);
    }
    rebuild_lmr_table();
}

/// The `option name ... type spin ...` lines for the `uci` response, each
/// terminated by a newline.
#[cfg(feature = "tune")]
pub fn uci_options() -> String {
    params()
        .map(|p| {
            format!(
                "option name {} type spin default {} min {} max {}\n",
                p.name, p.default, p.min, p.max
            )
        })
        .collect()
}
