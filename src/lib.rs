//! Rusty Rival: the engine as a library.
//!
//! With default features (`desktop`) this is everything the UCI binary in
//! `src/main.rs` uses. With `default-features = false` it is the engine alone
//! (search, evaluation, move generation, FEN), which is what the mobile crate
//! embeds: no Syzygy, no UCI command layer and nothing that prints. See the
//! `[features]` table in `Cargo.toml`.

/// The engine version, from the root `Cargo.toml`. Embedding crates report this
/// rather than a version of their own.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub mod bitboards;
pub mod book;
mod book_keys;
pub mod correction;
#[cfg(feature = "uci")]
pub mod datagen;
pub mod engine_constants;
pub mod evaluate;
pub mod fen;
pub mod hash;
pub mod magic_bitboards;
pub mod magic_moves_bishop;
pub mod magic_moves_rook;
pub mod make_move;
pub mod material_imbalance;
pub mod move_constants;
pub mod move_scores;
pub mod moves;
pub mod mvm_test_fens;
#[cfg(feature = "legacy-net")]
pub mod nnue;
#[cfg(not(feature = "legacy-net"))]
#[path = "nnue_kb4.rs"]
pub mod nnue;
pub mod perft;
pub mod piece_square_tables;
pub mod quiesce;
pub mod rating;
pub mod search;
pub mod see;
pub mod strength;
pub mod strength_golden;
#[cfg(feature = "tablebase")]
pub mod tablebase;
#[cfg(not(feature = "tablebase"))]
#[path = "tablebase_stub.rs"]
pub mod tablebase;
pub mod tune;
pub mod types;
#[cfg(feature = "uci")]
pub mod uci;
#[cfg(feature = "uci")]
pub mod uci_bench;
pub mod utils;
