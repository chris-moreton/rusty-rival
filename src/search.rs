use crate::engine_constants::{
    lmr_reduction, ALPHA_PRUNE_MARGINS, ASPIRATION_RADIUS, CORRECTION_HISTORY_MAX, CORRECTION_HISTORY_SIZE, HISTORY_MAX, LMP_MAX_DEPTH,
    LMR_FROM_SECOND_MOVE, LMR_IN_CHECK, LMR_PV_FLAG, LMR_SOFT_EXEMPTIONS, LMR_TACTICAL, LMR_THREAT_TERM, MAX_DEPTH, MAX_QUIESCE_DEPTH,
    MULTICUT_DEPTH_REDUCTION, MULTICUT_MIN_DEPTH, MULTICUT_MOVES_TO_TRY, MULTICUT_REQUIRED_CUTOFFS, RAZOR_MAX_DEPTH, ROOK_VALUE_AVERAGE,
    SINGULAR_MULTICUT, SINGULAR_NEGATIVE_EXTENSION, TM_INSTABILITY_EXTEND, TM_ITERATION_GROWTH, TM_MAX_EXTENSION_FACTOR,
    TM_MIN_DEPTH_FOR_TM, TM_NODE_BASE, TM_NODE_FACTOR_MAX, TM_NODE_FACTOR_MIN, TM_NODE_FRACTION, TM_NODE_SCALE,
    TM_ROOT_TB_FALLBACK_RESERVE_MS, TM_SCORE_DROP_EXTEND, TM_SCORE_DROP_THRESHOLD, TM_STABILITY_THRESHOLD,
};
use crate::evaluate::{evaluate_position, insufficient_material, pawn_material, piece_material};
use crate::tune;

// The search is compiled twice over `C960` (NET-1762, see make_move.rs): an
// orthodox form with no Chess960 code in it and a Chess960 form.
// `iterative_deepening` picks one from the root position, and the public
// names below are runtime-dispatching wrappers for other callers.

/// Make a move with lazy NNUE tracking. Saves pieces state and advances ply,
/// but defers accumulator computation until evaluate_position is called.
#[inline(never)]
pub fn make_move_nnue(position: &mut Position, mv: Move, search_state: &mut SearchState) -> UnmakeInfo {
    if position.castling_960 {
        make_move_nnue_c960::<true>(position, mv, search_state)
    } else {
        make_move_nnue_c960::<false>(position, mv, search_state)
    }
}

#[inline(always)]
pub fn make_move_nnue_c960<const C960: bool>(position: &mut Position, mv: Move, search_state: &mut SearchState) -> UnmakeInfo {
    let unmake = if search_state.correction.enabled() {
        search_state.correction.before_move(position);
        let before = position.pieces;
        let unmake = make_move_in_place_c960::<C960>(position, mv);
        search_state.correction.after_move(&before, position, mv);
        unmake
    } else {
        make_move_in_place_c960::<C960>(position, mv)
    };
    if search_state.use_nnue {
        search_state.nnue_ply += 1;
        search_state.nnue_pieces[search_state.nnue_ply] = position.pieces;
        search_state.nnue_computed[search_state.nnue_ply] = false;
    }
    unmake
}

/// Unmake a move and restore NNUE ply.
#[inline(never)]
pub fn unmake_move_nnue(position: &mut Position, mv: Move, unmake: &UnmakeInfo, search_state: &mut SearchState) {
    if position.castling_960 {
        unmake_move_nnue_c960::<true>(position, mv, unmake, search_state)
    } else {
        unmake_move_nnue_c960::<false>(position, mv, unmake, search_state)
    }
}

#[inline(always)]
pub fn unmake_move_nnue_c960<const C960: bool>(position: &mut Position, mv: Move, unmake: &UnmakeInfo, search_state: &mut SearchState) {
    unmake_move_c960::<C960>(position, mv, unmake);
    if search_state.correction.enabled() {
        search_state.correction.unmake();
    }
    if search_state.use_nnue {
        search_state.nnue_ply -= 1;
    }
}

/// Add deterministic noise to an eval score based on position hash.
/// Returns the score with noise in range [-noise_max, +noise_max].
/// Uses the zobrist hash to produce consistent noise for the same position.
#[inline(always)]
fn apply_eval_noise(score: Score, hash: u64, noise_max: Score) -> Score {
    if noise_max == 0 {
        return score;
    }
    // Simple hash-derived noise: take bits from hash, map to [-noise_max, noise_max]
    let noise_bits = (hash >> 17) as i32; // Arbitrary bit selection
    let noise = (noise_bits % (2 * noise_max + 1)) - noise_max;
    score + noise
}

use crate::fen::{set_uci_notation_rooks, uci_notation_move};
use crate::tablebase::{can_probe, probe_root_move_until, tablebase_available, RootProbe};

use crate::bitboards::{
    bit, north_fill, south_fill, BISHOP_RAYS, FILE_A_BITS, FILE_H_BITS, KNIGHT_MOVES_BITBOARDS, PAWN_MOVES_CAPTURE, ROOK_RAYS,
};
use crate::hash::{en_passant_zobrist_key_index, ZOBRIST_KEYS_EN_PASSANT, ZOBRIST_KEY_MOVER_SWITCH};
use crate::magic_bitboards::{magic_moves_bishop, magic_moves_rook};
use crate::make_move::{make_move_in_place_c960, unmake_move_c960, CAPTURED_NONE};
use crate::move_constants::{
    EN_PASSANT_NOT_AVAILABLE, PIECE_MASK_BISHOP, PIECE_MASK_FULL, PIECE_MASK_KING, PIECE_MASK_KNIGHT, PIECE_MASK_PAWN, PIECE_MASK_QUEEN,
    PIECE_MASK_ROOK, PROMOTION_FULL_MOVE_MASK, PROMOTION_QUEEN_MOVE_MASK,
};
use crate::move_scores::{score_move, score_move_with_see, victim_piece_index};
use crate::moves::{
    between_squares, generate_captures, generate_captures_into, generate_check_evasions_into, generate_moves_c960,
    generate_quiet_moves_into_c960, is_check, verify_move_c960,
};
use crate::opponent;
use crate::quiesce::quiesce_c960;
use crate::see::static_exchange_evaluation;
use crate::types::BoundType::{Exact, Lower, Upper};
use crate::types::{
    is_stopped, pv_prepend, pv_single, set_stop, take_pooled, Bitboard, BoundType, HashEntry, Move, MoveScore, MoveScoreArray,
    MoveScoreList, Mover, PathScore, Position, Score, SearchState, Square, UnmakeInfo, Window, BLACK, STATIC_EVAL_NONE, WHITE,
};
use crate::utils::{captured_piece_value, from_square_part, send_info, to_square_part, InfoBound, INFO_BOUND_MIN_MS};

/// NET-1188: per-node masks that certify, without making the move, that a
/// quiet non-king move is legal and cannot give check, so futility and LMP can
/// reject it before make/unmake. A move that fails a test simply takes the
/// make-then-test path, so the prune set is identical to the post-make checks.
#[derive(Default)]
struct PreMakeMasks {
    ready: bool,
    /// Our pieces that are the only piece between our king and an enemy
    /// slider (absolutely pinned). A non-king move by any other piece cannot
    /// expose our king, so it is legal when we are not in check.
    pin_candidates: Bitboard,
    /// Our pieces that are the only piece between the enemy king and one of
    /// our sliders: the only pieces whose move can give a discovered check.
    discovered_candidates: Bitboard,
    /// Squares from which a piece of each type gives direct check with the
    /// current occupancy, indexed by `(m & PIECE_MASK_FULL) >> 22`. This is
    /// exact for a quiet move: the only occupancy a quiet move removes is its
    /// own `from` square (`to` becomes occupied by the mover itself), and a
    /// piece whose line to the enemy king ran through its own `from` square
    /// would already have been giving check.
    check_squares: [Bitboard; 8],
}

/// Pieces of either colour that are the sole blocker between `king` and a
/// sniper (a rook/queen on the king's rank or file, or a bishop/queen on its
/// diagonals), as in Stockfish's `slider_blockers`.
#[inline(always)]
fn slider_blockers(king: Square, rook_snipers: Bitboard, bishop_snipers: Bitboard, all_pieces: Bitboard) -> Bitboard {
    let mut blockers: Bitboard = 0;
    let mut snipers = (ROOK_RAYS[king as usize] & rook_snipers) | (BISHOP_RAYS[king as usize] & bishop_snipers);
    while snipers != 0 {
        let sniper = snipers.trailing_zeros() as Square;
        snipers &= snipers - 1;
        let between = between_squares(king, sniper) & all_pieces;
        if between.is_power_of_two() {
            blockers |= between;
        }
    }
    blockers
}

impl PreMakeMasks {
    #[inline(always)]
    fn compute(&mut self, position: &Position) {
        let us = &position.pieces[position.mover as usize];
        let them = &position.pieces[opponent!(position.mover) as usize];
        let all_pieces = us.all_pieces_bitboard | them.all_pieces_bitboard;
        let enemy_king = them.king_square;
        let rook_attacks = magic_moves_rook(enemy_king, all_pieces);
        let bishop_attacks = magic_moves_bishop(enemy_king, all_pieces);
        self.check_squares = [0; 8];
        // Squares from which one of our pawns attacks the enemy king: the
        // reverse-colour convention used by is_square_attacked.
        self.check_squares[(PIECE_MASK_PAWN >> 22) as usize] = PAWN_MOVES_CAPTURE[opponent!(position.mover) as usize][enemy_king as usize];
        self.check_squares[(PIECE_MASK_KNIGHT >> 22) as usize] = KNIGHT_MOVES_BITBOARDS[enemy_king as usize];
        self.check_squares[(PIECE_MASK_BISHOP >> 22) as usize] = bishop_attacks;
        self.check_squares[(PIECE_MASK_ROOK >> 22) as usize] = rook_attacks;
        self.check_squares[(PIECE_MASK_QUEEN >> 22) as usize] = rook_attacks | bishop_attacks;
        // King moves never take the fast path; make the entry reject anyway.
        self.check_squares[(PIECE_MASK_KING >> 22) as usize] = !0;
        self.discovered_candidates = us.all_pieces_bitboard
            & slider_blockers(
                enemy_king,
                us.rook_bitboard | us.queen_bitboard,
                us.bishop_bitboard | us.queen_bitboard,
                all_pieces,
            );
        self.pin_candidates = us.all_pieces_bitboard
            & slider_blockers(
                us.king_square,
                them.rook_bitboard | them.queen_bitboard,
                them.bishop_bitboard | them.queen_bitboard,
                all_pieces,
            );
        self.ready = true;
    }

    /// True only if the quiet non-king move is provably legal (not in check,
    /// mover not pinned) and provably not a check (mover not a discovered-check
    /// blocker, destination not a direct-check square). A pinned or blocking
    /// piece moving along its line would be fine too, but is left to the
    /// make-then-test path.
    #[inline(always)]
    fn certainly_legal_and_quiet(&self, m: Move) -> bool {
        let from_bb = bit(from_square_part(m));
        let to_bb = bit(to_square_part(m));
        from_bb & (self.pin_candidates | self.discovered_candidates) == 0
            && to_bb & self.check_squares[((m & PIECE_MASK_FULL) >> 22) as usize] == 0
    }
}
use std::cmp::{max, min};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

pub const MAX_WINDOW: Score = 20000;
pub const MATE_SCORE: Score = 10000;
pub const MATE_MARGIN: Score = 1000;
pub const MATE_START: Score = MATE_SCORE - MATE_MARGIN;

pub const LAST_EXTENSION_LAYER: u8 = 4;

#[inline(always)]
fn width_kind(is_capture: bool, is_promotion: bool) -> usize {
    if is_promotion {
        2
    } else if is_capture {
        1
    } else {
        0
    }
}

#[inline(always)]
fn width_depth_bucket(depth: u8) -> usize {
    match depth {
        0..=2 => 0,
        3..=5 => 1,
        6..=9 => 2,
        10..=15 => 3,
        _ => 4,
    }
}

#[inline(always)]
fn record_searched_child(search_state: &mut SearchState, kind: usize, depth: u8, scouting: bool) {
    search_state.children_searched += 1;
    if cfg!(feature = "search-width-diagnostics") {
        search_state.children_by_kind[kind] += 1;
        search_state.children_by_depth[width_depth_bucket(depth)] += 1;
        search_state.children_by_node_type[scouting as usize] += 1;
    }
}

#[inline]
fn root_move_claims_threefold<const C960: bool>(position: &mut Position, search_state: &SearchState, m: Move) -> bool {
    let unmake = make_move_in_place_c960::<C960>(position, m);
    let child_lock = position.zobrist_lock;
    unmake_move_c960::<C960>(position, m, &unmake);

    // `position` commands retain the current position and all earlier game
    // positions in history. The candidate would be a claimable threefold if
    // its resulting position has already occurred twice.
    search_state.history.iter().filter(|&&lock| lock == child_lock).take(2).count() >= 2
}

fn emit_net365_diagnostic(search_state: &SearchState) {
    if std::env::var_os("RIVAL_NET365_DIAGNOSTIC").is_none() || search_state.thread_id != 0 {
        return;
    }
    let elapsed = Instant::now().saturating_duration_since(search_state.start_time).as_millis();
    let soft = search_state
        .original_soft_time_limit
        .saturating_duration_since(search_state.start_time)
        .as_millis();
    let hard = search_state.end_time.saturating_duration_since(search_state.start_time).as_millis();
    let ratio = if soft == 0 { 0.0 } else { elapsed as f64 / soft as f64 };
    eprintln!("{{\"net365\":true,\"soft_ms\":{},\"hard_ms\":{},\"elapsed_ms\":{},\"ratio\":{:.4},\"completed_depth\":{},\"thread\":{},\"tm\":{},\"ponder\":{},\"stop_reason\":{}}}", soft, hard, elapsed, ratio, search_state.last_completed_depth, search_state.thread_id, search_state.time_management_active, search_state.is_ponder_search, search_state.stop_reason.load(Ordering::Relaxed));
}

pub const MAX_NEW_EXTENSIONS_TREE_PART: [u8; 5] = [1, 0, 0, 0, 0];

#[macro_export]
macro_rules! time_remains {
    ($end_time:expr) => {
        $end_time > Instant::now()
    };
}

#[macro_export]
macro_rules! time_expired {
    ($search_state:expr) => {
        if is_stopped(&$search_state.stop) {
            $crate::types::set_stop_reason(&$search_state.stop_reason, $crate::types::StopReason::External);
            true
        } else if Instant::now() >= $search_state.end_time {
            $crate::types::set_stop_reason(&$search_state.stop_reason, $crate::types::StopReason::HardDeadline);
            if !is_stopped(&$search_state.stop) {
                set_stop(&$search_state.stop, true);
            }
            true
        } else {
            false
        }
    };
}

#[macro_export]
macro_rules! check_time {
    ($search_state:expr) => {
        if is_stopped(&$search_state.stop) {
            $crate::types::set_stop_reason(&$search_state.stop_reason, $crate::types::StopReason::External);
        }
        if !is_stopped(&$search_state.stop) && $search_state.nodes % 1000 == 0 {
            // Keep the shared node total current for `info nodes`/`nps`
            // (NET-1244): one relaxed add per 1,000 nodes per thread.
            $crate::search::sync_nodes($search_state);
            if $search_state.is_ponder_search && !$search_state.ponder_applied {
                if !$search_state.pondering.load(std::sync::atomic::Ordering::Relaxed) {
                    let hard_ms = $search_state.ponder_hard_ms.load(std::sync::atomic::Ordering::Relaxed);
                    let soft_ms = $search_state.ponder_soft_ms.load(std::sync::atomic::Ordering::Relaxed);
                    let now = std::time::Instant::now();
                    if hard_ms > 0 {
                        $search_state.end_time = now + std::time::Duration::from_millis(hard_ms);
                        $search_state.soft_time_limit = now + std::time::Duration::from_millis(soft_ms);
                        $search_state.original_soft_time_limit = $search_state.soft_time_limit;
                        // NET-1759: node-fraction scaling measures the budget from the
                        // ponderhit instant, like the rebased soft and ceiling limits below.
                        $search_state.budget_origin = now;
                        // Rebase the extension ceiling on the REAL soft budget
                        // (NET-362): the value computed at search start came from
                        // the 24h ponder placeholder, which would disable the
                        // NET-339 cap for the whole pondered move.
                        $search_state.max_soft_time_limit =
                            now + std::time::Duration::from_millis(soft_ms).mul_f64($crate::engine_constants::TM_MAX_EXTENSION_FACTOR);
                        // Exact budgets (movetime, emergency: soft == hard) must run
                        // to the deadline, matching the non-ponder exact path — TM's
                        // predictive cutoff would otherwise stop a commanded
                        // movetime as early as ~1/2.8 of it (NET-362). Clock-derived
                        // budgets (soft < hard) get full time management.
                        $search_state.time_management_active = soft_ms != hard_ms;
                    } else {
                        // Safety net: ponderhit on a search that was never given a
                        // budget must still terminate. Stop now and return the best
                        // move found so far rather than hang the engine (time forfeit).
                        $search_state.end_time = now;
                        $search_state.soft_time_limit = now;
                        $search_state.original_soft_time_limit = now;
                        $search_state.max_soft_time_limit = now;
                        $search_state.budget_origin = now;
                        $search_state.time_management_active = true;
                    }
                    $search_state.ponder_applied = true;
                }
            }
            let now = std::time::Instant::now();
            // NET-365: do not let an unexpectedly expensive iteration consume
            // the hard-clock reserve.  This is the existing completed-iteration
            // policy ceiling, not a new tuned multiplier.  Only thread 0 owns
            // the move result and may stop Lazy-SMP helpers; ponder waits until
            // ponderhit has installed the real clock budget.
            let soft_guard_expired = $search_state.thread_id == 0
                && $search_state.time_management_active
                && (!$search_state.is_ponder_search || $search_state.ponder_applied)
                && now >= std::cmp::min($search_state.end_time, $search_state.max_soft_time_limit);
            if $search_state.end_time < now || $search_state.nodes >= $search_state.nodes_limit || soft_guard_expired {
                if $search_state.end_time < now {
                    $crate::types::set_stop_reason(&$search_state.stop_reason, $crate::types::StopReason::HardDeadline);
                } else if $search_state.nodes >= $search_state.nodes_limit {
                    $crate::types::set_stop_reason(&$search_state.stop_reason, $crate::types::StopReason::NodeLimit);
                } else {
                    $crate::types::set_stop_reason(&$search_state.stop_reason, $crate::types::StopReason::MaxSoft);
                }
                set_stop(&$search_state.stop, true);
            }
        }
        // Exact `go nodes N` (NET-2203): test the node limit on every call,
        // not only every 1,000 nodes. At multiples of 1,000 the block above
        // has already stopped the search, so those limits behave as before.
        // `nodes_limit` is u64::MAX when no limit is set; the node compare
        // comes first so the atomic stop-flag load never runs without a limit.
        if $search_state.nodes >= $search_state.nodes_limit && !is_stopped(&$search_state.stop) {
            $crate::search::sync_nodes($search_state);
            $crate::types::set_stop_reason(&$search_state.stop_reason, $crate::types::StopReason::NodeLimit);
            set_stop(&$search_state.stop, true);
        }
    };
}

#[macro_export]
macro_rules! debug_out {
    ($s:expr) => {
        if DEBUG {
            $s
        }
    };
}

/// Whether another iterative-deepening iteration can be started without
/// overrunning the soft time limit, given how long the last one took.
///
/// Pure and public so the decision is regression-testable without running a
/// search. This matters: the NET-339 time-forfeit bug was invisible to every
/// existing timing test because they all asserted against the HARD limit, which
/// the engine honours to within a millisecond, while the soft limit - the budget
/// the engine is actually supposed to spend - was being exceeded ~4x.
pub fn next_iteration_fits(last_iteration: Duration, remaining_to_soft: Duration, growth: f64) -> bool {
    last_iteration.mul_f64(growth) <= remaining_to_soft
}

/// NET-1759 TMNODE: attribute `nodes` to root move `m` for this thread's search.
pub fn record_root_move_nodes(search_state: &mut SearchState, m: Move, nodes: u64) {
    if let Some(entry) = search_state.root_move_nodes.iter_mut().find(|entry| entry.0 == m) {
        entry.1 += nodes;
    } else {
        search_state.root_move_nodes.push((m, nodes));
    }
}

/// Share of this thread's root-attributed nodes that went to `best`, or None
/// when nothing has been attributed yet (zero total): the caller then applies
/// no node-fraction scaling. A best move with no entry counts as 0.
pub fn best_move_node_fraction(search_state: &SearchState, best: Move) -> Option<f64> {
    let total: u64 = search_state.root_move_nodes.iter().map(|entry| entry.1).sum();
    if total == 0 {
        return None;
    }
    let best_nodes = search_state
        .root_move_nodes
        .iter()
        .find(|entry| entry.0 == best)
        .map_or(0, |entry| entry.1);
    Some(best_nodes as f64 / total as f64)
}

/// Soft-budget multiplier from the best move's node fraction (see
/// TM_NODE_BASE in engine_constants). None (no information) gives 1.0.
pub fn node_time_factor(fraction: Option<f64>) -> f64 {
    match fraction {
        None => 1.0,
        Some(f) => ((TM_NODE_BASE - f) * TM_NODE_SCALE).clamp(TM_NODE_FACTOR_MIN, TM_NODE_FACTOR_MAX),
    }
}

/// The soft limit after node-fraction scaling: the budget from `start` to
/// `soft` is multiplied by `factor`, then clamped to the NET-339 extension
/// ceiling and the hard limit. The stored `soft_time_limit` is not changed, so
/// the instability and score-drop extensions keep their existing semantics.
pub fn node_scaled_soft_limit(start: Instant, soft: Instant, max_soft: Instant, end: Instant, factor: f64) -> Instant {
    let scaled = start + soft.saturating_duration_since(start).mul_f64(factor);
    min(min(scaled, max_soft), end)
}

/// Node-fraction scaling applies only to clock-derived budgets. Exact budgets
/// (movetime, emergency) have soft == hard and must run to the deadline.
#[inline(always)]
pub fn node_factor_for(search_state: &SearchState, best: Move) -> f64 {
    if TM_NODE_FRACTION && search_state.soft_time_limit < search_state.end_time {
        node_time_factor(best_move_node_fraction(search_state, best))
    } else {
        1.0
    }
}

/// The soft limit the time-management decisions compare against. The budget
/// is measured from `budget_origin` (the search start, or the ponderhit
/// instant once the real budget is installed), never from `start_time`.
#[inline(always)]
pub fn current_soft_limit(search_state: &SearchState, factor: f64) -> Instant {
    node_scaled_soft_limit(
        search_state.budget_origin,
        search_state.soft_time_limit,
        search_state.max_soft_time_limit,
        search_state.end_time,
        factor,
    )
}

/// Add this thread's nodes since the last sync to the shared counter. Called
/// every 1,000 nodes from `check_time!`, at the end of each iteration and
/// before every `info` line (NET-1244), so the printed total covers every
/// thread at the moment of printing.
#[inline(always)]
pub fn sync_nodes(search_state: &mut SearchState) {
    let unsynced = search_state.nodes.saturating_sub(search_state.synced_nodes);
    if unsynced > 0 {
        search_state.shared_nodes.fetch_add(unsynced, Ordering::Relaxed);
    }
    search_state.synced_nodes = search_state.nodes;
}

/// Search `position` with the form compiled for its castling: orthodox
/// whenever `Position::castling_960` is false, as in every standard game, and
/// Chess960 otherwise (NET-1762). The flag is a property of the root
/// position's kings and castling rooks (`castling_needs_960`), independent of
/// the UCI_Chess960 option, and every position below the root shares it.
#[inline(never)]
pub fn iterative_deepening(position: &mut Position, max_depth: u8, search_state: &mut SearchState, start_depth: u8) -> Move {
    if position.castling_960 {
        iterative_deepening_c960::<true>(position, max_depth, search_state, start_depth)
    } else {
        iterative_deepening_c960::<false>(position, max_depth, search_state, start_depth)
    }
}

/// Out of line so each form stays one function of its own, as
/// `iterative_deepening` was, rather than both merging into the wrapper.
#[inline(never)]
pub fn iterative_deepening_c960<const C960: bool>(
    position: &mut Position,
    max_depth: u8,
    search_state: &mut SearchState,
    start_depth: u8,
) -> Move {
    debug_assert_eq!(position.castling_960, C960);
    search_state.correction.begin_root(position);
    search_state.start_time = Instant::now();
    search_state.budget_origin = search_state.start_time;
    search_state.last_completed_depth = 0;
    search_state.interrupted_best = None;
    // NOTE: the stop flag is NOT reset here. Each real `go` creates a fresh stop
    // flag (see cmd_go), so resetting here would race with a stop/quit/second-go
    // that arrived before this line ran, erasing the request and hanging the
    // engine in join(). Callers that reuse a stop flag across searches (cmd_go_sync,
    // the mvm self-play loop) reset it themselves before each call.
    // Advance the shared TT generation once per search - helper threads share
    // the table and must not bump it again
    if search_state.thread_id == 0 {
        search_state.hash_table.bump_version();
    }
    search_state.best_move_stability = 0;
    search_state.prev_best_move = 0;
    search_state.prev_score = 0;
    search_state.root_move_nodes.clear();
    // The game's castling rooks, for spelling castles in PV and bestmove output
    set_uci_notation_rooks(position.castle_rook_squares());

    // Initialize NNUE accumulator from root position
    if search_state.use_nnue {
        if let Some(ref net) = search_state.nnue_network {
            search_state.nnue_ply = 0;
            search_state.nnue_accumulators[0].compute(net, position);
            search_state.nnue_pieces[0] = position.pieces;
            search_state.nnue_computed[0] = true;
        }
    }

    let original_mover = position.mover;
    let all_moves = generate_moves_c960::<C960>(position);
    let mut legal_moves: MoveScoreList = Vec::with_capacity(all_moves.len());

    for m in all_moves {
        if m == search_state.ignore_root_move {
            continue;
        }
        // If searchmoves specified, only include those moves
        if let Some(ref search_moves) = search_state.search_moves {
            if !search_moves.contains(&m) {
                continue;
            }
        }
        let unmake = make_move_in_place_c960::<C960>(position, m);
        let legal = !is_check(position, original_mover);
        unmake_move_c960::<C960>(position, m, &unmake);
        if legal {
            legal_moves.push((m, -MATE_SCORE));
        }
    }

    // No legal moves = checkmate or stalemate, return null move
    if legal_moves.is_empty() {
        return 0;
    }

    // Single legal move: return immediately, no need to search
    if legal_moves.len() == 1 && search_state.time_management_active {
        return legal_moves[0].0;
    }

    // Tablebase probe at root: if ≤6 pieces, return best move immediately.
    // Only for real timed moves (time_management_active): a ponder or infinite
    // search must NOT return bestmove before ponderhit/stop, or thread 0 emits an
    // unsolicited bestmove (UCI violation / desync — e.g. Ponder + SyzygyPath on
    // Lichess into any ≤6-man position). Those searches fall through to the normal
    // search, which still handles the TB position correctly and respects stop.
    // Skipped on a very short clock (root_tb_probe_allowed). The lookup cannot be
    // interrupted, so it runs on its own thread with a deadline.
    if search_state.time_management_active && search_state.root_tb_probe_allowed && tablebase_available() && can_probe(position) {
        // The lookup may run until the hard limit less a reserve. If the tables
        // have not answered by then, the move is searched normally in the
        // reserve: the soft limit has usually passed already, so it moves to
        // the hard limit to give that search more than one iteration.
        let now = Instant::now();
        let to_hard_limit = search_state.end_time.saturating_duration_since(now);
        let reserve = min(to_hard_limit / 2, Duration::from_millis(TM_ROOT_TB_FALLBACK_RESERVE_MS));
        let wait = to_hard_limit - reserve;
        let probe = probe_root_move_until(position, now + wait);
        if probe == RootProbe::TimedOut {
            search_state.soft_time_limit = search_state.end_time;
            search_state.original_soft_time_limit = search_state.end_time;
            if search_state.thread_id == 0 {
                println!(
                    "info string root tablebase lookup did not answer in {} ms, searching instead",
                    wait.as_millis()
                );
            }
        }
        if let RootProbe::Move(uci_move, best_score) = probe {
            let best_move = crate::utils::hydrate_move_from_algebraic_move(position, uci_move);

            // Syzygy has no knowledge of the positions played before this root.
            // Never let the shortcut convert a theoretical win into an actual
            // threefold draw. Falling through gives the repetition-aware normal
            // search a chance to choose a different winning move.
            if best_move == 0
                || !legal_moves.iter().any(|(m, _)| *m == best_move)
                || (best_score > 0 && root_move_claims_threefold::<C960>(position, search_state, best_move))
            {
                // Fall through to normal search.
            } else {
                if search_state.thread_id == 0 {
                    println!(
                        "info depth 1 score cp {}{} pv {}",
                        best_score,
                        crate::utils::wdl_field(search_state, best_score),
                        uci_notation_move(best_move)
                    );
                }
                return best_move;
            }
        }
    }

    decay_history_tables(search_state);
    clear_killers(search_state);

    if search_state.history.is_empty() {
        search_state.history.push(position.zobrist_lock)
    }
    // A null-move boundary is scoped to one recursive null subtree and is
    // always restored on return. Defensive reset keeps a reused SearchState's
    // root history fully visible even after an interrupted prior search.
    search_state.repetition_history_start = 0;

    let mut aspiration_window = (-MAX_WINDOW, MAX_WINDOW);

    // Initialize with the first legal move so we always have a valid move to return
    // even if time expires before the first search iteration completes
    search_state.current_best = (pv_single(legal_moves[0].0), -MATE_SCORE);

    // A caller that reset `nodes` without `synced_nodes` must not underflow
    // the first sync
    search_state.synced_nodes = search_state.synced_nodes.min(search_state.nodes);

    // Ceiling for the cumulative soft-limit extension, fixed against the ORIGINAL
    // soft budget before any iteration can move it (NET-339). Without this the
    // per-iteration extensions compound until soft == hard.
    //
    // Stored on SearchState (NET-362): for a pondered search the soft limit here
    // is the 24h placeholder, so this initial value is meaningless — check_time!
    // rebases the ceiling on the REAL budget when ponderhit installs it.
    search_state.max_soft_time_limit = search_state.start_time
        + search_state
            .soft_time_limit
            .saturating_duration_since(search_state.start_time)
            .mul_f64(TM_MAX_EXTENSION_FACTOR);

    for iterative_depth in start_depth..=max_depth {
        //println!("Iterative depth {}", iterative_depth);
        let mut c = 0;
        // A fully returned fail-high is usable even if its wider retry stops.
        // Scope this to one iteration; never retain unfinished child results.
        let mut completed_fail_high: Option<(PathScore, u8)> = None;
        search_state.iterative_depth = iterative_depth;
        search_state.sel_depth = 0;
        // Cost of this iteration, used to predict whether the next one fits in
        // the soft budget. Includes any aspiration re-searches, which is what we
        // want - a re-search storm is exactly the case that overruns.
        let iteration_start = Instant::now();

        loop {
            //println!("Searching with aspiration window {} {} at [{}]", aspiration_window.0, aspiration_window.1, c);
            let aspire_best = start_search_c960::<C960>(position, &mut legal_moves, search_state, aspiration_window);
            if time_expired!(search_state) {
                // Every thread flushes its remaining nodes on this exit too,
                // not only the printing one (Codex review: helpers used to
                // drop up to 999 nodes here)
                sync_nodes(search_state);
                if let Some((result, sel_depth)) = completed_fail_high {
                    search_state.sel_depth = sel_depth;
                    send_info(search_state, iterative_depth, result.1, &result.0, InfoBound::Lower, false);
                    let best_move = result.0[0];
                    search_state.interrupted_best = Some(result);
                    emit_net365_diagnostic(search_state);
                    return best_move;
                }
                // Final line for the GUI's node/time totals. Reports the
                // last COMPLETED depth and its line and seldepth, never the
                // interrupted iteration's; principal line only, because the
                // MultiPV runner-ups live in the `pv` map that the interrupted
                // root loop was still overwriting.
                let (pv, score, completed) = (
                    search_state.current_best.0.clone(),
                    search_state.current_best.1,
                    search_state.last_completed_depth,
                );
                search_state.sel_depth = search_state.completed_sel_depth;
                send_info(search_state, completed, score, &pv, InfoBound::Exact, false);
                emit_net365_diagnostic(search_state);
                return search_state.current_best.0[0];
            }

            if aspire_best.1 > aspiration_window.0 && aspire_best.1 < aspiration_window.1 {
                //println!("Found a move within the aspiration window {} {}", algebraic_move_from_move(aspire_best.0[0]), aspire_best.1);
                search_state.current_best = aspire_best;
                search_state.last_completed_depth = iterative_depth;
                search_state.completed_sel_depth = search_state.sel_depth;
                //println!("Current best move is {} {}", algebraic_move_from_move(search_state.current_best.0[0]), search_state.current_best.1);
                break;
            } else {
                // Aspiration fail: report the bound the way Stockfish does,
                // but only on a search long enough for someone to be watching.
                // Fail-high shows the failing move's line as a lower bound;
                // fail-low shows the previous iteration's line with the new
                // upper bound, because nothing better is known yet.
                if search_state.start_time.elapsed().as_millis() >= INFO_BOUND_MIN_MS {
                    let failed_low = aspire_best.1 <= aspiration_window.0;
                    let (pv, bound) = if failed_low {
                        (search_state.current_best.0.clone(), InfoBound::Upper)
                    } else {
                        (aspire_best.0.clone(), InfoBound::Lower)
                    };
                    send_info(search_state, iterative_depth, aspire_best.1, &pv, bound, false);
                }
                let failed_high = aspire_best.1 >= aspiration_window.1;
                if failed_high && search_state.multi_pv == 1 && aspire_best.1 > search_state.current_best.1 {
                    completed_fail_high = Some((aspire_best.clone(), search_state.sel_depth));
                } else {
                    // A completed fail-low supersedes any earlier lower bound.
                    // Do not reuse a result contradicted by a later attempt.
                    completed_fail_high = None;
                }
                c += 1;
                if c == ASPIRATION_RADIUS.len() {
                    aspiration_window = (-MAX_WINDOW, MAX_WINDOW);
                } else if aspire_best.1 <= aspiration_window.0 {
                    aspiration_window.0 = max(-MAX_WINDOW, aspiration_window.0 - tune::ASPIRATION_RADIUS(c));
                } else if failed_high {
                    aspiration_window.1 = min(MAX_WINDOW, aspiration_window.1 + tune::ASPIRATION_RADIUS(c));
                }
                if failed_high {
                    // NET-1190 / NET-1241: start_search returned as soon as this
                    // move beat beta; search it first on the retry.
                    rotate_root_move_to_front(&mut legal_moves, aspire_best.0[0]);
                }
                //println!("New aspiration window {} {}", aspiration_window.0, aspiration_window.1);
            };
        }

        legal_moves.sort_by(|(_, a), (_, b)| b.cmp(a));
        for mv in legal_moves.iter_mut() {
            mv.1 = -MATE_SCORE;
        }
        search_state.root_moves.clone_from(&legal_moves);

        if search_state.multi_pv == 1 {
            aspiration_window = (
                search_state.current_best.1 - tune::ASPIRATION_RADIUS(0),
                search_state.current_best.1 + tune::ASPIRATION_RADIUS(0),
            );
        }

        // The one line per completed iteration, from the move the search
        // actually believes in (NET-1244)
        let (pv, score) = (search_state.current_best.0.clone(), search_state.current_best.1);
        send_info(search_state, iterative_depth, score, &pv, InfoBound::Exact, true);

        // Time management decisions (thread 0 only)
        if search_state.time_management_active && search_state.thread_id == 0 && iterative_depth >= TM_MIN_DEPTH_FOR_TM {
            let current_move = search_state.current_best.0[0];
            let current_score = search_state.current_best.1;

            // Track best move stability
            if current_move == search_state.prev_best_move {
                search_state.best_move_stability = search_state.best_move_stability.saturating_add(1);
            } else {
                search_state.best_move_stability = 0;
            }

            // Track score drop
            let score_dropped = search_state.prev_score - current_score > TM_SCORE_DROP_THRESHOLD && search_state.prev_score != 0;

            let best_move_changed = search_state.prev_best_move != 0 && current_move != search_state.prev_best_move;

            search_state.prev_best_move = current_move;
            search_state.prev_score = current_score;

            let now = Instant::now();
            // NET-1759 TMNODE: scale the soft budget by the best move's node share.
            let node_factor = node_factor_for(search_state, current_move);

            // Early stop: stable best move and past soft limit
            if search_state.best_move_stability >= TM_STABILITY_THRESHOLD && now >= current_soft_limit(search_state, node_factor) {
                crate::types::set_stop_reason(&search_state.stop_reason, crate::types::StopReason::SoftDeadline);
                set_stop(&search_state.stop, true);
                break;
            }

            // Extend soft limit when best move changed
            if best_move_changed && now < search_state.end_time {
                let remaining_soft = search_state.soft_time_limit.saturating_duration_since(now);
                let extension = remaining_soft.mul_f64(TM_INSTABILITY_EXTEND - 1.0);
                let extended = search_state.soft_time_limit + extension;
                search_state.soft_time_limit = min(min(extended, search_state.max_soft_time_limit), search_state.end_time);
            }

            // Extend soft limit on score drop
            if score_dropped && now < search_state.end_time {
                let remaining_soft = search_state.soft_time_limit.saturating_duration_since(now);
                let extension = remaining_soft.mul_f64(TM_SCORE_DROP_EXTEND - 1.0);
                let extended = search_state.soft_time_limit + extension;
                search_state.soft_time_limit = min(min(extended, search_state.max_soft_time_limit), search_state.end_time);
            }

            // Past soft limit (possibly extended, then node-scaled) — stop
            if now >= current_soft_limit(search_state, node_factor) {
                crate::types::set_stop_reason(&search_state.stop_reason, crate::types::StopReason::SoftDeadline);
                set_stop(&search_state.stop, true);
                break;
            }
        }

        // Predictive iteration cutoff (NET-339). Everything above only decides
        // whether we are ALREADY past the soft limit; none of it can stop an
        // iteration once it has begun, because check_time!/time_expired! test
        // end_time (the hard limit) and nothing tests soft_time_limit inside the
        // search. So an iteration started just under the soft limit runs to the
        // hard limit instead - ~4.2x the intended budget. That is what lost games
        // on the clock. Predict the next iteration from the cost of this one and
        // decline to start it if it cannot finish in time.
        //
        // Deliberately not gated on TM_MIN_DEPTH_FOR_TM: shallow iterations cost
        // microseconds, so the prediction cannot fire early enough to matter, and
        // current_best always holds a legal move from before the loop.
        if search_state.time_management_active && search_state.thread_id == 0 {
            let now = Instant::now();
            let last_iteration = now.saturating_duration_since(iteration_start);
            let node_factor = node_factor_for(search_state, search_state.current_best.0[0]);
            let remaining_to_soft = current_soft_limit(search_state, node_factor).saturating_duration_since(now);
            if !next_iteration_fits(last_iteration, remaining_to_soft, TM_ITERATION_GROWTH) {
                crate::types::set_stop_reason(&search_state.stop_reason, crate::types::StopReason::Predictor);
                set_stop(&search_state.stop, true);
                break;
            }
        }

        // Sync local node count to the shared counter
        sync_nodes(search_state);
    }

    // Final sync of any remaining nodes
    sync_nodes(search_state);

    // Return the move whose score was actually validated, not whichever sorts
    // first (NET-610 review). These agree today - a probe over bench and the
    // whole suite found no divergence - but only by an invariant nothing
    // enforces: current_best takes the maximum mv.1, and the sort orders by
    // mv.1, so index 0 happens to be the same move.
    //
    // Root PVS makes that coupling fragile. mv.1 is now heterogeneous: an exact
    // score for the first move and for any scout that was re-searched, a
    // fail-low bound for every scout that was not. Sorting exact scores against
    // bounds is already only approximately meaningful for move ordering, which
    // is a use that tolerates being wrong. Choosing the returned move is not.
    //
    // The time-expiry path a few lines up also returns current_best (or, since
    // NET-1291, a completed root fail-high retained from this iteration, which
    // it records in `interrupted_best`), so this also removes a state/return
    // mismatch between the two exits.
    emit_net365_diagnostic(search_state);
    search_state.current_best.0[0]
}

#[inline(never)]
pub fn start_search(position: &mut Position, legal_moves: &mut MoveScoreList, search_state: &mut SearchState, window: Window) -> PathScore {
    if position.castling_960 {
        start_search_c960::<true>(position, legal_moves, search_state, window)
    } else {
        start_search_c960::<false>(position, legal_moves, search_state, window)
    }
}

pub fn start_search_c960<const C960: bool>(
    position: &mut Position,
    legal_moves: &mut MoveScoreList,
    search_state: &mut SearchState,
    window: Window,
) -> PathScore {
    let mut current_best: PathScore = (pv_single(legal_moves[0].0), window.0);
    let hash_mask = search_state.hash_table.mask();
    let mut first_root_move = true;

    for mv in legal_moves {
        let nodes_before = search_state.nodes;
        let unmake = make_move_nnue_c960::<C960>(position, mv.0, search_state);
        prefetch_hash(position, search_state, hash_mask); // Prefetch child position's hash entry
        search_state.history.push(position.zobrist_lock);

        // Principal-variation search at the root (NET-610). Before this, every
        // root child got the full aspiration window, which made each of them a
        // PV node - and since a PV node's first child also gets a full window,
        // the whole principal variation was searched with `scouting == false`
        // and therefore with razoring, null-move, probcut, multicut and the
        // futility prunes all switched off. That is a very expensive way to
        // protect the PV: it cost about 12% of the tree.
        //
        // Scouting the non-first root moves exposed a pre-existing unsoundness
        // rather than creating one - see the razoring note in RAZOR_MAX_DEPTH.
        let mut path_score = if first_root_move {
            search_c960::<C960>(
                position,
                search_state.iterative_depth - 1,
                1,
                (-window.1, -current_best.1),
                search_state,
                false,
                0,
                None,
            )
        } else {
            // Null window around the current best. Note the asymmetry: from
            // the child's point of view this is a fail-LOW test. The child
            // returns the negated score, so "this root move beats the current
            // best" means the child scored at or below its own alpha.
            let scout = search_c960::<C960>(
                position,
                search_state.iterative_depth - 1,
                1,
                (-current_best.1 - 1, -current_best.1),
                search_state,
                false,
                0,
                None,
            );
            if -scout.1 > current_best.1 {
                search_c960::<C960>(
                    position,
                    search_state.iterative_depth - 1,
                    1,
                    (-window.1, -current_best.1),
                    search_state,
                    false,
                    0,
                    None,
                )
            } else {
                scout
            }
        };
        first_root_move = false;
        path_score.1 = -path_score.1;

        search_state.history.pop();
        unmake_move_nnue_c960::<C960>(position, mv.0, &unmake, search_state);
        let spent = search_state.nodes.saturating_sub(nodes_before);
        record_root_move_nodes(search_state, mv.0, spent);
        mv.1 = path_score.1;

        search_state.pv.insert(mv.0, (pv_prepend(mv.0, &path_score.0), mv.1));

        if mv.1 > current_best.1 && time_remains!(search_state.end_time) {
            current_best = (pv_prepend(mv.0, &path_score.0), mv.1);
        }

        if time_expired!(search_state) {
            return current_best;
        }

        // NET-1190 / NET-1241: a root move that reaches the aspiration beta
        // ends this attempt. iterative_deepening widens beta and searches
        // again with this move first, so scouting the remaining moves against
        // a bound the window cannot contain would only produce results the
        // retry discards. A full window (multi-PV, or the final widening)
        // cannot fail high, so the exit is confined to single-PV aspiration
        // attempts.
        if mv.1 >= window.1 && window.1 < MAX_WINDOW {
            return current_best;
        }
    }
    current_best
}

/// NET-1190: after a root fail-high, put the failing move first for the retry
/// without disturbing the relative order of the others. The partially searched
/// list must not be sorted by score: entries the attempt never reached still
/// hold scores from an earlier attempt or the previous iteration.
pub fn rotate_root_move_to_front(legal_moves: &mut MoveScoreList, m: Move) {
    if let Some(index) = legal_moves.iter().position(|(candidate, _)| *candidate == m) {
        legal_moves[..=index].rotate_right(1);
    }
}

pub fn clear_killers(search_state: &mut SearchState) {
    for i in 0..MAX_DEPTH as usize {
        search_state.mate_killer[i] = 0;
        for j in 0..2 {
            search_state.killer_moves[i][j] = 0;
        }
    }
}

pub fn clear_history_table(search_state: &mut SearchState) {
    for piece in search_state.history_moves.iter_mut() {
        for from_sq in piece.iter_mut() {
            from_sq.fill(0);
        }
    }

    // Clear countermove history table
    for prev_piece in search_state.countermove_history.iter_mut() {
        for prev_to in prev_piece.iter_mut() {
            for curr_piece in prev_to.iter_mut() {
                curr_piece.fill(0);
            }
        }
    }

    // Clear followup history table
    for prev_piece in search_state.followup_history.iter_mut() {
        for prev_to in prev_piece.iter_mut() {
            for curr_piece in prev_to.iter_mut() {
                curr_piece.fill(0);
            }
        }
    }

    // Clear capture history table
    for attacker in &mut search_state.capture_history {
        for victim in attacker {
            victim.fill(0);
        }
    }

    // Clear eval-correction tables (they persist across searches otherwise -
    // the EMA re-converges within a game but must not leak between games)
    search_state.correction.clear();
    for side in search_state.correction_history.iter_mut() {
        side.fill(0);
    }
}

/// Countermoves are the one move-ordering table with no reset at all: the
/// history tables are decayed per search and cleared per game, the killers are
/// cleared per search, but a countermove learned in the first game is still
/// steering move ordering in the fiftieth.
///
/// `clear_history_table` still does not touch it, but the policy above changed
/// with NET-372. Now that thread 0's tables are actually written back to the
/// master, `cmd_ucinewgame` calls this explicitly, so countermoves persist
/// within a game and are cleared between games.
///
/// That is deliberate: NET-372 introduces the persistence, and letting it also
/// leak across games would mean the strength match measures within-game
/// carry-over and uncontrolled, order-dependent cross-game state at the same
/// time. Bounding it to one game keeps the match answering one question.
///
/// The sync path used by `bench` deliberately does NOT call this from
/// `ucinewgame` - `bench` clears countermoves itself, per position - so the
/// deterministic signature is unaffected. Clearing costs about 12% more nodes
/// on `bench`, which runs sixteen unrelated positions and so pays the
/// cold-table price fifteen times over.
///
/// Whether a real match would rather keep the warm table ACROSS games is still
/// open (NET-396); that ticket can test removing this reset, separately.
///
/// Self-play datagen calls this per game regardless, because there the warmth
/// is a liability: it makes a game's labels depend on which *other* games that
/// worker happened to be handed, which is both a reproducibility hole and a
/// source of label noise.
pub fn clear_countermoves(search_state: &mut SearchState) {
    for prev_piece in search_state.countermoves.iter_mut() {
        prev_piece.fill(0);
    }
}

/// Halve every history table at the start of a search: old signal decays but
/// still seeds move ordering for the early iterations of the next search
#[inline(always)]
fn decay_history_tables(search_state: &mut SearchState) {
    for piece in search_state.history_moves.iter_mut() {
        for from_sq in piece.iter_mut() {
            for entry in from_sq.iter_mut() {
                *entry /= 2;
            }
        }
    }
    for prev_piece in search_state.countermove_history.iter_mut() {
        for prev_to in prev_piece.iter_mut() {
            for curr_piece in prev_to.iter_mut() {
                for entry in curr_piece.iter_mut() {
                    *entry /= 2;
                }
            }
        }
    }
    for prev_piece in search_state.followup_history.iter_mut() {
        for prev_to in prev_piece.iter_mut() {
            for curr_piece in prev_to.iter_mut() {
                for entry in curr_piece.iter_mut() {
                    *entry /= 2;
                }
            }
        }
    }
    for attacker in &mut search_state.capture_history {
        for victim in attacker {
            for entry in victim.iter_mut() {
                *entry /= 2;
            }
        }
    }
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
pub fn store_hash_entry(
    position: &Position,
    height: u8,
    existing_height: u8,
    existing_version: u32,
    bound: BoundType,
    movescore: MoveScore,
    search_state: &mut SearchState,
    ply: u8,
    hash_index: usize,
    static_eval: Score,
) {
    let table_version = search_state.hash_table.version();
    // Replace when at least as deep, or when the incumbent is from an older
    // search (real aging - stale entries no longer block stores forever)
    if height >= existing_height || table_version != existing_version {
        search_state.hash_table.store(
            hash_index,
            HashEntry {
                // adjust any mate score so that the score appears calculated as if this ply were the root
                score: match movescore.1 {
                    x if x > MATE_START => movescore.1 + ply as Score,
                    x if x < -MATE_START => movescore.1 - ply as Score,
                    _ => movescore.1,
                },
                version: table_version,
                height,
                mv: movescore.0,
                bound,
                lock: position.zobrist_lock,
                static_eval,
            },
        );
    }
}

#[inline(always)]
fn total_material_value(position: &Position) -> Score {
    let piece_material = piece_material(position, WHITE) + piece_material(position, BLACK);
    let pawn_material = pawn_material(position, WHITE) + pawn_material(position, BLACK);
    piece_material + pawn_material
}

#[inline(always)]
fn is_end_game(position: &Position) -> bool {
    total_material_value(position) < ROOK_VALUE_AVERAGE * 4
}

#[inline(always)]
pub fn draw_value(position: &Position, search_state: &SearchState) -> Score {
    if is_end_game(position) {
        0
    } else {
        search_state.contempt
    }
}

/// Check if a move is a pawn push to the 7th rank (about to promote)
/// This is worth extending as promotions are game-changing
#[inline(always)]
pub fn is_pawn_push_to_7th(position: &Position, m: Move) -> bool {
    // Square layout: h1=0, a1=7, h2=8, ..., a8=63
    // 7th rank (white): 48-55, 2nd rank (black): 8-15
    let piece = m & PIECE_MASK_FULL;
    if piece != PIECE_MASK_PAWN {
        return false;
    }
    let to_sq = to_square_part(m);
    if position.mover == WHITE {
        (48..=55).contains(&to_sq) // 7th rank for white
    } else {
        (8..=15).contains(&to_sq) // 2nd rank for black
    }
}

/// Check if a move is a passed pawn push (passed pawn advancing to 5th rank or beyond)
/// Passed pawns are critical in endgames and worth extending
/// Extends for advanced passed pawns (5th/6th for white, 3rd/4th for black)
/// Note: 7th rank (white) / 2nd rank (black) already gets extension via is_pawn_push_to_7th
#[inline(always)]
pub fn is_passed_pawn_push(position: &Position, m: Move) -> bool {
    let piece = m & PIECE_MASK_FULL;
    if piece != PIECE_MASK_PAWN {
        return false;
    }

    let from_sq = from_square_part(m) as i8;
    let to_sq = to_square_part(m);

    // Extend for pawns reaching 5th or 6th rank (7th already gets extension separately)
    // White 5th rank: squares 32-39, 6th rank: 40-47
    // Black 4th rank: squares 24-31, 3rd rank: 16-23
    let is_advanced = if position.mover == WHITE {
        (32..=47).contains(&to_sq) // 5th or 6th rank for white
    } else {
        (16..=31).contains(&to_sq) // 3rd or 4th rank for black
    };

    if !is_advanced {
        return false;
    }

    // Check if this pawn is passed
    // A pawn is passed if there are no enemy pawns on the same file or adjacent files ahead of it
    let white_pawns = position.pieces[WHITE as usize].pawn_bitboard;
    let black_pawns = position.pieces[BLACK as usize].pawn_bitboard;

    // Calculate pawn attacks for blocking detection
    let white_pawn_attacks = ((white_pawns & !FILE_A_BITS) << 9) | ((white_pawns & !FILE_H_BITS) << 7);
    let black_pawn_attacks = ((black_pawns & !FILE_A_BITS) >> 7) | ((black_pawns & !FILE_H_BITS) >> 9);

    let pawn_bit = bit(from_sq);

    if position.mover == WHITE {
        // Check if this white pawn is passed
        // Passed = no black pawns or attacks ahead on same/adjacent files
        let blockers = south_fill(black_pawns | black_pawn_attacks | (white_pawns >> 8));
        (pawn_bit & !blockers) != 0
    } else {
        // Check if this black pawn is passed
        let blockers = north_fill(white_pawns | white_pawn_attacks | (black_pawns << 8));
        (pawn_bit & !blockers) != 0
    }
}

#[inline(always)]
pub fn null_move_reduced_depth(depth: u8, eval_above_beta: Score) -> u8 {
    // Base reduction plus a depth term. For obvious fail-high candidates,
    // search up to two plies less: conservative relative to the larger
    // eval-scaled reductions used by Stockfish/Ethereal/Berserk. (The failed
    // null search no longer feeds threat detection: LMR_THREAT_TERM is off.)
    let eval_reduction = (eval_above_beta.max(0) / 200).min(2) as u8;
    let reduction = tune::NULL_MOVE_REDUCE_DEPTH_BASE() + depth / 6 + eval_reduction;
    depth.saturating_sub(1 + reduction).max(1)
}

/// Prefetch the hash entry for the current position
/// Call this right after making a move to hide memory latency
#[inline(always)]
fn prefetch_hash(position: &Position, search_state: &SearchState, hash_mask: u64) {
    let index = (position.zobrist_lock as u64 & hash_mask) as usize;
    search_state.hash_table.prefetch(index);
}

#[allow(clippy::too_many_arguments)]
#[inline(never)]
pub fn search(
    position: &mut Position,
    depth: u8,
    ply: u8,
    window: Window,
    search_state: &mut SearchState,
    on_null_move: bool,
    excluded_move: Move,
    known_in_check: Option<bool>,
) -> PathScore {
    if position.castling_960 {
        search_c960::<true>(
            position,
            depth,
            ply,
            window,
            search_state,
            on_null_move,
            excluded_move,
            known_in_check,
        )
    } else {
        search_c960::<false>(
            position,
            depth,
            ply,
            window,
            search_state,
            on_null_move,
            excluded_move,
            known_in_check,
        )
    }
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
pub fn search_c960<const C960: bool>(
    position: &mut Position,
    depth: u8,
    ply: u8,
    window: Window,
    search_state: &mut SearchState,
    on_null_move: bool,
    excluded_move: Move, // For singular extension search: skip this move (0 = no exclusion)
    // Whether the side to move is in check, when the caller already knows it
    // (NET-355): the parent's gives_check IS the child's in_check, so passing
    // it down saves a redundant is_check at nearly every node entry.
    known_in_check: Option<bool>,
) -> PathScore {
    debug_assert_eq!(position.castling_960, C960);
    // Check stop flag at TOP before any moves are made - safe to return here
    if is_stopped(&search_state.stop) {
        return (pv_single(0), 0);
    }

    check_time!(search_state);
    if is_stopped(&search_state.stop) {
        return (pv_single(0), 0);
    }

    if ply > search_state.sel_depth {
        search_state.sel_depth = ply;
    }

    if is_draw_c960::<C960>(position, search_state, ply) {
        search_state.nodes += 1;
        return (pv_single(0), draw_value(position, search_state));
    }

    // Prevent stack overflow and array out of bounds at extreme depths
    if ply >= MAX_DEPTH {
        let eval = evaluate_position(position, search_state);
        return (
            pv_single(0),
            apply_eval_noise(eval, position.zobrist_lock as u64, search_state.eval_noise),
        );
    }

    // NOTE: Tablebase probing during search is disabled for performance.
    // The position_to_chess() conversion is too expensive to call at every node.
    // Instead, we probe DTZ at the root level in iterative_deepening to select
    // the best move in TB positions.

    let scouting = window.1 - window.0 == 1;

    if depth == 0 {
        return quiesce_c960::<C960>(position, MAX_QUIESCE_DEPTH, ply, window, search_state, known_in_check);
    }

    search_state.nodes += 1;

    let mut alpha = window.0;
    let mut beta = window.1;

    // Mate distance pruning: tighten bounds based on ply
    alpha = max(alpha, -MATE_SCORE + ply as Score);
    beta = min(beta, MATE_SCORE - ply as Score - 1);
    if alpha >= beta {
        return (pv_single(0), alpha);
    }

    let mut legal_move_count = 0;
    // Children actually searched at THIS node (NET-493). Distinct from
    // legal_move_count, which increments before alpha/LMP pruning.
    let mut children_here: u32 = 0;
    let mut children_here_by_kind = [0u32; 3];
    let mut hash_flag = Upper;
    let mut best_pathscore: PathScore = (pv_single(0), -MATE_SCORE);

    let hash_mask = search_state.hash_table.mask();
    let hash_index: usize = (position.zobrist_lock as u64 & hash_mask) as usize;
    // Checksum-verified probe: None on miss, foreign entry, or torn write
    // Reuse the same words for replacement metadata, including on a key miss.
    let (probed_entry, (hash_height, hash_version, slot_occupied)) =
        search_state.hash_table.probe_with_meta(hash_index, position.zobrist_lock);
    // Track hash entry info for singular extension (needed even if depth isn't sufficient for cutoff)
    search_state.tt_probes += 1;
    match probed_entry {
        Some(e) => {
            search_state.tt_hits += 1;
            if e.height >= depth {
                search_state.tt_deep_enough += 1;
            }
        }
        // Occupied by a different position - the slot exists, the entry we
        // wanted is gone. Distinguishes "table too small / bad replacement"
        // from "genuinely never searched this".
        None if slot_occupied => search_state.tt_slot_taken += 1,
        None => {}
    }

    let hash_entry_height = probed_entry.map_or(0, |e| e.height);
    let hash_entry_bound = probed_entry.map_or(Upper, |e| e.bound);
    // Stored score adjusted to the current ply (same rule as the cutoff path
    // below); anchors the singular verification window (NET-1193).
    let hash_entry_score = probed_entry.map_or(0, |e| match e.score {
        s if s > MATE_START => s - ply as Score,
        s if s < -MATE_START => s + ply as Score,
        s => s,
    });
    let hash_move = if let Some(hash_entry) = probed_entry {
        // Adjust any mate score so that the score appears calculated from the current root rather than the root when the position was stored
        // When we found the mate, we set the score to reflect the distance from the root, and then, when we stored the score in the TT, we
        // adjusted it again such that it represented the distance from the root at which it was stored - e.g. we found it at ply 7, and wound
        // up needing to store that score when it went back up to ply 5, so we adjusted it so it looked like it was found at ply 2.
        // In other words, we marked it as a mate in 7 plies (99.93) when we found it (even though it's already mate), but if we need to store it in the
        // has table at ply 5, we should record it as a mate in two plies (99.98).
        // Now that we are retrieving it, we need to adjust it for the current ply. Following the previous example, if the current ply is 10, then
        // we adjust the score to make it look like it was found at ply 12.
        let score = match hash_entry.score {
            s if s > MATE_START => s - ply as Score,
            s if s < -MATE_START => s + ply as Score,
            s => s,
        };

        // Skip hash cutoffs during singular extension search - the hash entry's score
        // includes the excluded move's contribution, so we can't use it for cutoffs.
        // NET-1700: this block returns a score or narrows alpha/beta only at
        // null-window (scout) nodes, as in essentially every stronger engine.
        // At a PV node (incoming window wider than one) it can neither
        // terminate the node nor narrow its window; the entry's move, static
        // eval and singular metadata are still used below. The returns before
        // this block (stop, draw, max-ply, quiescence handoff, mate distance
        // pruning) are unchanged and still apply at every node type.
        if excluded_move == 0 && scouting && hash_entry.height >= depth {
            if hash_entry.bound == Exact {
                search_state.hash_hits_exact += 1;
                // The checksum rules out torn entries, but a TT move still
                // never enters the PV unverified
                let pv_mv = if hash_entry.mv != 0 && verify_move_c960::<C960>(position, hash_entry.mv) {
                    hash_entry.mv
                } else {
                    0
                };
                return (pv_single(pv_mv), score);
            }
            if hash_entry.bound == Lower && score > alpha {
                alpha = score;
            }
            if hash_entry.bound == Upper && score < beta {
                beta = score
            }
            if alpha >= beta {
                let pv_mv = if hash_entry.mv != 0 && verify_move_c960::<C960>(position, hash_entry.mv) {
                    hash_entry.mv
                } else {
                    0
                };
                return (pv_single(pv_mv), score);
            }
        }
        hash_entry.mv
    } else if slot_occupied {
        search_state.hash_clashes += 1;
        0
    } else {
        0
    };

    let in_check = known_in_check.unwrap_or_else(|| is_check(position, position.mover));

    // Static eval for this node (correction-history adjusted), recorded per
    // ply so descendants can compute the improving flag; there is no
    // meaningful static eval while in check
    // Raw static eval, reused from the TT when this slot already holds one.
    // static_eval is depth-independent, so it is valid even when the entry's
    // height was too shallow to permit a score cutoff above.
    let raw_static_eval: Score = if in_check {
        STATIC_EVAL_NONE
    } else {
        match probed_entry {
            Some(e) if e.static_eval != STATIC_EVAL_NONE => e.static_eval,
            _ => evaluate_position(position, search_state),
        }
    };

    let lazy_eval: Score = if in_check {
        -Score::MAX
    } else {
        // Correction history is re-applied on every read rather than cached, so
        // a stale correction from an earlier search can never be resurrected.
        if search_state.correction.enabled() {
            crate::correction::corrected(raw_static_eval, search_state.correction.value(position))
        } else {
            raw_static_eval + eval_correction(position, search_state)
        }
    };
    search_state.eval_stack[ply as usize] = lazy_eval;

    // Improving: our static eval is better than it was 2 plies ago (same side
    // to move); fall back 4 plies when 2 back was in check, default true when
    // unknown so pruning stays conservative
    let improving = if in_check {
        false
    } else if ply >= 2 && search_state.eval_stack[ply as usize - 2] != -Score::MAX {
        lazy_eval > search_state.eval_stack[ply as usize - 2]
    } else if ply >= 4 && search_state.eval_stack[ply as usize - 4] != -Score::MAX {
        lazy_eval > search_state.eval_stack[ply as usize - 4]
    } else {
        true
    };

    if excluded_move == 0 && scouting && depth <= tune::BETA_PRUNE_MAX_DEPTH() && !in_check && beta.abs() < MATE_START {
        // An improving eval supports the fail-high conclusion, so a smaller
        // margin suffices; when not improving demand more
        let margin = tune::BETA_PRUNE_MARGIN_PER_DEPTH() * (depth as Score - improving as Score);
        if lazy_eval - margin >= beta {
            return (pv_single(0), lazy_eval - margin);
        }
    }

    // Razoring: at very shallow depth a static eval far below alpha usually means
    // the node is hopeless. Verify with quiescence (which sees captures/checks the
    // static eval misses) and only fail low if qsearch agrees - an unverified cut
    // here would drop real tactics.
    if scouting && !in_check && depth <= RAZOR_MAX_DEPTH && alpha.abs() < MATE_START && excluded_move == 0 {
        let razor_margin = tune::RAZOR_MARGINS(depth as usize);
        if lazy_eval + razor_margin < alpha {
            // This block is !in_check-gated, so the verification qsearch knows
            // its in_check exactly
            let q_score = quiesce_c960::<C960>(position, MAX_QUIESCE_DEPTH, ply, (alpha - 1, alpha), search_state, Some(false)).1;
            if is_stopped(&search_state.stop) {
                return (pv_single(0), 0);
            }
            if q_score < alpha {
                return (pv_single(0), q_score);
            }
        }
    }

    let alpha_prune_flag =
        if excluded_move == 0 && depth <= ALPHA_PRUNE_MARGINS.len() as u8 && scouting && !in_check && alpha.abs() < MATE_START {
            lazy_eval + tune::ALPHA_PRUNE_MARGINS(depth as usize - 1) < alpha
        } else {
            false
        };

    // NET-1194 ablation switch: the pre-bundle threat flag (a null move that
    // fails by more than a piece) takes one ply off every quiet reduction at
    // this node while LMR_THREAT_TERM is on
    let mut threat_detected = false;

    if excluded_move == 0 && !on_null_move && scouting && depth >= tune::NULL_MOVE_MIN_DEPTH() && null_move_material(position) && !in_check
    {
        if search_state.correction.enabled() {
            search_state.correction.push_null(position);
        }
        let old_ep = make_null_move(position);
        let old_repetition_history_start = search_state.repetition_history_start;
        search_state.repetition_history_start = search_state.history.len();
        // No real previous move exists for the null-move child's countermove context
        search_state.ply_move[ply as usize] = 0;
        // A null move is not a legal game move, so positions before it cannot
        // participate in a repetition inside this subtree. Remember the first
        // history slot after the null rather than pushing a synthetic lock.

        let score = -search_c960::<C960>(
            position,
            null_move_reduced_depth(depth, lazy_eval - beta),
            ply + 1,
            (-beta, (-beta) + 1),
            search_state,
            true,
            0,
            // After a null move the side to move is the side that did NOT just
            // move in the (legality-checked) parent, which cannot be in check
            Some(false),
        )
        .1;

        search_state.repetition_history_start = old_repetition_history_start;
        unmake_null_move(position, old_ep);
        if search_state.correction.enabled() {
            search_state.correction.unmake();
        }

        if is_stopped(&search_state.stop) {
            return (pv_single(0), 0);
        }

        if score >= beta {
            return (pv_single(0), beta);
        }
        if LMR_THREAT_TERM && score < alpha - tune::THREAT_EXTENSION_MARGIN() {
            threat_detected = true;
        }
    }

    // Probcut: at high depth, do a shallow search with raised beta
    // If a capture fails high, the position is probably winning and can be cut
    if excluded_move == 0 && scouting && !in_check && depth >= tune::PROBCUT_MIN_DEPTH() && beta.abs() < MATE_START {
        let probcut_beta = beta + tune::PROBCUT_MARGIN();
        let probcut_depth = depth - tune::PROBCUT_DEPTH_REDUCTION();

        // Generate captures and try them at reduced depth
        let captures = generate_captures(position);
        for &m in &captures {
            // Only try captures with non-negative SEE
            if static_exchange_evaluation(position, m) < 0 {
                continue;
            }

            let old_mover = position.mover;
            let unmake = make_move_nnue_c960::<C960>(position, m, search_state);
            prefetch_hash(position, search_state, hash_mask);
            search_state.ply_move[ply as usize] = m;

            if !is_check(position, old_mover) {
                // Real-move child: push the lock like every other recursion
                // does, or this subtree cannot see repetitions correctly and
                // the position is absent from the stack throughout (NET-367)
                search_state.history.push(position.zobrist_lock);
                let score = -search_c960::<C960>(
                    position,
                    probcut_depth,
                    ply + 1,
                    (-probcut_beta, -probcut_beta + 1),
                    search_state,
                    false,
                    0,
                    None,
                )
                .1;
                search_state.history.pop();

                unmake_move_nnue_c960::<C960>(position, m, &unmake, search_state);

                if is_stopped(&search_state.stop) {
                    return (pv_single(0), 0);
                }

                if score >= probcut_beta {
                    return (pv_single(0), beta);
                }
            } else {
                unmake_move_nnue_c960::<C960>(position, m, &unmake, search_state);
            }
        }
    }

    // Multi-cut: at high depth, if multiple moves fail high at shallow depth,
    // the position is probably good and can be cut
    if excluded_move == 0 && scouting && !in_check && depth >= MULTICUT_MIN_DEPTH && beta.abs() < MATE_START {
        let multicut_depth = depth - MULTICUT_DEPTH_REDUCTION;
        let mut fail_high_count: u8 = 0;

        // Generate and score captures for multi-cut
        let captures = generate_captures(position);
        let enemy = &position.pieces[opponent!(position.mover) as usize];
        let mut scored_captures: MoveScoreArray = MoveScoreArray::new();
        for &m in &captures {
            scored_captures.push((m, score_move(position, m, search_state, ply as usize, enemy)));
        }

        // Sort by score descending to try best captures first
        scored_captures.sort_by_key(|b| std::cmp::Reverse(b.1));

        for (m, _) in scored_captures.iter().take(MULTICUT_MOVES_TO_TRY as usize) {
            let old_mover = position.mover;
            let unmake = make_move_nnue_c960::<C960>(position, *m, search_state);
            prefetch_hash(position, search_state, hash_mask);
            search_state.ply_move[ply as usize] = *m;

            if !is_check(position, old_mover) {
                // Real-move child: see the probcut note above (NET-367)
                search_state.history.push(position.zobrist_lock);
                let score = -search_c960::<C960>(position, multicut_depth, ply + 1, (-beta, -beta + 1), search_state, false, 0, None).1;
                search_state.history.pop();

                unmake_move_nnue_c960::<C960>(position, *m, &unmake, search_state);

                if is_stopped(&search_state.stop) {
                    return (pv_single(0), 0);
                }

                if score >= beta {
                    fail_high_count += 1;
                    if fail_high_count >= MULTICUT_REQUIRED_CUTOFFS {
                        return (pv_single(0), beta);
                    }
                }
            } else {
                unmake_move_nnue_c960::<C960>(position, *m, &unmake, search_state);
            }
        }
    }

    let mut scout_search = false;

    // NET-1187: a singular-verification search must not search the move it is
    // meant to exclude. The TT probe inside the verification call returns the
    // same entry, so hash_move == excluded_move here; only the generated move
    // lists were being filtered before, and the excluded move was searched
    // first through this path at every verification.
    let verified_hash_move = hash_move != 0 && hash_move != excluded_move && verify_move_c960::<C960>(position, hash_move);

    // Check extension: extend by 1 ply when in check
    let check_extension: u8 = if in_check && (ply as u16) < (search_state.iterative_depth as u16) * 2 {
        1
    } else {
        0
    };
    let real_depth = depth + check_extension;

    // Try hash move first if valid
    // Singular extension: determine if hash move is much better than alternatives
    // Only apply when:
    // - Hash move is valid
    // - Not in check (check extension handles that)
    // - Depth is sufficient (overhead of singular search not worth it at low depth)
    // - Hash entry has sufficient depth (reliable information)
    // - Hash entry has a Lower or Exact bound (its score is a lower bound for the hash move)
    // - Not already in a singular search (excluded_move == 0)
    // - Not searching for mate, and not too deep in an extension chain
    let singular_extension: i8 = if verified_hash_move
        && !in_check
        && depth >= tune::SINGULAR_EXTENSION_MIN_DEPTH()
        && hash_entry_height >= depth.saturating_sub(tune::SINGULAR_EXTENSION_DEPTH_MARGIN())
        && (hash_entry_bound == Lower || hash_entry_bound == Exact) // NET-1193: peers accept both
        && excluded_move == 0 // Don't do singular search within singular search
        && alpha.abs() < MATE_START
        && hash_entry_score.abs() < MATE_START // Don't interfere with mate searches
        && (ply as u16) < (search_state.iterative_depth as u16) * 2
    // same chain guard as the other extensions
    {
        // NET-1193: verify at about half depth against a window anchored on the
        // TT score, as Stash/Ethereal/Stockfish do. If every alternative fails
        // below tt_score - margin, the hash move is singular.
        let singular_beta = hash_entry_score - (depth as Score * tune::SINGULAR_EXTENSION_MARGIN_MULTIPLIER());
        let singular_depth = ((depth - 1) / 2).max(1);

        // Note: no history push/pop needed here - we're searching from the current position
        // and search() handles history internally for each move it tries
        let singular_score = search_c960::<C960>(
            position,
            singular_depth,
            ply,
            (singular_beta - 1, singular_beta),
            search_state,
            false,
            hash_move,      // Exclude hash move from this search
            Some(in_check), // Same position, already computed
        )
        .1;

        if is_stopped(&search_state.stop) {
            return (pv_single(0), 0);
        }

        if cfg!(feature = "search-width-diagnostics") {
            search_state.singular_verifications += 1;
        }
        // If all alternatives fail low, extend the hash move
        if singular_score < singular_beta {
            1
        } else if SINGULAR_MULTICUT && singular_beta >= beta {
            // NET-1239 multicut: without the hash move the alternatives still
            // reach singular_beta >= beta at half depth, so several moves
            // appear to beat beta and the node is treated as a fail-high
            // (selective pruning, not a full-depth proof). Return the bound
            // unsearched; no TT store, as for every verification-derived score.
            if cfg!(feature = "search-width-diagnostics") {
                search_state.singular_multicuts += 1;
            }
            return (pv_single(0), singular_beta);
        } else if SINGULAR_NEGATIVE_EXTENSION && hash_entry_score >= beta {
            // NET-1239 negative extension: the alternatives beat singular_beta
            // while the TT score says the hash move fails high on its own. It
            // is one of several good moves, so it gets one ply less rather than
            // more. With multicut off this deliberately also covers
            // singular_beta >= beta, where the alternatives already reach beta
            // at half depth and the hash move is even less singular: about two
            // thirds of the negative extensions at depth 12 are such nodes,
            // and this variant (arm C) is the one that passed its SPRT, while
            // cutting those nodes outright (multicut, arm B) measured weaker.
            if cfg!(feature = "search-width-diagnostics") {
                search_state.singular_negative_extensions += 1;
            }
            -1
        } else {
            0
        }
    } else {
        0
    };

    // Quiets and captures already searched at this node without cutting off -
    // they get a history malus if a later move turns out to be the best one.
    // Taken from this ply's scratch pool (see NodeScratch) after the
    // same-ply singular verification above, and moved back before every
    // return below via `return_node_scratch!`.
    let ply_index = ply as usize;
    let mut searched_quiets = std::mem::take(&mut search_state.node_scratch.searched_quiets[ply_index]);
    searched_quiets.clear();
    let mut searched_captures = std::mem::take(&mut search_state.node_scratch.searched_captures[ply_index]);
    searched_captures.clear();
    macro_rules! return_node_scratch {
        ($($bad_captures:ident)?) => {{
            search_state.node_scratch.searched_quiets[ply_index] = searched_quiets;
            search_state.node_scratch.searched_captures[ply_index] = searched_captures;
            $(search_state.node_scratch.bad_captures[ply_index] = $bad_captures;)?
        }};
    }

    if verified_hash_move {
        let hash_captured_value = captured_piece_value(position, hash_move);
        let old_mover = position.mover;
        let unmake = make_move_nnue_c960::<C960>(position, hash_move, search_state);
        prefetch_hash(position, search_state, hash_mask); // Prefetch child position's hash entry
        search_state.ply_move[ply as usize] = hash_move;
        let hash_is_capture = unmake.captured_piece != CAPTURED_NONE;

        if !is_check(position, old_mover) {
            legal_move_count += 1;
            // The hash move is searched here, outside the staged move loop, so
            // it must be counted here too (NET-493). Missing this undercounted
            // every no-cut node by one, and silently dropped from no_cutoff_nodes any
            // node whose only searched child was the hash move - which biased
            // the reported children-per-no-cutoff-node figure. Caught in review.
            children_here += 1;
            // real_depth >= SINGULAR_EXTENSION_MIN_DEPTH whenever the extension
            // is non-zero, so a negative extension never drops the child below
            // depth 1; the clamp is a guard only and must not alter the
            // unextended case (real_depth 1 stays 1 and its child goes to
            // quiescence as before)
            let hash_search_depth = (real_depth as i16 + singular_extension as i16).max(1) as u8;
            debug_assert!(singular_extension >= 0 || real_depth >= tune::SINGULAR_EXTENSION_MIN_DEPTH());
            let child_kind = width_kind(hash_is_capture, hash_move & PROMOTION_FULL_MOVE_MASK != 0);
            if cfg!(feature = "search-width-diagnostics") {
                children_here_by_kind[child_kind] += 1;
            }
            // The hash move inherits this node's incoming window. Unlike later
            // PVS moves it is never forced through a new null-window scout.
            record_searched_child(search_state, child_kind, hash_search_depth, scouting);
            if cfg!(feature = "search-width-diagnostics") && check_extension != 0 {
                search_state.extension_children[0] += 1;
            }
            if cfg!(feature = "search-width-diagnostics") && singular_extension > 0 {
                search_state.extension_children[3] += 1;
            }
            let path_score = search_wrapper::<C960>(hash_search_depth, ply, search_state, (-beta, -alpha), position, 0, 0, None);
            let score = path_score.1;
            let singular_depth = hash_search_depth;

            unmake_move_nnue_c960::<C960>(position, hash_move, &unmake, search_state);
            check_time!(search_state);
            if is_stopped(&search_state.stop) {
                return_node_scratch!();
                return best_pathscore;
            }

            if score > best_pathscore.1 {
                best_pathscore = (pv_prepend(hash_move, &path_score.0), score);
                if best_pathscore.1 > alpha {
                    alpha = best_pathscore.1;
                    if alpha >= beta {
                        let result = cutoff_unmake::<C960>(
                            position,
                            singular_depth,
                            ply,
                            search_state,
                            best_pathscore,
                            hash_height,
                            hash_version,
                            hash_move,
                            hash_is_capture,
                            hash_captured_value,
                            hash_index,
                            excluded_move,
                            &searched_quiets,
                            &searched_captures,
                            lazy_eval,
                            raw_static_eval,
                            children_here.min(u8::MAX as u32) as u8,
                            true,
                            &children_here_by_kind,
                        );
                        return_node_scratch!();
                        return result;
                    }
                    hash_flag = Exact;
                }
                scout_search = true;
            }
            if hash_captured_value == 0 && hash_move & PROMOTION_FULL_MOVE_MASK == 0 {
                searched_quiets.push(hash_move);
            } else if hash_captured_value != 0 {
                searched_captures.push((hash_move, hash_captured_value));
            }
        } else {
            unmake_move_nnue_c960::<C960>(position, hash_move, &unmake, search_state);
        }
    }

    // MOVE GENERATION: Use check evasions when in check, staged generation otherwise
    let enemy = position.pieces[opponent!(position.mover) as usize];
    let mut move_scores: MoveScoreArray;
    let mut quiets_added: bool;
    // SEE-losing captures, deferred to a third stage behind the quiets (NET-229).
    // Previously captures were one stage consumed in full before any quiet was
    // generated, so a losing capture was always searched before killers and
    // high-history quiets - scoring alone could not fix that, because the
    // staging, not the score, decided the order.
    // Entries carry (move, ordering score, SEE) - the staging SEE is reused by
    // SEE pruning at pick time instead of recomputing it (NET-353).
    let mut bad_captures = std::mem::take(&mut search_state.node_scratch.bad_captures[ply_index]);
    bad_captures.clear();
    let mut bad_captures_added: bool = false;

    if in_check {
        // When in check, generate only check evasion moves
        // Pooled list (NodeScratch::search_moves), returned right after scoring
        let mut evasions = take_pooled(&mut search_state.node_scratch.search_moves);
        generate_check_evasions_into(position, &mut evasions);
        if verified_hash_move {
            evasions.retain(|m| *m != hash_move);
        }
        // Also exclude the singular extension search move if set
        if excluded_move != 0 {
            evasions.retain(|m| *m != excluded_move);
        }
        move_scores = MoveScoreArray::new();
        for &m in evasions.iter() {
            move_scores.push((m, score_move(position, m, search_state, ply as usize, &enemy)));
        }
        search_state.node_scratch.search_moves = Some(evasions);
        quiets_added = true; // No staged generation when in check
    } else {
        // Normal staged move generation: captures first, then quiets
        let mut captures = take_pooled(&mut search_state.node_scratch.search_moves);
        generate_captures_into(position, &mut captures);
        if verified_hash_move {
            captures.retain(|m| *m != hash_move);
        }
        // Also exclude the singular extension search move if set
        if excluded_move != 0 {
            captures.retain(|m| *m != excluded_move);
        }
        move_scores = MoveScoreArray::new();
        for &m in captures.iter() {
            let (score, see_score) = score_move_with_see(position, m, search_state, ply as usize, &enemy);
            // Promotions change material too much to demote on SEE alone
            if see_score < 0 && m & PROMOTION_FULL_MOVE_MASK == 0 {
                bad_captures.push((m, score, see_score));
            } else {
                move_scores.push((m, score));
            }
        }
        search_state.node_scratch.search_moves = Some(captures);
        quiets_added = false;
    }

    // Cache endgame status for current position - used in extension decisions
    let current_is_end_game = is_end_game(position);
    // NET-1188: computed lazily, on the first quiet move that futility or LMP
    // would reject if it turns out to be legal and non-checking.
    let mut pre_make = PreMakeMasks::default();

    loop {
        // Stage order: good captures -> quiets -> SEE-losing captures.
        // Advance a stage whenever the current list runs dry, and keep advancing
        // while stages come back empty (a position can easily have no quiets but
        // still have bad captures left, and vice versa).
        while move_scores.is_empty() {
            if !quiets_added {
                quiets_added = true;
                let mut quiets = take_pooled(&mut search_state.node_scratch.search_moves);
                generate_quiet_moves_into_c960::<C960>(position, &mut quiets);
                if verified_hash_move {
                    quiets.retain(|m| *m != hash_move);
                }
                // Also exclude the singular extension search move if set
                if excluded_move != 0 {
                    quiets.retain(|m| *m != excluded_move);
                }
                for &m in quiets.iter() {
                    move_scores.push((m, score_move(position, m, search_state, ply as usize, &enemy)));
                }
                search_state.node_scratch.search_moves = Some(quiets);
            } else if !bad_captures_added {
                bad_captures_added = true;
                // Copy only the live entries (mem::take of the full-capacity
                // ArrayVec was a ~2KB memcpy even when the list was empty);
                // bad_captures itself is kept for its stored SEE values.
                for &(bm, bscore, _) in bad_captures.iter() {
                    move_scores.push((bm, bscore));
                }
            } else {
                break; // All stages exhausted
            }
        }
        if move_scores.is_empty() {
            break; // All moves processed
        }

        let m = pick_high_score_move(&mut move_scores);
        let captured_value = captured_piece_value(position, m);
        let old_mover = position.mover;
        // For alpha pruning and LMR, treat promotions like captures (don't prune/reduce them)
        let is_tactical = captured_value > 0;
        let is_promotion = m & PROMOTION_FULL_MOVE_MASK != 0;
        // NET-1283: no move-loop pruning while the best score at this node is
        // a mated score. The prunes below also guard against mate with alpha,
        // but at a scout window the first move can return a mated score with
        // alpha unchanged; pruning the remaining moves would then store the
        // mate as this node's upper bound when a later move might have held.
        // Ethereal gates its move-loop pruning on `best > -TBWIN_IN_MAX`.
        let best_not_mated = best_pathscore.1 > -MATE_START;
        // NET-1194: capture history for the tactical LMR term, read from the
        // pre-move board (the victim is still on its square) with the same
        // indexing as the move scorer. En passant and non-capturing promotions
        // are never stored, so they read as 0. Only fetched when the move can
        // actually enter the tactical formula: the same terms as lmr_considered
        // below (const-folded away while LMR_TACTICAL is off).
        let capture_hist: i32 = if LMR_TACTICAL
            && is_tactical
            && depth > tune::LMR_MIN_DEPTH()
            && children_here >= if LMR_FROM_SECOND_MOVE { 1 } else { 3 }
            && (LMR_IN_CHECK || !in_check)
            && m & PROMOTION_FULL_MOVE_MASK != PROMOTION_QUEEN_MOVE_MASK
        {
            let tsq = to_square_part(m);
            if enemy.all_pieces_bitboard & bit(tsq) != 0 {
                search_state.capture_history[piece_type_to_index(m)][victim_piece_index(tsq, &enemy)][tsq as usize] as i32
            } else {
                0
            }
        } else {
            0
        };

        // SEE pruning: skip bad captures at low depths
        // Only in scout (null-window) searches to avoid missing important PV moves
        // Don't prune promotions (they change material dramatically) or when in check
        // Don't prune when searching for mate (alpha/beta near mate scores)
        //
        // NET-353: staging already ran SEE for every generated capture, so reuse
        // it rather than recomputing the Position-copying SEE per picked move.
        // Good-stage tactical moves all have SEE >= 0 (EP captures skip staging
        // SEE but are provably >= 0), and the threshold is always negative, so
        // the prune can only ever fire in the bad-captures stage.
        // `legal_move_count >= 1` (NET-374): this `continue` fires BEFORE the
        // move is made and before legal_move_count is incremented, and unlike
        // alpha-pruning and LMP it had no first-move protection. If every legal
        // move at a node were SEE-pruned, legal_move_count would stay 0 and the
        // node would be adjudicated stalemate/mate - a fabricated score, which
        // then gets stored in the TT.
        if legal_move_count >= 1
            && best_not_mated
            && excluded_move == 0
            && bad_captures_added
            && scouting
            && is_tactical
            && !is_promotion
            && !in_check
            && depth <= tune::SEE_PRUNE_MAX_DEPTH()
            && alpha.abs() < MATE_START
        {
            let see_threshold = -(tune::SEE_PRUNE_MARGIN() * (depth as Score) * (depth as Score));
            let stored_see = bad_captures.iter().find(|e| e.0 == m).map_or(0, |e| e.2);
            if stored_see < see_threshold {
                if cfg!(feature = "search-width-diagnostics") {
                    search_state.pruned_by_reason[0] += 1;
                }
                continue;
            }
        }

        // Pawn push extension: extend by 1 ply for pawn push to 7th rank
        // Only if no check extension already applied (avoid over-extending)
        let pawn_push_ext: u8 =
            if check_extension == 0 && is_pawn_push_to_7th(position, m) && (ply as u16) < (search_state.iterative_depth as u16) * 2 {
                1
            } else {
                0
            };

        // Passed pawn push extension: extend by 1 ply for passed pawn reaching 5th/6th rank
        // Only apply in endgames to avoid search explosion in complex middlegames
        // Only if no other extension already applied (avoid over-extending)
        let passed_pawn_ext: u8 = if check_extension == 0
            && pawn_push_ext == 0
            && current_is_end_game
            && is_passed_pawn_push(position, m)
            && (ply as u16) < (search_state.iterative_depth as u16) * 2
        {
            1
        } else {
            0
        };

        let move_extension = check_extension + pawn_push_ext + passed_pawn_ext;

        // NET-1188: reject a quiet move before make/unmake when futility or LMP
        // would reject it anyway and the per-node masks certify that it is
        // legal and cannot give check. The conditions mirror the two prunes
        // below exactly (with next_legal standing for the post-increment
        // legal_move_count); anything the certificates cannot prove still goes
        // through make, the legality test and the gives-check test as before.
        if !in_check && !is_tactical && !is_promotion && m & PIECE_MASK_FULL != PIECE_MASK_KING {
            let next_legal = legal_move_count + 1;
            let would_futility_prune = next_legal > 1 && alpha_prune_flag && best_not_mated;
            let would_lmp_prune = scouting
                && excluded_move == 0
                && depth <= LMP_MAX_DEPTH
                && next_legal
                    > if improving {
                        tune::LMP_MOVE_THRESHOLDS(depth as usize)
                    } else {
                        tune::LMP_MOVE_THRESHOLDS(depth as usize) / 2
                    }
                && m != search_state.killer_moves[ply as usize][0]
                && m != search_state.killer_moves[ply as usize][1]
                && alpha.abs() < MATE_START
                && best_not_mated;
            if would_futility_prune || would_lmp_prune {
                if !pre_make.ready {
                    pre_make.compute(position);
                }
                if pre_make.certainly_legal_and_quiet(m) {
                    #[cfg(debug_assertions)]
                    {
                        let unmake = make_move_nnue_c960::<C960>(position, m, search_state);
                        debug_assert!(!is_check(position, old_mover), "NET-1188: false legality certificate for {m:#x}");
                        debug_assert!(
                            !is_check(position, position.mover),
                            "NET-1188: false no-check certificate for {m:#x}"
                        );
                        unmake_move_nnue_c960::<C960>(position, m, &unmake, search_state);
                    }
                    legal_move_count += 1;
                    search_state.ply_move[ply as usize] = m;
                    if cfg!(feature = "search-width-diagnostics") {
                        search_state.pruned_by_reason[if would_futility_prune { 1 } else { 2 }] += 1;
                        search_state.pruned_by_reason[3] += 1;
                    }
                    continue;
                }
            }
        }

        let unmake = make_move_nnue_c960::<C960>(position, m, search_state);
        prefetch_hash(position, search_state, hash_mask); // Prefetch child position's hash entry
                                                          // Track move at this ply for countermove heuristic
        search_state.ply_move[ply as usize] = m;
        // For killer moves, use actual capture detection from unmake info
        let move_is_capture = unmake.captured_piece != CAPTURED_NONE;

        // Check if move is legal (king not in check after move)
        if !is_check(position, old_mover) {
            legal_move_count += 1;

            // Cache whether this move gives check (opponent's king in check).
            // Used by futility, LMP and both LMR terms (NET-1194), so it is
            // computed for every legal child that can be reduced; for a
            // tactical move or a check-extended child that cannot be reduced it
            // stays unknown, as before (NET-355), because nothing consumes it
            // there. Either way the value is passed down as the child's
            // in_check, so the parent-side is_check replaces the child's entry
            // recompute rather than adding one.
            let lmr_candidate =
                depth > tune::LMR_MIN_DEPTH() && children_here >= if LMR_FROM_SECOND_MOVE { 1 } else { 3 } && (LMR_IN_CHECK || !in_check);
            let gives_check_known: Option<bool> = if (is_tactical || check_extension != 0) && !lmr_candidate {
                None
            } else {
                Some(is_check(position, position.mover))
            };
            let gives_check = gives_check_known == Some(true);

            if legal_move_count > 1 && alpha_prune_flag && !is_tactical && !gives_check && best_not_mated {
                if cfg!(feature = "search-width-diagnostics") {
                    search_state.pruned_by_reason[1] += 1;
                }
                unmake_move_nnue_c960::<C960>(position, m, &unmake, search_state);
                continue;
            }

            // Late Move Pruning (LMP): skip late quiet moves at shallow depths
            // More aggressive than LMR - completely skips the move instead of reducing
            // NET round 8 LMPE: applies at every material level, endgames included
            if scouting
                && excluded_move == 0
                && depth <= LMP_MAX_DEPTH
                && !in_check
                && !is_tactical
                && !is_promotion
                && legal_move_count
                    > if improving {
                        tune::LMP_MOVE_THRESHOLDS(depth as usize)
                    } else {
                        // Falling eval: give late quiets half the budget
                        tune::LMP_MOVE_THRESHOLDS(depth as usize) / 2
                    }
                && m != search_state.killer_moves[ply as usize][0]
                && m != search_state.killer_moves[ply as usize][1]
                && !gives_check
                && alpha.abs() < MATE_START
                && best_not_mated
            {
                if cfg!(feature = "search-width-diagnostics") {
                    search_state.pruned_by_reason[2] += 1;
                }
                unmake_move_nnue_c960::<C960>(position, m, &unmake, search_state);
                continue;
            }

            // NET-1194: structural LMR. Every child after the first searched
            // one at incoming depth > LMR_MIN_DEPTH is a candidate, quiet or
            // tactical; the old absolute exemptions (killers, checking moves,
            // extended moves, captures) are +/-1 terms now. `r` is the total
            // descent below this node in Ethereal's convention (r == 1 is the
            // ordinary depth - 1 child), built with signed arithmetic and
            // clamped to [1, depth - 1], so a reduced child never searches
            // deeper than the unreduced one and never drops straight into
            // quiescence (an extension, if any, survives on top). Queen
            // promotions are never reduced; Ethereal gets the same effect by
            // inflating their capture history out of reduction range.
            let searched_index = children_here + 1;
            // Diagnostics classes: 0 quiet, 1 capture from the good-capture
            // stage (or a check evasion), 2 capture from the SEE-losing stage,
            // 3 promotion
            let lmr_kind = if !is_tactical {
                0
            } else if is_promotion {
                3
            } else if bad_captures_added {
                2
            } else {
                1
            };
            let lmr_considered =
                lmr_candidate && (LMR_TACTICAL || !is_tactical) && m & PROMOTION_FULL_MOVE_MASK != PROMOTION_QUEEN_MOVE_MASK;
            let (lmr, lmr_raw_hist, lmr_raw_r): (u8, i32, i32) = if lmr_considered {
                let (r, raw_hist): (i32, i32) = if is_tactical {
                    (
                        tune::LMR_CAPTURE_BASE() - capture_hist / tune::LMR_CAPTURE_HISTORY_DIVISOR() - gives_check as i32,
                        capture_hist,
                    )
                } else {
                    let curr_piece = piece_type_to_index(m);
                    let curr_to = to_square_part(m) as usize;
                    let curr_from = from_square_part(m) as usize;

                    // Previous move info for the countermove and continuation
                    // terms. m is already made here, so the side that played
                    // prev_move is old_mover ^ 1, not position.mover ^ 1
                    let (has_prev_move, prev_piece_12, prev_to) = if ply > 0 {
                        let prev_move = search_state.ply_move[ply as usize - 1];
                        if prev_move != 0 {
                            let opponent_side = old_mover ^ 1;
                            (
                                true,
                                piece_type_to_index(prev_move) + (opponent_side as usize * 6),
                                to_square_part(prev_move) as usize,
                            )
                        } else {
                            (false, 0, 0)
                        }
                    } else {
                        (false, 0, 0)
                    };
                    let is_killer = m == search_state.killer_moves[ply as usize][0] || m == search_state.killer_moves[ply as usize][1];
                    let killer_or_counter = is_killer || (has_prev_move && search_state.countermoves[prev_piece_12][prev_to] == m);

                    // Combined quiet history on the shared gravity scale:
                    // butterfly (indexed by old_mover, the side that played m)
                    // plus countermove and follow-up continuation history
                    let piece_12 = curr_piece + (old_mover as usize * 6);
                    let mut hist = search_state.history_moves[piece_12][curr_from][curr_to] as i32;
                    if has_prev_move {
                        hist += search_state.countermove_history[prev_piece_12][prev_to][curr_piece][curr_to] as i32;
                    }
                    if ply >= 2 {
                        let our_prev_move = search_state.ply_move[ply as usize - 2];
                        if our_prev_move != 0 {
                            let our_prev_piece = piece_type_to_index(our_prev_move);
                            let our_prev_to = to_square_part(our_prev_move) as usize;
                            hist += search_state.followup_history[our_prev_piece][our_prev_to][curr_piece][curr_to] as i32;
                        }
                    }

                    let king_evasion = in_check && m & PIECE_MASK_FULL == PIECE_MASK_KING;
                    let r = lmr_reduction(depth, searched_index.min(63) as u8) as i32
                        + (scouting || !LMR_PV_FLAG) as i32 // non-PV node
                        + (!improving) as i32 // our eval is falling
                        + king_evasion as i32
                        - killer_or_counter as i32
                        - gives_check as i32
                        - threat_detected as i32
                        - hist / tune::LMR_QUIET_HISTORY_DIVISOR();
                    // NET-1194 ablation switch: the pre-bundle absolute exemptions
                    let r = if !LMR_SOFT_EXEMPTIONS && (is_killer || gives_check) { 1 } else { r };
                    (r, hist)
                };
                ((r.clamp(1, depth as i32 - 1) - 1) as u8, raw_hist, r)
            } else {
                (0, 0, 1)
            };
            debug_assert!(
                lmr == 0 || lmr as u16 + 2 <= depth as u16,
                "NET-1194: a reduced child must keep at least extension + 1 plies"
            );
            if cfg!(feature = "search-width-diagnostics") && lmr_considered {
                search_state.lmr_eligible_by_kind[lmr_kind] += 1;
                search_state.lmr_reduction_hist[lmr_kind][(lmr as usize).min(5)] += 1;
                search_state.lmr_history_sum[lmr_kind] += lmr_raw_hist as i64;
                if lmr > 0 && searched_index <= 3 {
                    search_state.lmr_applied_early[lmr_kind] += 1;
                }
                let divisor = if is_tactical {
                    tune::LMR_CAPTURE_HISTORY_DIVISOR()
                } else {
                    tune::LMR_QUIET_HISTORY_DIVISOR()
                };
                search_state.lmr_quotient_hist[lmr_kind][((lmr_raw_hist / divisor).clamp(-3, 3) + 3) as usize] += 1;
                if lmr_raw_r < 1 {
                    search_state.lmr_clamp_hits[lmr_kind][0] += 1;
                } else if lmr_raw_r > depth as i32 - 1 {
                    search_state.lmr_clamp_hits[lmr_kind][1] += 1;
                }
            }
            if cfg!(feature = "search-width-diagnostics") && lmr > 0 {
                search_state.lmr_applied_by_kind[lmr_kind] += 1;
            }

            // Apply extensions to search depth
            let search_depth = depth + move_extension;

            children_here += 1;
            let child_kind = width_kind(move_is_capture, is_promotion);
            if cfg!(feature = "search-width-diagnostics") {
                children_here_by_kind[child_kind] += 1;
            }
            // Record the window used for this child call, rather than the
            // incoming window of the parent node. After the first legal move,
            // PVS searches children with a null window even at a full-window
            // parent and re-searches only when the scout raises alpha.
            record_searched_child(search_state, child_kind, search_depth, scout_search);
            if cfg!(feature = "search-width-diagnostics") && check_extension != 0 {
                search_state.extension_children[0] += 1;
            }
            if cfg!(feature = "search-width-diagnostics") && pawn_push_ext != 0 {
                search_state.extension_children[1] += 1;
            }
            if cfg!(feature = "search-width-diagnostics") && passed_pawn_ext != 0 {
                search_state.extension_children[2] += 1;
            }
            let path_score = if scout_search {
                // NET-1194 already clamps lmr to depth - 2 <= search_depth - 2
                // (checked by the debug_assert above); the min is a guard only
                lmr_scout_search::<C960>(
                    lmr.min(search_depth - 1),
                    ply,
                    search_state,
                    (alpha, beta),
                    search_depth,
                    position,
                    gives_check_known,
                    lmr_kind,
                )
            } else {
                search_wrapper::<C960>(search_depth, ply, search_state, (-beta, -alpha), position, 0, 0, gives_check_known)
            };

            let score = path_score.1;

            unmake_move_nnue_c960::<C960>(position, m, &unmake, search_state);

            check_time!(search_state);
            if is_stopped(&search_state.stop) {
                // Don't fall through to the TT store: the move list is only
                // partially searched, so the bound would be unsound
                return_node_scratch!(bad_captures);
                return best_pathscore;
            }

            if score > best_pathscore.1 {
                best_pathscore = (pv_prepend(m, &path_score.0), score);
                if best_pathscore.1 > alpha {
                    alpha = best_pathscore.1;
                    if alpha >= beta {
                        let result = cutoff_unmake::<C960>(
                            position,
                            real_depth,
                            ply,
                            search_state,
                            best_pathscore,
                            hash_height,
                            hash_version,
                            m,
                            move_is_capture,
                            captured_value,
                            hash_index,
                            excluded_move,
                            &searched_quiets,
                            &searched_captures,
                            lazy_eval,
                            raw_static_eval,
                            children_here.min(u8::MAX as u32) as u8,
                            false,
                            &children_here_by_kind,
                        );
                        return_node_scratch!(bad_captures);
                        return result;
                    }
                    hash_flag = Exact;
                }
                scout_search = true;
            }
            // Track searched moves that didn't cut off - malus candidates if a
            // later move proves best (the eventual best move itself is exempt)
            if captured_value == 0 && !is_promotion {
                searched_quiets.push(m);
            } else if captured_value != 0 {
                searched_captures.push((m, captured_value));
            }
        } else {
            unmake_move_nnue_c960::<C960>(position, m, &unmake, search_state);
        }
    }

    // Reaching here means the move loop finished without a beta cutoff - an
    // completed no-cut move-loop node. This includes PV nodes and excludes
    // forward-pruned fail-low nodes, so it is NOT an alpha-beta all-node. Cut
    // nodes return early
    // through cutoff_unmake and are not counted.
    if children_here > 0 {
        search_state.no_cutoff_nodes += 1;
        search_state.no_cutoff_children += children_here as u64;
        if cfg!(feature = "search-width-diagnostics") {
            for (total, local) in search_state.no_cutoff_children_by_kind.iter_mut().zip(children_here_by_kind) {
                *total += local as u64;
            }
        }
    }

    if legal_move_count == 0 {
        if excluded_move != 0 {
            // NET-1187: the exclusion left no legal alternative. The position
            // is not terminal, so report a fail-low for the verification
            // window instead of a mate or draw score (as Stockfish does).
            best_pathscore.1 = alpha;
        } else if in_check {
            best_pathscore.1 = -MATE_SCORE + ply as Score
        } else {
            best_pathscore.1 = draw_value(position, search_state)
        }
    };

    // PV completion: the move that raised alpha at an exact node is a proven
    // best move - reward it and push down the quiets tried before it
    if hash_flag == Exact && excluded_move == 0 {
        let best_move = best_pathscore.0[0];
        let best_captured = captured_piece_value(position, best_move);
        let bonus = history_bonus(real_depth);
        update_history(position, search_state, best_move, bonus, best_captured);
        update_countermove_history_for_move(
            position,
            ply,
            search_state,
            best_move,
            bonus,
            best_captured,
            best_move & PROMOTION_FULL_MOVE_MASK != 0,
        );
        update_followup_history_for_move(
            position,
            ply,
            search_state,
            best_move,
            bonus,
            best_captured,
            best_move & PROMOTION_FULL_MOVE_MASK != 0,
        );
        update_capture_history_for_move(position, search_state, best_move, bonus, best_captured);
        let malus = -bonus;
        for &qm in &searched_quiets {
            if qm != best_move {
                update_history(position, search_state, qm, malus, 0);
                update_countermove_history_for_move(position, ply, search_state, qm, malus, 0, false);
                update_followup_history_for_move(position, ply, search_state, qm, malus, 0, false);
            }
        }
        for &(cm, cv) in &searched_captures {
            if cm != best_move {
                update_capture_history_for_move(position, search_state, cm, malus, cv);
            }
        }
    }

    // Eval-correction update: exact scores always teach; a fail-low only
    // teaches when it lands below the static eval (usable upper bound)
    if search_state.correction.enabled() {
        let best = best_pathscore.0[0];
        let sample = crate::correction::Sample {
            bound: if hash_flag == Exact {
                crate::correction::Bound::Exact
            } else {
                crate::correction::Bound::Upper
            },
            depth: real_depth,
            score: best_pathscore.1,
            raw: raw_static_eval,
            corrected: lazy_eval,
            in_check,
            stopped: is_stopped(&search_state.stop),
            excluded: excluded_move != 0,
            legal: legal_move_count > 0,
            capture: best != 0 && captured_piece_value(position, best) != 0,
            promotion: best & PROMOTION_FULL_MOVE_MASK != 0,
        };
        search_state.correction.train(position, sample);
    } else if excluded_move == 0 && !in_check && legal_move_count > 0 && best_pathscore.1.abs() < MATE_START {
        let best_move = best_pathscore.0[0];
        let usable_bound = hash_flag == Exact || best_pathscore.1 < lazy_eval;
        if usable_bound && (best_move == 0 || captured_piece_value(position, best_move) == 0) {
            update_correction_history(position, search_state, real_depth, best_pathscore.1, lazy_eval);
        }
    }

    // A singular-verification search (excluded_move != 0) produces scores that
    // exclude the best move - storing them would poison this position's entry
    if excluded_move == 0 {
        store_hash_entry(
            position,
            real_depth,
            hash_height,
            hash_version,
            hash_flag,
            (best_pathscore.0[0], best_pathscore.1),
            search_state,
            ply,
            hash_index,
            raw_static_eval,
        );
    }

    return_node_scratch!(bad_captures);
    best_pathscore
}

#[inline(never)]
pub fn is_draw(position: &Position, search_state: &mut SearchState, ply: u8) -> bool {
    if position.castling_960 {
        is_draw_c960::<true>(position, search_state, ply)
    } else {
        is_draw_c960::<false>(position, search_state, ply)
    }
}

#[inline(always)]
pub fn is_draw_c960<const C960: bool>(position: &Position, search_state: &mut SearchState, ply: u8) -> bool {
    // Order checks from cheapest to most expensive (short-circuit evaluation)
    // 1. 50-move rule: single comparison except for the rare in-check boundary,
    //    where checkmate must take precedence over a draw claim (NET-225)
    // 2. Repetition: iterates history but usually short
    // 3. Insufficient material: piece counting, only at ply > 6
    is_fifty_move_draw::<C960>(position)
        || is_repeat_position(position, search_state)
        || (ply > 6
            && insufficient_material(
                position,
                (position.pieces[WHITE as usize].all_pieces_bitboard.count_ones()
                    + position.pieces[BLACK as usize].all_pieces_bitboard.count_ones()) as u8,
                true,
            ))
}

#[inline]
fn is_fifty_move_draw<const C960: bool>(position: &Position) -> bool {
    if position.half_moves < 100 {
        return false;
    }

    // A mating move ends the game before a 50-move draw can be claimed. Most
    // boundary positions are not in check and retain the original one-compare
    // fast path; only an in-check position needs to test for a legal evasion.
    if !is_check(position, position.mover) {
        return true;
    }

    for mv in generate_moves_c960::<C960>(position) {
        let mut child = *position;
        make_move_in_place_c960::<C960>(&mut child, mv);
        if !is_check(&child, position.mover) {
            return true;
        }
    }

    false
}

#[inline(always)]
fn is_repeat_position(position: &Position, search_state: &mut SearchState) -> bool {
    let mut repeats = 0;
    // The scan deliberately remains one slot short (NET-391): index 0 is the
    // current position, so a recurrence exactly at `half_moves` is missed.
    // Correcting that expanded the current-main tree by 16.08% and produced
    // only +6.3 Elo [-13.5, +26.2] over 604 games, so it is not affordable.
    for lock in search_state.history[search_state.repetition_history_start..]
        .iter()
        .rev()
        .take(position.half_moves as usize)
    {
        if position.zobrist_lock == *lock {
            repeats += 1;
            if repeats > 1 {
                return true;
            }
        }
    }
    false
}

#[inline(always)]
#[allow(clippy::needless_range_loop)]
pub fn pick_high_score_move(move_scores: &mut MoveScoreArray) -> Move {
    // Same packed key as before: the signed score in the high half and the
    // reversed index in the low half, so the maximum key is the first entry
    // with the highest score. Four independent running maxima (then the
    // remainder) give the same global maximum, because max is associative and
    // commutative and every key is distinct. Every real key exceeds the
    // i64::MIN starting value, whose low half would be zero.
    let mut maxima = [i64::MIN; 4];
    let mut offset = 0usize;
    for chunk in move_scores.as_chunks::<4>().0 {
        for lane in 0..4 {
            let key = ((chunk[lane].1 as i64) << 32) | ((u32::MAX - (offset + lane) as u32) as i64);
            maxima[lane] = maxima[lane].max(key);
        }
        offset += 4;
    }
    let mut best = maxima[0].max(maxima[1]).max(maxima[2].max(maxima[3]));
    for (i, entry) in move_scores.iter().enumerate().skip(offset) {
        let key = ((entry.1 as i64) << 32) | ((u32::MAX - i as u32) as i64);
        best = best.max(key);
    }
    let best_index = (u32::MAX - best as u32) as usize;
    move_scores.swap_remove(best_index).0
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn lmr_scout_search<const C960: bool>(
    lmr: u8,
    ply: u8,
    search_state: &mut SearchState,
    window: Window,
    real_depth: u8,
    new_position: &mut Position,
    known_in_check: Option<bool>,
    lmr_kind: usize,
) -> PathScore {
    let alpha = window.0;
    let beta = window.1;
    search_state.scout_searches += 1;
    let mut scout_path = search_wrapper::<C960>(
        real_depth,
        ply,
        search_state,
        (-alpha - 1, -alpha),
        new_position,
        lmr,
        0,
        known_in_check,
    );

    if scout_path.1 > alpha && lmr > 0 {
        // The reduced scout beat alpha: verify at full depth on the same null
        // window (NET-1194). The old middle step re-ran the REDUCED search on
        // the full window, which at a scout node is the identical search and
        // at a PV node accepted a reduced-depth score as exact.
        search_state.research_lmr_full += 1;
        if cfg!(feature = "search-width-diagnostics") {
            search_state.lmr_researched_by_kind[lmr_kind] += 1;
        }
        scout_path = search_wrapper::<C960>(
            real_depth,
            ply,
            search_state,
            (-alpha - 1, -alpha),
            new_position,
            0,
            0,
            known_in_check,
        );
        if scout_path.1 > alpha && scout_path.1 < beta {
            // Only reachable at a PV node (a scout node's window has no room
            // between alpha and beta): the full-depth scout also beat alpha,
            // so get the exact score on the full window
            search_state.research_full_depth += 1;
            scout_path = search_wrapper::<C960>(real_depth, ply, search_state, (-beta, -alpha), new_position, 0, 0, known_in_check);
        }
    } else if scout_path.1 > alpha && scout_path.1 < beta {
        search_state.research_pvs += 1;
        // Not doing a LMR search, but still need to research with a full window
        scout_path = search_wrapper::<C960>(real_depth, ply, search_state, (-beta, -alpha), new_position, 0, 0, known_in_check)
    }

    scout_path
}

#[inline(always)]
fn make_null_move(position: &mut Position) -> Square {
    let old_ep = position.en_passant_square;
    if position.en_passant_square != EN_PASSANT_NOT_AVAILABLE {
        position.zobrist_lock ^= ZOBRIST_KEYS_EN_PASSANT[en_passant_zobrist_key_index(position.en_passant_square)];
        position.en_passant_square = EN_PASSANT_NOT_AVAILABLE;
    }
    position.mover ^= 1;
    position.zobrist_lock ^= ZOBRIST_KEY_MOVER_SWITCH;
    // Deliberately NOT advancing half_moves: it widens the repetition scan
    // window inside the null subtree, and that window should not be reaching
    // across the null move in the first place (see the note at the call site).
    old_ep
}

#[inline(always)]
fn unmake_null_move(position: &mut Position, old_ep: Square) {
    position.mover ^= 1;
    position.zobrist_lock ^= ZOBRIST_KEY_MOVER_SWITCH;
    if old_ep != EN_PASSANT_NOT_AVAILABLE {
        position.en_passant_square = old_ep;
        position.zobrist_lock ^= ZOBRIST_KEYS_EN_PASSANT[en_passant_zobrist_key_index(old_ep)];
    }
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn search_wrapper<const C960: bool>(
    depth: u8,
    ply: u8,
    search_state: &mut SearchState,
    window: Window,
    position: &mut Position,
    lmr: u8,
    excluded_move: Move,
    known_in_check: Option<bool>,
) -> PathScore {
    search_state.history.push(position.zobrist_lock);
    let path_score = search_c960::<C960>(
        position,
        depth - 1 - lmr,
        ply + 1,
        window,
        search_state,
        false,
        excluded_move,
        known_in_check,
    );
    search_state.history.pop();
    (path_score.0, -path_score.1)
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn cutoff_unmake<const C960: bool>(
    position: &Position,
    depth: u8,
    ply: u8,
    search_state: &mut SearchState,
    best_pathscore: PathScore,
    hash_height: u8,
    hash_version: u32,
    m: Move,
    is_capture: bool,
    captured_value: Score,
    hash_index: usize,
    excluded_move: Move,
    searched_quiets: &[Move],
    searched_captures: &[MoveScore],
    static_eval: Score,
    // Raw (pre-correction) eval for the TT entry; `static_eval` above is the
    // correction-adjusted value and feeds correction history instead.
    raw_static_eval: Score,
    // 1-based index *among moves actually searched* of the move that caused
    // this cutoff, for the ordering statistic (NET-493).
    //
    // Deliberately not legal_move_count: that increments before the alpha and
    // LMP prunes, so moves that were skipped without ever being searched still
    // advanced it. A cutoff on the 2nd searched move landed in the "4-6" bucket
    // whenever four moves were pruned ahead of it, making move ordering look
    // worse than it is. Pruned moves cost no search, so they must not count
    // towards the ordering position. Caught by review of NET-493.
    searched_move_count: u8,
    // True only at the hash-move call site, which is tried before the loop.
    is_hash_move: bool,
    children_here_by_kind: &[u32; 3],
) -> PathScore {
    // Singular-verification cutoffs are artifacts of the excluded move and the
    // shifted window - keep them out of the TT and the ordering heuristics
    if excluded_move != 0 {
        return best_pathscore;
    }

    // Counted after the singular-verification bail above, so the statistic
    // reflects real cutoffs rather than artifacts of the excluded-move window.
    search_state.cutoffs += 1;
    if cfg!(feature = "search-width-diagnostics") {
        for (total, local) in search_state.cutoff_node_children_by_kind.iter_mut().zip(children_here_by_kind) {
            *total += *local as u64;
        }
    }
    if searched_move_count <= 1 {
        search_state.cutoffs_first_move += 1;
    }

    // Which heuristic supplied the cutting move (NET-493). This must mirror
    // the precedence in move_scores.rs::score_move exactly, because the point
    // of the statistic is "which heuristic got this move searched first". Two
    // ways it was wrong before, both found in review:
    //
    //   - non-capture promotions were falling through to "other quiet", when
    //     score_move ranks a queen promotion alongside a good capture and the
    //     under-promotions just below. They are not quiet moves in any sense
    //     the ordering cares about.
    //   - ply-2 distant killers were unclassified, so they landed in
    //     countermove or "other quiet". Distant killers outrank countermoves
    //     in score_move, so a move that is both was credited to the wrong
    //     heuristic - the classifier promised generator order and did not
    //     deliver it.
    let kind = if is_hash_move {
        0
    } else if is_capture {
        // Covers en passant too: the unmake records a captured piece for it.
        1
    } else if m & PROMOTION_FULL_MOVE_MASK != 0 {
        2
    } else if m == search_state.mate_killer[ply as usize]
        || m == search_state.killer_moves[ply as usize][0]
        || m == search_state.killer_moves[ply as usize][1]
    {
        3
    } else if ply > 2 && (m == search_state.killer_moves[(ply - 2) as usize][0] || m == search_state.killer_moves[(ply - 2) as usize][1]) {
        // `ply > 2` matches score_move's own guard, not `>= 2`.
        4
    } else if ply > 0 && {
        // Same derivation as update_countermove: index by the opponent's
        // previous move.
        let prev = search_state.ply_move[(ply - 1) as usize];
        prev != 0 && {
            let prev_piece = piece_type_to_index(prev) + ((position.mover ^ 1) as usize * 6);
            search_state.countermoves[prev_piece][to_square_part(prev) as usize] == m
        }
    } {
        5
    } else {
        6
    };
    search_state.cutoff_by_kind[kind] += 1;

    let idx = match searched_move_count {
        0 | 1 => 0,
        2 => 1,
        3 => 2,
        4..=6 => 3,
        _ => 4,
    };
    search_state.cutoff_by_index[idx] += 1;
    store_hash_entry(
        position,
        depth,
        hash_height,
        hash_version,
        Lower,
        (m, best_pathscore.1),
        search_state,
        ply,
        hash_index,
        raw_static_eval,
    );
    let bonus = history_bonus(depth);
    update_history(position, search_state, m, bonus, captured_value);
    update_killers(ply, search_state, m, best_pathscore.1, is_capture);
    update_countermove(position, ply, search_state, m, is_capture, depth);
    // Update followup history with positive bonus (quiet moves only)
    update_followup_history_for_move(
        position,
        ply,
        search_state,
        m,
        bonus,
        captured_value,
        m & PROMOTION_FULL_MOVE_MASK != 0,
    );
    // Update capture history with positive bonus (captures only)
    update_capture_history_for_move(position, search_state, m, bonus, captured_value);

    // Malus: the moves tried before the cutoff move failed to do the job -
    // push their history down so they order later next time
    let malus = -bonus;
    for &qm in searched_quiets {
        if qm != m {
            update_history(position, search_state, qm, malus, 0);
            update_countermove_history_for_move(position, ply, search_state, qm, malus, 0, false);
            update_followup_history_for_move(position, ply, search_state, qm, malus, 0, false);
        }
    }
    for &(cm, cv) in searched_captures {
        if cm != m {
            update_capture_history_for_move(position, search_state, cm, malus, cv);
        }
    }

    // A quiet fail-high above the static eval is a usable lower-bound signal
    // for the eval-correction table
    if search_state.correction.enabled() {
        let sample = crate::correction::Sample {
            bound: crate::correction::Bound::Lower,
            depth,
            score: best_pathscore.1,
            raw: raw_static_eval,
            corrected: static_eval,
            in_check: static_eval == -Score::MAX,
            stopped: is_stopped(&search_state.stop),
            excluded: excluded_move != 0,
            legal: true,
            capture: captured_value != 0,
            promotion: m & PROMOTION_FULL_MOVE_MASK != 0,
        };
        search_state.correction.train(position, sample);
    } else if static_eval != -Score::MAX && captured_value == 0 && best_pathscore.1 > static_eval && best_pathscore.1.abs() < MATE_START {
        update_correction_history(position, search_state, depth, best_pathscore.1, static_eval);
    }
    best_pathscore
}

/// Update countermove table: store move m as a good response to the previous opponent's move
/// Also update countermove history with depth-based bonus
#[inline(always)]
fn update_countermove(position: &Position, ply: u8, search_state: &mut SearchState, m: Move, is_capture: bool, depth: u8) {
    // Only store quiet moves as countermoves (captures are handled by MVV-LVA)
    if is_capture || (m & PROMOTION_FULL_MOVE_MASK != 0) {
        return;
    }
    // Need a previous move to respond to
    if ply == 0 {
        return;
    }
    let prev_move = search_state.ply_move[(ply - 1) as usize];
    if prev_move == 0 {
        return;
    }
    // Index by [piece_12][to_square] of the previous move
    // The previous move was made by the opponent (position.mover ^ 1)
    let opponent_side = position.mover ^ 1;
    let prev_piece = piece_type_to_index(prev_move) + (opponent_side as usize * 6);
    let prev_to = to_square_part(prev_move) as usize;

    // Store as THE countermove
    search_state.countermoves[prev_piece][prev_to] = m;

    // Update countermove history with gravity formula
    let curr_piece = piece_type_to_index(m);
    let curr_to = to_square_part(m) as usize;
    let bonus = history_bonus(depth);
    update_countermove_history(search_state, prev_piece, prev_to, curr_piece, curr_to, bonus);
}

/// Update countermove history using gravity formula: history += bonus - history * |bonus| / 16384
/// This keeps values bounded without explicit clamping
#[inline(always)]
fn update_countermove_history(
    search_state: &mut SearchState,
    prev_piece: usize,
    prev_to: usize,
    curr_piece: usize,
    curr_to: usize,
    bonus: i32,
) {
    let entry = &mut search_state.countermove_history[prev_piece][prev_to][curr_piece][curr_to];
    let current = *entry as i32;
    // Gravity formula: new = current + bonus - current * |bonus| / 16384
    let abs_bonus = bonus.abs();
    let new_value = current + bonus - current * abs_bonus / 16384;
    // Clamp to i16 range
    *entry = new_value.clamp(i16::MIN as i32, i16::MAX as i32) as i16;
}

/// Update countermove history for a move that failed to cause cutoff (negative bonus)
/// Called when a quiet move doesn't improve alpha
#[inline(always)]
fn update_countermove_history_for_move(
    position: &Position,
    ply: u8,
    search_state: &mut SearchState,
    m: Move,
    bonus: i32,
    captured_value: Score,
    is_promotion: bool,
) {
    // Only for quiet moves
    if captured_value != 0 || is_promotion {
        return;
    }
    if ply == 0 {
        return;
    }
    let prev_move = search_state.ply_move[(ply - 1) as usize];
    if prev_move == 0 {
        return;
    }
    let opponent_side = position.mover ^ 1;
    let prev_piece = piece_type_to_index(prev_move) + (opponent_side as usize * 6);
    let prev_to = to_square_part(prev_move) as usize;
    let curr_piece = piece_type_to_index(m);
    let curr_to = to_square_part(m) as usize;
    update_countermove_history(search_state, prev_piece, prev_to, curr_piece, curr_to, bonus);
}

/// Update followup history: tracks what works after our own move from 2 plies ago
#[inline(always)]
fn update_followup_history_for_move(
    _position: &Position,
    ply: u8,
    search_state: &mut SearchState,
    m: Move,
    bonus: i32,
    captured_value: Score,
    is_promotion: bool,
) {
    // Only for quiet moves
    if captured_value != 0 || is_promotion {
        return;
    }
    if ply < 2 {
        return;
    }
    let our_prev_move = search_state.ply_move[(ply - 2) as usize];
    if our_prev_move == 0 {
        return;
    }
    // Index by our move's piece (0-5) - we know it's our piece so no color offset needed
    let our_prev_piece = piece_type_to_index(our_prev_move);
    let our_prev_to = to_square_part(our_prev_move) as usize;
    let curr_piece = piece_type_to_index(m);
    let curr_to = to_square_part(m) as usize;

    let entry = &mut search_state.followup_history[our_prev_piece][our_prev_to][curr_piece][curr_to];
    let current = *entry as i32;
    // Gravity formula
    let abs_bonus = bonus.abs();
    let new_value = current + bonus - current * abs_bonus / 16384;
    *entry = new_value.clamp(i16::MIN as i32, i16::MAX as i32) as i16;
}

/// Update capture history: tracks how well captures perform
/// Indexed by [attacker_piece][victim_piece][to_square]
#[inline(always)]
fn update_capture_history_for_move(position: &Position, search_state: &mut SearchState, m: Move, bonus: i32, captured_value: Score) {
    if captured_value == 0 {
        return; // Not a capture
    }

    // Index the victim from the BOARD, exactly as the read side does
    // (capture_history_score_cached -> victim_piece_index). Deriving it from
    // captured_value instead was wrong for promotions, because that value
    // includes the promotion delta, so captured_piece_to_index matched no
    // piece value and fell through to bucket 5 - a bucket the reader never
    // consults. Every promotion, capturing or not, wrote its history into a
    // dead slot (NET-374).
    //
    // The move has been unmade by the time this runs, so `position` is the
    // pre-move board and the victim is still on the destination square.
    let enemy = &position.pieces[opponent!(position.mover) as usize];
    let to_square = to_square_part(m);
    if enemy.all_pieces_bitboard & bit(to_square) == 0 {
        // Quiet promotion (non-zero captured_value from the promo delta, but no
        // victim), or en passant - where the victim is not on the destination
        // square and which the read side likewise never looks up.
        return;
    }

    let attacker = piece_type_to_index(m);
    let victim = victim_piece_index(to_square, enemy);
    let to_sq = to_square as usize;

    let entry = &mut search_state.capture_history[attacker][victim][to_sq];
    let current = *entry as i32;
    // Gravity formula
    let abs_bonus = bonus.abs();
    let new_value = current + bonus - current * abs_bonus / 16384;
    *entry = new_value.clamp(i16::MIN as i32, i16::MAX as i32) as i16;
}

/// Convert move's piece mask to index 0-5
#[inline(always)]
fn piece_type_to_index(m: Move) -> usize {
    match m & PIECE_MASK_FULL {
        PIECE_MASK_PAWN => 0,
        PIECE_MASK_KNIGHT => 1,
        PIECE_MASK_BISHOP => 2,
        PIECE_MASK_ROOK => 3,
        PIECE_MASK_QUEEN => 4,
        PIECE_MASK_KING => 5,
        _ => 0,
    }
}

/// Correction to apply to the raw static eval: what the search has learned
/// about this pawn structure's systematic eval error for the side to move
#[inline(always)]
fn eval_correction(position: &Position, search_state: &SearchState) -> Score {
    // Incremental pawn key (NET-356) - identical value to the old
    // pawn_zobrist_key(position) as u64, without the per-node pawn loop
    let idx = (position.pawn_key as usize) & (CORRECTION_HISTORY_SIZE - 1);
    (search_state.correction_history[position.mover as usize][idx] as i32 / tune::CORRECTION_HISTORY_GRAIN()) as Score
}

/// Blend the observed (search score - static eval) gap into the correction
/// table as a depth-weighted exponential moving average
#[inline(always)]
fn update_correction_history(position: &Position, search_state: &mut SearchState, depth: u8, score: Score, static_eval: Score) {
    let idx = (position.pawn_key as usize) & (CORRECTION_HISTORY_SIZE - 1);
    let entry = &mut search_state.correction_history[position.mover as usize][idx];
    let diff = (score - static_eval) * tune::CORRECTION_HISTORY_GRAIN();
    let weight = (depth as i32 + 1).min(tune::CORRECTION_HISTORY_WEIGHT_MAX());
    let current = *entry as i32;
    let new_value = (current * (256 - weight) + diff * weight) / 256;
    *entry = new_value.clamp(-CORRECTION_HISTORY_MAX, CORRECTION_HISTORY_MAX) as i16;
}

/// NET-1192: the reward (and, negated, the penalty) applied to every history
/// table for a move searched at `depth`. This is 16x the old `depth * depth`
/// until the 2,048 cap (depth 5: 25 -> 400; depth 12: 144 -> 2,048, about
/// 14x), which puts the step size in the range peers use on the same 16,384
/// gravity scale (Ethereal 16d^2 + 128(d-1); Stash and Berserk capped near
/// 2,461 and 1,708). The old steps left the history-modulated LMR thresholds
/// almost never reached. Divisors, thresholds and decay are unchanged:
/// gravity fixes the equilibrium range, so only the response time and the
/// deep-versus-shallow weighting move.
#[inline(always)]
pub fn history_bonus(depth: u8) -> i32 {
    (16 * depth as i32 * depth as i32).min(2048)
}

#[inline(always)]
fn update_history(position: &Position, search_state: &mut SearchState, m: Move, bonus: i32, captured_value: Score) {
    if captured_value == 0 {
        let f = from_square_part(m) as usize;
        let t = to_square_part(m) as usize;

        let piece_index = piece_index_12(position, m);

        let entry = &mut search_state.history_moves[piece_index][f][t];
        let current = *entry as i32;
        // Gravity formula keeps values bounded within roughly +/- HISTORY_MAX
        let new_value = current + bonus - current * bonus.abs() / HISTORY_MAX;
        *entry = new_value.clamp(i16::MIN as i32, i16::MAX as i32) as i16;
    }
}

#[inline(always)]
pub fn piece_index_12(position: &Position, m: Move) -> usize {
    ((position.mover * 6)
        + match m & PIECE_MASK_FULL {
            PIECE_MASK_PAWN => 0,
            PIECE_MASK_KNIGHT => 1,
            PIECE_MASK_BISHOP => 2,
            PIECE_MASK_ROOK => 3,
            PIECE_MASK_QUEEN => 4,
            PIECE_MASK_KING => 5,
            _ => {
                panic!("Expected a valid piece mask.");
            }
        }) as usize
}

#[inline(always)]
fn update_killers(ply: u8, search_state: &mut SearchState, m: Move, score: Score, is_capture: bool) {
    if score > MATE_START {
        search_state.mate_killer[ply as usize] = m;
    }
    if search_state.killer_moves[ply as usize][0] != m && (m & PROMOTION_FULL_MOVE_MASK == 0) && !is_capture {
        search_state.killer_moves[ply as usize][1] = search_state.killer_moves[ply as usize][0];
        search_state.killer_moves[ply as usize][0] = m;
    }
}

#[inline(always)]
fn null_move_material(position: &Position) -> bool {
    // The side to move must have at least one non-pawn piece: with king+pawns
    // only, zugzwang makes a null-move "pass" wildly optimistic
    let stm_non_pawn = side_total_non_pawn_count(position, position.mover);
    stm_non_pawn >= 1 && stm_non_pawn + side_total_non_pawn_count(position, opponent!(position.mover)) >= 2
}

#[inline(always)]
fn side_total_non_pawn_count(position: &Position, side: Mover) -> u32 {
    (position.pieces[side as usize].bishop_bitboard
        | position.pieces[side as usize].knight_bitboard
        | position.pieces[side as usize].rook_bitboard
        | position.pieces[side as usize].queen_bitboard)
        .count_ones()
}

#[cfg(test)]
mod search_unit_tests {
    use super::*;

    #[test]
    fn tablebase_root_rejects_the_incident_threefold_move() {
        // Position before 73.Kg1 in https://lichess.org/tsivYCHe. The same
        // resulting position occurred after 69.Kg1 and 71.Kg1.
        let mut position = crate::fen::get_position("Q7/8/5k2/8/3N4/2P5/2P5/7K w - - 17 73");
        let candidate = crate::utils::hydrate_move_from_algebraic_move(&position, "h1g1".to_string());
        let repeated = crate::fen::get_position("Q7/8/5k2/8/3N4/2P5/2P5/6K1 b - - 18 73");
        let mut state = crate::types::default_search_state();
        state.history = vec![repeated.zobrist_lock, repeated.zobrist_lock, position.zobrist_lock];

        assert!(root_move_claims_threefold::<false>(&mut position, &state, candidate));
    }

    #[test]
    fn tablebase_root_allows_a_non_repeating_move() {
        let mut position = crate::fen::get_position("Q7/8/5k2/8/3N4/2P5/2P5/7K w - - 17 73");
        let candidate = crate::utils::hydrate_move_from_algebraic_move(&position, "c3c4".to_string());
        let mut state = crate::types::default_search_state();
        state.history = vec![position.zobrist_lock];

        assert!(!root_move_claims_threefold::<false>(&mut position, &state, candidate));
    }

    #[test]
    fn repetition_scan_does_not_cross_a_null_move_boundary() {
        let mut position = crate::fen::get_position(crate::move_constants::START_POS);
        position.half_moves = 10;
        let lock = position.zobrist_lock;
        let mut state = crate::types::default_search_state();
        state.history = vec![lock, lock];

        assert!(is_repeat_position(&position, &mut state));

        state.repetition_history_start = 1;
        assert!(!is_repeat_position(&position, &mut state));
    }
}

#[cfg(test)]
mod pick_equivalence_tests {
    use super::*;
    fn reference(moves: &mut MoveScoreArray) -> Move {
        let mut best = 0;
        for j in 1..moves.len() {
            if moves[j].1 > moves[best].1 {
                best = j;
            }
        }
        moves.swap_remove(best).0
    }
    #[test]
    fn exact_pick_and_remaining_order_including_ties() {
        let mut rng = 827364827364u64;
        for n in 1..=crate::types::MAX_MOVES {
            for mode in 0..6 {
                let mut moves = MoveScoreArray::new();
                for i in 0..n {
                    rng ^= rng << 13;
                    rng ^= rng >> 7;
                    rng ^= rng << 17;
                    let score = match mode {
                        0 => 0,
                        1 => i as i32,
                        2 => -(i as i32),
                        3 => (rng % 7) as i32 - 3,
                        4 => {
                            if i % 2 == 0 {
                                i32::MIN
                            } else {
                                i32::MAX
                            }
                        }
                        _ => rng as i32,
                    };
                    moves.push((i as Move + 1, score));
                }
                let mut expected = moves.clone();
                while !moves.is_empty() {
                    assert_eq!(pick_high_score_move(&mut moves), reference(&mut expected));
                    assert_eq!(moves, expected);
                }
            }
        }
    }
}
