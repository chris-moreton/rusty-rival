//! NET-2200: strength levels. Built without default features too (the mobile
//! library's configuration).

use std::collections::HashSet;
use std::time::{Duration, Instant};

use rusty_rival::fen::get_position;
use rusty_rival::make_move::make_move;
use rusty_rival::moves::{generate_moves, is_check};
use rusty_rival::strength::{choose_move, game_seed, splitmix64, Level, StrengthError, MAX_ELO, MIN_ELO, MIN_NODES};
use rusty_rival::types::{default_search_state, Move, Position, SearchState};
use rusty_rival::utils::hydrate_move_from_algebraic_move;

const START: &str = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";
const SICILIAN: &str = "r1bqkb1r/pp2pppp/2np1n2/8/3NP3/2N5/PPP2PPP/R1BQKB1R w KQkq - 2 6";
const KIWIPETE: &str = "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1";
const ENDGAME: &str = "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1";

/// The phase A rungs (docs/strength/rungs.csv).
const RUNGS: [(u64, u32, u8); 18] = [
    (300, 300, 16),
    (300, 220, 12),
    (400, 160, 10),
    (500, 120, 8),
    (700, 90, 7),
    (1000, 65, 6),
    (1500, 45, 5),
    (2000, 30, 4),
    (3000, 18, 3),
    (4000, 10, 2),
    (1000, 0, 1),
    (2000, 0, 1),
    (4000, 0, 1),
    (8000, 0, 1),
    (16000, 0, 1),
    (32000, 0, 1),
    (64000, 0, 1),
    (128000, 0, 1),
];

fn state() -> SearchState {
    let mut s = default_search_state();
    s.show_info = false;
    s.end_time = Instant::now() + Duration::from_secs(3600);
    s
}

fn legal(position: &Position) -> Vec<Move> {
    generate_moves(position)
        .into_iter()
        .filter(|&m| {
            let mut after = *position;
            make_move(position, m, &mut after);
            !is_check(&after, position.mover)
        })
        .collect()
}

fn play(fen: &str, level: &Level, seed: u64) -> rusty_rival::strength::StrengthResult {
    let mut s = state();
    choose_move(&mut get_position(fen), &mut s, level, seed)
}

fn mv(fen: &str, uci: &str) -> Move {
    hydrate_move_from_algebraic_move(&get_position(fen), uci.to_string())
}

#[test]
fn elo_range_and_raw_controls_are_validated() {
    assert!(Level::from_elo(MIN_ELO, 0).is_ok());
    assert!(Level::from_elo(MAX_ELO, 0).is_ok());
    assert_eq!(Level::from_elo(399, 0), Err(StrengthError::EloOutOfRange(399)));
    assert_eq!(Level::from_elo(2801, 0), Err(StrengthError::EloOutOfRange(2801)));
    assert_eq!(Level::raw(299, 100, 5), Err(StrengthError::InvalidControls));
    assert_eq!(Level::raw(300, 1001, 5), Err(StrengthError::InvalidControls));
    assert_eq!(Level::raw(300, 100, 0), Err(StrengthError::InvalidControls));
    for (n, t, k) in RUNGS {
        assert!(Level::raw(n, t, k).is_ok());
    }
}

#[test]
fn no_level_searches_fewer_than_the_floor() {
    for elo in MIN_ELO..=MAX_ELO {
        for seed in [0u64, 1, 7, u64::MAX] {
            let level = Level::from_elo(elo, seed).unwrap();
            assert!(level.nodes >= MIN_NODES, "{elo}: {level:?}");
        }
    }
}

#[test]
fn the_seam_mixes_its_endpoints_per_game_in_proportion() {
    // Between the last noisy knot (1955) and the first pure one (2098) the
    // level is one of the two endpoints for the whole game, the pure one in
    // proportion to the distance travelled across the seam (64 seed slots).
    let pure_share = |elo: i32| {
        (0..6400u64)
            .filter(|&s| Level::from_elo(elo, splitmix64(s)).unwrap().is_pure())
            .count() as f64
            / 6400.0
    };
    assert!(pure_share(1956) < 0.1);
    let mid = pure_share(2026);
    assert!((0.35..0.65).contains(&mid), "{mid}");
    assert!(pure_share(2097) > 0.9);
    assert!(Level::from_elo(2098, 123).unwrap().is_pure());
    assert!(!Level::from_elo(1955, 123).unwrap().is_pure());
}

#[test]
fn the_same_seed_gives_the_same_move_and_seeds_vary_noisy_play() {
    for (n, t, k) in RUNGS {
        let level = Level::raw(n, t, k).unwrap();
        for fen in [START, SICILIAN, KIWIPETE] {
            for seed in [1u64, 42, 0xDEAD_BEEF] {
                let a = play(fen, &level, seed);
                let b = play(fen, &level, seed);
                assert_eq!(a, b, "{fen} {level:?} {seed}");
            }
        }
    }
    let noisy = Level::raw(300, 220, 12).unwrap();
    let moves: HashSet<Move> = (0..32u64).map(|s| play(SICILIAN, &noisy, splitmix64(s)).mv).collect();
    assert!(moves.len() >= 4, "only {} distinct moves over 32 seeds", moves.len());
    let pure = Level::raw(4000, 0, 1).unwrap();
    let moves: HashSet<Move> = (0..8u64).map(|s| play(SICILIAN, &pure, splitmix64(s)).mv).collect();
    assert_eq!(moves.len(), 1, "a pure level ignores the seed");
}

#[test]
fn every_choice_is_a_legal_move() {
    let fens = [
        START,
        SICILIAN,
        KIWIPETE,
        ENDGAME,
        "7k/8/5K2/8/8/8/3Q4/8 w - - 0 1",
        "r3k2r/Pppp1ppp/1b3nbN/nP6/BBP1P3/q4N2/Pp1P2PP/R2Q1RK1 w kq - 0 1",
        "4k3/8/8/8/8/8/8/4K2R w K - 0 1",
        "8/8/8/8/8/8/1k6/R6K b - - 0 1",
    ];
    for fen in fens {
        let position = get_position(fen);
        let legal = legal(&position);
        for (n, t, k) in RUNGS {
            for seed in 0..6u64 {
                let r = play(fen, &Level::raw(n, t, k).unwrap(), splitmix64(seed));
                assert!(legal.contains(&r.mv), "{fen} {n},{t},{k} seed {seed}: {}", r.mv);
            }
        }
    }
}

#[test]
fn mate_in_one_and_a_hanging_queen_are_taken_at_every_rung() {
    let mate = "6k1/5ppp/8/8/8/8/5PPP/3R2K1 w - - 0 1";
    let queen = "4k3/8/8/3q4/8/8/8/3RK3 w - - 0 1";
    for (n, t, k) in RUNGS {
        let level = Level::raw(n, t, k).unwrap();
        for seed in 0..8u64 {
            assert_eq!(play(mate, &level, splitmix64(seed)).mv, mv(mate, "d1d8"), "mate, {n},{t},{k}");
            assert_eq!(play(queen, &level, splitmix64(seed)).mv, mv(queen, "d1d5"), "queen, {n},{t},{k}");
        }
    }
}

#[test]
fn no_legal_move_and_a_single_legal_move() {
    let mated = "7k/6Q1/5K2/8/8/8/8/8 b - - 0 1";
    let r = play(mated, &Level::raw(1000, 0, 1).unwrap(), 1);
    assert_eq!((r.mv, r.nodes), (0, 0));
    let forced = "7k/8/5K2/8/8/8/8/6Q1 b - - 0 1"; // Kh7 is the only move
    let r = play(forced, &Level::raw(4000, 30, 4).unwrap(), 1);
    assert_eq!(r.mv, mv(forced, "h8h7"));
}

#[test]
fn when_no_depth_completes_the_root_scan_decides() {
    // Stopped before the search starts: the scan alone decides. It must take
    // the free queen, which is not the first move generated.
    let fen = "4k3/8/8/3q4/8/8/P7/3RK3 w - - 0 1";
    let position = get_position(fen);
    assert_ne!(
        legal(&position)[0],
        mv(fen, "d1d5"),
        "the fixture needs the capture not to be first"
    );
    for level in [Level::raw(1000, 0, 1).unwrap(), Level::raw(300, 220, 12).unwrap()] {
        let mut s = state();
        rusty_rival::types::set_stop(&s.stop, true);
        let r = choose_move(&mut get_position(fen), &mut s, &level, 5);
        assert!(r.scan_only && r.depth == 0, "{r:?}");
        assert_eq!(r.mv, mv(fen, "d1d5"), "{level:?}");
    }
}

#[test]
fn pure_levels_search_exactly_their_budget() {
    for nodes in [1000u64, 4000, 16000] {
        for fen in [START, SICILIAN, KIWIPETE] {
            let r = play(fen, &Level::raw(nodes, 0, 1).unwrap(), 1);
            assert!(!r.scan_only && r.depth >= 1, "{fen} {nodes}: {r:?}");
            // The root scan charges one node per legal move inside the budget.
            assert_eq!(r.nodes, nodes, "{fen}");
        }
    }
}

#[test]
fn search_moves_restrict_a_level_to_the_listed_legal_moves() {
    let position = get_position(START);
    let only = vec![mv(START, "a2a3"), mv(START, "h2h3")];
    for (n, t, k) in [(1000, 0, 1), (300, 220, 12), (2000, 30, 4)] {
        let mut s = state();
        s.search_moves = Some(only.clone());
        let r = choose_move(&mut position.clone(), &mut s, &Level::raw(n, t, k).unwrap(), 9);
        assert!(only.contains(&r.mv), "{n},{t},{k}: {}", r.mv);
        assert_eq!(s.search_moves, Some(only.clone()), "the caller's list is restored");
    }
}

#[test]
fn the_game_seed_comes_from_the_base_seed_and_the_first_position() {
    let a = game_seed(7, &get_position(START));
    assert_eq!(a, game_seed(7, &get_position(START)));
    assert_ne!(a, game_seed(8, &get_position(START)));
    assert_ne!(a, game_seed(7, &get_position(SICILIAN)));
}

#[test]
fn choose_move_searches_even_with_time_management_on_and_restores_the_flag() {
    // With time management on, the search would return a single root move
    // unsearched; a noisy level must still rank by completed depths.
    let level = Level::raw(2000, 30, 4).unwrap();
    let mut s = state();
    s.time_management_active = true;
    let r = choose_move(&mut get_position(SICILIAN), &mut s, &level, 7);
    assert!(!r.scan_only && r.depth >= 1, "{r:?}");
    assert!(s.time_management_active, "the caller's flag is restored");
    assert_eq!(r, play(SICILIAN, &level, 7), "same choice as with the flag off");
}

#[test]
fn the_public_table_resolves_to_measured_rungs() {
    // docs/strength/table.txt: every knot's label is exactly its rung.
    for (elo, rung) in [
        (417, (300, 300, 20, 500)),
        (631, (300, 300, 16, 300)),
        (725, (300, 220, 12, 300)),
        (872, (400, 160, 10, 300)),
        (999, (500, 120, 8, 300)),
        (1146, (700, 90, 7, 300)),
        (1300, (1000, 65, 6, 300)),
        (1423, (1273, 53, 5, 300)),
        (1482, (1500, 45, 5, 300)),
        (1584, (1798, 36, 4, 300)),
        (1663, (2000, 30, 4, 300)),
        (1861, (3000, 18, 3, 300)),
        (1955, (4000, 10, 2, 300)),
        (2098, (1000, 0, 1, 300)),
        (2337, (2000, 0, 1, 300)),
        (2574, (4000, 0, 1, 300)),
    ] {
        for seed in [0u64, 1, 99] {
            let l = Level::from_elo(elo, seed).unwrap();
            assert_eq!((l.nodes, l.temperature_cp, l.candidates, l.margin_cp), rung, "{elo}");
        }
    }
}

#[test]
fn the_ends_interpolate_toward_b1_and_rung_14() {
    // 400 lies between b1 (280) and a1 (417); 2800 between rung 13 (2574) and rung 14 (2808).
    let bottom = Level::from_elo(400, 0).unwrap();
    assert_eq!(
        (bottom.nodes, bottom.temperature_cp, bottom.candidates, bottom.margin_cp),
        (300, 309, 20, 519)
    );
    let top = Level::from_elo(2800, 0).unwrap();
    assert!(top.is_pure() && top.nodes == 7813, "{top:?}");
}

#[test]
fn the_margin_is_validated_and_defaults_to_300() {
    assert_eq!(Level::raw(300, 220, 12).unwrap().margin_cp, 300);
    assert!(Level::raw_with_margin(300, 1000, 32, 5000).is_ok());
    assert_eq!(Level::raw_with_margin(300, 100, 5, 299), Err(StrengthError::InvalidControls));
    assert_eq!(Level::raw_with_margin(300, 100, 5, 10_001), Err(StrengthError::InvalidControls));
    for elo in 631..=MAX_ELO {
        assert_eq!(
            Level::from_elo(elo, 0).unwrap().margin_cp,
            300,
            "{elo}: from rung 1 up the margin is the default"
        );
    }
    let margins: Vec<u32> = (MIN_ELO..631).map(|elo| Level::from_elo(elo, 0).unwrap().margin_cp).collect();
    assert!(
        margins.windows(2).all(|w| w[0] >= w[1]),
        "below rung 1 the margin narrows as the level rises"
    );
    assert!(margins[0] > 500);
}

#[test]
fn a_wide_margin_lets_a_weak_level_leave_a_piece_hanging() {
    // White can take a free queen. Within a 300 cp margin no other move
    // qualifies, so every phase A rung takes it (tested above); the weakest
    // phase A2 rung (margin 5,000) sometimes plays something else.
    let queen = "4k3/8/8/3q4/8/8/P7/3RK3 w - - 0 1";
    let take = mv(queen, "d1d5");
    let a1 = Level::raw_with_margin(300, 300, 20, 500).unwrap();
    let a5 = Level::raw_with_margin(300, 1000, 32, 5000).unwrap();
    let a1_takes = (0..64u64).filter(|&s| play(queen, &a1, splitmix64(s)).mv == take).count();
    let a5_takes = (0..64u64).filter(|&s| play(queen, &a5, splitmix64(s)).mv == take).count();
    assert_eq!(a1_takes, 64, "a 500 cp margin still never gives away the queen");
    assert!(
        a5_takes < 48,
        "the widest rung misses the free queen sometimes: took it {a5_takes}/64"
    );
    assert!(a5_takes > 0);
}
