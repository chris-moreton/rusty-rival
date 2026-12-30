//! The command interface on the host: the same code the WebAssembly module
//! runs, with the app API's worker thread instead of the caller's stack.
//!
//! The module has one engine, so the tests that use it take a lock.

use std::collections::HashMap;
use std::sync::Mutex;

use rusty_rival_wasm::command;

const START: &str = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";

static ENGINE: Mutex<()> = Mutex::new(());

fn ok(input: &str) -> HashMap<String, String> {
    let answer = command(input);
    let mut lines = answer.lines();
    assert_eq!(lines.next(), Some("ok"), "{} -> {}", input, answer);
    lines
        .map(|l| {
            let (k, v) = l.split_once('=').expect("key=value");
            (k.to_string(), v.to_string())
        })
        .collect()
}

fn position(name: &str, fen: &str, moves: &str) -> HashMap<String, String> {
    ok(&format!("{}\n{}\n{}", name, fen, moves))
}

#[test]
fn version_is_the_engine_version() {
    assert_eq!(ok("version")["version"], rusty_rival::VERSION);
}

#[test]
fn errors_name_their_kind() {
    let _guard = ENGINE.lock().unwrap_or_else(|e| e.into_inner());
    assert!(command("").starts_with("error argument: "));
    assert!(command("fly").starts_with("error argument: unknown command"));
    assert!(command("inspect").starts_with("error argument: missing FEN"));
    assert!(command("inspect\nnot a fen\n").starts_with("error fen: "));
    assert!(command(&format!("inspect\n{}\ne2e5", START)).starts_with("error move: "));
    assert!(command("strength 100").starts_with("error argument: "));
    assert!(command("rating 600 600 maybe 0").starts_with("error argument: "));
    assert!(!command(&format!("go 1\n{}\n", START)).contains('\n'), "an error is one line");
}

#[test]
fn inspect_gives_the_position() {
    let _guard = ENGINE.lock().unwrap_or_else(|e| e.into_inner());
    let start = position("inspect", START, "");
    assert_eq!(start["turn"], "w");
    assert_eq!(start["state"], "playing");
    assert_eq!(start["legal"].split(' ').count(), 20);
    let mate = position("inspect", START, "f2f3 e7e5 g2g4 d8h4");
    assert_eq!(mate["state"], "checkmate");
    assert_eq!(mate["legal"], "");
    assert_eq!(mate["turn"], "w");
}

#[test]
fn san_is_written_for_every_kind_of_move() {
    let _guard = ENGINE.lock().unwrap_or_else(|e| e.into_inner());
    let san = |fen: &str, moves: &str| position("san", fen, moves)["san"].clone();
    assert_eq!(san(START, "e2e4"), "e4");
    assert_eq!(san(START, "g1f3"), "Nf3");
    assert_eq!(san(START, "e2e4 d7d5 e4d5"), "exd5");
    assert_eq!(san(START, "f2f3 e7e5 g2g4 d8h4"), "Qh4#");
    // A check that also completes the fifty-move count, or a third repetition, is still written with its sign.
    assert_eq!(command("san\n4k3/8/8/8/8/8/8/R3K3 w - - 99 1\na1a8"), "ok\nsan=Ra8+\nstate=fifty");
    let repeated = command("san\n4k3/8/8/8/8/8/8/R3K3 w - - 0 1\na1a8 e8e7 a8a1 e7e8 a1a8 e8e7 a8a1 e7e8 a1a8");
    assert_eq!(repeated, "ok\nsan=Ra8+\nstate=threefold");
    assert_eq!(san(START, "e2e4 e7e5 g1f3 b8c6 f1c4 g8f6 e1g1"), "O-O");
    // King-takes-rook spelling of the same castle.
    assert_eq!(san(START, "e2e4 e7e5 g1f3 b8c6 f1c4 g8f6 e1h1"), "O-O");
    assert_eq!(san("r3k2r/8/8/8/8/8/8/R3K2R b KQkq - 0 1", "e8c8"), "O-O-O");
    // En passant, promotion with capture and check, and the three disambiguations.
    assert_eq!(san("4k3/8/8/3pP3/8/8/8/4K3 w - d6 0 1", "e5d6"), "exd6");
    assert_eq!(san("1n2k3/P7/8/8/8/8/8/4K3 w - - 0 1", "a7b8q"), "axb8=Q+");
    assert_eq!(san("4k3/8/8/8/8/8/4K3/R6R w - - 0 1", "a1d1"), "Rad1");
    assert_eq!(san("R7/7k/8/8/8/8/8/R3K3 w - - 0 1", "a1a4"), "R1a4");
    assert_eq!(san("8/7k/8/8/Q5Q1/8/8/Q3K3 w - - 0 1", "a4d1"), "Qa4d1");
    assert_eq!(san("4k3/8/8/8/8/2N5/8/4K1N1 w - - 0 1", "g1e2"), "Nge2");
}

#[test]
fn a_level_plays_a_legal_game_and_a_seed_replays_it() {
    let _guard = ENGINE.lock().unwrap_or_else(|e| e.into_inner());
    let play = |seed: u64| {
        ok("newgame");
        ok(&format!("seed {}", seed));
        let mut moves: Vec<String> = Vec::new();
        for ply in 0..60 {
            // Below 1400 a level never uses the book, so the game is the seed's.
            ok(if ply % 2 == 0 { "strength 600" } else { "strength 1300" });
            let before = position("inspect", START, &moves.join(" "));
            let found = position("go 1000", START, &moves.join(" "));
            if found["status"] == "nolegal" {
                assert!(before["legal"].is_empty());
                break;
            }
            assert_eq!(found["status"], "move");
            assert_eq!(found["book"], "false");
            assert!(before["legal"].split(' ').any(|m| m == found["move"]), "legal move");
            assert!(found["nodes"].parse::<u64>().unwrap() <= 8_000, "a level is its node budget");
            moves.push(found["move"].clone());
            position("san", START, &moves.join(" "));
        }
        moves
    };
    let first = play(2_163_001);
    assert!(first.len() >= 10);
    assert_eq!(first, play(2_163_001), "the same seed plays the same game");
    assert_ne!(first, play(77), "another seed plays another");
}

#[test]
fn the_book_is_used_from_1400_and_can_be_turned_off() {
    let _guard = ENGINE.lock().unwrap_or_else(|e| e.into_inner());
    ok("newgame");
    ok("strength 1400");
    assert_eq!(ok("book on")["book"], "on");
    assert_eq!(position("go 1000", START, "")["book"], "true");
    ok("book off");
    assert_eq!(position("go 1000", START, "")["book"], "false");
    ok("book on");
    assert_eq!(ok("strength 1399")["strength"], "1399");
    assert_eq!(position("go 1000", START, "")["book"], "false");
    assert_eq!(ok("strength full")["strength"], "full");
}

#[test]
fn rating_follows_the_engine_s_rating_module() {
    use rusty_rival::rating::{opponent_elo, update, GameResult};
    assert_eq!(
        ok("rating 600 600 win 0")["rating"],
        update(600.0, 600, GameResult::Win, 0).unwrap().to_string()
    );
    assert_eq!(ok("rating 600 600 win 0")["rating"], "632");
    assert_eq!(
        ok("rating 1512.5 1400 loss 20")["rating"],
        update(1512.5, 1400, GameResult::Loss, 20).unwrap().to_string()
    );
    assert_eq!(
        ok("rating 1512.5 1400 draw 3")["rating"],
        update(1512.5, 1400, GameResult::Draw, 3).unwrap().to_string()
    );
    assert_eq!(ok("opponent 1512.5 0")["elo"], opponent_elo(1512.5, 0).unwrap().to_string());
    assert_eq!(ok("opponent 150 0")["elo"], "400");
    assert_eq!(ok("opponent 2790 100")["elo"], "2800");
}
