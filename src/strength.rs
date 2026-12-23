//! Playing strength set by an Elo number, 400–2800 (NET-2200).
//!
//! The Java engine's design (`StrengthParameters`, `Search.limitedRootSearch`,
//! `chooseRoot`), adapted to Rusty Rival: a level is a node budget plus a
//! seeded error model, so it plays the same on every device and does not depend
//! on the clock. One function, [`choose_move`], serves both the app API and
//! UCI (`UCI_LimitStrength` / `UCI_Elo`), so calibration games and the apps
//! cannot drift apart.
//!
//! * **Pure levels** (temperature 0 or one candidate): an ordinary search with
//!   an exact node budget (one thread).
//! * **Noisy levels**: every root move is searched with a full window, depth by
//!   depth, and only fully completed depths count. Then a move is drawn among
//!   the best `candidates` within 300 cp of the leader, with weight
//!   `exp((score − best) / temperature)`.
//! * **Root scan**: before any search, every legal root move gets a static score
//!   (the evaluation after the move, less what the opponent wins by capturing
//!   the moved piece; mate in one and stalemate recognised). When the budget
//!   ends before depth 1 is complete, at any level, the move comes from this
//!   ranking, never from move-generation order.
//!
//! Determinism: the draw uses SplitMix64 seeded from the game seed and the
//! position's key, and `libm::exp`, so a level makes the same choice on every
//! platform given the same position, Hash size and game history. A restored or
//! taken-back game starts with empty tables and may differ (strength does not).
//!
//! Requirements on the caller's `SearchState`: one search thread; `stop`
//! cleared; `history` set to the game's positions; `end_time` far enough away
//! (a level is its node budget, not a time). `choose_move` sets the node limit,
//! search moves, info output and time management itself, and restores the
//! caller's search moves, info flag and time-management flag afterwards.
//!
//! A noisy level draws the same number again in a repeated position, so it
//! tends to repeat its move there; that is part of a level's character.

use std::fmt;

use crate::evaluate::evaluate_position;
use crate::make_move::make_move;
use crate::moves::{generate_captures, generate_moves, is_check};
use crate::search::{iterative_deepening, MATE_SCORE, MATE_START};
use crate::see::static_exchange_evaluation;
use crate::types::{is_stopped, Move, Position, Score, SearchState};
use crate::utils::to_square_part;

/// The weakest and strongest public levels.
pub const MIN_ELO: i32 = 400;
pub const MAX_ELO: i32 = 2800;
/// The level used when none is chosen (Java `StrengthParameters.DEFAULT_ELO`).
pub const DEFAULT_ELO: i32 = 1600;
/// No level searches fewer nodes than this (audit N1 of #134: below ~286 nodes
/// depth 1 may not complete; the root scan then decides).
pub const MIN_NODES: u64 = 300;
/// By default a noisy level only considers moves this close to the best
/// (every phase A rung). Weaker levels widen it ([`Level::margin_cp`]) so that
/// they can, like a beginner, leave a piece hanging.
pub const POOL_MARGIN_CP: Score = 300;
/// The widest margin a level may use.
pub const MAX_MARGIN_CP: u32 = 10_000;
/// Deepest iteration a level's ranking loop tries (the budget ends it first).
const MAX_RANK_DEPTH: u8 = 64;

/// One level's controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Level {
    /// The public Elo this level was resolved from (0 for a raw override).
    pub elo: i32,
    /// Total node budget per move.
    pub nodes: u64,
    /// Error temperature in centipawns; 0 plays the best move.
    pub temperature_cp: u32,
    /// Most moves the error model chooses among; 1 plays the best move.
    pub candidates: u8,
    /// How far below the best move, in centipawns, a candidate may score and
    /// still be chosen ([`POOL_MARGIN_CP`] unless a weak level widens it).
    pub margin_cp: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StrengthError {
    EloOutOfRange(i32),
    InvalidControls,
}

impl fmt::Display for StrengthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StrengthError::EloOutOfRange(elo) => write!(f, "Elo must be {MIN_ELO}..={MAX_ELO}, got {elo}"),
            StrengthError::InvalidControls => {
                write!(
                    f,
                    "nodes must be {MIN_NODES}..=2000000, temperature 0..=1000 cp, candidates 1..=32, margin {POOL_MARGIN_CP}..={MAX_MARGIN_CP} cp"
                )
            }
        }
    }
}

impl std::error::Error for StrengthError {}

/// A calibration knot: a public Elo and the controls measured to play at it.
#[derive(Debug, Clone, Copy)]
struct Knot {
    elo: i32,
    nodes: u64,
    temperature_cp: u32,
    candidates: u8,
    margin_cp: u32,
}

const fn knot(elo: i32, nodes: u64, temperature_cp: u32, candidates: u8) -> Knot {
    knot_with_margin(elo, nodes, temperature_cp, candidates, POOL_MARGIN_CP as u32)
}

const fn knot_with_margin(elo: i32, nodes: u64, temperature_cp: u32, candidates: u8, margin_cp: u32) -> Knot {
    Knot {
        elo,
        nodes,
        temperature_cp,
        candidates,
        margin_cp,
    }
}

// The public table (NET-2200, docs/strength/README.md; generated by
// docs/strength/make_table.py). Each knot is a measured rung at
// label = round(self-play rating + offset): the self-play ratings are one joint
// Bradley-Terry fit of phases A, A2, A3 and A4 (39,600 games, rung 1 = 0,
// docs/strength/fit-pooled.json); the offset, +630.56, gives the labels zero mean
// difference from Stockfish 18's limited levels over the eight rungs anchored in
// phase B (4,200 games, docs/strength/phase-b/). Rungs that 400..2800 cannot
// reach are left out; b1 (280) and rung 14 (2808) are the interpolation endpoints.
// Every noisy rung is below every pure one.
const NOISY_KNOTS: [Knot; 14] = [
    knot_with_margin(280, 300, 375, 22, 650), // b1
    knot_with_margin(417, 300, 300, 20, 500), // a1
    knot(631, 300, 300, 16),                  // rung 1
    knot(725, 300, 220, 12),                  // rung 2
    knot(872, 400, 160, 10),                  // rung 3
    knot(999, 500, 120, 8),                   // rung 4
    knot(1146, 700, 90, 7),                   // rung 5
    knot(1300, 1000, 65, 6),                  // rung 6
    knot(1423, 1273, 53, 5),                  // c14
    knot(1482, 1500, 45, 5),                  // rung 7
    knot(1584, 1798, 36, 4),                  // c16
    knot(1663, 2000, 30, 4),                  // rung 8
    knot(1861, 3000, 18, 3),                  // rung 9
    knot(1955, 4000, 10, 2),                  // rung 10
];
const PURE_KNOTS: [Knot; 4] = [
    knot(2098, 1000, 0, 1), // rung 11
    knot(2337, 2000, 0, 1), // rung 12
    knot(2574, 4000, 0, 1), // rung 13
    knot(2808, 8000, 0, 1), // rung 14
];

impl Level {
    /// Raw controls with the default margin, for calibration (UCI
    /// `Rival_LimitParams nodes,temperature,candidates`).
    pub fn raw(nodes: u64, temperature_cp: u32, candidates: u8) -> Result<Level, StrengthError> {
        Level::raw_with_margin(nodes, temperature_cp, candidates, POOL_MARGIN_CP as u32)
    }

    /// Raw controls including the margin (UCI
    /// `Rival_LimitParams nodes,temperature,candidates,margin`).
    pub fn raw_with_margin(nodes: u64, temperature_cp: u32, candidates: u8, margin_cp: u32) -> Result<Level, StrengthError> {
        if !(MIN_NODES..=2_000_000).contains(&nodes)
            || temperature_cp > 1000
            || !(1..=32).contains(&candidates)
            || !(POOL_MARGIN_CP as u32..=MAX_MARGIN_CP).contains(&margin_cp)
        {
            return Err(StrengthError::InvalidControls);
        }
        Ok(Level {
            elo: 0,
            nodes,
            temperature_cp,
            candidates,
            margin_cp,
        })
    }

    /// The level for a public Elo. `game_seed` matters only where the noisy and
    /// pure regimes meet: there each game uses one endpoint profile throughout,
    /// chosen with probability proportional to the distance (Java's seam).
    pub fn from_elo(elo: i32, game_seed: u64) -> Result<Level, StrengthError> {
        if !(MIN_ELO..=MAX_ELO).contains(&elo) {
            return Err(StrengthError::EloOutOfRange(elo));
        }
        let weak_top = NOISY_KNOTS[NOISY_KNOTS.len() - 1];
        let pure_bottom = PURE_KNOTS[0];
        let k = if elo <= weak_top.elo {
            interpolate(elo, &NOISY_KNOTS)
        } else if elo >= pure_bottom.elo {
            interpolate(elo, &PURE_KNOTS)
        } else {
            // 64 equal slots from the game seed; the pure endpoint takes
            // (elo - weak_top) / (pure_bottom - weak_top) of them.
            let slot = (splitmix64(game_seed ^ SEAM_DOMAIN) >> 58) as i32;
            if slot * (pure_bottom.elo - weak_top.elo) < (elo - weak_top.elo) * 64 {
                pure_bottom
            } else {
                weak_top
            }
        };
        Ok(Level {
            elo,
            nodes: k.nodes.max(MIN_NODES),
            temperature_cp: k.temperature_cp,
            candidates: k.candidates,
            margin_cp: k.margin_cp,
        })
    }

    /// Plays the best move it finds (no error model).
    pub fn is_pure(&self) -> bool {
        self.temperature_cp == 0 || self.candidates == 1
    }
}

/// Between knots: log2 of the node budget and the three noise controls vary
/// linearly; each is rounded once.
fn interpolate(elo: i32, knots: &[Knot]) -> Knot {
    let upper = knots.iter().position(|k| k.elo >= elo).unwrap_or(knots.len() - 1);
    let hi = knots[upper];
    if upper == 0 || hi.elo == elo {
        return hi;
    }
    let lo = knots[upper - 1];
    let t = f64::from(elo - lo.elo) / f64::from(hi.elo - lo.elo);
    let nodes = lo.nodes as f64 * libm::pow(hi.nodes as f64 / lo.nodes as f64, t);
    let temperature = f64::from(lo.temperature_cp) + t * (f64::from(hi.temperature_cp) - f64::from(lo.temperature_cp));
    let candidates = f64::from(lo.candidates) + t * (f64::from(hi.candidates) - f64::from(lo.candidates));
    let margin = f64::from(lo.margin_cp) + t * (f64::from(hi.margin_cp) - f64::from(lo.margin_cp));
    knot_with_margin(
        elo,
        libm::round(nodes) as u64,
        libm::round(temperature) as u32,
        libm::round(candidates) as u8,
        libm::round(margin) as u32,
    )
}

const SEAM_DOMAIN: u64 = 0x5EA4_D0A1_2200_0001;
const MOVE_DOMAIN: u64 = 0x40FE_D0A1_2200_0002;
const GAME_DOMAIN: u64 = 0x6A4E_D0A1_2200_0003;
const BOOK_DOMAIN: u64 = 0xB00C_D0A1_2200_0004;

/// The number in [0, 1) a limited level uses to pick among book moves, from
/// the game seed and the position, so a game with the book is reproducible
/// from its seed too.
pub fn book_draw(game_seed: u64, position: &Position) -> f64 {
    (splitmix64(game_seed ^ BOOK_DOMAIN ^ position_key(position)) >> 11) as f64 / (1u64 << 53) as f64
}

/// SplitMix64: a fixed, platform-independent mixer (no platform RNG).
pub fn splitmix64(x: u64) -> u64 {
    let mut z = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// The 64-bit key of a position (both halves of its 128-bit lock).
pub fn position_key(position: &Position) -> u64 {
    (position.zobrist_lock as u64) ^ ((position.zobrist_lock >> 64) as u64)
}

/// The per-game seed UCI derives at the first limited search after
/// `ucinewgame`: the base seed mixed with the key of that first position, so
/// a game is reproducible from the base seed and its PGN.
pub fn game_seed(base_seed: u64, first_position: &Position) -> u64 {
    splitmix64(base_seed ^ GAME_DOMAIN ^ position_key(first_position))
}

/// What [`choose_move`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StrengthResult {
    /// The move to play; 0 only when the position has no legal move.
    pub mv: Move,
    /// Nodes searched (the root scan counts one per legal move).
    pub nodes: u64,
    /// The deepest fully completed depth behind the choice; 0 if the root
    /// scan alone decided.
    pub depth: u8,
    /// The chosen move's score, from the side to move.
    pub score: Score,
    /// True when no depth completed and the root scan decided.
    pub scan_only: bool,
}

#[derive(Debug, Clone, Copy)]
struct Ranked {
    mv: Move,
    score: Score,
    terminal: bool,
}

fn rank(list: &mut [Ranked]) {
    // Stable and complete: ties broken by the move, never by search order.
    list.sort_by(|a, b| b.score.cmp(&a.score).then(a.mv.cmp(&b.mv)));
}

fn legal_moves(position: &Position) -> Vec<Move> {
    generate_moves(position)
        .into_iter()
        .filter(|&m| {
            let mut after = *position;
            make_move(position, m, &mut after);
            !is_check(&after, position.mover)
        })
        .collect()
}

/// The static root ranking: the evaluation after each move (from the mover's
/// side) less the best exchange the opponent has on the moved piece's square.
fn root_scan(position: &Position, moves: &[Move], state: &mut SearchState) -> Vec<Ranked> {
    let mut ranked = Vec::with_capacity(moves.len());
    for &m in moves {
        let mut after = *position;
        make_move(position, m, &mut after);
        state.nodes += 1;
        let replies = legal_moves(&after);
        let (score, terminal) = if replies.is_empty() {
            if is_check(&after, after.mover) {
                (MATE_SCORE - 1, true)
            } else {
                (0, true)
            }
        } else {
            let to = to_square_part(m);
            let exposure = generate_captures(&after)
                .into_iter()
                .filter(|&c| to_square_part(c) == to && replies.contains(&c))
                .map(|c| static_exchange_evaluation(&after, c))
                .max()
                .unwrap_or(0)
                .max(0);
            (-evaluate_position(&after, state) - exposure, false)
        };
        ranked.push(Ranked { mv: m, score, terminal });
    }
    rank(&mut ranked);
    ranked
}

/// The error model: a seeded softmax over the best `candidates` within
/// the level's margin of the leader. Mates and pure levels take the best.
fn choose_root(ranked: &[Ranked], level: &Level, game_seed: u64, key: u64) -> Ranked {
    let best = ranked[0];
    if level.is_pure() || best.score.abs() >= MATE_START {
        return best;
    }
    let pool: Vec<Ranked> = ranked
        .iter()
        .take(usize::from(level.candidates))
        .take_while(|r| i64::from(best.score) - i64::from(r.score) <= i64::from(level.margin_cp) && r.score > -MATE_START)
        .copied()
        .collect();
    let t = f64::from(level.temperature_cp);
    let weights: Vec<f64> = pool.iter().map(|r| libm::exp(f64::from(r.score - best.score) / t)).collect();
    let total: f64 = weights.iter().sum();
    let draw = (splitmix64(game_seed ^ MOVE_DOMAIN ^ key) >> 11) as f64 / (1u64 << 53) as f64;
    let mut pick = draw * total;
    for (r, w) in pool.iter().zip(&weights) {
        pick -= w;
        if pick < 0.0 {
            return *r;
        }
    }
    *pool.last().unwrap()
}

/// Chooses a move for `position` at `level`. See the module notes for what the
/// caller must set up. `game_seed` stays the same for a whole game; the choice
/// in a position is derived from it and the position's key.
pub fn choose_move(position: &mut Position, state: &mut SearchState, level: &Level, game_seed: u64) -> StrengthResult {
    let show_info = state.show_info;
    let time_management = state.time_management_active;
    let saved_search_moves = state.search_moves.take();
    state.show_info = false;
    // A level is its node budget. Time management would also let the search
    // return a single root move unsearched, leaving noisy levels to the scan.
    state.time_management_active = false;
    state.nodes = 0;
    state.synced_nodes = 0;
    state.nodes_limit = level.nodes.max(MIN_NODES);

    let mut moves = legal_moves(position);
    if let Some(ref only) = saved_search_moves {
        let restricted: Vec<Move> = moves.iter().copied().filter(|m| only.contains(m)).collect();
        if !restricted.is_empty() {
            moves = restricted;
        }
    }
    let result = if moves.is_empty() {
        StrengthResult {
            mv: 0,
            nodes: 0,
            depth: 0,
            score: if is_check(position, position.mover) { -MATE_SCORE } else { 0 },
            scan_only: true,
        }
    } else {
        search_level(position, state, level, game_seed, &moves)
    };
    state.search_moves = saved_search_moves;
    state.show_info = show_info;
    state.time_management_active = time_management;
    result
}

fn search_level(position: &mut Position, state: &mut SearchState, level: &Level, game_seed: u64, moves: &[Move]) -> StrengthResult {
    let key = position_key(position);
    let scan = root_scan(position, moves, state);
    let scan_result = |state: &SearchState, choice: Ranked| StrengthResult {
        mv: choice.mv,
        nodes: state.nodes,
        depth: 0,
        score: choice.score,
        scan_only: true,
    };
    let best = scan[0];
    if scan.len() == 1 || best.score == MATE_SCORE - 1 || scan.iter().all(|r| r.terminal) || is_stopped(&state.stop) {
        return scan_result(state, choose_root(&scan, level, game_seed, key));
    }

    if level.is_pure() {
        state.search_moves = Some(moves.to_vec());
        let mv = iterative_deepening(position, 250, state, 1);
        state.search_moves = None;
        if state.last_completed_depth == 0 {
            return scan_result(state, best);
        }
        return StrengthResult {
            mv,
            nodes: state.nodes,
            depth: state.last_completed_depth,
            score: state.current_best.1,
            scan_only: false,
        };
    }

    // Noisy: rank by fully completed full-window iterations only.
    let mut ranked = scan.clone();
    let mut completed = 0u8;
    for depth in 1..=MAX_RANK_DEPTH {
        let mut next = Vec::with_capacity(ranked.len());
        for r in &ranked {
            if r.terminal {
                next.push(*r);
                continue;
            }
            if is_stopped(&state.stop) {
                break;
            }
            state.search_moves = Some(vec![r.mv]);
            // One iteration at `depth`, full window: an exact score for this move.
            iterative_deepening(position, depth, state, depth);
            if state.last_completed_depth < depth {
                break;
            }
            next.push(Ranked {
                mv: r.mv,
                score: state.current_best.1,
                terminal: false,
            });
        }
        state.search_moves = None;
        if next.len() != ranked.len() {
            break;
        }
        rank(&mut next);
        ranked = next;
        completed = depth;
        if ranked[0].score >= MATE_START || is_stopped(&state.stop) {
            break;
        }
    }
    let choice = choose_root(&ranked, level, game_seed, key);
    StrengthResult {
        mv: choice.mv,
        nodes: state.nodes,
        depth: completed,
        score: choice.score,
        scan_only: completed == 0,
    }
}
