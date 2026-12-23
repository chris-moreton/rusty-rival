//! Cross-check of `RivalEngine::inspect_position` against the Java engine
//! (NET-2199). Two modes:
//!
//!     crosscheck gen <seed> <games>   # write input lines: random games and fixed cases
//!     crosscheck run                  # read input lines on stdin, write results
//!
//! Lines and results have the format of `tools/java-crosscheck/CrossCheck.java`,
//! which runs the same lines through the Java facade. `tests/data/java_inspect.txt`
//! is the Java output for `gen 2199 120`; `tests/crosscheck.rs` compares this
//! engine with it. To regenerate (see `tools/java-crosscheck/README.md`):
//!
//!     cargo run --release -p rusty-rival-mobile --example crosscheck gen 2199 120 > lines.txt
//!     java -cp rival.jar:out CrossCheck < lines.txt > mobile/tests/data/java_inspect.txt

use rusty_rival_mobile::{GameState, RivalEngine};
use std::io::{BufRead, Write};

/// Start positions for the random games: orthodox, tactical, en passant,
/// promotion, castling and Chess960 (Shredder-FEN and X-FEN rights).
const STARTS: [(&str, bool); 12] = [
    (RivalEngine::START_FEN, false),
    ("r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1", false),
    ("rnbqkbnr/ppp1p1pp/8/3pPp2/8/8/PPPP1PPP/RNBQKBNR w KQkq f6 0 3", false),
    ("8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1", false),
    ("r3k2r/Pppp1ppp/1b3nbN/nP6/BBP1P3/q4N2/Pp1P2PP/R2Q1RK1 w kq - 0 1", false),
    ("n1n5/PPPk4/8/8/8/8/4Kppp/5N1N b - - 0 1", false),
    ("4k3/8/8/8/8/8/8/R3K2R w KQ - 0 1", false),
    ("bqnb1rkr/pp3ppp/3ppn2/2p5/5P2/P2P4/NPP1P1PP/BQ1BNRKR w HFhf - 2 9", true),
    ("2nnrbkr/p1qppppp/8/1ppb4/6PP/3PP3/PPP2P2/BQNNRBKR w HEhe - 1 9", true),
    ("rkrbqnnb/pppppppp/8/8/8/8/PPPPPPPP/RKRBQNNB w KQkq - 0 1", true),
    ("4k3/8/8/8/8/8/8/5K1R w H - 0 1", true),
    ("6k1/8/8/3n4/8/8/1B6/4K3 w - - 0 1", false),
];

/// Lines that test one rule each, valid and invalid.
const FIXED: [&str; 52] = [
    // Repetition: a knight shuffle, twice and three times; broken by a pawn move.
    "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1|0|g1f3 g8f6 f3g1 f6g8 g1f3 g8f6 f3g1 f6g8",
    "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1|0|g1f3 g8f6 f3g1 f6g8",
    "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1|0|g1f3 g8f6 f3g1 f6g8 e2e4 e7e5 g1f3 g8f6 f3g1 f6g8 g1f3 g8f6 f3g1 f6g8",
    // Castling rights lost by a king walk differ for repetition.
    "r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1|0|e1f1 e8f8 f1e1 f8e8 e1f1 e8f8 f1e1 f8e8",
    // An en passant square with and without a legal capture.
    "4k3/8/8/8/3p4/8/4P3/4K3 w - - 0 1|0|e2e4",
    "4k3/8/8/8/8/8/4P3/4K3 w - - 0 1|0|e2e4",
    "4k3/8/8/8/3p4/8/4P3/4K3 w - - 0 1|0|e2e4 e8d8 e1d1 d8e8 d1e1",
    // Fifty moves, insufficient material, mate, stalemate, check.
    "6k1/8/8/8/8/8/8/4K2R b - - 99 42|0|g8f7",
    "6k1/8/8/8/8/8/8/4K3 w - - 0 9|0|",
    "7k/6Q1/5K2/8/8/8/8/8 b - - 0 1|0|",
    "7k/5Q2/6K1/8/8/8/8/8 b - - 0 1|0|",
    "R3k3/8/8/4K3/8/8/8/8 b - - 0 1|0|",
    "6k1/8/8/8/8/8/8/2B1K1b1 w - - 0 1|0|",
    "6k1/8/8/8/8/8/8/2B1Kb2 w - - 0 1|0|",
    // Both castling spellings, orthodox and Chess960.
    "r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1|0|e1g1",
    "r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1|0|e1h1",
    "4k3/8/8/8/8/8/8/5K1R w H - 0 1|1|f1h1",
    "4k3/8/8/8/8/8/8/5K1R w H - 0 1|1|f1g1",
    // Promotions.
    "7k/P7/8/8/8/8/8/4K3 w - - 0 1|0|a7a8n",
    // Black to move first: the full-move number.
    "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq e3 0 1|0|e7e5 g1f3",
    // Chess960 castling rights must name a rook beside a king on the back
    // rank, one per side (rival_app_reviewer's cases on #132, and more).
    "4k3/8/8/8/8/8/8/4K3 w KQkq - 0 1|1|",
    "4k3/8/8/8/8/8/8/4K3 w HAha - 0 1|1|",
    "4k3/8/8/8/8/8/8/4K2R w A - 0 1|1|",
    "4k3/8/8/8/8/8/8/R3K2R w B - 0 1|1|",
    "bqnb1rkr/pp3ppp/3ppn2/2p5/5P2/P2P4/NPP1P1PP/BQ1BNRKR w Gg - 2 9|1|",
    "r3k2r/8/8/8/8/8/8/R3K2R w KK - 0 1|1|",
    "r3k2r/8/8/8/8/8/8/R3K2R w HK - 0 1|1|",
    "r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1|1|",
    "r3k2r/8/8/8/8/8/8/1R2K2R w KQkq - 0 1|1|",
    "r3k2r/8/8/8/8/8/8/1R2K2R w HBha - 0 1|1|",
    "4k3/8/8/8/8/8/8/4KRR1 w K - 0 1|1|",
    "4k3/8/8/8/8/8/8/4KRR1 w F - 0 1|1|",
    "4k3/8/8/8/8/8/8/RK5R w AH - 0 1|1|",
    "4k3/8/8/8/8/8/4K3/R6R w HA - 0 1|1|",
    "rkrbqnnb/pppppppp/8/8/8/8/PPPPPPPP/RKRBQNNB w CAca - 0 1|1|",
    // Move counters as Java reads them: a sign is allowed.
    "4k3/8/8/8/8/8/8/4K3 w - - -0 1|0|",
    "4k3/8/8/8/8/8/8/4K3 w - - +3 5|0|",
    "4k3/8/8/8/8/8/8/4K3 w - - -1 1|0|",
    // Rejected: bad FENs and moves.
    "not a fen|0|",
    "8/8/8/8/8/8/8/8 w - - 0 1|0|",
    "P6k/8/8/8/8/8/8/K7 w - - 0 1|0|",
    "4k3/8/8/8/8/8/8/4K3 w K - 0 1|0|",
    "4k3/8/8/8/8/8/8/4K3 w - e6 0 1|0|",
    "4k3/8/8/8/8/8/8/4K3 w - - 0 0|0|",
    "4k3/4R3/8/8/8/8/8/4K3 w - - 0 1|0|",
    "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1|0|e2e5",
    "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1|0|e2e4q",
    "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1|0|E2E4",
    "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1|0|e1g1",
    "7k/P7/8/8/8/8/8/4K3 w - - 0 1|0|a7a8",
    "7k/P7/8/8/8/8/8/4K3 w - - 0 1|0|a7a8k",
    "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1|0|e2e4 e2e4",
];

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

/// This engine's answer for one input line, in the Java driver's format.
pub fn inspect_line(engine: &RivalEngine, line: &str) -> String {
    let f: Vec<&str> = line.splitn(3, '|').collect();
    let moves: Vec<&str> = if f[2].is_empty() { vec![] } else { f[2].split(' ').collect() };
    match engine.inspect_position(f[0], &moves, f[1] == "1") {
        Ok(p) => {
            let mut legal = p.legal_moves.clone();
            legal.sort();
            format!("{}|{}|{}|{}", line, p.fen, state_name(p.state), legal.join(" "))
        }
        Err(_) => format!("{}|ERROR", line),
    }
}

/// xorshift64*, seeded: the same lines on every machine.
struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        (x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 33) as usize % n
    }
}

fn generate(seed: u64, games: usize) -> Vec<String> {
    let engine = RivalEngine::new().unwrap();
    let mut random = Random(seed | 1);
    let mut lines: Vec<String> = FIXED.iter().map(|s| s.to_string()).collect();
    for game in 0..games {
        let (fen, chess960) = STARTS[game % STARTS.len()];
        let mut moves: Vec<String> = Vec::new();
        let length = 20 + random.below(100);
        for ply in 0..length {
            let refs: Vec<&str> = moves.iter().map(|s| s.as_str()).collect();
            let info = engine.inspect_position(fen, &refs, chess960).unwrap();
            // Every eighth prefix, and the end of the game, is a test line.
            if ply % 8 == 0 || info.legal_moves.is_empty() {
                lines.push(format!("{}|{}|{}", fen, u8::from(chess960), refs.join(" ")));
            }
            if info.legal_moves.is_empty() {
                break;
            }
            let mut legal = info.legal_moves;
            legal.sort();
            let choice = legal[random.below(legal.len())].clone();
            moves.push(choice);
        }
    }
    lines
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    match args.get(1).map(String::as_str) {
        Some("gen") => {
            let seed = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(2199);
            let games = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(300);
            for line in generate(seed, games) {
                writeln!(out, "{}", line).unwrap();
            }
        }
        Some("run") => {
            let engine = RivalEngine::new().unwrap();
            for line in std::io::stdin().lock().lines() {
                let line = line.unwrap();
                if !line.is_empty() {
                    writeln!(out, "{}", inspect_line(&engine, &line)).unwrap();
                }
            }
        }
        _ => eprintln!("usage: crosscheck gen <seed> <games> | crosscheck run"),
    }
}
