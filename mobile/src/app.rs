//! The app API: the same behaviour as the Java engine's `RivalEngine` facade
//! (rivalchess-uci `api/RivalEngine.kt`), which the Android app calls today.
//!
//! * One search at a time per engine. Every other call needs the engine idle
//!   and fails with [`EngineError::Busy`] otherwise (Java: `IllegalStateException`).
//! * [`RivalEngine::start_search`] checks the position and the line before it
//!   returns, then searches on a worker thread of its own, which ends with
//!   the request: no engine thread remains between searches.
//! * A [`Request`] is stopped, polled or awaited; a stop reaches only its own
//!   search, and a stopped request reports [`Status::Stopped`] with no move.
//! * Bad input (FEN, move, Elo, move time) fails with
//!   [`EngineError::InvalidFen`], [`EngineError::IllegalMove`] or
//!   [`EngineError::InvalidArgument`] (Java: `IllegalArgumentException`).

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
// Unused on WebAssembly outside the tests: no threads there.
#[cfg_attr(target_family = "wasm", allow(unused_imports))]
use std::thread;

use rusty_rival::book::{book_allowed, BookSelection, PolyglotBook, DEFAULT_BOOK_MIN_ELO};
use rusty_rival::utils::format_uci_score;

use crate::position::{self, GameState};
#[cfg(not(target_family = "wasm"))]
use crate::SEARCH_STACK_BYTES;
use crate::{Engine, EngineConfig, EngineError, Finish, SearchLimits, StrengthLimit};
use rusty_rival::strength::{game_seed, Level};

/// Shortest move time the API accepts, in milliseconds (Java `MIN_SEARCH_MILLIS`).
pub const MIN_MOVE_TIME_MS: u64 = 25;
/// Longest move time the API accepts: one hour (Java `MAX_SEARCH_MILLIS`).
pub const MAX_MOVE_TIME_MS: u64 = 60 * 60 * 1000;
/// Lowest strength level, in Elo.
pub const MIN_ELO: i32 = 400;
/// Highest strength level, in Elo.
pub const MAX_ELO: i32 = 2800;
/// Limited-strength levels below this Elo do not use the opening book unless
/// the app changes it (Java `DEFAULT_OPENING_BOOK_MIN_ELO`).
pub const DEFAULT_OPENING_BOOK_MIN_ELO: i32 = DEFAULT_BOOK_MIN_ELO;
/// The standard start position.
pub const START_FEN: &str = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";

/// Most of the move time is searched; this much is kept back to deliver the
/// result: 50 ms, or half the move time when that is less (Java v41.0.0,
/// which made 25 ms searches really search: about 13 ms of it).
fn search_budget_ms(move_time_ms: u64) -> u64 {
    move_time_ms - (move_time_ms / 2).min(50)
}

/// How a search request ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// The engine chose a move.
    Move,
    /// The request was stopped before its result was published: no move.
    Stopped,
    /// The side to move has no legal move (checkmate or stalemate).
    NoLegalMove,
}

/// The result of a search request (Java `RivalEngine.Result`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchResult {
    /// How the request ended.
    pub status: Status,
    /// The move in lower-case UCI coordinates, for [`Status::Move`] only.
    /// Chess960 castles are written king-takes-rook.
    pub uci_move: Option<String>,
    /// Nodes searched (0 for a book move or no search).
    pub nodes: u64,
    /// Deepest completed iteration (0 for a book move or no search).
    pub depth: u32,
    /// Search time in milliseconds (0 for a book move or no search).
    pub elapsed_ms: u64,
    /// The score as text, `cp 38`, `mate 2` or `mate -3`, from the engine's
    /// side; `None` for a book move, or when no iteration completed.
    pub score: Option<String>,
    /// True when the move came from the opening book rather than a search.
    pub is_book_move: bool,
}

impl SearchResult {
    fn without_move(status: Status) -> SearchResult {
        SearchResult {
            status,
            uci_move: None,
            nodes: 0,
            depth: 0,
            elapsed_ms: 0,
            score: None,
            is_book_move: false,
        }
    }
}

/// A position after a line of moves (Java `RivalEngine.Position`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PositionInfo {
    /// The current position as FEN, full-move number counted from the start FEN.
    pub fen: String,
    /// Every legal move in lower-case UCI coordinates (promotions as `a7a8q`,
    /// `a7a8r`, `a7a8b`, `a7a8n`; a Chess960 castle as king-takes-rook).
    pub legal_moves: Vec<String>,
    /// Check, mate, stalemate or a claimable draw.
    pub state: GameState,
}

/// What a finished request hands to whoever waits for it.
type Outcome = Result<SearchResult, EngineError>;

/// One search request (Java `RivalEngine.Request`).
pub struct Request {
    job: Arc<Job>,
    shared: Arc<Shared>,
}

struct Job {
    /// The search's stop flag, armed before the request is returned.
    stop: Arc<AtomicBool>,
    /// Set by `Request::stop` while this request is the engine's active one.
    stopped: AtomicBool,
    result: Mutex<Option<Outcome>>,
    done: Condvar,
}

impl Request {
    /// Ask this request's search to stop, without waiting for it. Its result
    /// is then [`Status::Stopped`] with no move. Does nothing once the result
    /// is published, and never touches a later request.
    pub fn stop(&self) {
        let inner = self.shared.lock();
        if inner.active.as_ref().is_some_and(|active| Arc::ptr_eq(active, &self.job)) {
            self.job.stopped.store(true, Ordering::SeqCst);
            self.job.stop.store(true, Ordering::SeqCst);
        }
    }

    /// True once the result is available.
    pub fn is_done(&self) -> bool {
        lock(&self.job.result).is_some()
    }

    /// Wait for the result. An internal failure of the search comes back as
    /// [`EngineError::Internal`] (Java: `ExecutionException`).
    pub fn wait(&self) -> Result<SearchResult, EngineError> {
        let mut result = lock(&self.job.result);
        while result.is_none() {
            result = self.job.done.wait(result).unwrap_or_else(|e| e.into_inner());
        }
        result
            .clone()
            .unwrap_or_else(|| Err(EngineError::Internal("no result".to_string())))
    }
}

/// A chess engine for an app (Java `RivalEngine`).
pub struct RivalEngine {
    shared: Arc<Shared>,
}

struct Shared {
    inner: Mutex<Inner>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        lock(&self.inner)
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

struct Inner {
    /// The engine, or `None` while a worker has it.
    engine: Option<Engine>,
    config: EngineConfig,
    active: Option<Arc<Job>>,
    /// The strength level in Elo, or `None` for full strength.
    strength_elo: Option<i32>,
    /// The game's base seed, drawn at `new_game` (or set for a replay). With
    /// the line's start position it makes the seed of the strength levels'
    /// choices, like UCI's base seed after `ucinewgame`.
    game_seed: u64,
    /// The last searched line (start FEN, moves), to notice a new game
    /// started without `new_game`.
    last_line: Option<(String, Vec<String>)>,
    /// True once a search has used the current base seed.
    seed_in_use: bool,
    /// Test switch: the next worker panics after its search (tests Publisher).
    #[cfg(test)]
    panic_next_worker: bool,
    /// Test switch: the next worker waits this long before it publishes
    /// (tests that a stop beats a result not yet published).
    #[cfg(test)]
    delay_next_worker_ms: u64,
    random: Random,
    book: Option<Arc<PolyglotBook>>,
    book_enabled: bool,
    book_min_elo: i32,
    book_selection: BookSelection,
}

impl Inner {
    fn require_idle(&self) -> Result<(), EngineError> {
        if self.active.is_some() {
            Err(EngineError::Busy("Wait for the previous request to finish first".to_string()))
        } else {
            Ok(())
        }
    }

    /// A legal book move for the line's position when the book applies: a
    /// book set and enabled, an orthodox game, a legal move to play, and full
    /// strength or a level from the book's minimum Elo up.
    fn book_move(&mut self, line: &position::Line, legal: &[String], chess960: bool) -> Option<String> {
        let book = self.book.clone()?;
        if !self.book_enabled || legal.is_empty() || !book_allowed(chess960, self.strength_elo, self.book_min_elo) {
            return None;
        }
        let random = self.random.next_f64();
        book.choose(&position::current_fen(line), self.book_selection, random, |m| {
            legal.iter().any(|l| l == m)
        })
    }

    /// The engine, made afresh if the last one was lost (a worker that
    /// failed, or a search thread that could not be started).
    fn engine(&mut self) -> Result<&mut Engine, EngineError> {
        if self.engine.is_none() {
            self.engine = Some(Engine::new(self.config.clone())?);
        }
        Ok(self.engine.as_mut().expect("just made"))
    }
}

/// Hands a request's result and the engine back on every way out of the
/// worker thread: through `publish` when the search returns, or from `drop`
/// if anything on the worker panics, as Java's `finally` does. Without it a
/// failed worker would leave the engine busy for ever and `wait` blocked.
struct Publisher {
    shared: Arc<Shared>,
    job: Arc<Job>,
    engine: Option<Engine>,
    published: bool,
    on_done: Option<Box<dyn FnOnce(Outcome) + Send>>,
}

impl Publisher {
    fn engine(&mut self) -> &mut Engine {
        self.engine.as_mut().expect("the worker owns the engine until it publishes")
    }

    /// Publish under the engine lock, as Java does: a stop that got in before
    /// this point turns the result into STOPPED.
    /// Then calls the request's callback, if it has one, with the result.
    fn publish(&mut self, searched: Outcome) {
        let outcome = {
            let mut inner = self.shared.lock();
            let outcome = if searched.is_ok() && self.job.stopped.load(Ordering::SeqCst) {
                Ok(SearchResult::without_move(Status::Stopped))
            } else {
                searched
            };
            // `None` after a failure: the next call makes a new engine.
            inner.engine = self.engine.take();
            inner.active = None;
            *lock(&self.job.result) = Some(outcome.clone());
            outcome
        };
        self.published = true;
        self.job.done.notify_all();
        if let Some(on_done) = self.on_done.take() {
            on_done(outcome);
        }
    }
}

impl Drop for Publisher {
    fn drop(&mut self) {
        if !self.published {
            // Its tables may be half-written: do not hand this engine back.
            self.engine = None;
            self.publish(Err(EngineError::Internal("the search thread failed".to_string())));
        }
    }
}

impl RivalEngine {
    /// The standard start position.
    pub const START_FEN: &'static str = START_FEN;

    /// An engine with a 16 MiB hash (the Hash the levels are calibrated at),
    /// at full strength.
    pub fn new() -> Result<RivalEngine, EngineError> {
        RivalEngine::with_config(EngineConfig::default())
    }

    /// An engine with the given settings, at full strength.
    pub fn with_config(config: EngineConfig) -> Result<RivalEngine, EngineError> {
        let engine = Engine::new(config.clone())?;
        let mut random = Random::from_entropy();
        let game_seed = random.next_u64();
        Ok(RivalEngine {
            shared: Arc::new(Shared {
                inner: Mutex::new(Inner {
                    engine: Some(engine),
                    config,
                    active: None,
                    strength_elo: None,
                    game_seed,
                    last_line: None,
                    seed_in_use: false,
                    #[cfg(test)]
                    panic_next_worker: false,
                    #[cfg(test)]
                    delay_next_worker_ms: 0,
                    random,
                    book: None,
                    book_enabled: true,
                    book_min_elo: DEFAULT_OPENING_BOOK_MIN_ELO,
                    book_selection: BookSelection::WeightedRandom,
                }),
            }),
        })
    }

    /// Play at `elo` (400 to 2800) from the next search on. Stays set across
    /// [`new_game`](Self::new_game).
    ///
    /// The calibrated levels of NET-2200: a level searches with its node
    /// budget and seeded error model (`rusty_rival::strength::choose_move`,
    /// as UCI_LimitStrength), not the move time.
    pub fn set_strength_elo(&self, elo: i32) -> Result<(), EngineError> {
        let mut inner = self.shared.lock();
        inner.require_idle()?;
        if !(MIN_ELO..=MAX_ELO).contains(&elo) {
            return Err(EngineError::InvalidArgument(format!("Elo must be in {}..{}", MIN_ELO, MAX_ELO)));
        }
        inner.strength_elo = Some(elo);
        Ok(())
    }

    /// Play at full strength from the next search on.
    pub fn clear_strength_limit(&self) -> Result<(), EngineError> {
        let mut inner = self.shared.lock();
        inner.require_idle()?;
        inner.strength_elo = None;
        Ok(())
    }

    /// The strength level in Elo, or `None` at full strength.
    pub fn strength_elo(&self) -> Option<i32> {
        self.shared.lock().strength_elo
    }

    /// The opening book bundled with the engine (Rival's own book from the
    /// Lichess database), read on first use and shared by every engine.
    pub fn bundled_book() -> Arc<PolyglotBook> {
        static BUNDLED: std::sync::OnceLock<Arc<PolyglotBook>> = std::sync::OnceLock::new();
        // Parsed here from the embedded bytes, not cloned from the engine
        // crate's own copy, so a process holds the book once.
        BUNDLED
            .get_or_init(|| Arc::new(PolyglotBook::from_bytes(PolyglotBook::bundled_bytes()).expect("the bundled book is valid")))
            .clone()
    }

    /// Give the engine an opening book, or remove it with `None`. With a book
    /// set and enabled (the default), a search in an orthodox position the
    /// book covers returns a legal book move at once instead of searching.
    /// Full strength and levels from the book's minimum Elo upwards use it;
    /// weaker levels and Chess960 games never do. One book can be shared by
    /// several engines.
    pub fn set_opening_book(&self, book: Option<Arc<PolyglotBook>>) -> Result<(), EngineError> {
        let mut inner = self.shared.lock();
        inner.require_idle()?;
        inner.book = book;
        Ok(())
    }

    /// Turn the opening book on or off without removing it.
    pub fn set_opening_book_enabled(&self, enabled: bool) -> Result<(), EngineError> {
        let mut inner = self.shared.lock();
        inner.require_idle()?;
        inner.book_enabled = enabled;
        Ok(())
    }

    /// True when a book is set and enabled.
    pub fn is_opening_book_active(&self) -> bool {
        let inner = self.shared.lock();
        inner.book.is_some() && inner.book_enabled
    }

    /// The lowest strength level, 400 to 2800, that uses the book;
    /// [`DEFAULT_OPENING_BOOK_MIN_ELO`] unless changed. Full strength always
    /// uses it.
    pub fn set_opening_book_min_elo(&self, elo: i32) -> Result<(), EngineError> {
        let mut inner = self.shared.lock();
        inner.require_idle()?;
        if !(MIN_ELO..=MAX_ELO).contains(&elo) {
            return Err(EngineError::InvalidArgument(format!("Elo must be in {}..{}", MIN_ELO, MAX_ELO)));
        }
        inner.book_min_elo = elo;
        Ok(())
    }

    /// How to choose between several book moves; weighted random by default.
    pub fn set_opening_book_selection(&self, selection: BookSelection) -> Result<(), EngineError> {
        let mut inner = self.shared.lock();
        inner.require_idle()?;
        inner.book_selection = selection;
        Ok(())
    }

    /// Forget the last game: cleared hash and search tables. Keeps the level.
    pub fn new_game(&self) -> Result<(), EngineError> {
        let mut inner = self.shared.lock();
        inner.require_idle()?;
        inner.engine()?.new_game()?;
        inner.game_seed = inner.random.next_u64();
        inner.last_line = None;
        inner.seed_in_use = false;
        Ok(())
    }

    /// The game's base seed: with the game's start position it decides every
    /// seeded choice a strength level makes. Log it with a game to replay it.
    pub fn game_seed(&self) -> u64 {
        self.shared.lock().game_seed
    }

    /// Sets the game's base seed, to replay a game (call after `new_game`, or
    /// instead of it for the replayed game). The next search uses it whatever
    /// line it is given.
    pub fn set_game_seed(&self, seed: u64) -> Result<(), EngineError> {
        let mut inner = self.shared.lock();
        inner.require_idle()?;
        inner.game_seed = seed;
        inner.last_line = None;
        inner.seed_in_use = false;
        Ok(())
    }

    /// Start searching the position reached by `moves` from `initial_fen`,
    /// for about `move_time_ms` (25 ms to one hour).
    ///
    /// The FEN and every move are checked before this returns; the search
    /// itself runs on a worker thread. Earlier positions of the line count
    /// for repetition, so pass the game's start FEN and every move rather than
    /// only the current FEN. Both castling spellings are accepted (`e1g1`,
    /// `e1h1`); `chess960` says which one results are written in.
    pub fn start_search(&self, initial_fen: &str, moves: &[&str], chess960: bool, move_time_ms: u64) -> Result<Request, EngineError> {
        self.start(initial_fen, moves, chess960, move_time_ms, None)
    }

    /// [`start_search`](Self::start_search), calling `on_done` with the
    /// result on the worker thread once it is published (post it to the UI
    /// thread from there). [`Request::wait`] works as well.
    pub fn start_search_with_callback(
        &self,
        initial_fen: &str,
        moves: &[&str],
        chess960: bool,
        move_time_ms: u64,
        on_done: impl FnOnce(Result<SearchResult, EngineError>) + Send + 'static,
    ) -> Result<Request, EngineError> {
        self.start(initial_fen, moves, chess960, move_time_ms, Some(Box::new(on_done)))
    }

    #[allow(clippy::type_complexity)]
    fn start(
        &self,
        initial_fen: &str,
        moves: &[&str],
        chess960: bool,
        move_time_ms: u64,
        on_done: Option<Box<dyn FnOnce(Outcome) + Send>>,
    ) -> Result<Request, EngineError> {
        let mut inner = self.shared.lock();
        inner.require_idle()?;
        if !(MIN_MOVE_TIME_MS..=MAX_MOVE_TIME_MS).contains(&move_time_ms) {
            return Err(EngineError::InvalidArgument(format!(
                "Move time must be in {}..{} milliseconds",
                MIN_MOVE_TIME_MS, MAX_MOVE_TIME_MS
            )));
        }
        let line = position::load_line(initial_fen, moves, chess960)?;
        let legal: Vec<String> = position::legal_moves(&line.position)
            .iter()
            .map(|&m| position::uci(&line.position, m, chess960))
            .collect();
        let book_move = inner.book_move(&line, &legal, chess960);

        // Call new_game() for each game. As a safety net, a search that is
        // plainly another game gets a fresh base seed, so games without
        // new_game() do not all repeat the same choices. The same game is the
        // same start FEN and either line empty or the same first move: so
        // takebacks keep the seed, including a different move after one. A
        // takeback of the game's first move keeps it when the engine is White
        // (the next line is empty); with the engine Black, a different first
        // move after it counts as a new game (rival_app_reviewer, #148).
        let this_line: Vec<String> = moves.iter().map(|m| m.to_string()).collect();
        if let Some((last_fen, last_moves)) = &inner.last_line {
            let same_game = *last_fen == line.start_fen && (last_moves.is_empty() || this_line.is_empty() || last_moves[0] == this_line[0]);
            if !same_game && inner.seed_in_use {
                inner.game_seed = inner.random.next_u64();
            }
        }

        // At a level: the level's node budget and seeded choices, through the
        // same strength::choose_move UCI calibrates with; the move time is then
        // not a limit (as Java's limited mode). Otherwise a timed search.
        // The game's seed: the base seed mixed with the game's start position
        // (UCI mixes it with the first position it searches; the two agree
        // when the engine moves first, and this one survives a takeback of
        // the first move). It chooses the level's side of the seam and every
        // seeded choice of the game. Resolved before the engine is taken out.
        let strength = match inner.strength_elo {
            Some(elo) => {
                let seed = game_seed(inner.game_seed, &line.start);
                let level = Level::from_elo(elo, seed).map_err(|e| EngineError::InvalidArgument(format!("{:?}", e)))?;
                Some(StrengthLimit { level, game_seed: seed })
            }
            None => None,
        };
        inner.last_line = Some((line.start_fen.clone(), this_line));
        inner.seed_in_use = true;

        let job = Arc::new(Job {
            stop: Arc::new(AtomicBool::new(false)),
            stopped: AtomicBool::new(false),
            result: Mutex::new(None),
            done: Condvar::new(),
        });
        inner.engine()?;
        let engine = inner.engine.take();
        #[cfg(test)]
        let (test_panic, test_delay_ms) = (
            std::mem::take(&mut inner.panic_next_worker),
            std::mem::take(&mut inner.delay_next_worker_ms),
        );
        let limits = SearchLimits {
            move_time_ms: Some(search_budget_ms(move_time_ms)),
            strength,
            ..SearchLimits::default()
        };

        let shared = self.shared.clone();
        let worker_job = job.clone();
        // The request's work: on a worker thread with the search stack, or,
        // where there are no threads (WebAssembly), on the calling thread.
        let work = move || {
            let stop = worker_job.stop.clone();
            let mut publisher = Publisher {
                shared,
                job: worker_job,
                engine,
                published: false,
                on_done,
            };
            // Everything that could fail runs inside catch_unwind, and the
            // result is published after it, so the app's callback never
            // runs while a panic is unwinding (a panicking callback there
            // would abort the process). The Publisher's drop stays as the
            // last resort.
            let body = catch_unwind(AssertUnwindSafe(|| {
                let searched = if legal.is_empty() {
                    Ok(SearchResult::without_move(Status::NoLegalMove))
                } else if let Some(book_move) = book_move {
                    Ok(SearchResult {
                        status: Status::Move,
                        uci_move: Some(book_move),
                        is_book_move: true,
                        ..SearchResult::without_move(Status::Move)
                    })
                } else {
                    publisher
                        .engine()
                        .search_here(line.position, line.history, chess960, &limits, stop)
                        .map(|outcome| to_result(outcome, &legal))
                };
                #[cfg(test)]
                if test_panic {
                    panic!("test: worker panic outside the search");
                }
                #[cfg(test)]
                thread::sleep(std::time::Duration::from_millis(test_delay_ms));
                searched
            }));
            match body {
                Ok(searched) => publisher.publish(searched),
                Err(_) => {
                    // Its tables may be half-written: do not hand this engine back.
                    publisher.engine = None;
                    publisher.publish(Err(EngineError::Internal("the search thread failed".to_string())));
                }
            }
        };
        // WebAssembly has no threads here: the search runs now, on the
        // caller's stack (the module is linked with a search-sized stack), and
        // the request returned is already done. The engine lock is released
        // first, because publishing the result takes it. A stop cannot arrive
        // while the search runs, so a request is never `Stopped`.
        // Two differences from native that callers must know: `on_done`
        // runs inside this call, before `start` returns (the lock is free
        // and `active` is cleared by then, so a callback that starts the
        // next search simply recurses); and the target builds with
        // `panic = "abort"`, so the `catch_unwind` in `work` catches nothing
        // and a panic traps the module instead of returning `Internal`.
        #[cfg(target_family = "wasm")]
        {
            inner.active = Some(job.clone());
            drop(inner);
            work();
            Ok(Request {
                job,
                shared: self.shared.clone(),
            })
        }
        #[cfg(not(target_family = "wasm"))]
        {
            let spawned = thread::Builder::new()
                .name("rival-search".to_string())
                .stack_size(SEARCH_STACK_BYTES)
                .spawn(work);
            match spawned {
                Ok(_) => {
                    inner.active = Some(job.clone());
                    Ok(Request {
                        job,
                        shared: self.shared.clone(),
                    })
                }
                Err(e) => {
                    // The closure, and the engine in it, was dropped; `engine()`
                    // makes a new one on the next call.
                    Err(EngineError::Internal(format!("cannot start the search thread: {}", e)))
                }
            }
        }
    }

    /// The position reached by `moves` from `initial_fen`: its FEN, legal
    /// moves and state, under the same rules as a search.
    pub fn inspect_position(&self, initial_fen: &str, moves: &[&str], chess960: bool) -> Result<PositionInfo, EngineError> {
        let inner = self.shared.lock();
        inner.require_idle()?;
        drop(inner);
        let line = position::load_line(initial_fen, moves, chess960)?;
        let legal = position::legal_moves(&line.position);
        Ok(PositionInfo {
            fen: position::current_fen(&line),
            legal_moves: legal.iter().map(|&m| position::uci(&line.position, m, chess960)).collect(),
            state: position::game_state(&line, &legal),
        })
    }
}

impl Drop for RivalEngine {
    /// Dropping the engine stops its search, if any; the worker finishes on
    /// its own and frees the engine.
    fn drop(&mut self) {
        let inner = self.shared.lock();
        if let Some(job) = &inner.active {
            job.stop.store(true, Ordering::SeqCst);
        }
    }
}

/// The search outcome as the Java facade reports it. A best move the search
/// could not name (a stop before the first move was tried) falls back to the
/// first legal move, as Java plays `legal.first()`.
fn to_result(outcome: crate::SearchOutcome, legal: &[String]) -> SearchResult {
    if outcome.finish == Finish::NoLegalMove {
        return SearchResult::without_move(Status::NoLegalMove);
    }
    let named = outcome.best_move.filter(|m| legal.contains(m));
    let score = if named.is_some() && outcome.depth >= 1 {
        Some(format_uci_score(outcome.score))
    } else {
        None
    };
    SearchResult {
        status: Status::Move,
        uci_move: Some(named.unwrap_or_else(|| legal[0].clone())),
        nodes: outcome.nodes,
        depth: u32::from(outcome.depth),
        elapsed_ms: outcome.elapsed_ms,
        score,
        is_book_move: false,
    }
}

/// A small seedable generator (xorshift64*) for the per-game seed and, with
/// the book, the weighted book choice. Not for anything that needs to be
/// unpredictable.
struct Random(u64);

impl Random {
    fn from_entropy() -> Random {
        use std::hash::{BuildHasher, Hasher};
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0),
        );
        Random(hasher.finish() | 1)
    }

    /// Uniform in [0, 1).
    fn next_f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stop_before_publication_beats_a_book_move() {
        // A one-entry book: the start position (Polyglot key 463b96181691fc9c)
        // plays d2d4 (raw move: from d2 = 11, to d4 = 27).
        let mut bytes = 0x463b_9618_1691_fc9c_u64.to_be_bytes().to_vec();
        bytes.extend_from_slice(&((11u16 << 6) | 27).to_be_bytes());
        bytes.extend_from_slice(&1u16.to_be_bytes());
        bytes.extend_from_slice(&0u32.to_be_bytes());
        let e = RivalEngine::new().unwrap();
        e.set_opening_book(Some(Arc::new(PolyglotBook::from_bytes(&bytes).unwrap())))
            .unwrap();
        let unstopped = e.start_search(START_FEN, &[], false, 100).unwrap().wait().unwrap();
        assert!(unstopped.is_book_move);
        assert_eq!(unstopped.uci_move.as_deref(), Some("d2d4"));
        for _ in 0..5 {
            // The worker holds its book move for 200 ms; the stop lands first.
            e.shared.lock().delay_next_worker_ms = 200;
            let request = e.start_search(START_FEN, &[], false, 100).unwrap();
            request.stop();
            let r = request.wait().unwrap();
            assert_eq!(r.status, Status::Stopped);
            assert_eq!(r.uci_move, None);
            assert!(!r.is_book_move);
        }
    }

    #[test]
    fn a_worker_that_panics_outside_the_search_leaves_the_engine_usable() {
        let e = RivalEngine::new().unwrap();
        e.shared.lock().panic_next_worker = true;
        let request = e.start_search(START_FEN, &[], false, 50).unwrap();
        assert!(matches!(request.wait(), Err(EngineError::Internal(_))));
        assert!(request.is_done());
        // Idle again, with a new engine: every call works.
        e.new_game().unwrap();
        e.set_strength_elo(1500).unwrap();
        e.clear_strength_limit().unwrap();
        assert_eq!(e.inspect_position(START_FEN, &[], false).unwrap().legal_moves.len(), 20);
        let next = e.start_search(START_FEN, &["e2e4"], false, 50).unwrap().wait().unwrap();
        assert_eq!(next.status, Status::Move);

        // The callback form gets the error too.
        let (tx, rx) = std::sync::mpsc::channel();
        e.shared.lock().panic_next_worker = true;
        e.start_search_with_callback(START_FEN, &[], false, 50, move |r| tx.send(r).unwrap())
            .unwrap();
        let result = rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
        assert!(matches!(result, Err(EngineError::Internal(_))));
        assert!(e.new_game().is_ok());
    }

    #[test]
    fn a_callback_that_panics_after_a_worker_panic_does_not_abort() {
        // Before the worker body ran inside catch_unwind, the callback ran
        // from the Publisher's drop during unwinding, and a panicking
        // callback there aborted the whole process (rival_app_reviewer, #136).
        let e = RivalEngine::new().unwrap();
        e.shared.lock().panic_next_worker = true;
        let request = e
            .start_search_with_callback(START_FEN, &[], false, 50, |result| {
                assert!(matches!(result, Err(EngineError::Internal(_))));
                panic!("test: the app's callback panics too");
            })
            .unwrap();
        // Still running here: the result was published before the callback.
        assert!(matches!(request.wait(), Err(EngineError::Internal(_))));
        e.new_game().unwrap();
        let next = e.start_search(START_FEN, &["e2e4"], false, 50).unwrap().wait().unwrap();
        assert_eq!(next.status, Status::Move);
    }

    #[test]
    fn a_level_is_deterministic_for_a_game_seed_and_ignores_the_move_time() {
        let seeded = |seed: u64| {
            let e = RivalEngine::new().unwrap();
            e.set_strength_elo(1200).unwrap();
            e.set_game_seed(seed).unwrap();
            e
        };
        let a = seeded(42);
        let b = seeded(42);
        let line = ["e2e4", "e7e5", "g1f3"];
        // Same seed, same position: the same choice and nodes; and the move
        // time (25 ms or 1 s) does not change a level's search.
        let short = a.start_search(START_FEN, &line, false, 25).unwrap().wait().unwrap();
        let long = b.start_search(START_FEN, &line, false, 1000).unwrap().wait().unwrap();
        assert_eq!(short.status, Status::Move);
        assert_eq!(
            (short.uci_move.clone(), short.nodes, short.depth),
            (long.uci_move.clone(), long.nodes, long.depth)
        );
        // The level's budget bounds it: far fewer nodes than full strength.
        let seed = game_seed(42, &rusty_rival::fen::get_position(START_FEN));
        let level = Level::from_elo(1200, seed).unwrap();
        assert!(
            short.nodes <= level.nodes.max(rusty_rival::strength::MIN_NODES) + 64,
            "{} > {}",
            short.nodes,
            level.nodes
        );
        a.clear_strength_limit().unwrap();
        let full = a.start_search(START_FEN, &line, false, 300).unwrap().wait().unwrap();
        assert!(full.nodes > 10 * short.nodes, "{} vs {}", full.nodes, short.nodes);
    }

    #[test]
    fn the_game_seed_is_redrawn_for_a_new_game_but_kept_within_one() {
        let e = RivalEngine::new().unwrap();
        e.set_game_seed(7).unwrap();
        assert_eq!(e.game_seed(), 7);
        let run = |moves: &[&str]| e.start_search(START_FEN, moves, false, 25).unwrap().wait().unwrap();
        // One game: continuing, taking back, a different move after a
        // takeback, a two-ply takeback and (engine White) a takeback of the
        // first move to the empty line all keep the seed.
        run(&["e2e4"]);
        run(&["e2e4", "e7e5", "g1f3"]);
        run(&["e2e4", "e7e5"]);
        run(&["e2e4", "e7e5", "b1c3"]);
        run(&["e2e4", "e7e5", "b1c3", "b8c6", "f1c4"]);
        run(&["e2e4", "e7e5", "b1c3"]);
        run(&[]);
        run(&["d2d4"]);
        assert_eq!(e.game_seed(), 7);
        // A different first move after a game in progress: a new game.
        run(&["d2d4", "d7d5"]);
        run(&["c2c4", "e7e5"]);
        assert_ne!(e.game_seed(), 7);
        // new_game draws afresh; set_game_seed replays, whatever the next line.
        e.new_game().unwrap();
        e.set_game_seed(7).unwrap();
        run(&["c2c4"]);
        assert_eq!(e.game_seed(), 7);
        assert!(matches!(e.set_game_seed(1), Ok(())));
    }

    #[test]
    fn the_search_budget_keeps_a_margin_of_at_most_half() {
        assert_eq!(search_budget_ms(25), 13);
        assert_eq!(search_budget_ms(60), 30);
        assert_eq!(search_budget_ms(100), 50);
        assert_eq!(search_budget_ms(1000), 950);
    }
}
