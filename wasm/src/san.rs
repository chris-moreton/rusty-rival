//! Standard algebraic notation for a move, from what the app API gives: the
//! position's FEN, its legal moves in UCI notation, and the state after the
//! move. Orthodox chess only (castling written `e1g1`).

use rusty_rival_mobile::GameState;

/// The piece letter on `square` (0 = a8 .. 63 = h1 in FEN order), if any.
fn piece_at(placement: &str, square: usize) -> Option<char> {
    let mut index = 0;
    for c in placement.chars() {
        match c {
            '/' => {}
            d if d.is_ascii_digit() => index += d.to_digit(10)? as usize,
            p => {
                if index == square {
                    return Some(p);
                }
                index += 1;
            }
        }
        if index > square {
            return None;
        }
    }
    None
}

/// Index in FEN order of a square written `e4`.
fn square_index(name: &str) -> Option<usize> {
    let b = name.as_bytes();
    if b.len() != 2 || !(b'a'..=b'h').contains(&b[0]) || !(b'1'..=b'8').contains(&b[1]) {
        return None;
    }
    Some((b'8' - b[1]) as usize * 8 + (b[0] - b'a') as usize)
}

/// The SAN of `mv`, a legal move of the position `fen`. `after` is the state
/// of the position the move leads to, for the `+` or `#`.
pub fn san(fen: &str, legal: &[String], mv: &str, after: GameState) -> Option<String> {
    if !mv.is_ascii() || mv.len() < 4 {
        return None;
    }
    // Either castling spelling may have been played; the legal list has one.
    let mut fields = fen.split_whitespace();
    let placement = fields.next()?;
    let en_passant = fields.nth(2).unwrap_or("-");
    let (from, to) = (&mv[0..2], &mv[2..4]);
    let promotion = mv[4..].chars().next();
    let piece = piece_at(placement, square_index(from)?)?;
    let target = piece_at(placement, square_index(to)?);
    let kind = piece.to_ascii_uppercase();

    let mut text = String::new();
    let file_step = (to.as_bytes()[0] as i32 - from.as_bytes()[0] as i32).abs();
    let own_rook = target.is_some_and(|t| t.eq_ignore_ascii_case(&'R') && t.is_ascii_uppercase() == piece.is_ascii_uppercase());
    if kind == 'K' && (file_step == 2 || own_rook) {
        let kingside = to.as_bytes()[0] > from.as_bytes()[0];
        text.push_str(if kingside { "O-O" } else { "O-O-O" });
    } else if kind == 'P' {
        let capture = target.is_some() || to == en_passant;
        if capture {
            text.push_str(&from[0..1]);
            text.push('x');
        }
        text.push_str(to);
        if let Some(p) = promotion {
            text.push('=');
            text.push(p.to_ascii_uppercase());
        }
    } else {
        text.push(kind);
        // Other pieces of the same kind that can also go there.
        let rivals: Vec<&str> = legal
            .iter()
            .map(String::as_str)
            .filter(|m| m.len() >= 4 && &m[2..4] == to && &m[0..2] != from)
            .filter(|m| square_index(&m[0..2]).and_then(|s| piece_at(placement, s)) == Some(piece))
            .map(|m| &m[0..2])
            .collect();
        if !rivals.is_empty() {
            let same_file = rivals.iter().any(|r| r[0..1] == from[0..1]);
            let same_rank = rivals.iter().any(|r| r[1..2] == from[1..2]);
            if !same_file {
                text.push_str(&from[0..1]);
            } else if !same_rank {
                text.push_str(&from[1..2]);
            } else {
                text.push_str(from);
            }
        }
        if target.is_some() {
            text.push('x');
        }
        text.push_str(to);
    }
    match after {
        GameState::Checkmate => text.push('#'),
        GameState::Check => text.push('+'),
        _ => {}
    }
    Some(text)
}
