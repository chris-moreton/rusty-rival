//! Rusty Rival for apps: the native library the Android AAR (NET-2204) and,
//! later, the iOS framework (NET-2205) load.
//!
//! The bindings are hand-written over permissively licensed crates (the
//! NET-2207 licence policy rules out UniFFI, which is MPL-2.0):
//! * `jni_api` (feature `jni`): the entry points of the Java classes in
//!   `android/`, which mirror the Java engine's `RivalEngine`, `PolyglotBook`
//!   and `PlayerRating`.
//! * `c_api`: a C ABI (`include/rusty_rival.h`), the single source of the
//!   iOS framework and its Swift wrapper in `apple/`.
//!
//! Every entry point catches panics and turns them, and every engine error,
//! into an exception or error of the calling language; nothing unwinds into
//! foreign code. App callbacks run on the search's worker thread, and an
//! exception thrown by one is caught and cleared there.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

use rusty_rival_mobile::{EngineConfig, Request};
pub use rusty_rival_mobile::{EngineError, RivalEngine, SearchResult};

pub mod c_api;
#[cfg(feature = "jni")]
pub mod jni_api;

/// The engine version, from the `rusty-rival` package.
pub const ENGINE_VERSION: &str = rusty_rival::VERSION;

/// One engine behind a foreign handle, with the request it is running, so a
/// foreign request object can stop exactly its own search by id.
pub struct EngineHandle {
    pub engine: RivalEngine,
    current: Arc<Mutex<Option<(i64, Request)>>>,
    next_id: AtomicI64,
}

impl EngineHandle {
    pub fn new(hash_mb: usize) -> Result<EngineHandle, EngineError> {
        Ok(EngineHandle {
            engine: RivalEngine::with_config(EngineConfig { hash_mb })?,
            current: Arc::new(Mutex::new(None)),
            next_id: AtomicI64::new(1),
        })
    }

    /// Starts a search and returns its id; `on_done` gets the result on the
    /// worker thread. A panic in `on_done` is caught.
    pub fn start(
        &self,
        fen: &str,
        moves: &[String],
        chess960: bool,
        move_time_ms: u64,
        on_done: impl FnOnce(Result<SearchResult, EngineError>) + Send + 'static,
    ) -> Result<i64, EngineError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let current = self.current.clone();
        let refs: Vec<&str> = moves.iter().map(String::as_str).collect();
        // Held across the start, so the callback (which clears `current`)
        // cannot run before the request is recorded.
        let mut slot = lock(&self.current);
        let request = self
            .engine
            .start_search_with_callback(fen, &refs, chess960, move_time_ms, move |result| {
                {
                    let mut slot = lock(&current);
                    if slot.as_ref().is_some_and(|(running, _)| *running == id) {
                        *slot = None;
                    }
                }
                let _ = catch_unwind(AssertUnwindSafe(|| on_done(result)));
            })?;
        *slot = Some((id, request));
        Ok(id)
    }

    /// Stops the search `id` if it is still the one running.
    pub fn stop(&self, id: i64) {
        if let Some((running, request)) = lock(&self.current).as_ref() {
            if *running == id {
                request.stop();
            }
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The message of a caught panic.
pub fn panic_message(panic: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = panic.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = panic.downcast_ref::<String>() {
        s.clone()
    } else {
        "engine panicked".to_string()
    }
}
