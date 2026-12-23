//! NET-2200: UCI_LimitStrength / UCI_Elo / Rival_LimitParams / Rival_LimitSeed
//! through the UCI layer (the sync path; the threaded path, ponder and
//! infinite are in tests/protocol/test_uci.py).
#![cfg(feature = "uci")]

use std::sync::atomic::Ordering;

use either::{Left, Right};
use rusty_rival::fen::get_position;
use rusty_rival::make_move::make_move;
use rusty_rival::moves::{generate_moves, is_check};
use rusty_rival::strength::{game_seed, MIN_NODES};
use rusty_rival::types::{default_search_state, default_uci_state, SearchState, UciState};
use rusty_rival::uci::run_command_test;
use rusty_rival::utils::hydrate_move_from_algebraic_move;

const START: &str = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";

fn engine(options: &[&str]) -> (UciState, SearchState) {
    let mut uci = default_uci_state();
    let mut search = default_search_state();
    search.show_info = false;
    for option in options {
        assert_eq!(
            run_command_test(&mut uci, &mut search, &format!("setoption name {option}")),
            Right(None),
            "{option}"
        );
    }
    (uci, search)
}

fn bestmove(uci: &mut UciState, search: &mut SearchState, position: &str, go: &str) -> String {
    assert_eq!(run_command_test(uci, search, position), Right(None));
    match run_command_test(uci, search, go) {
        Right(Some(line)) => line.split_whitespace().nth(1).unwrap().to_string(),
        other => panic!("{go}: {other:?}"),
    }
}

fn legal(fen: &str, uci_move: &str) -> bool {
    let position = get_position(fen);
    let m = hydrate_move_from_algebraic_move(&position, uci_move.to_string());
    generate_moves(&position).contains(&m) && {
        let mut after = position;
        make_move(&position, m, &mut after);
        !is_check(&after, position.mover)
    }
}

#[test]
fn the_options_are_advertised_and_off_by_default() {
    let (mut uci, mut search) = engine(&[]);
    let Right(Some(text)) = run_command_test(&mut uci, &mut search, "uci") else {
        panic!()
    };
    for line in [
        "option name UCI_LimitStrength type check default false",
        "option name UCI_Elo type spin default 1600 min 400 max 2800",
        "option name Rival_LimitParams type string default auto",
        "option name Rival_LimitSeed type spin default 0 min 0 max 2147483647",
    ] {
        assert!(text.contains(line), "{line}");
    }
    // Off: a normal search, no game seed.
    bestmove(&mut uci, &mut search, "position startpos", "go depth 3");
    assert_eq!(uci.limit_game_seed, None);
}

#[test]
fn bad_values_are_refused_and_the_old_ones_kept() {
    let (mut uci, mut search) = engine(&["UCI_Elo value 1200", "Rival_LimitParams value 500,120,8"]);
    for bad in ["UCI_Elo value 399", "UCI_Elo value 2801", "UCI_Elo value x"] {
        assert!(
            matches!(run_command_test(&mut uci, &mut search, &format!("setoption name {bad}")), Left(_)),
            "{bad}"
        );
    }
    for bad in ["299,100,5", "500,1001,5", "500,100,0", "500,100", "a,b,c"] {
        let reply = run_command_test(&mut uci, &mut search, &format!("setoption name Rival_LimitParams value {bad}"));
        assert!(matches!(reply, Left(_)), "{bad}");
    }
    assert_eq!(uci.uci_elo, 1200);
    assert_eq!(uci.limit_params.unwrap().nodes, 500);
}

#[test]
fn a_limited_game_derives_and_keeps_its_seed_and_counts_its_moves() {
    let (mut uci, mut search) = engine(&[
        "UCI_LimitStrength value true",
        "Rival_LimitParams value 500,120,8",
        "Rival_LimitSeed value 17",
    ]);
    let first = bestmove(&mut uci, &mut search, "position startpos", "go wtime 1000 btime 1000");
    assert!(legal(START, &first));
    let seed = uci.limit_game_seed.expect("derived at the first limited search");
    assert_eq!(seed, game_seed(17, &get_position(START)));
    bestmove(&mut uci, &mut search, "position startpos moves e2e4 e7e5", "go depth 5");
    assert_eq!(uci.limit_game_seed, Some(seed), "one seed for the whole game");
    let counted = uci.limit_scan_moves.load(Ordering::Relaxed) + uci.limit_searched_moves.load(Ordering::Relaxed);
    assert_eq!(counted, 2);
    // A new game: seed and counts reset; the same start gives the same seed and move.
    assert_eq!(run_command_test(&mut uci, &mut search, "ucinewgame"), Right(None));
    assert_eq!(uci.limit_game_seed, None);
    assert_eq!(
        uci.limit_scan_moves.load(Ordering::Relaxed) + uci.limit_searched_moves.load(Ordering::Relaxed),
        0
    );
    assert_eq!(
        bestmove(&mut uci, &mut search, "position startpos", "go wtime 1000 btime 1000"),
        first
    );
    assert_eq!(uci.limit_game_seed, Some(seed));
}

#[test]
fn go_nodes_lowers_the_budget_but_never_below_the_floor() {
    let (mut uci, mut search) = engine(&["UCI_LimitStrength value true", "Rival_LimitParams value 4000,0,1"]);
    bestmove(&mut uci, &mut search, "position startpos", "go nodes 1500");
    assert_eq!(search.nodes, 1500);
    bestmove(&mut uci, &mut search, "position startpos", "go nodes 10");
    assert_eq!(search.nodes, MIN_NODES);
    bestmove(&mut uci, &mut search, "position startpos", "go nodes 1000000");
    assert_eq!(search.nodes, 4000, "a larger go nodes does not raise the level's budget");
}

#[test]
fn searchmoves_multipv_and_mate_with_the_limit_on() {
    for params in ["1000,0,1", "300,220,12", "2000,30,4"] {
        let (mut uci, mut search) = engine(&["UCI_LimitStrength value true", &format!("Rival_LimitParams value {params}")]);
        let m = bestmove(&mut uci, &mut search, "position startpos", "go depth 4 searchmoves a2a3 h2h3");
        assert!(m == "a2a3" || m == "h2h3", "{params}: {m}");
        // An all-illegal list is ignored, as at full strength.
        let m = bestmove(&mut uci, &mut search, "position startpos", "go depth 4 searchmoves a1a8");
        assert!(legal(START, &m), "{params}: {m}");
        // MultiPV is ignored while limited: one legal move, one line.
        assert_eq!(
            run_command_test(&mut uci, &mut search, "setoption name MultiPV value 3"),
            Right(None)
        );
        let m = bestmove(&mut uci, &mut search, "position startpos", "go depth 4");
        assert!(legal(START, &m), "{params}: {m}");
        assert_eq!(
            run_command_test(&mut uci, &mut search, "setoption name MultiPV value 1"),
            Right(None)
        );
        // go mate is ignored: the level plays (and still mates in one).
        let fen = "6k1/5ppp/8/8/8/8/5PPP/3R2K1 w - - 0 1";
        assert_eq!(
            bestmove(&mut uci, &mut search, &format!("position fen {fen}"), "go mate 3"),
            "d1d8",
            "{params}"
        );
    }
}

#[test]
fn no_legal_move_answers_none_with_the_limit_on() {
    let (mut uci, mut search) = engine(&["UCI_LimitStrength value true", "UCI_Elo value 800"]);
    let reply = run_command_test(&mut uci, &mut search, "position fen 7k/6Q1/5K2/8/8/8/8/8 b - - 0 1");
    assert_eq!(reply, Right(None));
    assert_eq!(
        run_command_test(&mut uci, &mut search, "go depth 3"),
        Right(Some("bestmove (none)".to_string()))
    );
}

#[test]
fn every_public_elo_plays_a_legal_move() {
    for elo in (400..=2800).step_by(100) {
        let (mut uci, mut search) = engine(&["UCI_LimitStrength value true", &format!("UCI_Elo value {elo}")]);
        let m = bestmove(
            &mut uci,
            &mut search,
            "position startpos moves e2e4 c7c5 g1f3",
            "go wtime 1000 btime 1000",
        );
        let fen = "rnbqkbnr/pp1ppppp/8/2p5/4P3/5N2/PPPP1PPP/RNBQKB1R b KQkq - 1 2";
        assert!(legal(fen, &m), "{elo}: {m}");
    }
}

#[test]
fn with_own_book_on_a_limited_level_uses_the_book_only_from_its_minimum_elo() {
    // A book reply searches no nodes; a level's own search always does.
    let from_book = |options: &[&str]| {
        let (mut uci, mut search) = engine(options);
        bestmove(&mut uci, &mut search, "position startpos", "go wtime 1000 btime 1000");
        search.nodes == 0
    };
    assert!(from_book(&["OwnBook value true"]), "full strength uses the book");
    assert!(!from_book(&[
        "OwnBook value true",
        "UCI_LimitStrength value true",
        "UCI_Elo value 1399"
    ]));
    assert!(from_book(&[
        "OwnBook value true",
        "UCI_LimitStrength value true",
        "UCI_Elo value 1400"
    ]));
    assert!(from_book(&[
        "OwnBook value true",
        "UCI_LimitStrength value true",
        "UCI_Elo value 2600"
    ]));
    // A raw calibration level never takes the book.
    assert!(!from_book(&[
        "OwnBook value true",
        "UCI_LimitStrength value true",
        "Rival_LimitParams value 64000,0,1"
    ]));
    // OwnBook off: never.
    assert!(!from_book(&["UCI_LimitStrength value true", "UCI_Elo value 2600"]));
}

#[test]
fn base_seed_zero_draws_a_new_base_each_game_and_the_printed_base_replays_it() {
    let (mut uci, mut search) = engine(&["UCI_LimitStrength value true", "Rival_LimitParams value 500,120,8"]);
    let mut bases = std::collections::HashSet::new();
    for _ in 0..8 {
        assert_eq!(run_command_test(&mut uci, &mut search, "ucinewgame"), Right(None));
        let m = bestmove(&mut uci, &mut search, "position startpos", "go wtime 1000 btime 1000");
        let base = uci.limit_game_base.unwrap();
        assert!((1..=2_147_483_647).contains(&base));
        assert_eq!(uci.limit_game_seed, Some(game_seed(base, &get_position(START))));
        bases.insert(base);
        // Replaying with the printed base gives the same seed and move.
        let (mut replay, mut replay_search) = engine(&[
            "UCI_LimitStrength value true",
            "Rival_LimitParams value 500,120,8",
            &format!("Rival_LimitSeed value {base}"),
        ]);
        assert_eq!(
            bestmove(&mut replay, &mut replay_search, "position startpos", "go wtime 1000 btime 1000"),
            m
        );
        assert_eq!(replay.limit_game_seed, uci.limit_game_seed);
    }
    assert!(bases.len() >= 7, "a fresh base for each game: {bases:?}");
}

#[test]
fn a_limited_levels_book_moves_follow_the_game_seed() {
    let book_move = |seed: u64| {
        let (mut uci, mut search) = engine(&[
            "OwnBook value true",
            "UCI_LimitStrength value true",
            "UCI_Elo value 2000",
            &format!("Rival_LimitSeed value {seed}"),
        ]);
        let m = bestmove(&mut uci, &mut search, "position startpos", "go wtime 1000 btime 1000");
        assert_eq!(search.nodes, 0, "a book reply");
        m
    };
    for seed in [3u64, 99, 123_456] {
        assert_eq!(book_move(seed), book_move(seed), "seed {seed}");
    }
    let moves: std::collections::HashSet<String> = (1..=24).map(book_move).collect();
    assert!(moves.len() >= 2, "seeds vary the book move: {moves:?}");
}

#[test]
fn rival_limit_params_takes_an_optional_margin() {
    let (mut uci, mut search) = engine(&["Rival_LimitParams value 300,1000,32,5000"]);
    let level = uci.limit_params.unwrap();
    assert_eq!(
        (level.nodes, level.temperature_cp, level.candidates, level.margin_cp),
        (300, 1000, 32, 5000)
    );
    assert_eq!(
        run_command_test(&mut uci, &mut search, "setoption name Rival_LimitParams value 300,220,12"),
        Right(None)
    );
    assert_eq!(uci.limit_params.unwrap().margin_cp, 300);
    let reply = run_command_test(&mut uci, &mut search, "setoption name Rival_LimitParams value 300,220,12,200");
    assert!(matches!(reply, Left(_)));
}
