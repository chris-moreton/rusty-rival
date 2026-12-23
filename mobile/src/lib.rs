//! Rusty Rival embedded in an app process.
//!
//! This crate is the base the app API (NET-2199) and the Android and iOS
//! packages (NET-2204, NET-2205) build on. It uses the engine library with its
//! default features off, so it contains no Syzygy code (and none of the GPL
//! `shakmaty` crates), no UCI command layer, no line editor and no allocator
//! override, and the engine writes nothing to stdout. (A panic, should one
//! happen, still passes through the process's panic hook, which by default
//! writes to stderr, before it is turned into an error.)
//!
//! * An [`Engine`] owns all of its state: transposition table, pawn hash,
//!   history and correction tables. Two engines in one process do not share
//!   anything they write, and an engine can be created, used and dropped any
//!   number of times. What engines do share is read-only: the move tables and
//!   the NNUE network, which is embedded in the library and parsed once per
//!   process.
//! * A search runs on a thread of its own with a 16 MiB stack (an app's
//!   threads have far less than the recursive search needs) and one search
//!   thread only. The calling thread waits for it; [`StopHandle`] stops it
//!   from any other thread.
//! * A panic inside the engine never crosses this crate's boundary: it comes
//!   back as [`EngineError::Internal`], and the engine's own state is left as
//!   it was before the call.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use rusty_rival::fen::{get_position, set_uci_notation, uci_notation_move};
use rusty_rival::make_move::make_move;
use rusty_rival::moves::{generate_moves, is_check};
use rusty_rival::search::{iterative_deepening, sync_nodes};
use rusty_rival::types::{search_state_with_hash_mb, Position, SearchState, StopReason, BLACK, WHITE};
use rusty_rival::utils::{hydrate_move_from_algebraic_move, is_legal_move};

/// The engine's version (the `rusty-rival` package version).
pub const ENGINE_VERSION: &str = rusty_rival::VERSION;

/// Default transposition table size, as in the Java engine's app facade.
pub const DEFAULT_HASH_MB: usize = 8;

/// Largest transposition table an engine accepts. Well above what a phone
/// should use; the limit keeps the size arithmetic safe on 32-bit ARM.
pub const MAX_HASH_MB: usize = 1024;

/// Stack for the search thread, as the UCI binary gives its search threads.
const SEARCH_STACK_BYTES: usize = 16 * 1024 * 1024;

/// Deepest search the engine runs, as for UCI `go` without a depth.
const MAX_SEARCH_DEPTH: u8 = 250;

/// The search deadline used when there is no time limit (as UCI `go infinite`).
const NO_TIME_LIMIT: Duration = Duration::from_secs(86_400);

/// Why a call failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineError {
    /// The FEN is malformed or describes an impossible position.
    InvalidFen(String),
    /// A move in the list is malformed or not legal where it is played.
    IllegalMove(String),
    /// A setting or limit is out of range.
    InvalidArgument(String),
    /// The engine failed inside (a panic, or no thread could be started).
    /// The engine is still usable.
    Internal(String),
}

impl std::fmt::Display for EngineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EngineError::InvalidFen(m) => write!(f, "invalid FEN: {}", m),
            EngineError::IllegalMove(m) => write!(f, "illegal move: {}", m),
            EngineError::InvalidArgument(m) => write!(f, "invalid argument: {}", m),
            EngineError::Internal(m) => write!(f, "internal engine error: {}", m),
        }
    }
}

impl std::error::Error for EngineError {}

/// Settings fixed when an engine is created.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineConfig {
    /// Transposition table size in MiB, 1 to [`MAX_HASH_MB`]. Rounded down to
    /// a power-of-two number of entries, as the UCI `Hash` option is.
    pub hash_mb: usize,
}

impl Default for EngineConfig {
    fn default() -> Self {
        EngineConfig { hash_mb: DEFAULT_HASH_MB }
    }
}

/// When a search ends. With none of these set the search runs until it is
/// stopped through a [`StopHandle`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchLimits {
    /// Search for this long, in milliseconds. This is the search's hard
    /// deadline, with no margin: the result arrives just after it. (The app
    /// API, NET-2199, keeps the Java facade's margin.)
    pub move_time_ms: Option<u64>,
    /// Search to this depth (1 to 250).
    pub depth: Option<u8>,
    /// Stop after about this many nodes. The search checks the limit every
    /// 1,000 nodes, so a limit below 1,000 searches 1,000.
    pub nodes: Option<u64>,
}

/// How a search finished.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Finish {
    /// The search ended by itself: it reached the depth limit, found a forced
    /// mate, or the position had one legal move.
    Completed,
    /// Stopped through a [`StopHandle`].
    Stopped,
    /// The move time ran out.
    TimeUp,
    /// The node limit was reached.
    NodeLimit,
    /// The side to move has no legal move (checkmate or stalemate); nothing
    /// was searched.
    NoLegalMove,
}

/// The result of a search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchOutcome {
    /// The move in UCI notation (castling as king-takes-rook when the search
    /// was for Chess960), or `None` when there is no legal move.
    pub best_move: Option<String>,
    /// Score in centipawns from the side to move's view; mate scores as the
    /// engine reports them internally. Meaningless when `depth` is 0 (a search
    /// stopped before its first iteration finished): it then reads as a lost
    /// score, -10000, and the move is the first one tried, not a searched one.
    pub score: i32,
    /// Deepest completed iteration.
    pub depth: u8,
    /// Nodes searched.
    pub nodes: u64,
    /// Time from the start of the search to its end, in milliseconds.
    pub elapsed_ms: u64,
    /// Why it ended.
    pub finish: Finish,
}

/// Stops the engine's search in progress from any thread. Stopping when no
/// search is running does nothing, and never affects a later search.
#[derive(Debug, Clone)]
pub struct StopHandle {
    current: Arc<Mutex<Option<Arc<AtomicBool>>>>,
}

impl StopHandle {
    /// Ask the running search, if any, to stop. The search then returns the
    /// best move it has found so far as soon as it can.
    pub fn stop(&self) {
        if let Some(flag) = self.current.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            flag.store(true, Ordering::Relaxed);
        }
    }
}

/// One engine instance: its own transposition table and search tables.
///
/// Searches run one at a time (`search` takes `&mut self`). Learned move
/// ordering carries from one search to the next, as in the UCI engine during
/// a game; [`Engine::new_game`] clears it.
pub struct Engine {
    config: EngineConfig,
    state: Box<SearchState>,
    current_stop: Arc<Mutex<Option<Arc<AtomicBool>>>>,
}

impl Engine {
    /// Create an engine.
    pub fn new(config: EngineConfig) -> Result<Engine, EngineError> {
        if !(1..=MAX_HASH_MB).contains(&config.hash_mb) {
            return Err(EngineError::InvalidArgument(format!(
                "hash size must be 1 to {} MiB, not {}",
                MAX_HASH_MB, config.hash_mb
            )));
        }
        let hash_mb = config.hash_mb;
        let state = on_engine_thread(move || Box::new(fresh_state(hash_mb)))?;
        Ok(Engine {
            config,
            state,
            current_stop: Arc::new(Mutex::new(None)),
        })
    }

    /// The settings this engine was created with.
    pub fn config(&self) -> &EngineConfig {
        &self.config
    }

    /// A handle that stops this engine's searches from another thread.
    pub fn stop_handle(&self) -> StopHandle {
        StopHandle {
            current: self.current_stop.clone(),
        }
    }

    /// Forget everything learned in earlier searches: a cleared transposition
    /// table and history tables, as a newly created engine has.
    pub fn new_game(&mut self) -> Result<(), EngineError> {
        let hash_mb = self.config.hash_mb;
        self.state = on_engine_thread(move || Box::new(fresh_state(hash_mb)))?;
        Ok(())
    }

    /// Search the position reached by playing `moves` (UCI notation, castling
    /// in either spelling) from `fen`, and return the best move. Blocks until
    /// the search ends; [`StopHandle::stop`] ends it early.
    ///
    /// Earlier positions in `moves` count for repetition. `chess960` sets how
    /// the result writes a castle (king-takes-rook); a Chess960 position
    /// itself is described by its FEN (Shredder-FEN or X-FEN castling rights).
    pub fn search(&mut self, fen: &str, moves: &[&str], chess960: bool, limits: &SearchLimits) -> Result<SearchOutcome, EngineError> {
        check_limits(limits)?;
        let (position, history) = setup_position(fen, moves)?;

        if !has_legal_move(&position) {
            return Ok(SearchOutcome {
                best_move: None,
                score: 0,
                depth: 0,
                nodes: 0,
                elapsed_ms: 0,
                finish: Finish::NoLegalMove,
            });
        }

        let stop = Arc::new(AtomicBool::new(false));
        *self.current_stop.lock().unwrap_or_else(|e| e.into_inner()) = Some(stop.clone());

        let state: &mut SearchState = &mut self.state;
        let limits = limits.clone();
        let result = on_engine_thread(move || run_search(state, position, history, chess960, &limits, stop));

        *self.current_stop.lock().unwrap_or_else(|e| e.into_inner()) = None;

        match result {
            Ok(outcome) => Ok(outcome),
            Err(error) => {
                // The search stopped part-way through changing its tables:
                // start again from a clean state rather than trust them.
                self.new_game()?;
                Err(error)
            }
        }
    }
}

/// A search state with nothing learned and a `hash_mb` table, set up for an
/// app: one thread, no output.
fn fresh_state(hash_mb: usize) -> SearchState {
    let mut state = search_state_with_hash_mb(hash_mb);
    state.show_info = false;
    state
}

fn check_limits(limits: &SearchLimits) -> Result<(), EngineError> {
    if let Some(depth) = limits.depth {
        if depth == 0 || depth > MAX_SEARCH_DEPTH {
            return Err(EngineError::InvalidArgument(format!(
                "depth must be 1 to {}, not {}",
                MAX_SEARCH_DEPTH, depth
            )));
        }
    }
    if limits.move_time_ms == Some(0) {
        return Err(EngineError::InvalidArgument("move time must be at least 1 ms".to_string()));
    }
    if limits.nodes == Some(0) {
        return Err(EngineError::InvalidArgument("node limit must be at least 1".to_string()));
    }
    Ok(())
}

/// Runs `f` on a new thread with the search stack and waits for it. A panic in
/// `f` becomes `EngineError::Internal`.
fn on_engine_thread<'a, T: Send + 'a>(f: impl FnOnce() -> T + Send + 'a) -> Result<T, EngineError> {
    thread::scope(|scope| {
        let handle = thread::Builder::new()
            .name("rusty-rival".to_string())
            .stack_size(SEARCH_STACK_BYTES)
            .spawn_scoped(scope, move || catch_unwind(AssertUnwindSafe(f)))
            .map_err(|e| EngineError::Internal(format!("cannot start the engine thread: {}", e)))?;
        match handle.join() {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(panic)) | Err(panic) => Err(EngineError::Internal(panic_message(panic.as_ref()))),
        }
    })
}

fn panic_message(panic: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = panic.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = panic.downcast_ref::<String>() {
        s.clone()
    } else {
        "engine panicked".to_string()
    }
}

/// The search itself, on the engine thread, in the engine's own state: what
/// it learns stays there for the next search. This is the single-threaded
/// search the UCI `bench` runs (`go depth` through `run_command_sync`).
fn run_search(
    state: &mut SearchState,
    mut position: Position,
    history: Vec<u128>,
    chess960: bool,
    limits: &SearchLimits,
    stop: Arc<AtomicBool>,
) -> SearchOutcome {
    // The thread's move notation (NET-1762): set here, on the thread that
    // writes the result, never inherited from the caller's thread.
    set_uci_notation(chess960, position.castle_rook_squares());

    state.history = history;
    state.nodes = 0;
    state.synced_nodes = 0;
    state.sel_depth = 0;
    state.qnodes = 0;
    state.nodes_limit = limits.nodes.unwrap_or(u64::MAX);
    state.stop = stop;
    state.stop_reason = Arc::new(AtomicU8::new(StopReason::None as u8));
    state.shared_nodes = Arc::new(AtomicU64::new(0));
    state.thread_id = 0;
    state.show_info = false;
    state.search_moves = None;
    state.time_management_active = false;
    state.root_tb_probe_allowed = false;
    state.is_ponder_search = false;
    state.ponder_applied = false;
    state.pondering = Arc::new(AtomicBool::new(false));

    let start = Instant::now();
    let budget = limits.move_time_ms.map(Duration::from_millis).unwrap_or(NO_TIME_LIMIT);
    let end = start + budget;
    state.end_time = end;
    state.soft_time_limit = end;
    state.original_soft_time_limit = end;

    let max_depth = limits.depth.unwrap_or(MAX_SEARCH_DEPTH);
    let best = iterative_deepening(&mut position, max_depth, state, 1);
    let elapsed_ms = start.elapsed().as_millis() as u64;

    sync_nodes(state);
    let nodes = state.shared_nodes.load(Ordering::Relaxed).max(state.nodes);
    let finish = match state.stop_reason.load(Ordering::Relaxed) {
        r if r == StopReason::External as u8 => Finish::Stopped,
        r if r == StopReason::NodeLimit as u8 => Finish::NodeLimit,
        r if r == StopReason::None as u8 => Finish::Completed,
        _ => Finish::TimeUp,
    };
    SearchOutcome {
        best_move: if best == 0 { None } else { Some(uci_notation_move(best)) },
        score: state.selected_result().1,
        depth: state.last_completed_depth,
        nodes,
        elapsed_ms,
        finish,
    }
}

/// The position after `moves` from `fen`, and the position keys of the game so
/// far (for repetition), as UCI `position fen ... moves ...` builds them.
fn setup_position(fen: &str, moves: &[&str]) -> Result<(Position, Vec<u128>), EngineError> {
    let fen = check_fen(fen)?;
    let mut position =
        catch_unwind(|| get_position(&fen)).map_err(|_| EngineError::InvalidFen(format!("cannot read the position: {}", fen)))?;
    let opponent = if position.mover == WHITE { BLACK } else { WHITE };
    if is_check(&position, opponent) {
        return Err(EngineError::InvalidFen("the side not to move is in check".to_string()));
    }

    let mut history = vec![position.zobrist_lock];
    for &m in moves {
        if !is_legal_move(&position, m) {
            return Err(EngineError::IllegalMove(m.to_string()));
        }
        let mv = hydrate_move_from_algebraic_move(&position, m.to_string());
        let mut next = position;
        make_move(&position, mv, &mut next);
        history.push(next.zobrist_lock);
        position = next;
    }
    Ok((position, history))
}

fn has_legal_move(position: &Position) -> bool {
    generate_moves(position).into_iter().any(|m| {
        let mut next = *position;
        make_move(position, m, &mut next);
        !is_check(&next, position.mover)
    })
}

/// Checks the shape of a FEN, as the UCI `position` command does, and returns
/// it with move counters added when it has none. The board must have exactly
/// one king of each colour: the position reader indexes off the board
/// otherwise (NET-369).
fn check_fen(fen: &str) -> Result<String, EngineError> {
    let fields: Vec<&str> = fen.split_whitespace().collect();
    let invalid = |why: &str| Err(EngineError::InvalidFen(format!("{}: {}", why, fen)));
    if fields.len() != 4 && fields.len() != 6 {
        return invalid("needs 4 or 6 fields");
    }

    let ranks: Vec<&str> = fields[0].split('/').collect();
    if ranks.len() != 8 {
        return invalid("the board needs 8 ranks");
    }
    for rank in &ranks {
        let mut squares = 0u32;
        let mut last_was_digit = false;
        for c in rank.chars() {
            match c {
                '1'..='8' if !last_was_digit => {
                    squares += c.to_digit(10).unwrap_or(0);
                    last_was_digit = true;
                }
                'p' | 'n' | 'b' | 'r' | 'q' | 'k' | 'P' | 'N' | 'B' | 'R' | 'Q' | 'K' => {
                    squares += 1;
                    last_was_digit = false;
                }
                _ => return invalid("bad character or digits in a row on the board"),
            }
        }
        if squares != 8 {
            return invalid("a rank does not have 8 squares");
        }
    }
    if fields[0].matches('K').count() != 1 || fields[0].matches('k').count() != 1 {
        return invalid("needs exactly one king of each colour");
    }
    if fields[1] != "w" && fields[1] != "b" {
        return invalid("side to move must be w or b");
    }
    let castling = fields[2];
    if castling != "-"
        && (castling.is_empty()
            || castling.len() > 4
            || !castling.chars().all(|c| matches!(c, 'K' | 'Q' | 'k' | 'q' | 'A'..='H' | 'a'..='h')))
    {
        return invalid("bad castling rights");
    }
    let ep = fields[3].as_bytes();
    if fields[3] != "-" && !(ep.len() == 2 && (b'a'..=b'h').contains(&ep[0]) && (ep[1] == b'3' || ep[1] == b'6')) {
        return invalid("bad en passant square");
    }
    if fields.len() == 6 {
        let halfmove = fields[4].parse::<u32>();
        let fullmove = fields[5].parse::<u32>();
        if halfmove.is_err() || !matches!(fullmove, Ok(n) if n >= 1) {
            return invalid("bad move counters");
        }
        Ok(fields.join(" "))
    } else {
        Ok(format!("{} 0 1", fields.join(" ")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_fen_accepts_and_completes() {
        assert_eq!(check_fen("8/8/8/8/8/8/8/K6k w - -").unwrap(), "8/8/8/8/8/8/8/K6k w - - 0 1");
        assert!(check_fen("rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1").is_ok());
        assert!(check_fen("bqnb1rkr/pp3ppp/3ppn2/2p5/5P2/P2P4/NPP1P1PP/BQ1BNRKR w HFhf - 2 9").is_ok());
    }

    #[test]
    fn check_fen_rejects_malformed() {
        for fen in [
            "",
            "8/8/8/8/8/8/8/8 w - - 0 1",
            "8/8/8/8/8/8/8/K6k x - - 0 1",
            "8/8/8/8/8/8/8/K7k w - - 0 1",
            "8/8/8/8/8/8/8/K15k w - - 0 1",
            "8/8/8/8/8/8/K6k w - - 0 1",
            "8/8/8/8/8/8/8/K6k w - e4 0 1",
            "8/8/8/8/8/8/8/K6k w - - 0",
            "8/8/8/8/8/8/8/K6k w - - 0 0",
            "8/8/8/8/8/8/8/KK5k w - - 0 1",
            "8/8/8/8/8/8/8/K6k w XYZ - 0 1",
        ] {
            assert!(matches!(check_fen(fen), Err(EngineError::InvalidFen(_))), "{}", fen);
        }
    }
}
