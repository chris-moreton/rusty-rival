//! Rusty Rival for web pages: the engine as a WebAssembly module.
//!
//! The module wraps the app API ([`rusty_rival_mobile::RivalEngine`]), so a
//! page gets what the phone apps get: the calibrated strength levels
//! (NET-2200), the bundled opening book, the position rules and the player
//! rating. It is built for `wasm32-wasip1` (see `README.md`) and has no
//! third-party dependencies.
//!
//! # The interface
//!
//! One text command in, one text answer out ([`command`]). A command is its
//! name and arguments on the first line; commands about a position carry the
//! game's start FEN on the second line and its moves so far, in UCI notation
//! and separated by spaces, on the third (empty or missing for none).
//!
//! The answer's first line is `ok`, or `error <kind>: <message>` with kind
//! `fen`, `move`, `argument`, `busy` or `internal`. After `ok` come
//! `key=value` lines.
//!
//! | Command | Answer |
//! |---|---|
//! | `version` | `version` |
//! | `newgame` | `seed` (the game's base seed) |
//! | `seed <n>` | sets the base seed, to replay a game |
//! | `strength <elo>` or `strength full` | `strength` (`400`..`2800` or `full`) |
//! | `book on` or `book off` | `book` |
//! | `inspect` + FEN + moves | `fen`, `turn` (`w`/`b`), `state`, `legal` (UCI moves, space separated) |
//! | `san` + FEN + moves | `san` of the last move of the line, and the `state` after it |
//! | `go <move time ms>` + FEN + moves | `status` (`move`/`nolegal`), then `move`, `nodes`, `depth`, `ms`, `score`, `book` |
//! | `rating <player> <opponent> <win/draw/loss> <games already rated>` | `rating` (unrounded) |
//! | `opponent <player> <offset>` | `elo`, the level to offer |
//!
//! `state` is one of `playing`, `check`, `checkmate`, `stalemate`,
//! `threefold`, `fifty`, `insufficient`.
//!
//! At a strength level a search is bound by the level's node budget, not the
//! move time, and takes a few milliseconds. At full strength it runs for the
//! move time and nothing can interrupt it: the module has one thread, so the
//! page should keep it in a Web Worker.
//!
//! # The C ABI
//!
//! `rr_alloc` / `rr_free` manage buffers in the module's memory; `rr_command`
//! takes a UTF-8 command and returns a pointer to the answer: its length as
//! four little-endian bytes, then the UTF-8 text. The answer stays valid
//! until the next `rr_command`.

use std::sync::Mutex;

use rusty_rival::rating::{self, GameResult};
use rusty_rival_mobile::{EngineError, GameState, RivalEngine, Status};

mod san;

/// The engine version (the `rusty-rival` package version).
pub const ENGINE_VERSION: &str = rusty_rival::VERSION;

static ENGINE: Mutex<Option<RivalEngine>> = Mutex::new(None);
static ANSWER: Mutex<Vec<u8>> = Mutex::new(Vec::new());

/// Runs one command and returns its answer (see the module documentation).
pub fn command(input: &str) -> String {
    match run(input) {
        Ok(lines) => {
            let mut out = String::from("ok");
            for (key, value) in lines {
                out.push('\n');
                out.push_str(key);
                out.push('=');
                out.push_str(&value);
            }
            out
        }
        Err(e) => format!("error {}", describe(&e)),
    }
}

fn describe(e: &EngineError) -> String {
    let (kind, message) = match e {
        EngineError::InvalidFen(m) => ("fen", m),
        EngineError::IllegalMove(m) => ("move", m),
        EngineError::InvalidArgument(m) => ("argument", m),
        EngineError::Busy(m) => ("busy", m),
        EngineError::Internal(m) => ("internal", m),
    };
    // One line, whatever the message holds.
    format!("{}: {}", kind, message.replace(['\n', '\r'], " "))
}

type Lines = Vec<(&'static str, String)>;

fn bad(message: impl Into<String>) -> EngineError {
    EngineError::InvalidArgument(message.into())
}

/// Calls `f` with the module's engine, made on first use with the bundled
/// opening book set (levels below 1400 never use it, as in the apps).
fn with_engine<T>(f: impl FnOnce(&RivalEngine) -> Result<T, EngineError>) -> Result<T, EngineError> {
    let mut slot = ENGINE.lock().unwrap_or_else(|e| e.into_inner());
    if slot.is_none() {
        let engine = RivalEngine::new()?;
        engine.set_opening_book(Some(RivalEngine::bundled_book()))?;
        *slot = Some(engine);
    }
    f(slot.as_ref().expect("just made"))
}

fn state_name(state: GameState) -> &'static str {
    match state {
        GameState::Playing => "playing",
        GameState::Check => "check",
        GameState::Checkmate => "checkmate",
        GameState::Stalemate => "stalemate",
        GameState::Threefold => "threefold",
        GameState::FiftyMove => "fifty",
        GameState::InsufficientMaterial => "insufficient",
    }
}

fn parse<T: std::str::FromStr>(text: Option<&str>, what: &str) -> Result<T, EngineError> {
    let text = text.ok_or_else(|| bad(format!("missing {}", what)))?;
    text.parse().map_err(|_| bad(format!("bad {}: {}", what, text)))
}

fn run(input: &str) -> Result<Lines, EngineError> {
    let mut lines = input.lines();
    let mut head = lines.next().unwrap_or("").split_whitespace();
    let name = head.next().unwrap_or("");
    let fen = lines.next().unwrap_or("").trim();
    let moves: Vec<&str> = lines.next().unwrap_or("").split_whitespace().collect();
    let need_fen = || if fen.is_empty() { Err(bad("missing FEN line")) } else { Ok(fen) };

    match name {
        "version" => Ok(vec![("version", ENGINE_VERSION.to_string())]),
        "newgame" => with_engine(|engine| {
            engine.new_game()?;
            Ok(vec![("seed", engine.game_seed().to_string())])
        }),
        "seed" => {
            let seed: u64 = parse(head.next(), "seed")?;
            with_engine(|engine| {
                engine.set_game_seed(seed)?;
                Ok(vec![("seed", seed.to_string())])
            })
        }
        "strength" => {
            let level = head.next().ok_or_else(|| bad("missing level"))?;
            with_engine(|engine| {
                if level == "full" {
                    engine.clear_strength_limit()?;
                } else {
                    engine.set_strength_elo(parse(Some(level), "level")?)?;
                }
                let now = engine.strength_elo().map_or("full".to_string(), |elo| elo.to_string());
                Ok(vec![("strength", now)])
            })
        }
        "book" => {
            let on = match head.next() {
                Some("on") => true,
                Some("off") => false,
                _ => return Err(bad("book takes on or off")),
            };
            with_engine(|engine| {
                engine.set_opening_book_enabled(on)?;
                Ok(vec![("book", if on { "on" } else { "off" }.to_string())])
            })
        }
        "inspect" => {
            let fen = need_fen()?;
            with_engine(|engine| {
                let info = engine.inspect_position(fen, &moves, false)?;
                let turn = info.fen.split_whitespace().nth(1).unwrap_or("w").to_string();
                Ok(vec![
                    ("fen", info.fen),
                    ("turn", turn),
                    ("state", state_name(info.state).to_string()),
                    ("legal", info.legal_moves.join(" ")),
                ])
            })
        }
        "san" => {
            let fen = need_fen()?;
            let (last, before) = moves.split_last().ok_or_else(|| bad("san needs at least one move"))?;
            with_engine(|engine| {
                let from = engine.inspect_position(fen, before, false)?;
                let after = engine.inspect_position(fen, &moves, false)?;
                // The state names one thing only, and a draw (fifty moves, repetition) comes before check there, so
                // whether the move gives check is read from the position itself.
                let position = rusty_rival::fen::get_position(&after.fen);
                let check = rusty_rival::moves::is_check(&position, position.mover);
                let mate = after.state == rusty_rival_mobile::GameState::Checkmate;
                let text = san::san(&from.fen, &from.legal_moves, last, check, mate).ok_or_else(|| bad("cannot write the move"))?;
                Ok(vec![("san", text), ("state", state_name(after.state).to_string())])
            })
        }
        "go" => {
            let move_time_ms: u64 = parse(head.next(), "move time")?;
            let fen = need_fen()?;
            with_engine(|engine| {
                let result = engine.start_search(fen, &moves, false, move_time_ms)?.wait()?;
                let status = match result.status {
                    Status::Move => "move",
                    Status::NoLegalMove => "nolegal",
                    Status::Stopped => "stopped",
                };
                let mut out = vec![("status", status.to_string())];
                if let Some(mv) = result.uci_move {
                    out.push(("move", mv));
                    out.push(("nodes", result.nodes.to_string()));
                    out.push(("depth", result.depth.to_string()));
                    out.push(("ms", result.elapsed_ms.to_string()));
                    if let Some(score) = result.score {
                        out.push(("score", score));
                    }
                    out.push(("book", result.is_book_move.to_string()));
                }
                Ok(out)
            })
        }
        "rating" => {
            let player: f64 = parse(head.next(), "player rating")?;
            let opponent: i32 = parse(head.next(), "opponent rating")?;
            let result = match head.next() {
                Some("win") => GameResult::Win,
                Some("draw") => GameResult::Draw,
                Some("loss") => GameResult::Loss,
                _ => return Err(bad("result must be win, draw or loss")),
            };
            let games: u32 = parse(head.next(), "games already rated")?;
            let updated = rating::update(player, opponent, result, games).map_err(|e| bad(e.to_string()))?;
            Ok(vec![("rating", updated.to_string())])
        }
        "opponent" => {
            let player: f64 = parse(head.next(), "player rating")?;
            let offset: i32 = parse(head.next(), "offset")?;
            let elo = rating::opponent_elo(player, offset).map_err(|e| bad(e.to_string()))?;
            Ok(vec![("elo", elo.to_string())])
        }
        "" => Err(bad("empty command")),
        other => Err(bad(format!("unknown command: {}", other))),
    }
}

/// Allocates `len` bytes in the module's memory for the page to write a
/// command into. Free with [`rr_free`].
#[no_mangle]
pub extern "C" fn rr_alloc(len: usize) -> *mut u8 {
    let mut buffer = Vec::<u8>::with_capacity(len.max(1));
    let pointer = buffer.as_mut_ptr();
    std::mem::forget(buffer);
    pointer
}

/// Frees a buffer from [`rr_alloc`]; `len` must be the length it was made with.
///
/// # Safety
/// `pointer` must come from `rr_alloc(len)` and not have been freed.
#[no_mangle]
pub unsafe extern "C" fn rr_free(pointer: *mut u8, len: usize) {
    if !pointer.is_null() {
        drop(Vec::from_raw_parts(pointer, 0, len.max(1)));
    }
}

/// Runs the UTF-8 command at `pointer` and returns its answer: four
/// little-endian length bytes, then the text. Valid until the next call.
///
/// # Safety
/// `pointer` must point to `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn rr_command(pointer: *const u8, len: usize) -> *const u8 {
    let bytes = if pointer.is_null() {
        &[][..]
    } else {
        std::slice::from_raw_parts(pointer, len)
    };
    let text = match std::str::from_utf8(bytes) {
        Ok(input) => command(input),
        Err(_) => "error argument: the command is not UTF-8".to_string(),
    };
    let mut answer = ANSWER.lock().unwrap_or_else(|e| e.into_inner());
    answer.clear();
    answer.extend_from_slice(&(text.len() as u32).to_le_bytes());
    answer.extend_from_slice(text.as_bytes());
    answer.as_ptr()
}
