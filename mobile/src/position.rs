//! Positions for the app API: FEN and move validation, legal moves and game
//! state, with the Java `RivalEngine` facade's rules (`PositionInput.kt`,
//! `RivalEngine.inspectPosition`, `BoardExtensions.hasInsufficientMaterial`).

use std::panic::catch_unwind;

use rusty_rival::fen::{algebraic_squareref_from_bitref, get_fen, get_position, uci_move_from_move};
use rusty_rival::hash::zobrist_lock;
use rusty_rival::make_move::make_move;
use rusty_rival::move_constants::{CASTLE_RIGHT_MASKS, EN_PASSANT_NOT_AVAILABLE};
use rusty_rival::moves::{generate_moves, is_check};
use rusty_rival::types::{Move, Position, BLACK, WHITE};
use rusty_rival::utils::{from_square_part, hydrate_move_from_algebraic_move, is_legal_move, to_square_part};

use crate::EngineError;

/// A game line: the start position, every position after it, and what the
/// caller asked for.
pub(crate) struct Line {
    /// The FEN the line starts from, as checked (with move counters).
    pub start_fen: String,
    /// The position the line starts from (the game's first position, which
    /// seeds a strength level's choices).
    pub start: Position,
    /// The position after the last move.
    pub position: Position,
    /// Zobrist key of every position in the line, start first: the search's
    /// repetition history.
    pub history: Vec<u128>,
    /// Repetition key of every position in the line (see `repetition_key`).
    pub repetition_keys: Vec<u128>,
    /// Number of moves played from the start FEN.
    pub plies: usize,
    /// Whether the line is a Chess960 game.
    pub chess960: bool,
    /// The FEN's en passant field for the last position, as Java writes it:
    /// the square behind a pawn that has just moved two squares, whether or
    /// not a capture onto it is possible (the start FEN's field when no move
    /// was played).
    pub en_passant_field: String,
}

/// How a position stands, in the Java facade's order of precedence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameState {
    /// Nothing special: the side to move has moves and is not in check.
    Playing,
    /// The side to move is in check and has a move.
    Check,
    /// The side to move is in check and has no move.
    Checkmate,
    /// The side to move is not in check and has no move.
    Stalemate,
    /// The position has occurred three times: a draw can be claimed.
    Threefold,
    /// Fifty moves (100 plies) without a capture or pawn move: a draw can be claimed.
    FiftyMove,
    /// Neither side can mate: kings alone, a single knight, or bishops all on one colour.
    InsufficientMaterial,
}

fn invalid_fen<T>(why: &str) -> Result<T, EngineError> {
    Err(EngineError::InvalidFen(format!("Invalid initial FEN: {}", why)))
}

/// Checks a FEN as the Java facade's `checkedFen` does and returns it with
/// move counters added when it has none.
pub(crate) fn checked_fen(fen: &str, chess960: bool) -> Result<String, EngineError> {
    let f: Vec<&str> = fen.split_whitespace().collect();
    if f.len() != 4 && f.len() != 6 {
        return invalid_fen("needs 4 or 6 fields");
    }
    let ranks: Vec<&str> = f[0].split('/').collect();
    if ranks.len() != 8 || f[0].matches('K').count() != 1 || f[0].matches('k').count() != 1 {
        return invalid_fen("needs 8 ranks and one king of each colour");
    }
    for rank in &ranks {
        if !rank.chars().all(|c| "prnbqkPRNBQK12345678".contains(c)) {
            return invalid_fen("bad character on the board");
        }
        let squares: u32 = rank.chars().map(|c| c.to_digit(10).unwrap_or(1)).sum();
        if squares != 8 {
            return invalid_fen("a rank does not have 8 squares");
        }
    }
    if ranks[0].contains(['p', 'P']) || ranks[7].contains(['p', 'P']) {
        return invalid_fen("a pawn on the first or last rank");
    }
    if f[0].chars().filter(|c| "KQRBNP".contains(*c)).count() > 16 || f[0].chars().filter(|c| "kqrbnp".contains(*c)).count() > 16 {
        return invalid_fen("more than 16 pieces a side");
    }
    if f[1] != "w" && f[1] != "b" {
        return invalid_fen("side to move must be w or b");
    }
    // The board as 8 strings of 8 characters, rank 8 first, '.' for empty.
    let diagram: Vec<Vec<char>> = ranks
        .iter()
        .map(|rank| {
            rank.chars()
                .flat_map(|c| match c.to_digit(10) {
                    Some(n) => vec!['.'; n as usize],
                    None => vec![c],
                })
                .collect()
        })
        .collect();
    if !chess960 {
        if f[2] != "-" && !is_orthodox_castling(f[2]) {
            return invalid_fen("bad castling rights");
        }
        for right in f[2].chars().filter(|c| *c != '-') {
            let white = right.is_ascii_uppercase();
            let row = &diagram[if white { 7 } else { 0 }];
            let (king, rook) = if white { ('K', 'R') } else { ('k', 'r') };
            let rook_file = if right.eq_ignore_ascii_case(&'k') { 7 } else { 0 };
            if row[4] != king || row[rook_file] != rook {
                return invalid_fen("a castling right without its king and rook");
            }
        }
    } else if f[2] != "-" {
        check_chess960_castling(f[2], &diagram)?;
    }
    if f[3] != "-" {
        let ep = f[3].as_bytes();
        let white = f[1] == "w";
        if ep.len() != 2 || !(b'a'..=b'h').contains(&ep[0]) || ep[1] != if white { b'6' } else { b'3' } {
            return invalid_fen("bad en passant square");
        }
        let file = (ep[0] - b'a') as usize;
        let (ep_row, pawn_row, pawn) = if white { (2, 3, 'p') } else { (5, 4, 'P') };
        if diagram[ep_row][file] != '.' || diagram[pawn_row][file] != pawn {
            return invalid_fen("en passant square without a pawn that just moved");
        }
    }
    if f.len() == 6 {
        // Parsed as Java's toInt does (a sign is allowed, so `-0` is 0) and
        // written back as plain numbers for the board reader.
        let halfmove = f[4].parse::<i64>().ok().filter(|n| (0..=10_000).contains(n));
        let fullmove = f[5].parse::<i64>().ok().filter(|n| (1..=1_000_000).contains(n));
        match (halfmove, fullmove) {
            (Some(h), Some(n)) => Ok(format!("{} {} {} {} {} {}", f[0], f[1], f[2], f[3], h, n)),
            _ => invalid_fen("bad move counters"),
        }
    } else {
        Ok(format!("{} 0 1", f.join(" ")))
    }
}

/// Chess960 castling rights, as the Java board parser accepts them: each
/// right names a rook of its colour on the back rank, beside a king on that
/// rank, and each side of each king has at most one right. `K`/`Q` (X-FEN)
/// name the outermost rook on the king's or queen's side; a file letter
/// (Shredder-FEN, `A`-`H`) names the rook on that file.
fn check_chess960_castling(field: &str, diagram: &[Vec<char>]) -> Result<(), EngineError> {
    if field.is_empty() || field.len() > 4 {
        return invalid_fen("bad castling rights");
    }
    // [colour][king side, queen side]
    let mut seen = [[false; 2]; 2];
    for right in field.chars() {
        let white = right.is_ascii_uppercase();
        let row = &diagram[if white { 7 } else { 0 }];
        let (king, rook) = if white { ('K', 'R') } else { ('k', 'r') };
        let Some(king_file) = row.iter().position(|&c| c == king) else {
            return invalid_fen("a castling right without its king on the back rank");
        };
        let rook_file = match right.to_ascii_lowercase() {
            'k' => (king_file + 1..8).rev().find(|&f| row[f] == rook),
            'q' => (0..king_file).find(|&f| row[f] == rook),
            letter @ 'a'..='h' => Some((letter as u8 - b'a') as usize).filter(|&f| row[f] == rook && f != king_file),
            _ => return invalid_fen("bad castling rights"),
        };
        let Some(rook_file) = rook_file else {
            return invalid_fen("a castling right without its rook");
        };
        let side = usize::from(rook_file < king_file);
        let colour = usize::from(!white);
        if seen[colour][side] {
            return invalid_fen("two castling rights for one side");
        }
        seen[colour][side] = true;
    }
    Ok(())
}

/// `K?Q?k?q?`, not empty.
fn is_orthodox_castling(s: &str) -> bool {
    let mut rest = s;
    for c in ['K', 'Q', 'k', 'q'] {
        if let Some(r) = rest.strip_prefix(c) {
            rest = r;
        }
    }
    rest.is_empty() && !s.is_empty()
}

/// `[a-h][1-8][a-h][1-8][qrbn]?`
fn is_coordinate_move(token: &str) -> bool {
    let b = token.as_bytes();
    let square = |f: u8, r: u8| (b'a'..=b'h').contains(&f) && (b'1'..=b'8').contains(&r);
    (b.len() == 4 || (b.len() == 5 && b"qrbn".contains(&b[4]))) && square(b[0], b[1]) && square(b[2], b[3])
}

/// Reads `fen` and plays `moves` from it, as the Java facade's `load` does:
/// the FEN is checked first, the side not to move must not be in check, and
/// each move must be a well-formed legal move.
pub(crate) fn load_line(fen: &str, moves: &[&str], chess960: bool) -> Result<Line, EngineError> {
    let start_fen = checked_fen(fen, chess960)?;
    let start = catch_unwind(|| get_position(&start_fen))
        .map_err(|_| EngineError::InvalidFen("Invalid initial FEN: cannot read the position".to_string()))?;
    let opponent = if start.mover == WHITE { BLACK } else { WHITE };
    if is_check(&start, opponent) {
        return Err(EngineError::InvalidFen("The non-moving king is in check".to_string()));
    }

    let mut position = start;
    let mut history = vec![position.zobrist_lock];
    let mut repetition_keys = vec![repetition_key(&position)];
    let mut en_passant_field = start_fen.split(' ').nth(3).unwrap_or("-").to_string();
    for (index, &token) in moves.iter().enumerate() {
        if !is_coordinate_move(token) {
            return Err(EngineError::IllegalMove(format!("Invalid move at ply {}: {}", index + 1, token)));
        }
        if !is_legal_move(&position, token) {
            return Err(EngineError::IllegalMove(format!("Illegal move at ply {}: {}", index + 1, token)));
        }
        let mv = hydrate_move_from_algebraic_move(&position, token.to_string());
        let mut next = position;
        make_move(&position, mv, &mut next);
        let (from, to) = (from_square_part(mv), to_square_part(mv));
        let pawn = position.pieces[position.mover as usize].pawn_bitboard & (1u64 << from) != 0;
        en_passant_field = if pawn && (from - to).abs() == 16 {
            algebraic_squareref_from_bitref((from + to) / 2)
        } else {
            "-".to_string()
        };
        position = next;
        history.push(position.zobrist_lock);
        repetition_keys.push(repetition_key(&position));
    }
    Ok(Line {
        start_fen,
        start,
        position,
        history,
        repetition_keys,
        plies: moves.len(),
        chess960,
        en_passant_field,
    })
}

/// The legal moves of a position.
pub(crate) fn legal_moves(position: &Position) -> Vec<Move> {
    generate_moves(position)
        .into_iter()
        .filter(|&m| {
            let mut next = *position;
            make_move(position, m, &mut next);
            !is_check(&next, position.mover)
        })
        .collect()
}

/// A move in lower-case UCI coordinates; a castle as the king's destination
/// (`e1g1`) or, for Chess960, king-takes-rook (`e1h1`).
pub(crate) fn uci(position: &Position, m: Move, chess960: bool) -> String {
    uci_move_from_move(m, &position.castle_rook_squares(), chess960)
}

/// The key two positions share when they are the same for repetition: same
/// pieces, side to move and castling rights, and the same en passant capture
/// (an en passant square counts only when a legal capture onto it exists, as
/// in Java's `sameEnPassantRights`).
fn repetition_key(position: &Position) -> u128 {
    let mut normalised = *position;
    let ep = position.en_passant_square;
    if ep != EN_PASSANT_NOT_AVAILABLE {
        let ep_capture = legal_moves(position).into_iter().any(|m| {
            to_square_part(m) == ep && position.pieces[position.mover as usize].pawn_bitboard & (1u64 << from_square_part(m)) != 0
        });
        if !ep_capture {
            normalised.en_passant_square = EN_PASSANT_NOT_AVAILABLE;
        }
    }
    zobrist_lock(&normalised)
}

/// How many times the current position occurred before in the line, looking
/// back only as far as the last capture or pawn move.
fn previous_occurrences(line: &Line) -> usize {
    let keys = &line.repetition_keys;
    let current = keys.len() - 1;
    let reach = (line.position.half_moves as usize).min(current);
    (2..=reach).step_by(2).filter(|back| keys[current - back] == keys[current]).count()
}

/// Java's `hasInsufficientMaterial`: no pawns, rooks or queens, and either one
/// knight and no bishop, or no knight and every bishop on one square colour.
fn insufficient_material(position: &Position) -> bool {
    let [w, b] = &position.pieces;
    if (w.pawn_bitboard | b.pawn_bitboard | w.rook_bitboard | b.rook_bitboard | w.queen_bitboard | b.queen_bitboard) != 0 {
        return false;
    }
    let bishops = w.bishop_bitboard | b.bishop_bitboard;
    let knights = w.knight_bitboard | b.knight_bitboard;
    if knights != 0 {
        return bishops == 0 && knights.count_ones() == 1;
    }
    bishops & LIGHT_SQUARES == 0 || bishops & !LIGHT_SQUARES == 0
}

/// Light squares in the engine's square numbering (h1 = 0, a8 = 63): h1 is light.
const LIGHT_SQUARES: u64 = {
    let mut mask = 0u64;
    let mut sq = 0;
    while sq < 64 {
        let file_from_h = sq % 8;
        let rank = sq / 8;
        // a1 (file 0 from a, rank 0) is dark; file from a = 7 - file_from_h.
        if ((7 - file_from_h) + rank) % 2 == 1 {
            mask |= 1u64 << sq;
        }
        sq += 1;
    }
    mask
};

/// The state of the line's last position, in Java's order: no move (mate or
/// stalemate), insufficient material, fifty moves, threefold, check.
pub(crate) fn game_state(line: &Line, legal: &[Move]) -> GameState {
    let position = &line.position;
    let check = is_check(position, position.mover);
    if legal.is_empty() {
        if check {
            GameState::Checkmate
        } else {
            GameState::Stalemate
        }
    } else if insufficient_material(position) {
        GameState::InsufficientMaterial
    } else if position.half_moves >= 100 {
        GameState::FiftyMove
    } else if previous_occurrences(line) >= 2 {
        GameState::Threefold
    } else if check {
        GameState::Check
    } else {
        GameState::Playing
    }
}

/// The FEN of the line's last position, written as the Java facade writes it:
/// * castling rights as rook files (Shredder-FEN, `HAha`) in a Chess960 game,
///   `KQkq` otherwise;
/// * the en passant square after every double pawn move (see `Line`);
/// * the full-move number counted from the start FEN's.
pub(crate) fn current_fen(line: &Line) -> String {
    let engine_fen = get_fen(&line.position);
    let mut fields: Vec<String> = engine_fen.split(' ').map(str::to_string).collect();
    if line.chess960 && line.position.castle_flags != 0 {
        let mut rights = String::new();
        for (index, mask) in CASTLE_RIGHT_MASKS.iter().enumerate() {
            if line.position.castle_flags & mask != 0 {
                let rook = line.position.castle_rook_square(index);
                let file = (b'a' + (7 - rook % 8) as u8) as char;
                rights.push(if index < 2 { file.to_ascii_uppercase() } else { file });
            }
        }
        fields[2] = rights;
    }
    fields[3] = line.en_passant_field.clone();
    let start: Vec<&str> = line.start_fen.split(' ').collect();
    let start_fullmove: usize = start[5].parse().unwrap_or(1);
    let black_first = usize::from(start[1] == "b");
    fields[5] = (start_fullmove + (line.plies + black_first) / 2).to_string();
    fields.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn light_squares_are_right() {
        // h1 (0) light, a1 (7) dark, a8 (63) light, h8 (56) dark.
        assert_ne!(LIGHT_SQUARES & 1, 0);
        assert_eq!(LIGHT_SQUARES & (1 << 7), 0);
        assert_ne!(LIGHT_SQUARES & (1 << 63), 0);
        assert_eq!(LIGHT_SQUARES & (1 << 56), 0);
        assert_eq!(LIGHT_SQUARES.count_ones(), 32);
    }

    #[test]
    fn checked_fen_follows_the_java_rules() {
        let ok = |f: &str, c: bool| checked_fen(f, c).is_ok();
        assert!(ok("rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1", false));
        assert_eq!(
            checked_fen("8/8/8/8/8/8/8/K6k w - -", false).unwrap(),
            "8/8/8/8/8/8/8/K6k w - - 0 1"
        );
        assert!(ok("rnbqkbnr/pppp1ppp/8/8/3Pp3/8/PPP1PPPP/RNBQKBNR b KQkq d3 0 3", false));
        assert!(ok("4k3/8/8/8/8/8/8/5K1R w H - 0 1", true));
        for bad in [
            "",
            "8/8/8/8/8/8/8/8 w - - 0 1",
            "P6k/8/8/8/8/8/8/K7 w - - 0 1",
            "4k3/8/8/8/8/8/8/4K3 w K - 0 1",
            "4k3/8/8/8/8/8/8/4K2R w KX - 0 1",
            "4k3/8/8/8/8/8/8/4K2R w H - 0 1",
            "4k3/8/8/8/8/8/8/4K3 w - e6 0 1",
            "4k3/8/8/8/8/8/8/4K3 b - e3 0 1",
            "4k3/8/8/8/8/8/8/4K3 w - - 0 0",
            "4k3/8/8/8/8/8/8/4K3 w - - 10001 1",
            "4k3/8/8/8/8/8/8/4K3 x - - 0 1",
            "QQQQQQQQ/QQQQQQQQ/QQ6/8/8/8/8/4K2k w - - 0 1",
        ] {
            assert!(checked_fen(bad, false).is_err(), "{}", bad);
        }
    }

    #[test]
    fn coordinate_moves() {
        for good in ["e2e4", "a7a8q", "h1a8"] {
            assert!(is_coordinate_move(good));
        }
        for bad in ["", "e2e", "e2e4k", "i2e4", "e9e4", "E2E4", "e2e4qq"] {
            assert!(!is_coordinate_move(bad), "{}", bad);
        }
    }
}
