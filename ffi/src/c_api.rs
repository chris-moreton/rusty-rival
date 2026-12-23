//! The C ABI (NET-2205): the single source of the iOS framework, declared in
//! `ffi/include/rusty_rival.h`, which the Swift wrapper in `apple/` calls.
//!
//! Rules every function keeps (and the header states):
//! * No panic crosses the boundary: each function catches it and reports
//!   `RR_INTERNAL`.
//! * Errors go to an optional `RrError *` out-parameter: `code` 0 for success,
//!   otherwise an `RR_*` code and a message the caller frees with
//!   `rr_error_clear`.
//! * Strings and arrays the library returns belong to the caller and are
//!   freed with the matching `rr_*_clear` / `rr_*_free` function. Strings
//!   passed in are UTF-8 and only borrowed for the call.
//! * A search's callback is called exactly once, on the search's worker
//!   thread, if and only if `rr_engine_start_search` returned a request id
//!   (> 0). Its pointers are valid only during the call.

// The functions below are called from C with pointers whose validity is the
// caller's contract (ffi/include/rusty_rival.h), checked for null here; they
// stay safe `extern "C"` functions so Rust code never calls them by mistake
// with that contract unstated.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::ffi::{c_char, c_void, CStr, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr;
use std::sync::Arc;

use rusty_rival::book::BookSelection;
use rusty_rival::rating::{self, GameResult};
use rusty_rival_mobile::{EngineError, GameState, PolyglotBook, SearchResult, Status};

use crate::{panic_message, EngineHandle};

pub const RR_OK: i32 = 0;
pub const RR_INVALID_FEN: i32 = 1;
pub const RR_ILLEGAL_MOVE: i32 = 2;
pub const RR_INVALID_ARGUMENT: i32 = 3;
pub const RR_BUSY: i32 = 4;
pub const RR_INTERNAL: i32 = 5;

/// An error: `code` is `RR_OK` (0) or an `RR_*` code; `message` is owned by the caller.
#[repr(C)]
pub struct RrError {
    pub code: i32,
    pub message: *mut c_char,
}

/// The result of a search (see `RivalEngine.Result` in the Java API).
#[repr(C)]
pub struct RrSearchResult {
    /// `RR_STATUS_MOVE` (0), `RR_STATUS_STOPPED` (1) or `RR_STATUS_NO_LEGAL_MOVE` (2).
    pub status: i32,
    /// The move in UCI coordinates, or null.
    pub uci_move: *mut c_char,
    pub nodes: i64,
    pub depth: i32,
    pub elapsed_ms: i64,
    /// `cp N` / `mate N`, or null.
    pub score: *mut c_char,
    pub is_book_move: bool,
}

/// A position after a line of moves.
#[repr(C)]
pub struct RrPosition {
    pub fen: *mut c_char,
    pub legal_moves: *mut *mut c_char,
    pub legal_move_count: usize,
    /// `RR_STATE_*`: 0 playing, 1 check, 2 checkmate, 3 stalemate, 4 threefold,
    /// 5 fifty-move, 6 insufficient material.
    pub state: i32,
}

/// One book move.
#[repr(C)]
pub struct RrBookMove {
    pub uci_move: *mut c_char,
    pub weight: i32,
}

/// An opening book (opaque).
pub struct RrBook(Arc<PolyglotBook>);

/// The search callback: `result` on success, `error` otherwise (the other is null).
pub type RrSearchCallback = Option<unsafe extern "C" fn(context: *mut c_void, result: *const RrSearchResult, error: *const RrError)>;

struct Failure(i32, String);

impl From<EngineError> for Failure {
    fn from(e: EngineError) -> Failure {
        match e {
            EngineError::InvalidFen(m) => Failure(RR_INVALID_FEN, m),
            EngineError::IllegalMove(m) => Failure(RR_ILLEGAL_MOVE, m),
            EngineError::InvalidArgument(m) => Failure(RR_INVALID_ARGUMENT, m),
            EngineError::Busy(m) => Failure(RR_BUSY, m),
            EngineError::Internal(m) => Failure(RR_INTERNAL, m),
        }
    }
}

fn invalid(message: &str) -> Failure {
    Failure(RR_INVALID_ARGUMENT, message.to_string())
}

fn c_string(s: &str) -> *mut c_char {
    // Interior NULs cannot occur in what the engine writes; drop any to be safe.
    CString::new(s.replace('\0', "")).map(CString::into_raw).unwrap_or(ptr::null_mut())
}

fn write_error(error: *mut RrError, failure: Option<Failure>) {
    if error.is_null() {
        return;
    }
    // SAFETY: the caller passes a valid RrError or null.
    let error = unsafe { &mut *error };
    match failure {
        None => {
            error.code = RR_OK;
            error.message = ptr::null_mut();
        }
        Some(Failure(code, message)) => {
            error.code = code;
            error.message = c_string(&message);
        }
    }
}

/// Runs a function body: a failure or panic is written to `error` and
/// `default` returned.
fn call<T>(error: *mut RrError, default: T, f: impl FnOnce() -> Result<T, Failure>) -> T {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(Ok(value)) => {
            write_error(error, None);
            value
        }
        Ok(Err(failure)) => {
            write_error(error, Some(failure));
            default
        }
        Err(panic) => {
            write_error(
                error,
                Some(Failure(
                    RR_INTERNAL,
                    format!("rusty-rival panicked: {}", panic_message(panic.as_ref())),
                )),
            );
            default
        }
    }
}

fn engine<'a>(handle: *const EngineHandle) -> Result<&'a EngineHandle, Failure> {
    // SAFETY: a non-null handle is a live engine from rr_engine_new.
    unsafe { handle.as_ref() }.ok_or_else(|| invalid("engine is null"))
}

fn text<'a>(s: *const c_char, what: &str) -> Result<&'a str, Failure> {
    if s.is_null() {
        return Err(invalid(&format!("{} is null", what)));
    }
    // SAFETY: the caller passes a NUL-terminated string.
    unsafe { CStr::from_ptr(s) }
        .to_str()
        .map_err(|_| invalid(&format!("{} is not UTF-8", what)))
}

fn move_list(moves: *const *const c_char, count: usize) -> Result<Vec<String>, Failure> {
    if count == 0 {
        return Ok(Vec::new());
    }
    if moves.is_null() {
        return Err(invalid("moves is null"));
    }
    // SAFETY: the caller passes `count` string pointers.
    let slice = unsafe { std::slice::from_raw_parts(moves, count) };
    slice.iter().map(|&m| text(m, "a move").map(str::to_string)).collect()
}

fn state_code(state: GameState) -> i32 {
    match state {
        GameState::Playing => 0,
        GameState::Check => 1,
        GameState::Checkmate => 2,
        GameState::Stalemate => 3,
        GameState::Threefold => 4,
        GameState::FiftyMove => 5,
        GameState::InsufficientMaterial => 6,
    }
}

fn result_to_c(r: &SearchResult) -> RrSearchResult {
    RrSearchResult {
        status: match r.status {
            Status::Move => 0,
            Status::Stopped => 1,
            Status::NoLegalMove => 2,
        },
        uci_move: r.uci_move.as_deref().map(c_string).unwrap_or(ptr::null_mut()),
        nodes: r.nodes as i64,
        depth: r.depth as i32,
        elapsed_ms: r.elapsed_ms as i64,
        score: r.score.as_deref().map(c_string).unwrap_or(ptr::null_mut()),
        is_book_move: r.is_book_move,
    }
}

/// # Safety
/// `s` is null or a string this library returned, not yet freed.
unsafe fn free_string(s: *mut c_char) {
    if !s.is_null() {
        drop(CString::from_raw(s));
    }
}

// ------------------------------------------------------------------ general

/// The engine version, a static string (do not free).
#[no_mangle]
pub extern "C" fn rr_engine_version() -> *const c_char {
    static VERSION: std::sync::OnceLock<CString> = std::sync::OnceLock::new();
    VERSION
        .get_or_init(|| CString::new(crate::ENGINE_VERSION).unwrap_or_default())
        .as_ptr()
}

/// Frees an error's message and resets it to `RR_OK`.
///
/// # Safety
/// `error` is null or an `RrError` this library filled in.
#[no_mangle]
pub unsafe extern "C" fn rr_error_clear(error: *mut RrError) {
    if let Some(e) = error.as_mut() {
        free_string(e.message);
        e.message = ptr::null_mut();
        e.code = RR_OK;
    }
}

/// Frees a search result's strings.
///
/// # Safety
/// `result` is null or a result this library filled in, not yet cleared.
#[no_mangle]
pub unsafe extern "C" fn rr_search_result_clear(result: *mut RrSearchResult) {
    if let Some(r) = result.as_mut() {
        free_string(r.uci_move);
        free_string(r.score);
        r.uci_move = ptr::null_mut();
        r.score = ptr::null_mut();
    }
}

/// Frees a position's strings.
///
/// # Safety
/// `position` is null or a position this library filled in, not yet cleared.
#[no_mangle]
pub unsafe extern "C" fn rr_position_clear(position: *mut RrPosition) {
    if let Some(p) = position.as_mut() {
        free_string(p.fen);
        if !p.legal_moves.is_null() {
            // Exactly the boxed slice rr_engine_inspect_position made.
            let moves = Box::from_raw(ptr::slice_from_raw_parts_mut(p.legal_moves, p.legal_move_count));
            for &m in moves.iter() {
                free_string(m);
            }
        }
        p.fen = ptr::null_mut();
        p.legal_moves = ptr::null_mut();
        p.legal_move_count = 0;
    }
}

// ------------------------------------------------------------------- engine

/// A new engine with a `hash_mb` MiB hash (1 to 1024; 8 matches the Java
/// facade), at full strength, the opening book off. Null on failure.
#[no_mangle]
pub extern "C" fn rr_engine_new(hash_mb: i32, error: *mut RrError) -> *mut EngineHandle {
    call(error, ptr::null_mut(), || {
        let hash_mb = usize::try_from(hash_mb).map_err(|_| invalid("hash size must be positive"))?;
        Ok(Box::into_raw(Box::new(EngineHandle::new(hash_mb)?)))
    })
}

/// Stops any search and frees the engine. A running search's callback is
/// still called once, on its worker thread.
///
/// # Safety
/// `engine` is null or from `rr_engine_new`, freed only once, and not used
/// by another thread during or after this call.
#[no_mangle]
pub unsafe extern "C" fn rr_engine_free(engine: *mut EngineHandle) {
    if !engine.is_null() {
        let _ = catch_unwind(AssertUnwindSafe(|| drop(Box::from_raw(engine))));
    }
}

/// Plays at `elo` (400 to 2800) from the next search on.
#[no_mangle]
pub extern "C" fn rr_engine_set_strength_elo(engine_handle: *const EngineHandle, elo: i32, error: *mut RrError) -> bool {
    call(error, false, || {
        engine(engine_handle)?.engine.set_strength_elo(elo)?;
        Ok(true)
    })
}

/// Plays at full strength from the next search on.
#[no_mangle]
pub extern "C" fn rr_engine_clear_strength_limit(engine_handle: *const EngineHandle, error: *mut RrError) -> bool {
    call(error, false, || {
        engine(engine_handle)?.engine.clear_strength_limit()?;
        Ok(true)
    })
}

/// Forgets the last game; keeps the level and book settings.
#[no_mangle]
pub extern "C" fn rr_engine_new_game(engine_handle: *const EngineHandle, error: *mut RrError) -> bool {
    call(error, false, || {
        engine(engine_handle)?.engine.new_game()?;
        Ok(true)
    })
}

/// The game's base seed (with the start position it decides a level's choices).
#[no_mangle]
pub extern "C" fn rr_engine_game_seed(engine_handle: *const EngineHandle) -> u64 {
    call(ptr::null_mut(), 0, || Ok(engine(engine_handle)?.engine.game_seed()))
}

/// Sets the game's base seed, to replay a game.
#[no_mangle]
pub extern "C" fn rr_engine_set_game_seed(engine_handle: *const EngineHandle, seed: u64, error: *mut RrError) -> bool {
    call(error, false, || {
        engine(engine_handle)?.engine.set_game_seed(seed)?;
        Ok(true)
    })
}

/// Sets the opening book (null removes it). The engine keeps its own
/// reference: the caller may free `book` afterwards.
#[no_mangle]
pub extern "C" fn rr_engine_set_opening_book(engine_handle: *const EngineHandle, book: *const RrBook, error: *mut RrError) -> bool {
    call(error, false, || {
        // SAFETY: a non-null book is a live RrBook.
        let chosen = unsafe { book.as_ref() }.map(|b| b.0.clone());
        engine(engine_handle)?.engine.set_opening_book(chosen)?;
        Ok(true)
    })
}

#[no_mangle]
pub extern "C" fn rr_engine_set_opening_book_enabled(engine_handle: *const EngineHandle, enabled: bool, error: *mut RrError) -> bool {
    call(error, false, || {
        engine(engine_handle)?.engine.set_opening_book_enabled(enabled)?;
        Ok(true)
    })
}

/// True when a book is set and enabled.
#[no_mangle]
pub extern "C" fn rr_engine_is_opening_book_active(engine_handle: *const EngineHandle) -> bool {
    call(ptr::null_mut(), false, || {
        Ok(engine(engine_handle)?.engine.is_opening_book_active())
    })
}

/// The lowest level (400 to 2800) that uses the book; 1400 by default.
#[no_mangle]
pub extern "C" fn rr_engine_set_opening_book_min_elo(engine_handle: *const EngineHandle, elo: i32, error: *mut RrError) -> bool {
    call(error, false, || {
        engine(engine_handle)?.engine.set_opening_book_min_elo(elo)?;
        Ok(true)
    })
}

/// 0 weighted random (default), 1 best.
#[no_mangle]
pub extern "C" fn rr_engine_set_opening_book_selection(engine_handle: *const EngineHandle, selection: i32, error: *mut RrError) -> bool {
    call(error, false, || {
        let selection = match selection {
            0 => BookSelection::WeightedRandom,
            1 => BookSelection::Best,
            _ => return Err(invalid("selection must be 0 (weighted random) or 1 (best)")),
        };
        engine(engine_handle)?.engine.set_opening_book_selection(selection)?;
        Ok(true)
    })
}

/// The position after `moves` from `fen`: written to `out` (free it with
/// `rr_position_clear`).
#[no_mangle]
pub extern "C" fn rr_engine_inspect_position(
    engine_handle: *const EngineHandle,
    fen: *const c_char,
    moves: *const *const c_char,
    move_count: usize,
    chess960: bool,
    out: *mut RrPosition,
    error: *mut RrError,
) -> bool {
    call(error, false, || {
        if out.is_null() {
            return Err(invalid("out is null"));
        }
        let fen = text(fen, "fen")?;
        let moves = move_list(moves, move_count)?;
        let refs: Vec<&str> = moves.iter().map(String::as_str).collect();
        let info = engine(engine_handle)?.engine.inspect_position(fen, &refs, chess960)?;
        // A boxed slice: its allocation is exactly `count` long, so
        // rr_position_clear can rebuild it.
        let legal: Box<[*mut c_char]> = info.legal_moves.iter().map(|m| c_string(m)).collect();
        let count = legal.len();
        let legal_ptr = if count == 0 {
            ptr::null_mut()
        } else {
            Box::into_raw(legal) as *mut *mut c_char
        };
        // SAFETY: checked non-null above.
        unsafe {
            *out = RrPosition {
                fen: c_string(&info.fen),
                legal_moves: legal_ptr,
                legal_move_count: count,
                state: state_code(info.state),
            };
        }
        Ok(true)
    })
}

/// The context pointer, sent to the worker thread. The caller promises it
/// may be used there (see the header).
struct Context(*mut c_void);
// SAFETY: the C contract makes the context usable from the worker thread.
unsafe impl Send for Context {}

/// Starts a search of `move_time_ms` (25 to 3,600,000) and returns its id
/// (> 0), or 0 on failure (then the callback is never called). The callback
/// is called once with the result, on the search's worker thread.
#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub extern "C" fn rr_engine_start_search(
    engine_handle: *const EngineHandle,
    fen: *const c_char,
    moves: *const *const c_char,
    move_count: usize,
    chess960: bool,
    move_time_ms: i64,
    callback: RrSearchCallback,
    context: *mut c_void,
    error: *mut RrError,
) -> i64 {
    call(error, 0, || {
        let callback = callback.ok_or_else(|| invalid("callback is null"))?;
        let fen = text(fen, "fen")?;
        let moves = move_list(moves, move_count)?;
        let move_time_ms = u64::try_from(move_time_ms).unwrap_or(0);
        let context = Context(context);
        let id = engine(engine_handle)?.start(fen, &moves, chess960, move_time_ms, move |result| {
            let context = context;
            match result {
                Ok(r) => {
                    let mut c = result_to_c(&r);
                    // SAFETY: the callback contract: valid pointers for the call.
                    unsafe {
                        callback(context.0, &c, ptr::null());
                        rr_search_result_clear(&mut c);
                    }
                }
                Err(e) => {
                    let Failure(code, message) = Failure::from(e);
                    let mut c = RrError {
                        code,
                        message: c_string(&message),
                    };
                    // SAFETY: as above.
                    unsafe {
                        callback(context.0, ptr::null(), &c);
                        rr_error_clear(&mut c);
                    }
                }
            }
        })?;
        Ok(id)
    })
}

/// Stops the search `request_id` if it is still running; otherwise nothing.
#[no_mangle]
pub extern "C" fn rr_engine_stop(engine_handle: *const EngineHandle, request_id: i64) {
    call(ptr::null_mut(), (), || {
        engine(engine_handle)?.stop(request_id);
        Ok(())
    })
}

// --------------------------------------------------------------------- book

/// The bundled opening book (free with `rr_book_free`).
#[no_mangle]
pub extern "C" fn rr_book_bundled() -> *mut RrBook {
    call(ptr::null_mut(), ptr::null_mut(), || {
        Ok(Box::into_raw(Box::new(RrBook(rusty_rival_mobile::RivalEngine::bundled_book()))))
    })
}

/// A book from Polyglot data; null with `RR_INVALID_ARGUMENT` if the data is not a sorted Polyglot book.
#[no_mangle]
pub extern "C" fn rr_book_from_bytes(data: *const u8, length: usize, error: *mut RrError) -> *mut RrBook {
    call(error, ptr::null_mut(), || {
        if data.is_null() && length > 0 {
            return Err(invalid("data is null"));
        }
        let bytes = if length == 0 {
            &[][..]
        } else {
            // SAFETY: the caller passes `length` readable bytes.
            unsafe { std::slice::from_raw_parts(data, length) }
        };
        let book = PolyglotBook::from_bytes(bytes).map_err(|e| invalid(&format!("Not a Polyglot book: {}", e)))?;
        Ok(Box::into_raw(Box::new(RrBook(Arc::new(book)))))
    })
}

/// # Safety
/// `book` is null or from this library, freed once.
#[no_mangle]
pub unsafe extern "C" fn rr_book_free(book: *mut RrBook) {
    if !book.is_null() {
        drop(Box::from_raw(book));
    }
}

/// The number of entries in the book.
#[no_mangle]
pub extern "C" fn rr_book_size(book: *const RrBook) -> usize {
    // SAFETY: a non-null book is a live RrBook.
    call(ptr::null_mut(), 0, || Ok(unsafe { book.as_ref() }.map(|b| b.0.len()).unwrap_or(0)))
}

/// The book moves for `fen`, highest weight first, into `out` / `count`
/// (free with `rr_book_moves_free`).
#[no_mangle]
pub extern "C" fn rr_book_moves_for(
    book: *const RrBook,
    fen: *const c_char,
    out: *mut *mut RrBookMove,
    count: *mut usize,
    error: *mut RrError,
) -> bool {
    call(error, false, || {
        if out.is_null() || count.is_null() {
            return Err(invalid("out is null"));
        }
        // SAFETY: a non-null book is a live RrBook.
        let book = unsafe { book.as_ref() }.ok_or_else(|| invalid("book is null"))?;
        let fen = text(fen, "fen")?;
        let entries = book.0.moves_for(fen).map_err(|e| invalid(&format!("{}", e)))?;
        let moves: Box<[RrBookMove]> = entries
            .iter()
            .map(|e| RrBookMove {
                uci_move: c_string(&e.uci_move),
                weight: i32::from(e.weight),
            })
            .collect();
        // SAFETY: checked non-null above. A boxed slice, as rr_book_moves_free expects.
        unsafe {
            *count = moves.len();
            *out = if moves.is_empty() {
                ptr::null_mut()
            } else {
                Box::into_raw(moves) as *mut RrBookMove
            };
        }
        Ok(true)
    })
}

/// # Safety
/// `moves` / `count` as `rr_book_moves_for` returned them, freed once.
#[no_mangle]
pub unsafe extern "C" fn rr_book_moves_free(moves: *mut RrBookMove, count: usize) {
    if !moves.is_null() {
        for m in Box::from_raw(ptr::slice_from_raw_parts_mut(moves, count)).iter() {
            free_string(m.uci_move);
        }
    }
}

// ------------------------------------------------------------------- rating

/// The player's new rating after a game: `result` 0 loss, 1 draw, 2 win.
#[no_mangle]
pub extern "C" fn rr_rating_update(player: f64, opponent: i32, result: i32, games_already_rated: i32, error: *mut RrError) -> f64 {
    call(error, player, || {
        let result = match result {
            0 => GameResult::Loss,
            1 => GameResult::Draw,
            2 => GameResult::Win,
            _ => return Err(invalid("result must be 0 (loss), 1 (draw) or 2 (win)")),
        };
        // As Java: require(gamesAlreadyRated >= 0).
        let games = u32::try_from(games_already_rated).map_err(|_| invalid("games_already_rated must not be negative"))?;
        rating::update(player, opponent, result, games).map_err(|e| invalid(&format!("{}", e)))
    })
}

/// The opponent's Elo for a player plus `offset`, rounded and clamped to 400..2800.
#[no_mangle]
pub extern "C" fn rr_rating_opponent_elo(player: f64, offset: i32, error: *mut RrError) -> i32 {
    call(error, 0, || {
        rating::opponent_elo(player, offset).map_err(|e| invalid(&format!("{}", e)))
    })
}
