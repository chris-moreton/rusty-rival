//! Syzygy tablebase probing support
//!
//! This module provides integration with Syzygy endgame tablebases for perfect
//! endgame play in positions with 6 or fewer pieces.

use crate::types::{Bitboard, Position, Score, BLACK, WHITE};
use shakmaty::uci::UciMove;
use shakmaty::{CastlingMode, Chess, Color, FromSetup, Piece, Role, Setup, Square};
use shakmaty_syzygy::{AmbiguousWdl, MaybeRounded, Tablebase};
use std::path::Path;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, RwLock};
use std::time::Instant;

/// Maximum number of pieces for tablebase probe (6-man tables)
pub const TB_MAX_PIECES: u32 = 6;

/// Score to return for tablebase wins. This must remain strictly below the
/// engine's mate band (`MATE_START == 9000`) so TB results are never formatted
/// or ordered as synthetic mates.
pub const TB_WIN_SCORE: Score = 8999;

/// Score to return for tablebase losses
pub const TB_LOSS_SCORE: Score = -TB_WIN_SCORE;

/// Global tablebase instance (lazy loaded when path is set)
///
/// Held in an `Arc` so that a lookup works on its own handle and the lock is
/// free while it reads the files: a slow or abandoned lookup must not block
/// `setoption name SyzygyPath`, which takes the write lock.
static TABLEBASE: RwLock<Option<Arc<Tablebase<Chess>>>> = RwLock::new(None);

/// The loaded tables, if any. The read lock is released before this returns.
fn tablebase_handle() -> Option<Arc<Tablebase<Chess>>> {
    TABLEBASE.read().unwrap().clone()
}

/// Fast atomic flag to avoid RwLock overhead when tablebases not loaded
static TABLEBASE_AVAILABLE: AtomicBool = AtomicBool::new(false);

/// Initialize the tablebase with the given path
pub fn init_tablebase(path: &str) -> Result<usize, String> {
    let path = Path::new(path);
    if !path.exists() {
        return Err(format!("Tablebase path does not exist: {}", path.display()));
    }

    let mut tb = Tablebase::new();
    let count = tb.add_directory(path).map_err(|e| format!("Failed to load tablebases: {}", e))?;

    let mut global_tb = TABLEBASE.write().unwrap();
    *global_tb = Some(Arc::new(tb));

    // Set atomic flag for fast checking in hot path
    TABLEBASE_AVAILABLE.store(true, Ordering::Release);

    Ok(count)
}

/// Check if tablebases are available (uses atomic flag for speed)
#[inline(always)]
pub fn tablebase_available() -> bool {
    TABLEBASE_AVAILABLE.load(Ordering::Acquire)
}

/// Convert our square representation to shakmaty's
/// Our engine: h1=0, g1=1, ..., a1=7, h2=8, ..., a8=63
/// Shakmaty:   a1=0, b1=1, ..., h1=7, a2=8, ..., h8=63
#[inline(always)]
fn convert_square(our_sq: i8) -> Square {
    let rank = our_sq / 8;
    let file = 7 - (our_sq % 8);
    // Safety: rank and file are in valid range 0-7
    Square::from_coords(shakmaty::File::new(file as u32), shakmaty::Rank::new(rank as u32))
}

/// Convert a bitboard from our representation to shakmaty's
fn convert_bitboard(mut our_bb: Bitboard) -> shakmaty::Bitboard {
    let mut result = shakmaty::Bitboard::EMPTY;
    while our_bb != 0 {
        let sq = our_bb.trailing_zeros() as i8;
        our_bb &= our_bb - 1;
        result = result.with(convert_square(sq));
    }
    result
}

/// Convert our Position to a shakmaty Chess position
fn position_to_chess(pos: &Position) -> Result<Chess, String> {
    let mut setup = Setup::empty();

    // Set up white pieces
    let white_pawns = convert_bitboard(pos.pieces[WHITE as usize].pawn_bitboard);
    let white_knights = convert_bitboard(pos.pieces[WHITE as usize].knight_bitboard);
    let white_bishops = convert_bitboard(pos.pieces[WHITE as usize].bishop_bitboard);
    let white_rooks = convert_bitboard(pos.pieces[WHITE as usize].rook_bitboard);
    let white_queens = convert_bitboard(pos.pieces[WHITE as usize].queen_bitboard);
    let white_king = convert_square(pos.pieces[WHITE as usize].king_square);

    // Set up black pieces
    let black_pawns = convert_bitboard(pos.pieces[BLACK as usize].pawn_bitboard);
    let black_knights = convert_bitboard(pos.pieces[BLACK as usize].knight_bitboard);
    let black_bishops = convert_bitboard(pos.pieces[BLACK as usize].bishop_bitboard);
    let black_rooks = convert_bitboard(pos.pieces[BLACK as usize].rook_bitboard);
    let black_queens = convert_bitboard(pos.pieces[BLACK as usize].queen_bitboard);
    let black_king = convert_square(pos.pieces[BLACK as usize].king_square);

    // Build the board
    for sq in white_pawns {
        setup.board.set_piece_at(
            sq,
            Piece {
                color: Color::White,
                role: Role::Pawn,
            },
        );
    }
    for sq in white_knights {
        setup.board.set_piece_at(
            sq,
            Piece {
                color: Color::White,
                role: Role::Knight,
            },
        );
    }
    for sq in white_bishops {
        setup.board.set_piece_at(
            sq,
            Piece {
                color: Color::White,
                role: Role::Bishop,
            },
        );
    }
    for sq in white_rooks {
        setup.board.set_piece_at(
            sq,
            Piece {
                color: Color::White,
                role: Role::Rook,
            },
        );
    }
    for sq in white_queens {
        setup.board.set_piece_at(
            sq,
            Piece {
                color: Color::White,
                role: Role::Queen,
            },
        );
    }
    setup.board.set_piece_at(
        white_king,
        Piece {
            color: Color::White,
            role: Role::King,
        },
    );

    for sq in black_pawns {
        setup.board.set_piece_at(
            sq,
            Piece {
                color: Color::Black,
                role: Role::Pawn,
            },
        );
    }
    for sq in black_knights {
        setup.board.set_piece_at(
            sq,
            Piece {
                color: Color::Black,
                role: Role::Knight,
            },
        );
    }
    for sq in black_bishops {
        setup.board.set_piece_at(
            sq,
            Piece {
                color: Color::Black,
                role: Role::Bishop,
            },
        );
    }
    for sq in black_rooks {
        setup.board.set_piece_at(
            sq,
            Piece {
                color: Color::Black,
                role: Role::Rook,
            },
        );
    }
    for sq in black_queens {
        setup.board.set_piece_at(
            sq,
            Piece {
                color: Color::Black,
                role: Role::Queen,
            },
        );
    }
    setup.board.set_piece_at(
        black_king,
        Piece {
            color: Color::Black,
            role: Role::King,
        },
    );

    // Set side to move
    setup.turn = if pos.mover == WHITE { Color::White } else { Color::Black };

    // Set en passant square
    if pos.en_passant_square != -1 {
        setup.ep_square = Some(convert_square(pos.en_passant_square));
    }

    // Set castling rights - for tablebase positions (<=6 pieces), castling is not possible
    // so we can leave castling_rights empty (the default)
    // In positions with more pieces we'd need to set this, but we won't probe those anyway

    // Set halfmove clock and fullmove number
    setup.halfmoves = pos.half_moves as u32;
    setup.fullmoves = std::num::NonZeroU32::new(pos.move_number as u32).unwrap_or(std::num::NonZeroU32::MIN);

    Chess::from_setup(setup, CastlingMode::Standard).map_err(|e| format!("Invalid position: {:?}", e))
}

/// Count total pieces on the board
#[inline(always)]
pub fn count_pieces(pos: &Position) -> u32 {
    let white = &pos.pieces[WHITE as usize];
    let black = &pos.pieces[BLACK as usize];

    white.pawn_bitboard.count_ones()
        + white.knight_bitboard.count_ones()
        + white.bishop_bitboard.count_ones()
        + white.rook_bitboard.count_ones()
        + white.queen_bitboard.count_ones()
        + 1 // white king
        + black.pawn_bitboard.count_ones()
        + black.knight_bitboard.count_ones()
        + black.bishop_bitboard.count_ones()
        + black.rook_bitboard.count_ones()
        + black.queen_bitboard.count_ones()
        + 1 // black king
}

/// Whether a position is safe to probe with the installed Syzygy tables.
///
/// Syzygy does not encode castling rights. Dropping live rights while converting
/// the position would probe a different game state, so reject the whole root
/// rather than mixing probed and unprobed child moves.
#[inline(always)]
pub fn can_probe(pos: &Position) -> bool {
    count_pieces(pos) <= TB_MAX_PIECES && pos.castle_flags == 0
}

/// Fast WDL-only probe for use during search (no DTZ probing).
/// Returns a flat score: TB_WIN_SCORE for wins, TB_LOSS_SCORE for losses, 0 for draws.
/// This is much faster than probe_dtz() since it avoids the expensive DTZ table lookup.
#[inline]
pub fn probe_wdl_only(pos: &Position) -> Option<Score> {
    // Quick check: only probe if we have few enough pieces
    if !can_probe(pos) {
        return None;
    }

    let tb = tablebase_handle()?;

    let chess = position_to_chess(pos).ok()?;

    match tb.probe_wdl(&chess) {
        Ok(wdl) => match wdl {
            AmbiguousWdl::Win => Some(TB_WIN_SCORE),
            AmbiguousWdl::Loss => Some(TB_LOSS_SCORE),
            _ => Some(0), // Draw, CursedWin, BlessedLoss, MaybeWin, MaybeLoss
        },
        Err(_) => None,
    }
}

/// Probe the tablebase for the current position using DTZ for accurate scoring.
/// Returns Some(score) if the position is in the tablebase, None otherwise.
///
/// DTZ (Distance To Zeroing) is used to ensure progress toward the win:
/// - For wins: score decreases with DTZ so faster wins are preferred
/// - For losses: score increases with DTZ so slower losses are preferred (gives opponent chances to err)
/// - For draws: score is 0
///
/// Use this at the root position for accurate move ordering. During search,
/// prefer probe_wdl_only() which is faster.
pub fn probe_dtz(pos: &Position) -> Option<Score> {
    // Quick check: only probe if we have few enough pieces
    if !can_probe(pos) {
        return None;
    }

    let tb = tablebase_handle()?;

    let chess = position_to_chess(pos).ok()?;

    // First check WDL to determine if position is won/drawn/lost
    let wdl = match tb.probe_wdl(&chess) {
        Ok(w) => w,
        Err(_) => return None,
    };

    // For draws and ambiguous results, return 0
    match wdl {
        AmbiguousWdl::Draw | AmbiguousWdl::CursedWin | AmbiguousWdl::BlessedLoss | AmbiguousWdl::MaybeWin | AmbiguousWdl::MaybeLoss => {
            return Some(0)
        }
        AmbiguousWdl::Win | AmbiguousWdl::Loss => {}
    }

    // For wins/losses, probe DTZ to get distance to zeroing move
    // This ensures the engine makes progress toward the win
    match tb.probe_dtz(&chess) {
        Ok(dtz) => {
            let dtz_value = match dtz {
                MaybeRounded::Rounded(d) | MaybeRounded::Precise(d) => d.0.abs() as Score,
            };

            // Clamp DTZ to reasonable range (max 500 plies)
            let dtz_clamped = dtz_value.min(500);

            match wdl {
                AmbiguousWdl::Win => {
                    // Win: higher score for faster wins (lower DTZ)
                    // Score ranges from TB_WIN_SCORE-500 to TB_WIN_SCORE
                    Some(TB_WIN_SCORE - dtz_clamped)
                }
                AmbiguousWdl::Loss => {
                    // Loss: higher (less negative) score for slower losses
                    // Score ranges from TB_LOSS_SCORE to TB_LOSS_SCORE+500
                    Some(TB_LOSS_SCORE + dtz_clamped)
                }
                _ => Some(0), // Should not reach here
            }
        }
        Err(_) => {
            // DTZ probe failed, fall back to plain WDL score
            match wdl {
                AmbiguousWdl::Win => Some(TB_WIN_SCORE),
                AmbiguousWdl::Loss => Some(TB_LOSS_SCORE),
                _ => Some(0),
            }
        }
    }
}

/// Test-only slow disk (`tb-delay` feature): sleep before a root lookup.
#[cfg(feature = "tb-delay")]
fn injected_root_delay() {
    use std::sync::atomic::AtomicU64;
    static LOOKUPS: AtomicU64 = AtomicU64::new(0);
    let read = |name: &str, default: u64| std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default);
    let every = read("RIVAL_TB_ROOT_DELAY_EVERY", 1).max(1);
    let delay_ms = read("RIVAL_TB_ROOT_DELAY_MS", 0);
    let n = LOOKUPS.fetch_add(1, Ordering::Relaxed) + 1;
    if delay_ms > 0 && n % every == 0 {
        std::thread::sleep(std::time::Duration::from_millis(delay_ms));
    }
}

/// Ask Syzygy for its root move recommendation.
///
/// This deliberately uses `Tablebase::best_move` instead of ranking the DTZ
/// values of child positions ourselves. A capture or pawn move is a zeroing
/// move *at the root*; looking only at the child loses that information and
/// can prefer a reversible move whose zeroing move is perpetually two plies
/// away (NET-1153).
pub fn probe_root_move(pos: &Position) -> Option<(String, Score)> {
    if !can_probe(pos) {
        return None;
    }

    #[cfg(feature = "tb-delay")]
    injected_root_delay();

    let tb = tablebase_handle()?;
    let chess = position_to_chess(pos).ok()?;

    let score = match tb.probe_wdl(&chess).ok()? {
        AmbiguousWdl::Win => TB_WIN_SCORE,
        AmbiguousWdl::Loss => TB_LOSS_SCORE,
        _ => 0,
    };
    let (best_move, _) = tb.best_move(&chess).ok()??;

    Some((UciMove::from_standard(&best_move).to_string(), score))
}

/// Root lookups running on their own threads, including abandoned ones.
static ROOT_LOOKUPS_IN_FLIGHT: AtomicUsize = AtomicUsize::new(0);

/// At most this many root lookups run at once. An abandoned lookup keeps its
/// thread until the tables answer, so on very slow storage they could pile up
/// move after move; past the limit the move is searched instead. Every search
/// thread makes its own root lookup, so the limit is well above the usual
/// thread counts.
const MAX_ROOT_LOOKUPS_IN_FLIGHT: usize = 64;

/// One slot of `ROOT_LOOKUPS_IN_FLIGHT`, given back when the lookup ends.
struct LookupSlot;

impl LookupSlot {
    fn take() -> Option<LookupSlot> {
        if ROOT_LOOKUPS_IN_FLIGHT.fetch_add(1, Ordering::AcqRel) >= MAX_ROOT_LOOKUPS_IN_FLIGHT {
            ROOT_LOOKUPS_IN_FLIGHT.fetch_sub(1, Ordering::AcqRel);
            return None;
        }
        Some(LookupSlot)
    }
}

impl Drop for LookupSlot {
    fn drop(&mut self) {
        ROOT_LOOKUPS_IN_FLIGHT.fetch_sub(1, Ordering::AcqRel);
    }
}

/// What became of a lookup that was given a deadline.
#[derive(Debug, PartialEq, Eq)]
enum Waited<T> {
    Answered(T),
    TimedOut,
    /// Not started: too many lookups are already running.
    Busy,
}

/// Run `lookup` on its own thread and wait for it until `deadline`.
///
/// The thread cannot be stopped, so after the deadline it runs on to its end
/// and its result is dropped. It holds its slot until then.
fn run_until<T: Send + 'static>(deadline: Instant, lookup: impl FnOnce() -> T + Send + 'static) -> Waited<T> {
    let Some(slot) = LookupSlot::take() else {
        return Waited::Busy;
    };
    let (sender, receiver) = mpsc::sync_channel(1);
    let spawned = std::thread::Builder::new().name("tb-root".to_string()).spawn(move || {
        let _slot = slot;
        // The receiver is gone after a timeout; nothing to do then.
        let _ = sender.send(lookup());
    });
    if spawned.is_err() {
        // The closure, and the slot in it, were dropped with the error.
        return Waited::Busy;
    }
    match receiver.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        Ok(answer) => Waited::Answered(answer),
        Err(_) => Waited::TimedOut,
    }
}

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

/// `probe_root_move` with a deadline.
///
/// A Syzygy lookup reads memory-mapped files and cannot be interrupted. On a
/// cold page cache or a busy disk it has taken hundreds of milliseconds
/// (NET-2039: up to 788 ms; later 5 s sudden-death checks: 461 ms with 571 ms
/// on the clock). The lookup therefore runs on its own thread and the caller
/// stops waiting at `deadline`. The abandoned lookup finishes in the
/// background, which also brings the pages into the cache for the next move.
pub fn probe_root_move_until(pos: &Position, deadline: Instant) -> RootProbe {
    if !can_probe(pos) {
        return RootProbe::NoMove;
    }
    let position = *pos;
    match run_until(deadline, move || probe_root_move(&position)) {
        Waited::Answered(Some((uci_move, score))) => RootProbe::Move(uci_move, score),
        Waited::Answered(None) => RootProbe::NoMove,
        Waited::TimedOut => RootProbe::TimedOut,
        Waited::Busy => RootProbe::Busy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fen::get_position;

    /// The slot tests share one process-wide counter, and one of them takes
    /// every slot, so they run one at a time.
    static SLOT_TESTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// Take the test lock, then wait for the workers that earlier tests
    /// abandoned: each still holds a slot until its lookup ends, and giving it
    /// back in the middle of the next test would change what that test sees.
    fn slot_tests() -> std::sync::MutexGuard<'static, ()> {
        let guard = SLOT_TESTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let started = Instant::now();
        while ROOT_LOOKUPS_IN_FLIGHT.load(Ordering::Acquire) != 0 {
            assert!(
                started.elapsed() < std::time::Duration::from_secs(60),
                "earlier lookups never ended"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        guard
    }

    #[test]
    fn run_until_returns_a_result_that_arrives_before_the_deadline() {
        let _serial = slot_tests();
        let deadline = Instant::now() + std::time::Duration::from_secs(30);
        assert_eq!(run_until(deadline, || 7), Waited::Answered(7));
    }

    #[test]
    fn run_until_stops_waiting_at_the_deadline() {
        let _serial = slot_tests();
        let started = Instant::now();
        let deadline = started + std::time::Duration::from_millis(20);
        let result = run_until(deadline, || {
            std::thread::sleep(std::time::Duration::from_millis(300));
            7
        });
        assert_eq!(result, Waited::TimedOut);
        assert!(started.elapsed() < std::time::Duration::from_millis(200));
    }

    #[test]
    fn run_until_with_a_past_deadline_does_not_wait() {
        let _serial = slot_tests();
        let started = Instant::now();
        let result = run_until(started, || {
            std::thread::sleep(std::time::Duration::from_millis(300));
            7
        });
        assert_eq!(result, Waited::TimedOut);
        assert!(started.elapsed() < std::time::Duration::from_millis(200));
    }

    #[test]
    fn a_lookup_slot_is_given_back_when_the_lookup_ends_not_at_the_deadline() {
        let _serial = slot_tests();
        // The lookup has timed out but not ended, so its slot is still held.
        let (release, hold) = mpsc::channel::<()>();
        let (done_tx, done_rx) = mpsc::channel::<()>();
        let result = run_until(Instant::now() + std::time::Duration::from_millis(10), move || {
            let _ = hold.recv_timeout(std::time::Duration::from_secs(30));
            let _ = done_tx.send(());
        });
        assert_eq!(result, Waited::TimedOut);
        assert_eq!(ROOT_LOOKUPS_IN_FLIGHT.load(Ordering::Acquire), 1);
        release.send(()).unwrap();
        done_rx.recv_timeout(std::time::Duration::from_secs(30)).unwrap();
    }

    #[test]
    fn no_slot_is_given_past_the_limit() {
        let _serial = slot_tests();
        let mut held = Vec::new();
        while let Some(slot) = LookupSlot::take() {
            held.push(slot);
            assert!(held.len() <= MAX_ROOT_LOOKUPS_IN_FLIGHT);
        }
        assert_eq!(run_until(Instant::now() + std::time::Duration::from_secs(30), || 7), Waited::Busy);
        drop(held);
    }

    #[test]
    fn root_probe_without_tables_or_with_too_many_pieces_has_no_move() {
        let _serial = slot_tests();
        let start = get_position("rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1");
        let deadline = Instant::now() + std::time::Duration::from_secs(30);
        assert_eq!(probe_root_move_until(&start, deadline), RootProbe::NoMove);
    }

    #[test]
    fn test_count_pieces_starting_position() {
        let pos = get_position("rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1");
        assert_eq!(count_pieces(&pos), 32);
    }

    #[test]
    fn test_count_pieces_kpk() {
        let pos = get_position("8/8/8/4k3/8/8/4P3/4K3 w - - 0 1");
        assert_eq!(count_pieces(&pos), 3);
    }

    #[test]
    fn test_count_pieces_krk() {
        let pos = get_position("8/8/8/4k3/8/8/8/R3K3 w - - 0 1");
        assert_eq!(count_pieces(&pos), 3);
    }

    #[test]
    fn test_convert_square() {
        // h1 in our system is 0, should be h1 (square 7) in shakmaty
        assert_eq!(convert_square(0), Square::H1);
        // a1 in our system is 7, should be a1 (square 0) in shakmaty
        assert_eq!(convert_square(7), Square::A1);
        // h8 in our system is 56, should be h8 (square 63) in shakmaty
        assert_eq!(convert_square(56), Square::H8);
        // a8 in our system is 63, should be a8 (square 56) in shakmaty
        assert_eq!(convert_square(63), Square::A8);
        // e4 in our system: rank=3, file=4 (e), so square = 3*8 + (7-4) = 27
        assert_eq!(convert_square(27), Square::E4);
    }

    #[test]
    fn tablebase_scores_stay_outside_the_mate_band() {
        assert!(TB_WIN_SCORE < crate::search::MATE_START);
        assert!(TB_LOSS_SCORE > -crate::search::MATE_START);
    }

    #[test]
    fn positions_with_castling_rights_are_not_probeable() {
        let with_rights = get_position("4k3/8/8/8/8/8/8/R3K2R w KQ - 0 1");
        let without_rights = get_position("4k3/8/8/8/8/8/8/R3K2R w - - 0 1");

        assert!(!can_probe(&with_rights));
        assert!(can_probe(&without_rights));
    }
}
