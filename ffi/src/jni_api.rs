//! JNI entry points for the Java API in `android/` (NET-2204): the native
//! methods of `com.netsensia.rivalchess.api.RivalEngine`,
//! `com.netsensia.rivalchess.book.PolyglotBook` and
//! `com.netsensia.rivalchess.engine.rating.PlayerRating`.
//!
//! Handles are `Box` pointers held as Java `long`s; the Java classes keep a
//! closed handle from ever reaching here. Errors become Java exceptions with
//! the Java engine's types: bad input `IllegalArgumentException`, a call while
//! searching `IllegalStateException`, anything else `RuntimeException`.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Arc;

use jni::objects::{GlobalRef, JByteArray, JClass, JObject, JObjectArray, JString, JValue};
use jni::sys::{jboolean, jdouble, jint, jlong, jobjectArray, JNI_FALSE, JNI_TRUE};
use jni::{JNIEnv, JavaVM};

use rusty_rival::book::BookSelection;
use rusty_rival::rating::{self, GameResult};
use rusty_rival_mobile::{EngineError, GameState, PolyglotBook, SearchResult, Status};

use crate::{panic_message, EngineHandle};

/// A Java exception to throw: its class and message.
struct Thrown(&'static str, String);

impl From<EngineError> for Thrown {
    fn from(e: EngineError) -> Thrown {
        match e {
            EngineError::InvalidFen(m) | EngineError::IllegalMove(m) | EngineError::InvalidArgument(m) => {
                Thrown("java/lang/IllegalArgumentException", m)
            }
            EngineError::Busy(m) => Thrown("java/lang/IllegalStateException", m),
            EngineError::Internal(m) => Thrown("java/lang/RuntimeException", m),
        }
    }
}

impl From<jni::errors::Error> for Thrown {
    fn from(e: jni::errors::Error) -> Thrown {
        Thrown("java/lang/RuntimeException", format!("JNI: {}", e))
    }
}

/// Runs an entry point: its error becomes a Java exception, a panic a
/// `RuntimeException`, and `default` is returned to Java in either case.
fn entry<'local, T>(env: &mut JNIEnv<'local>, default: T, f: impl FnOnce(&mut JNIEnv<'local>) -> Result<T, Thrown>) -> T {
    let outcome = catch_unwind(AssertUnwindSafe(|| f(env)));
    let thrown = match outcome {
        Ok(Ok(value)) => return value,
        Ok(Err(thrown)) => thrown,
        Err(panic) => Thrown(
            "java/lang/RuntimeException",
            format!("rusty-rival panicked: {}", panic_message(panic.as_ref())),
        ),
    };
    // A JNI call that failed may already have left an exception pending.
    if !env.exception_check().unwrap_or(false) {
        let _ = env.throw_new(thrown.0, thrown.1);
    }
    default
}

fn engine<'a>(handle: jlong) -> Result<&'a EngineHandle, Thrown> {
    if handle == 0 {
        return Err(Thrown("java/lang/IllegalStateException", "The engine is closed".to_string()));
    }
    // SAFETY: a non-zero handle is a live Box<EngineHandle> from nativeNew;
    // the Java class frees it only in close(), after which it passes 0.
    Ok(unsafe { &*(handle as *const EngineHandle) })
}

fn book<'a>(handle: jlong) -> Result<&'a Arc<PolyglotBook>, Thrown> {
    if handle == 0 {
        return Err(Thrown("java/lang/IllegalStateException", "The book is closed".to_string()));
    }
    // SAFETY: as for `engine`: a live Box<Arc<PolyglotBook>> from PolyglotBook.
    Ok(unsafe { &*(handle as *const Arc<PolyglotBook>) })
}

fn string(env: &mut JNIEnv, s: &JString) -> Result<String, Thrown> {
    if s.is_null() {
        return Err(Thrown("java/lang/NullPointerException", "null string".to_string()));
    }
    Ok(env.get_string(s)?.into())
}

fn strings(env: &mut JNIEnv, array: &JObjectArray) -> Result<Vec<String>, Thrown> {
    if array.is_null() {
        return Err(Thrown("java/lang/NullPointerException", "null list".to_string()));
    }
    let n = env.get_array_length(array)?;
    // One local frame per element: JNI local references (the element and any
    // the jni crate makes) are freed as the loop goes. Before Android 8 a native
    // call may hold only 512, and a game's move list can be far longer.
    (0..n)
        .map(|i| {
            env.with_local_frame(8, |env| -> Result<String, Thrown> {
                let element = JString::from(env.get_object_array_element(array, i)?);
                string(env, &element)
            })
        })
        .collect()
}

fn string_array(env: &mut JNIEnv, values: &[String]) -> Result<jobjectArray, Thrown> {
    let array = env.new_object_array(values.len() as i32, "java/lang/String", JObject::null())?;
    for (i, v) in values.iter().enumerate() {
        // As in `strings`: free each element's local reference at once.
        env.with_local_frame(4, |env| -> Result<(), Thrown> {
            let s = env.new_string(v)?;
            env.set_object_array_element(&array, i as i32, s)?;
            Ok(())
        })?;
    }
    Ok(array.into_raw())
}

fn state_name(state: GameState) -> &'static str {
    match state {
        GameState::Playing => "PLAYING",
        GameState::Check => "CHECK",
        GameState::Checkmate => "CHECKMATE",
        GameState::Stalemate => "STALEMATE",
        GameState::Threefold => "THREEFOLD",
        GameState::FiftyMove => "FIFTY_MOVE",
        GameState::InsufficientMaterial => "INSUFFICIENT_MATERIAL",
    }
}

fn status_name(status: Status) -> &'static str {
    match status {
        Status::Move => "MOVE",
        Status::Stopped => "STOPPED",
        Status::NoLegalMove => "NO_LEGAL_MOVE",
    }
}

// ---------------------------------------------------------------- RivalEngine

#[no_mangle]
pub extern "system" fn Java_com_netsensia_rivalchess_api_RivalEngine_nativeVersion<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
) -> jni::sys::jstring {
    entry(&mut env, std::ptr::null_mut(), |env| {
        Ok(env.new_string(crate::ENGINE_VERSION)?.into_raw())
    })
}

#[no_mangle]
pub extern "system" fn Java_com_netsensia_rivalchess_api_RivalEngine_nativeNew<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    hash_mb: jint,
) -> jlong {
    entry(&mut env, 0, |_| {
        let handle = EngineHandle::new(hash_mb.max(0) as usize)?;
        Ok(Box::into_raw(Box::new(handle)) as jlong)
    })
}

#[no_mangle]
pub extern "system" fn Java_com_netsensia_rivalchess_api_RivalEngine_nativeFree<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    handle: jlong,
) {
    entry(&mut env, (), |_| {
        if handle != 0 {
            // SAFETY: the Java class calls this once per handle, then forgets it.
            // Dropping the engine stops its search; the worker finishes alone.
            drop(unsafe { Box::from_raw(handle as *mut EngineHandle) });
        }
        Ok(())
    })
}

#[no_mangle]
pub extern "system" fn Java_com_netsensia_rivalchess_api_RivalEngine_nativeSetStrengthElo<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    handle: jlong,
    elo: jint,
) {
    entry(&mut env, (), |_| Ok(engine(handle)?.engine.set_strength_elo(elo)?))
}

#[no_mangle]
pub extern "system" fn Java_com_netsensia_rivalchess_api_RivalEngine_nativeClearStrengthLimit<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    handle: jlong,
) {
    entry(&mut env, (), |_| Ok(engine(handle)?.engine.clear_strength_limit()?))
}

#[no_mangle]
pub extern "system" fn Java_com_netsensia_rivalchess_api_RivalEngine_nativeNewGame<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    handle: jlong,
) {
    entry(&mut env, (), |_| Ok(engine(handle)?.engine.new_game()?))
}

#[no_mangle]
pub extern "system" fn Java_com_netsensia_rivalchess_api_RivalEngine_nativeGameSeed<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    handle: jlong,
) -> jlong {
    entry(&mut env, 0, |_| Ok(engine(handle)?.engine.game_seed() as jlong))
}

#[no_mangle]
pub extern "system" fn Java_com_netsensia_rivalchess_api_RivalEngine_nativeSetGameSeed<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    handle: jlong,
    seed: jlong,
) {
    entry(&mut env, (), |_| Ok(engine(handle)?.engine.set_game_seed(seed as u64)?))
}

#[no_mangle]
pub extern "system" fn Java_com_netsensia_rivalchess_api_RivalEngine_nativeSetOpeningBook<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    handle: jlong,
    book_handle: jlong,
) {
    entry(&mut env, (), |_| {
        let chosen = if book_handle == 0 { None } else { Some(book(book_handle)?.clone()) };
        Ok(engine(handle)?.engine.set_opening_book(chosen)?)
    })
}

#[no_mangle]
pub extern "system" fn Java_com_netsensia_rivalchess_api_RivalEngine_nativeSetOpeningBookEnabled<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    handle: jlong,
    enabled: jboolean,
) {
    entry(&mut env, (), |_| {
        Ok(engine(handle)?.engine.set_opening_book_enabled(enabled != JNI_FALSE)?)
    })
}

#[no_mangle]
pub extern "system" fn Java_com_netsensia_rivalchess_api_RivalEngine_nativeIsOpeningBookActive<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    handle: jlong,
) -> jboolean {
    entry(&mut env, JNI_FALSE, |_| {
        Ok(if engine(handle)?.engine.is_opening_book_active() {
            JNI_TRUE
        } else {
            JNI_FALSE
        })
    })
}

#[no_mangle]
pub extern "system" fn Java_com_netsensia_rivalchess_api_RivalEngine_nativeSetOpeningBookMinElo<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    handle: jlong,
    elo: jint,
) {
    entry(&mut env, (), |_| Ok(engine(handle)?.engine.set_opening_book_min_elo(elo)?))
}

#[no_mangle]
pub extern "system" fn Java_com_netsensia_rivalchess_api_RivalEngine_nativeSetOpeningBookSelection<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    handle: jlong,
    best: jboolean,
) {
    entry(&mut env, (), |_| {
        let selection = if best != JNI_FALSE {
            BookSelection::Best
        } else {
            BookSelection::WeightedRandom
        };
        Ok(engine(handle)?.engine.set_opening_book_selection(selection)?)
    })
}

/// `[fen, state, legal moves...]`
#[no_mangle]
pub extern "system" fn Java_com_netsensia_rivalchess_api_RivalEngine_nativeInspect<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    handle: jlong,
    fen: JString<'local>,
    moves: JObjectArray<'local>,
    chess960: jboolean,
) -> jobjectArray {
    entry(&mut env, std::ptr::null_mut(), |env| {
        let fen = string(env, &fen)?;
        let moves = strings(env, &moves)?;
        let refs: Vec<&str> = moves.iter().map(String::as_str).collect();
        let info = engine(handle)?.engine.inspect_position(&fen, &refs, chess960 != JNI_FALSE)?;
        let mut out = vec![info.fen, state_name(info.state).to_string()];
        out.extend(info.legal_moves);
        string_array(env, &out)
    })
}

/// Starts a search; `job.complete(...)` receives the result on the worker
/// thread. Returns the request id for `nativeStop`.
#[no_mangle]
pub extern "system" fn Java_com_netsensia_rivalchess_api_RivalEngine_nativeStartSearch<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    handle: jlong,
    fen: JString<'local>,
    moves: JObjectArray<'local>,
    chess960: jboolean,
    move_time_ms: jint,
    job: JObject<'local>,
) -> jlong {
    entry(&mut env, 0, |env| {
        let fen = string(env, &fen)?;
        let moves = strings(env, &moves)?;
        let vm = env.get_java_vm()?;
        let job = env.new_global_ref(job)?;
        let move_time_ms = u64::try_from(move_time_ms).unwrap_or(0);
        let id = engine(handle)?.start(&fen, &moves, chess960 != JNI_FALSE, move_time_ms, move |result| {
            deliver(&vm, &job, result)
        })?;
        Ok(id)
    })
}

/// Calls `job.complete(status, move, nodes, depth, elapsed, score, book, error)`
/// on the worker thread. An exception from Java is cleared here: it must not
/// stay pending on a thread that returns to Rust.
fn deliver(vm: &JavaVM, job: &GlobalRef, result: Result<SearchResult, EngineError>) {
    // Attaching a thread fails only when the VM is shutting down (or out of
    // memory), when no Java code is left to wait for this result; there is no
    // way to complete the job without a JVM, so it is left as it is.
    let Ok(mut env) = vm.attach_current_thread() else {
        return;
    };
    let _ = (|| -> Result<(), jni::errors::Error> {
        let (status, mv, nodes, depth, elapsed, score, book_move, error) = match result {
            Ok(r) => (
                status_name(r.status),
                r.uci_move,
                r.nodes as i64,
                r.depth as i32,
                r.elapsed_ms as i64,
                r.score,
                r.is_book_move,
                None,
            ),
            Err(e) => ("ERROR", None, 0, 0, 0, None, false, Some(format!("{}", e))),
        };
        let status = JObject::from(env.new_string(status)?);
        let mv = match mv {
            Some(m) => JObject::from(env.new_string(m)?),
            None => JObject::null(),
        };
        let score = match score {
            Some(s) => JObject::from(env.new_string(s)?),
            None => JObject::null(),
        };
        let error = match error {
            Some(e) => JObject::from(env.new_string(e)?),
            None => JObject::null(),
        };
        env.call_method(
            job,
            "complete",
            "(Ljava/lang/String;Ljava/lang/String;JIJLjava/lang/String;ZLjava/lang/String;)V",
            &[
                JValue::Object(&status),
                JValue::Object(&mv),
                JValue::Long(nodes),
                JValue::Int(depth),
                JValue::Long(elapsed),
                JValue::Object(&score),
                JValue::Bool(book_move as jboolean),
                JValue::Object(&error),
            ],
        )?;
        Ok(())
    })();
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_describe();
        let _ = env.exception_clear();
    }
}

#[no_mangle]
pub extern "system" fn Java_com_netsensia_rivalchess_api_RivalEngine_nativeStop<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    handle: jlong,
    id: jlong,
) {
    entry(&mut env, (), |_| {
        engine(handle)?.stop(id);
        Ok(())
    })
}

// --------------------------------------------------------------- PolyglotBook

#[no_mangle]
pub extern "system" fn Java_com_netsensia_rivalchess_book_PolyglotBook_nativeBundled<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
) -> jlong {
    entry(&mut env, 0, |_| {
        Ok(Box::into_raw(Box::new(rusty_rival_mobile::RivalEngine::bundled_book())) as jlong)
    })
}

#[no_mangle]
pub extern "system" fn Java_com_netsensia_rivalchess_book_PolyglotBook_nativeFromBytes<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    data: JByteArray<'local>,
) -> jlong {
    entry(&mut env, 0, |env| {
        let bytes = env.convert_byte_array(&data)?;
        let parsed = PolyglotBook::from_bytes(&bytes)
            .map_err(|e| Thrown("java/lang/IllegalArgumentException", format!("Not a Polyglot book: {}", e)))?;
        Ok(Box::into_raw(Box::new(Arc::new(parsed))) as jlong)
    })
}

#[no_mangle]
pub extern "system" fn Java_com_netsensia_rivalchess_book_PolyglotBook_nativeFree<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    handle: jlong,
) {
    entry(&mut env, (), |_| {
        if handle != 0 {
            // SAFETY: called once per handle by the Java class. Engines that
            // use the book hold their own Arc.
            drop(unsafe { Box::from_raw(handle as *mut Arc<PolyglotBook>) });
        }
        Ok(())
    })
}

#[no_mangle]
pub extern "system" fn Java_com_netsensia_rivalchess_book_PolyglotBook_nativeSize<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    handle: jlong,
) -> jint {
    entry(&mut env, 0, |_| Ok(book(handle)?.len() as jint))
}

/// `[move, weight, move, weight, ...]`, highest weight first.
#[no_mangle]
pub extern "system" fn Java_com_netsensia_rivalchess_book_PolyglotBook_nativeMovesFor<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    handle: jlong,
    fen: JString<'local>,
) -> jobjectArray {
    entry(&mut env, std::ptr::null_mut(), |env| {
        let fen = string(env, &fen)?;
        let entries = book(handle)?
            .moves_for(&fen)
            .map_err(|e| Thrown("java/lang/IllegalArgumentException", format!("{}", e)))?;
        let flat: Vec<String> = entries.into_iter().flat_map(|e| [e.uci_move, e.weight.to_string()]).collect();
        string_array(env, &flat)
    })
}

// --------------------------------------------------------------- PlayerRating

fn rating_error(e: rating::RatingError) -> Thrown {
    Thrown("java/lang/IllegalArgumentException", format!("{}", e))
}

#[no_mangle]
pub extern "system" fn Java_com_netsensia_rivalchess_engine_rating_PlayerRating_nativeUpdate<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    player: jdouble,
    opponent: jint,
    result: jint,
    games_already_rated: jint,
) -> jdouble {
    entry(&mut env, 0.0, |_| {
        let result = match result {
            0 => GameResult::Loss,
            1 => GameResult::Draw,
            _ => GameResult::Win,
        };
        // As Java: require(gamesAlreadyRated >= 0).
        let games = u32::try_from(games_already_rated).map_err(|_| {
            Thrown(
                "java/lang/IllegalArgumentException",
                "gamesAlreadyRated must not be negative".to_string(),
            )
        })?;
        rating::update(player, opponent, result, games).map_err(rating_error)
    })
}

#[no_mangle]
pub extern "system" fn Java_com_netsensia_rivalchess_engine_rating_PlayerRating_nativeOpponentElo<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    player: jdouble,
    offset: jint,
) -> jint {
    entry(&mut env, 0, |_| rating::opponent_elo(player, offset).map_err(rating_error))
}
