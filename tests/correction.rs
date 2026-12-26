use rusty_rival::correction::{bonus, corrected, correction_cp, gravity, Bound, Correction, Keys, Mode, Sample};
use rusty_rival::evaluate::evaluate_position;
use rusty_rival::fen::get_position;
use rusty_rival::moves::{generate_moves, is_check};
use rusty_rival::search::{make_move_nnue, search, unmake_move_nnue, MATE_START, MAX_WINDOW};
#[cfg(feature = "uci")]
use rusty_rival::types::default_uci_state;
use rusty_rival::types::{default_search_state, BoundType, HashEntry, Position, SearchState};
#[cfg(feature = "uci")]
use rusty_rival::uci::run_command_sync;
use rusty_rival::utils::hydrate_move_from_algebraic_move;
const START: &str = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";
fn sample() -> Sample {
    Sample {
        bound: Bound::Exact,
        depth: 10,
        score: 100,
        raw: 0,
        corrected: 0,
        in_check: false,
        stopped: false,
        excluded: false,
        legal: true,
        capture: false,
        promotion: false,
    }
}
fn state(mode: Mode) -> SearchState {
    let mut s = default_search_state();
    s.use_nnue = false;
    s.show_info = false;
    s.correction.configure(mode, false);
    s.end_time = std::time::Instant::now() + std::time::Duration::from_secs(60);
    s
}
fn play(p: &mut Position, s: &mut SearchState, m: &str) -> (u32, rusty_rival::types::UnmakeInfo) {
    let m = hydrate_move_from_algebraic_move(p, m.into());
    let u = make_move_nnue(p, m, s);
    (m, u)
}
#[test]
fn independent_integer_oracle() {
    for line in include_str!("fixtures/correction-integers.txt")
        .lines()
        .filter(|l| !l.starts_with('#'))
    {
        let f: Vec<_> = line.split_whitespace().collect();
        let n: Vec<i64> = f[1..].iter().map(|s| s.parse().unwrap()).collect();
        match f[0] {
            "v" => assert_eq!(correction_cp(std::array::from_fn(|i| n[i] as i16)) as i64, n[6]),
            "g" => assert_eq!(gravity(n[0] as i16, n[1]) as i64, n[2]),
            "b" => {
                let mut s = sample();
                s.score = n[0] as i32;
                s.corrected = n[1] as i32;
                s.depth = n[2] as u8;
                s.bound = if n[3] == 1 { Bound::Upper } else { Bound::Exact };
                assert_eq!(bonus(s), n[4]);
            }
            _ => panic!(),
        }
    }
}
#[test]
fn range_rounding_and_sign() {
    assert_eq!(correction_cp([1024, 0, 0, 0, 0, 0]), 39);
    assert_eq!(correction_cp([1024; 6]), 177);
    assert_eq!(correction_cp([-1024; 6]), -177);
    for e in -1024..=1024 {
        for b in [-2000, -1024, -371, -1, 0, 1, 371, 1024, 2000] {
            assert!((-1024..=1024).contains(&gravity(e, b)));
        }
    }
    assert_eq!(corrected(MATE_START - 2, 177), MATE_START - 1);
    assert_eq!(corrected(-MATE_START + 2, -177), -MATE_START + 1);
}
#[test]
fn admission_directions_and_sentinels() {
    let s = sample();
    assert!(s.admissible());
    assert!(Sample { score: -100, ..s }.admissible());
    assert!(!Sample {
        bound: Bound::Lower,
        score: -1,
        ..s
    }
    .admissible());
    assert!(!Sample { bound: Bound::Upper, ..s }.admissible());
    assert!(Sample {
        bound: Bound::Upper,
        score: -1,
        ..s
    }
    .admissible());
    for bad in [
        Sample { in_check: true, ..s },
        Sample { stopped: true, ..s },
        Sample { excluded: true, ..s },
        Sample { legal: false, ..s },
        Sample { capture: true, ..s },
        Sample { promotion: true, ..s },
        Sample { score: MATE_START, ..s },
        Sample { raw: i32::MIN, ..s },
        Sample { corrected: i32::MAX, ..s },
    ] {
        assert!(!bad.admissible());
    }
}
#[test]
fn side_banks_private_clone_and_absorb_epoch() {
    let mut p = get_position(START);
    let mut c = Correction::default();
    c.configure(Mode::All, false);
    c.train(&p, sample());
    let learned = c.entries(&p);
    assert!(learned[0] > 0);
    let mut other = c.clone();
    other.train(&p, Sample { score: -100, ..sample() });
    assert_eq!(c.entries(&p), learned);
    p.mover = 1;
    assert_eq!(c.entries(&p), [0; 6]);
    p.mover = 0;
    c.absorb(&mut other);
    assert_ne!(c.entries(&p), learned);
    c.configure(Mode::Pawn, false);
    c.absorb(&mut other);
    assert_eq!(c.entries(&p), [0; 6]);
}
#[test]
fn piece_keys_and_special_move_restore() {
    let positions = [
        START,
        "r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1",
        "4k3/8/8/3pP3/8/8/8/4K3 w - d6 0 1",
        "1r2k3/P7/8/8/8/8/8/4K3 w - - 0 1",
        "4k3/8/8/8/8/8/8/1R1K2R1 w BG - 0 1",
    ];
    for fen in positions {
        let mut p = get_position(fen);
        let original = p;
        let mut s = state(Mode::All);
        s.correction.begin_root(&p);
        let keys = Keys::refresh(&p);
        assert_eq!(keys.pawn, p.pawn_key);
        for m in generate_moves(&p) {
            let u = make_move_nnue(&mut p, m, &mut s);
            assert_eq!(s.correction.keys(&p), Keys::refresh(&p), "{fen} {m}");
            assert_eq!(s.correction.keys(&p).pawn, p.pawn_key);
            unmake_move_nnue(&mut p, m, &u, &mut s);
            assert_eq!(s.correction.keys(&p), keys);
            assert_eq!(p.zobrist_lock, original.zobrist_lock);
            assert_eq!(s.correction.context_indices(), [None, None]);
        }
    }
}
#[test]
fn long_legal_sequences_full_refresh() {
    let mut seed = 221304u64;
    for _ in 0..8 {
        let mut p = get_position(START);
        let mut s = state(Mode::All);
        let mut undo = vec![];
        for _ in 0..100 {
            let mut moves = generate_moves(&p);
            let mut legal = vec![];
            for m in moves.drain(..) {
                let side = p.mover;
                let u = make_move_nnue(&mut p, m, &mut s);
                if !is_check(&p, side) {
                    legal.push(m);
                }
                unmake_move_nnue(&mut p, m, &u, &mut s);
            }
            if legal.is_empty() {
                break;
            }
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let m = legal[seed as usize % legal.len()];
            let u = make_move_nnue(&mut p, m, &mut s);
            assert_eq!(s.correction.keys(&p), Keys::refresh(&p));
            undo.push((m, u));
        }
        while let Some((m, u)) = undo.pop() {
            unmake_move_nnue(&mut p, m, &u, &mut s);
            assert_eq!(s.correction.keys(&p), Keys::refresh(&p));
        }
        assert_eq!(p.zobrist_lock, get_position(START).zobrist_lock);
    }
}
#[test]
fn contexts_null_barriers_and_unmake() {
    let mut p = get_position(START);
    let mut s = state(Mode::All);
    for m in ["e2e4", "e7e5", "g1f3", "b8c6"] {
        play(&mut p, &mut s, m);
    }
    let ctx = s.correction.context_indices();
    assert!(ctx.iter().all(Option::is_some));
    s.correction.train(&p, sample());
    assert!(s.correction.entries(&p)[4..].iter().all(|e| *e > 0));
    s.correction.push_null(&p);
    assert_eq!(s.correction.context_indices(), [None, None]);
    s.correction.unmake();
    assert_eq!(s.correction.context_indices(), ctx);
    s.correction.begin_root(&p);
    assert_eq!(s.correction.context_indices(), [None, None]);
}
#[test]
fn pawn_control_has_no_other_contexts() {
    let mut p = get_position(START);
    let mut s = state(Mode::Pawn);
    for m in ["e2e4", "e7e5", "g1f3", "b8c6"] {
        play(&mut p, &mut s, m);
    }
    s.correction.train(&p, sample());
    let e = s.correction.entries(&p);
    assert!(e[0] > 0);
    assert_eq!(&e[1..], &[0; 5]);
}
#[test]
fn raw_tt_reapplies_current_correction() {
    let mut p = get_position(START);
    let mut s = state(Mode::All);
    let raw = evaluate_position(&p, &mut s);
    s.correction.train(
        &p,
        Sample {
            raw,
            corrected: raw,
            score: raw + 100,
            ..sample()
        },
    );
    let delta = s.correction.value(&p);
    assert!(delta > 0);
    let idx = (p.zobrist_lock as u64 & s.hash_table.mask()) as usize;
    s.hash_table.store(
        idx,
        HashEntry {
            score: 0,
            static_eval: raw,
            height: 0,
            mv: 0,
            version: s.hash_table.version(),
            bound: BoundType::Upper,
            lock: p.zobrist_lock,
        },
    );
    s.iterative_depth = 1;
    search(&mut p, 1, 0, (-MAX_WINDOW, MAX_WINDOW), &mut s, false, 0, Some(false));
    assert_eq!(s.eval_stack[0], corrected(raw, delta));
    assert_eq!(s.hash_table.probe(idx, p.zobrist_lock).unwrap().static_eval, raw);
}
#[test]
fn qsearch_reads_without_learning_and_respects_check() {
    for in_check in [false, true] {
        let mut p = get_position(if in_check { "4k3/8/8/8/8/8/4r3/4K3 w - - 0 1" } else { START });
        let mut s = state(Mode::All);
        s.correction.configure(Mode::All, true);
        s.correction.train(&p, sample());
        let e = s.correction.entries(&p);
        let raw = evaluate_position(&p, &mut s);
        let delta = s.correction.value(&p);
        let r = rusty_rival::quiesce::quiesce(&mut p, 0, 0, (-MAX_WINDOW, MAX_WINDOW), &mut s, Some(in_check));
        assert_eq!(r.1, if in_check { raw } else { corrected(raw, delta) });
        assert_eq!(s.correction.entries(&p), e);
    }
}
// Uses the UCI command layer, which the mobile (no-default-features) build does not have.
#[cfg(feature = "uci")]
#[test]
fn configuration_newgame_and_stale_worker() {
    let p = get_position(START);
    let mut s = state(Mode::All);
    let mut u = default_uci_state();
    s.correction.train(&p, sample());
    let mut old = s.clone();
    run_command_sync(&mut u, &mut s, "setoption name CorrectionQsearch value true");
    assert_eq!(s.correction.entries(&p), [0; 6]);
    old.correction_history[0][0] = 123;
    s.absorb_learned_tables(&mut old);
    assert_eq!(s.correction.entries(&p), [0; 6]);
    assert_eq!(s.correction_history[0][0], 0);
    s.correction.train(&p, sample());
    run_command_sync(&mut u, &mut s, "ucinewgame");
    assert_eq!(s.correction.entries(&p), [0; 6]);
    assert_eq!(s.correction.mode, Mode::All);
    assert!(s.correction.qsearch);
}
#[test]
fn main_learning_persists_and_helpers_are_private() {
    let p = get_position(START);
    let mut s = state(Mode::All);
    let mut worker = s.clone();
    let helper = s.clone();
    worker.correction.train(&p, sample());
    let expected = worker.correction.entries(&p);
    s.absorb_learned_tables(&mut worker);
    assert_eq!(s.correction.entries(&p), expected);
    assert_eq!(helper.correction.entries(&p), [0; 6]);
}

#[test]
fn no_training_for_inadmissible_samples() {
    let p = get_position(START);
    let mut c = Correction::default();
    c.configure(Mode::All, false);
    let s = sample();
    for bad in [
        Sample { in_check: true, ..s },
        Sample { stopped: true, ..s },
        Sample { excluded: true, ..s },
        Sample { legal: false, ..s },
        Sample { capture: true, ..s },
        Sample { promotion: true, ..s },
        Sample { score: MATE_START, ..s },
        Sample { bound: Bound::Upper, ..s },
        Sample {
            bound: Bound::Lower,
            score: -10,
            ..s
        },
    ] {
        c.train(&p, bad);
        assert_eq!(c.entries(&p), [0; 6]);
    }
}
#[test]
fn context_uses_promoted_piece_and_actual_castle_destination() {
    for (fen, m, feature) in [
        ("4k3/P7/8/8/8/8/8/4K3 w - - 0 1", "a7a8q", 5 * 64 + 63),
        ("4k3/8/8/8/8/8/8/1R1K2R1 w BG - 0 1", "d1g1", 4 * 64 + 1),
    ] {
        let mut p = get_position(fen);
        let mut s = state(Mode::All);
        play(&mut p, &mut s, m);
        // Add a synthetic null marker then undo it: no context may survive the barrier.
        s.correction.push_null(&p);
        assert_eq!(s.correction.context_indices(), [None, None]);
        s.correction.unmake();
        // A second legal king move exposes the first move's older-feature index.
        let reply = generate_moves(&p)
            .into_iter()
            .find(|m| {
                let mut q = p;
                let u = make_move_nnue(&mut q, *m, &mut s);
                let ok = !is_check(&q, p.mover);
                unmake_move_nnue(&mut q, *m, &u, &mut s);
                ok
            })
            .unwrap();
        make_move_nnue(&mut p, reply, &mut s);
        assert_eq!(s.correction.context_indices()[0].unwrap() / 768, feature);
    }
}

// The library default, checked without the UCI layer so the mobile build tests it too.
#[test]
fn library_default_is_all_with_qsearch_and_a_learner() {
    let p = get_position(START);
    assert_eq!(Mode::default(), Mode::All);
    let mut s = default_search_state();
    assert_eq!(s.correction.mode, Mode::All);
    assert!(s.correction.qsearch);
    assert_eq!(s.correction.entries(&p), [0; 6]);
    // An enabled mode without an allocated learner would panic here.
    s.correction.train(&p, sample());
    assert!(s.correction.entries(&p)[..4].iter().all(|&x| x > 0));
}
// Uses the UCI command layer, which the mobile (no-default-features) build does not have.
#[cfg(feature = "uci")]
#[test]
fn release_defaults_are_active_all_with_qsearch_and_options_still_work() {
    let p = get_position(START);
    assert_eq!(Mode::default(), Mode::All);
    let mut s = default_search_state();
    assert_eq!(s.correction.mode, Mode::All);
    assert!(s.correction.qsearch);
    assert_eq!(s.correction.entries(&p), [0; 6]);
    // An enabled mode without an allocated learner would panic here.
    s.correction.train(&p, sample());
    assert!(s.correction.entries(&p)[..4].iter().all(|&x| x > 0));
    let mut u = default_uci_state();
    let advertised = run_command_sync(&mut u, &mut s, "uci").right().unwrap().unwrap();
    assert!(advertised.contains("option name CorrectionMode type combo default all var off var pawn var all"));
    assert!(advertised.contains("option name CorrectionQsearch type check default true"));
    for (mode, expected) in [("off", Mode::Off), ("pawn", Mode::Pawn), ("all", Mode::All)] {
        assert!(!run_command_sync(&mut u, &mut s, &format!("setoption name CorrectionMode value {mode}")).is_left());
        assert_eq!(s.correction.mode, expected);
        assert_eq!(s.correction.entries(&p), [0; 6]);
        assert!(s.correction.qsearch);
    }
    assert!(!run_command_sync(&mut u, &mut s, "setoption name CorrectionQsearch value false").is_left());
    assert!(!s.correction.qsearch);
}
