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
// Unused on WebAssembly outside the tests: no threads there.
#[cfg_attr(target_family = "wasm", allow(unused_imports))]
use std::thread;
use std::time::{Duration, Instant};

use rusty_rival::fen::{set_uci_notation, uci_notation_move};
use rusty_rival::search::{iterative_deepening, sync_nodes};
use rusty_rival::strength::{choose_move, Level};
use rusty_rival::types::{search_state_with_hash_mb, Position, SearchState, StopReason};

mod app;
mod position;

pub use app::{PositionInfo, Request, RivalEngine, SearchResult, Status, DEFAULT_OPENING_BOOK_MIN_ELO};
pub use position::GameState;
pub use rusty_rival::book::{BookEntry, BookError, BookSelection, PolyglotBook};

/// The engine's version (the `rusty-rival` package version).
pub const ENGINE_VERSION: &str = rusty_rival::VERSION;

/// The app engine's transposition table size: the Hash the strength levels
/// are calibrated at (NET-2200), so levels play exactly as measured. The Java
/// facade used 8 MiB; at 8 MiB the top levels choose differently in a few
/// positions (rival_app_reviewer, #148).
pub const DEFAULT_HASH_MB: usize = 16;

/// Largest transposition table an engine accepts. Well above what a phone
/// should use; the limit keeps the size arithmetic safe on 32-bit ARM.
pub const MAX_HASH_MB: usize = 1024;

/// Stack for the search thread, as the UCI binary gives its search threads.
#[cfg_attr(target_family = "wasm", allow(dead_code))]
pub(crate) const SEARCH_STACK_BYTES: usize = 16 * 1024 * 1024;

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
    /// The engine is searching: wait for the request to finish first (the
    /// Java facade's `IllegalStateException`).
    Busy(String),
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
            EngineError::Busy(m) => write!(f, "engine busy: {}", m),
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
    /// Play at a strength level (NET-2200) instead of searching for the best
    /// move. The level's node budget then bounds the search; the other limits
    /// are ignored, and a stop still ends it.
    pub strength: Option<StrengthLimit>,
}

/// A strength level and the game's seed, for [`SearchLimits::strength`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StrengthLimit {
    /// The level, from `rusty_rival::strength::Level::from_elo`.
    pub level: Level,
    /// The same for a whole game: with the position, it decides the level's
    /// seeded choices (`rusty_rival::strength::game_seed`).
    pub game_seed: u64,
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
    /// The engine's search state. `None` only between dropping an old state
    /// and building its replacement (`new_game`, panic recovery), so the two
    /// never exist together: each holds a hash table of `hash_mb`. A search
    /// that finds it `None` (the rebuild failed) builds it then.
    state: Option<Box<SearchState>>,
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
            state: Some(state),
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
        // Drop the old state first: building the new one while the old one
        // still exists would hold two hash tables at once.
        self.state = None;
        self.state = Some(on_engine_thread(move || Box::new(fresh_state(hash_mb)))?);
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
        let line = position::load_line(fen, moves, chess960)?;
        let stop = Arc::new(AtomicBool::new(false));
        *self.current_stop.lock().unwrap_or_else(|e| e.into_inner()) = Some(stop.clone());
        let limits = limits.clone();
        let result = on_engine_thread(|| self.search_here(line.position, line.history, chess960, &limits, stop));
        *self.current_stop.lock().unwrap_or_else(|e| e.into_inner()) = None;
        result?
    }

    /// The search on the calling thread, which must have the search stack
    /// ([`SEARCH_STACK_BYTES`]): the app API's worker thread, or
    /// `on_engine_thread`. A panic becomes `EngineError::Internal` and leaves
    /// the engine with a clean state.
    pub(crate) fn search_here(
        &mut self,
        position: Position,
        history: Vec<u128>,
        chess960: bool,
        limits: &SearchLimits,
        stop: Arc<AtomicBool>,
    ) -> Result<SearchOutcome, EngineError> {
        if position::legal_moves(&position).is_empty() {
            return Ok(SearchOutcome {
                best_move: None,
                score: 0,
                depth: 0,
                nodes: 0,
                elapsed_ms: 0,
                finish: Finish::NoLegalMove,
            });
        }
        let hash_mb = self.config.hash_mb;
        let state: &mut SearchState = self.state.get_or_insert_with(|| Box::new(fresh_state(hash_mb)));
        match catch_unwind(AssertUnwindSafe(|| run_search(state, position, history, chess960, limits, stop))) {
            Ok(outcome) => Ok(outcome),
            Err(panic) => {
                // The search stopped part-way through changing its tables:
                // start again from a clean state rather than trust them
                // (dropping the old one first, as new_game does).
                self.state = None;
                self.state = Some(Box::new(fresh_state(hash_mb)));
                Err(EngineError::Internal(panic_message(panic.as_ref())))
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

/// Runs `f` on a new thread with the search stack and waits for it (on
/// WebAssembly: on the calling thread). A panic in `f` becomes
/// `EngineError::Internal`, except on WebAssembly: `wasm32-wasip1` builds
/// with `panic = "abort"`, so `catch_unwind` catches nothing there and a
/// panic traps the module instance. The host must load a new instance.
fn on_engine_thread<'a, T: Send + 'a>(f: impl FnOnce() -> T + Send + 'a) -> Result<T, EngineError> {
    // WebAssembly has no threads here: run on the calling thread, whose stack
    // the module is linked with at search size.
    #[cfg(target_family = "wasm")]
    return catch_unwind(AssertUnwindSafe(f)).map_err(|panic| EngineError::Internal(panic_message(panic.as_ref())));
    #[cfg(not(target_family = "wasm"))]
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
    if let Some(strength) = limits.strength {
        // A level is its node budget, not a time (strength.rs's requirements:
        // one thread, stop cleared, history set, end_time far away). The same
        // function UCI_LimitStrength calls, so the app plays the calibrated levels.
        let end = start + NO_TIME_LIMIT;
        state.end_time = end;
        state.soft_time_limit = end;
        state.original_soft_time_limit = end;
        let r = choose_move(&mut position, state, &strength.level, strength.game_seed);
        let stopped = state.stop.load(Ordering::Relaxed);
        return SearchOutcome {
            best_move: if r.mv == 0 { None } else { Some(uci_notation_move(r.mv)) },
            score: r.score,
            depth: r.depth,
            nodes: r.nodes,
            elapsed_ms: start.elapsed().as_millis() as u64,
            finish: if stopped { Finish::Stopped } else { Finish::Completed },
        };
    }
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
