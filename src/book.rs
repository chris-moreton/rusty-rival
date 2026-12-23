//! Polyglot opening books (NET-2201).
//!
//! A port of the Java engine's `com.netsensia.rivalchess.book.PolyglotBook`
//! (`rivalchess-uci` v41.0.0). A book is the standard Polyglot `.bin` format
//! held in memory: a sorted sequence of 16-byte big-endian entries (key, move,
//! weight, learn). A loaded book is immutable, so one book can be shared
//! between engines and threads.
//!
//! The module reads FENs itself and checks no move for legality: the caller
//! passes a legality test to [`PolyglotBook::choose`], so it depends on
//! nothing else in the engine. Polyglot keys only describe orthodox chess, so
//! never use a book in a Chess960 game.

use std::fmt;
use std::path::Path;
use std::sync::OnceLock;

use crate::book_keys::POLYGLOT_KEYS;

const ENTRY_BYTES: usize = 16;

/// Limited-strength levels below this Elo do not use the book (Java
/// `RivalEngine` default for `setOpeningBookMinElo`). The app API and UCI hold
/// the current threshold; this is its default.
pub const DEFAULT_BOOK_MIN_ELO: i32 = 1400;

/// Rival's own book: built from strong players' games in the Lichess open
/// database (CC0), the first 8 moves for each side. See `tools/book/README.md`.
/// SHA-256 `b2b54e77adef58d44ce752a2e9f609425e5c81537d6e7a48b06b06997b5de3fa`.
static BUNDLED_BOOK_BYTES: &[u8] = include_bytes!("../books/rival-book.bin");
static BUNDLED_BOOK: OnceLock<PolyglotBook> = OnceLock::new();

/// How a move is picked when a position has several book moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BookSelection {
    /// Random, in proportion to each move's weight (the usual Polyglot behaviour).
    #[default]
    WeightedRandom,
    /// Always the move with the highest weight.
    Best,
}

/// One book move: a lower-case UCI move such as `e2e4`, `e1g1` or `a7a8q`, and its Polyglot weight.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookEntry {
    pub uci_move: String,
    pub weight: u16,
}

/// Why a book could not be read or a FEN could not be looked up.
#[derive(Debug)]
pub enum BookError {
    /// The data is empty or not a whole number of 16-byte entries.
    BadSize(usize),
    /// Entry `index` has a smaller key than the one before it.
    NotSorted(usize),
    /// The FEN is not a well-formed orthodox position.
    InvalidFen,
    /// The book file could not be read.
    Io(std::io::Error),
}

impl fmt::Display for BookError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BookError::BadSize(n) => write!(f, "a Polyglot book is a non-empty sequence of 16-byte entries; got {n} bytes"),
            BookError::NotSorted(i) => write!(f, "Polyglot book entries must be sorted by key (entry {i} is out of order)"),
            BookError::InvalidFen => write!(f, "invalid FEN"),
            BookError::Io(e) => write!(f, "could not read the book: {e}"),
        }
    }
}

impl std::error::Error for BookError {}

impl From<std::io::Error> for BookError {
    fn from(e: std::io::Error) -> Self {
        BookError::Io(e)
    }
}

/// A Polyglot opening book held in memory.
#[derive(Debug, Clone)]
pub struct PolyglotBook {
    keys: Vec<u64>,
    moves: Vec<u16>,
    weights: Vec<u16>,
}

impl PolyglotBook {
    /// Rival's bundled book, parsed on the first call and shared after that.
    pub fn bundled() -> &'static PolyglotBook {
        BUNDLED_BOOK
            .get_or_init(|| PolyglotBook::from_bytes(BUNDLED_BOOK_BYTES).expect("the bundled opening book is a valid Polyglot book"))
    }

    /// The bytes of the bundled book, for an app that wants to save or inspect it.
    pub fn bundled_bytes() -> &'static [u8] {
        BUNDLED_BOOK_BYTES
    }

    /// Reads a Polyglot book file.
    pub fn load(path: impl AsRef<Path>) -> Result<PolyglotBook, BookError> {
        PolyglotBook::from_bytes(&std::fs::read(path)?)
    }

    /// Builds a book from the bytes of a Polyglot `.bin` file. Rejects data
    /// that is empty, not a whole number of entries, or not sorted by key.
    pub fn from_bytes(data: &[u8]) -> Result<PolyglotBook, BookError> {
        if data.is_empty() || !data.len().is_multiple_of(ENTRY_BYTES) {
            return Err(BookError::BadSize(data.len()));
        }
        let count = data.len() / ENTRY_BYTES;
        let mut keys = Vec::with_capacity(count);
        let mut moves = Vec::with_capacity(count);
        let mut weights = Vec::with_capacity(count);
        for (i, entry) in data.as_chunks::<ENTRY_BYTES>().0.iter().enumerate() {
            let key = u64::from_be_bytes(entry[0..8].try_into().unwrap());
            if keys.last().is_some_and(|&previous| key < previous) {
                return Err(BookError::NotSorted(i));
            }
            keys.push(key);
            moves.push(u16::from_be_bytes([entry[8], entry[9]]));
            weights.push(u16::from_be_bytes([entry[10], entry[11]]));
        }
        Ok(PolyglotBook { keys, moves, weights })
    }

    /// Number of entries in the book file.
    pub fn len(&self) -> usize {
        self.keys.len()
    }

    /// Always false: an empty book is rejected when it is read.
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// The book moves for an orthodox position, highest weight first (ties in
    /// file order). Entries with weight 0 are left out: Polyglot books use
    /// weight 0 for moves not to be played. The moves are not checked for
    /// legality.
    pub fn moves_for(&self, fen: &str) -> Result<Vec<BookEntry>, BookError> {
        let position = PolyglotPosition::parse(fen)?;
        Ok(self.entries_for(&position))
    }

    fn entries_for(&self, position: &PolyglotPosition) -> Vec<BookEntry> {
        let key = position.key();
        let first = self.keys.partition_point(|&k| k < key);
        let mut found: Vec<BookEntry> = (first..self.keys.len())
            .take_while(|&i| self.keys[i] == key)
            .filter(|&i| self.weights[i] > 0)
            .map(|i| BookEntry {
                uci_move: position.uci_move(self.moves[i]),
                weight: self.weights[i],
            })
            .collect();
        // A stable sort, like Java's sortWith, so equal weights keep file order.
        found.sort_by_key(|e| std::cmp::Reverse(e.weight));
        found
    }

    /// Picks a book move for `fen` among those `is_legal` accepts, or `None`
    /// when there is none (or the FEN is malformed). `random` is a number in
    /// `[0, 1)` from the caller's generator; [`BookSelection::Best`] ignores it.
    ///
    /// The choice depends on the position alone, so in a game that shuffles
    /// inside the book it can repeat a position already on the board (as the
    /// Java engine's book does).
    pub fn choose(&self, fen: &str, selection: BookSelection, random: f64, mut is_legal: impl FnMut(&str) -> bool) -> Option<String> {
        let position = PolyglotPosition::parse(fen).ok()?;
        let candidates: Vec<BookEntry> = self.entries_for(&position).into_iter().filter(|e| is_legal(&e.uci_move)).collect();
        if candidates.is_empty() {
            return None;
        }
        if selection == BookSelection::Best {
            return Some(candidates[0].uci_move.clone());
        }
        // At most 65,535 per entry, so a u64 total cannot overflow.
        let total: u64 = candidates.iter().map(|e| u64::from(e.weight)).sum();
        let mut pick = ((random * total as f64) as u64).min(total - 1) as i64;
        for entry in &candidates {
            pick -= i64::from(entry.weight);
            if pick < 0 {
                return Some(entry.uci_move.clone());
            }
        }
        candidates.last().map(|e| e.uci_move.clone())
    }
}

/// Whether a game may use the book at all, as the Java `RivalEngine` decides:
/// never in Chess960 (Polyglot keys only describe orthodox chess); always at
/// full strength (`limit_elo` is `None`); at a limited level only from
/// `min_elo` upwards ([`DEFAULT_BOOK_MIN_ELO`] unless the app changes it).
/// Whether the book is loaded and switched on is the caller's state.
pub fn book_allowed(chess960: bool, limit_elo: Option<i32>, min_elo: i32) -> bool {
    !chess960 && limit_elo.is_none_or(|elo| elo >= min_elo)
}

/// The Polyglot key of an orthodox position given as a FEN.
pub fn polyglot_key(fen: &str) -> Result<u64, BookError> {
    Ok(PolyglotPosition::parse(fen)?.key())
}

/// An orthodox position read from a FEN, with just what Polyglot needs.
/// Square 0 is a1, 63 is h8; `b' '` is an empty square.
struct PolyglotPosition {
    pieces: [u8; 64],
    white_to_move: bool,
    castling: String,
    ep_file: Option<usize>,
}

impl PolyglotPosition {
    fn parse(fen: &str) -> Result<PolyglotPosition, BookError> {
        let fields: Vec<&str> = fen.split_whitespace().collect();
        if fields.len() < 2 {
            return Err(BookError::InvalidFen);
        }
        let ranks: Vec<&str> = fields[0].split('/').collect();
        if ranks.len() != 8 {
            return Err(BookError::InvalidFen);
        }
        let mut pieces = [b' '; 64];
        for (row, text) in ranks.iter().enumerate() {
            let mut file = 0usize;
            let mut previous_was_digit = false;
            for c in text.bytes() {
                if (b'1'..=b'8').contains(&c) {
                    // "44" adds up to 8 but is not a FEN rank: empty squares are one digit.
                    if previous_was_digit {
                        return Err(BookError::InvalidFen);
                    }
                    previous_was_digit = true;
                    file += usize::from(c - b'0');
                } else {
                    previous_was_digit = false;
                    if file >= 8 || !b"pnbrqk".contains(&c.to_ascii_lowercase()) {
                        return Err(BookError::InvalidFen);
                    }
                    pieces[(7 - row) * 8 + file] = c;
                    file += 1;
                }
            }
            if file != 8 {
                return Err(BookError::InvalidFen);
            }
        }
        if pieces.iter().filter(|&&p| p == b'K').count() != 1 || pieces.iter().filter(|&&p| p == b'k').count() != 1 {
            return Err(BookError::InvalidFen);
        }
        let white_to_move = match fields[1] {
            "w" => true,
            "b" => false,
            _ => return Err(BookError::InvalidFen),
        };
        let castling = fields.get(2).copied().unwrap_or("-").to_string();
        let ep = fields.get(3).copied().unwrap_or("-").as_bytes();
        let ep_file = if ep.len() == 2 && (b'a'..=b'h').contains(&ep[0]) {
            Some(usize::from(ep[0] - b'a'))
        } else {
            None
        };
        Ok(PolyglotPosition {
            pieces,
            white_to_move,
            castling,
            ep_file,
        })
    }

    fn key(&self) -> u64 {
        let mut key = 0u64;
        for (square, &piece) in self.pieces.iter().enumerate() {
            if piece == b' ' {
                continue;
            }
            let kind = b"pnbrqk".iter().position(|&p| p == piece.to_ascii_lowercase()).unwrap();
            let white = usize::from(piece.is_ascii_uppercase());
            key ^= POLYGLOT_KEYS[64 * (kind * 2 + white) + square];
        }
        for (flag, index) in [('K', 768), ('Q', 769), ('k', 770), ('q', 771)] {
            if self.castling.contains(flag) {
                key ^= POLYGLOT_KEYS[index];
            }
        }
        if let Some(file) = self.ep_file {
            if self.pawn_can_take_en_passant(file) {
                key ^= POLYGLOT_KEYS[772 + file];
            }
        }
        if self.white_to_move {
            key ^= POLYGLOT_KEYS[780];
        }
        key
    }

    /// Polyglot hashes the en passant file only when a pawn of the side to move
    /// stands beside the pawn that has just moved two squares, whether or not
    /// the capture would be legal.
    fn pawn_can_take_en_passant(&self, file: usize) -> bool {
        let (rank, pawn) = if self.white_to_move { (4, b'P') } else { (3, b'p') };
        (file > 0 && self.pieces[rank * 8 + file - 1] == pawn) || (file < 7 && self.pieces[rank * 8 + file + 1] == pawn)
    }

    /// Converts a raw Polyglot move to UCI. Polyglot writes castling as the
    /// king taking its own rook; UCI (orthodox) writes the king's destination.
    fn uci_move(&self, raw: u16) -> String {
        let raw = usize::from(raw);
        let to = raw & 63;
        let from = (raw >> 6) & 63;
        let promotion = (raw >> 12) & 7;
        let mut target = to;
        if from == 4 && self.pieces[4] == b'K' && (to == 7 || to == 0) {
            target = if to == 7 { 6 } else { 2 };
        }
        if from == 60 && self.pieces[60] == b'k' && (to == 63 || to == 56) {
            target = if to == 63 { 62 } else { 58 };
        }
        let mut uci = String::with_capacity(5);
        for square in [from, target] {
            uci.push((b'a' + (square % 8) as u8) as char);
            uci.push((b'1' + (square / 8) as u8) as char);
        }
        if (1..=4).contains(&promotion) {
            uci.push(b"nbrq"[promotion - 1] as char);
        }
        uci
    }
}
