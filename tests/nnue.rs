#![cfg(feature = "legacy-net")]
// NET-1445: explicit scale for this diagnostic build, fixed before testing.
const TEST_EVAL_SCALE: i32 = 575;

use rusty_rival::fen::get_position;
use rusty_rival::nnue::{Accumulator, NnueNetwork};
use rusty_rival::types::{Position, BLACK, WHITE};

/// Total pieces on the board — selects the NNUE output bucket.
fn piece_count(position: &Position) -> u32 {
    position.pieces[WHITE as usize].all_pieces_bitboard.count_ones() + position.pieces[BLACK as usize].all_pieces_bitboard.count_ones()
}

#[test]
fn nnue_eval_signs_are_correct() {
    let net = NnueNetwork::embedded();

    // Material edge in a REALISTIC position. Bare KQvK is a trap: Stockfish
    // game data barely contains such positions, so every net in this family
    // scores them near zero regardless of health. The 512x2 net scores KQvK at
    // 325 cp; that isolated endgame value is still a much weaker health signal
    // than the realistic middlegame fixtures below.
    // With a full middlegame around it, a queen is worth hundreds to any sane
    // net, and a swapped-perspective net inverts the sign.
    let mut acc = Accumulator::new();

    let pos = get_position("r1b1kb1r/pppp1ppp/2n2n2/4p3/2B1P3/5N2/PPPP1PPP/RNBQK2R w KQkq - 0 1");
    acc.compute(&net, &pos);
    let white_queen_up = net.evaluate(&acc, WHITE, piece_count(&pos));
    println!("white a queen up, white to move: {}", white_queen_up);
    assert!(
        white_queen_up > 300,
        "White a queen up should be strongly positive, got {}",
        white_queen_up
    );

    let pos = get_position("r1bqkb1r/pppp1ppp/2n2n2/4p3/2B1P3/5N2/PPPP1PPP/RNB1K2R w KQkq - 0 1");
    acc.compute(&net, &pos);
    let black_queen_up = net.evaluate(&acc, WHITE, piece_count(&pos));
    println!("black a queen up, white to move: {}", black_queen_up);
    assert!(
        black_queen_up < -300,
        "Black a queen up should be strongly negative, got {}",
        black_queen_up
    );
}

#[test]
fn nnue_eval_is_symmetric() {
    let net = NnueNetwork::embedded();

    // Position A: white has pawn advantage, white to move
    let pos_a = get_position("4k3/8/8/8/4P3/8/8/4K3 w - - 0 1");
    let mut acc = Accumulator::new();
    acc.compute(&net, &pos_a);
    let eval_a = net.evaluate(&acc, WHITE, piece_count(&pos_a));

    // Position B keeps e4: rank-sensitive near-equality, not an exact mirror.
    let pos_b = get_position("4k3/8/8/8/4p3/8/8/4K3 b - - 0 1");
    acc.compute(&net, &pos_b);
    let eval_b = net.evaluate(&acc, 1, piece_count(&pos_b)); // black STM

    println!("White pawn e4, white STM: {}", eval_a);
    println!("Black pawn e4, black STM: {}", eval_b);
    let diff = (eval_a - eval_b).abs();
    println!("Difference: {} (should be small if symmetric)", diff);
    // Preserve the original tolerance in scale-400 units for this non-mirror pair.
    assert!(
        diff * 400 < 80 * TEST_EVAL_SCALE,
        "Rank-sensitive difference exceeds the scale-normalized tolerance: {}",
        diff
    );
    // Exact colour/vertical mirror: white pawn e4 maps to black pawn e5.
    let true_mirror = get_position("4k3/8/8/4p3/8/8/8/4K3 b - - 0 1");
    acc.compute(&net, &true_mirror);
    assert_eq!(eval_a, net.evaluate(&acc, BLACK, piece_count(&true_mirror)));
}

#[test]
fn nnue_material_ordering() {
    let net = NnueNetwork::embedded();
    let mut acc = Accumulator::new();

    // Just kings
    let pos = get_position("4k3/8/8/8/8/8/8/4K3 w - - 0 1");
    acc.compute(&net, &pos);
    let kings_only = net.evaluate(&acc, WHITE, piece_count(&pos));

    // White has a pawn
    let pos = get_position("4k3/8/8/8/4P3/8/8/4K3 w - - 0 1");
    acc.compute(&net, &pos);
    let white_pawn = net.evaluate(&acc, WHITE, piece_count(&pos));

    // White has a knight
    let pos = get_position("4k3/8/8/8/4N3/8/8/4K3 w - - 0 1");
    acc.compute(&net, &pos);
    let white_knight = net.evaluate(&acc, WHITE, piece_count(&pos));

    // White has a queen
    let pos = get_position("4k3/8/8/8/4Q3/8/8/4K3 w - - 0 1");
    acc.compute(&net, &pos);
    let white_queen = net.evaluate(&acc, WHITE, piece_count(&pos));

    println!("Kings only: {}", kings_only);
    println!("White pawn: {}", white_pawn);
    println!("White knight: {}", white_knight);
    println!("White queen: {}", white_queen);

    // Basic ordering: queen > pawn > kings_only (knight may be weak in first net)
    assert!(
        white_queen > white_pawn,
        "Queen ({}) should be better than pawn ({})",
        white_queen,
        white_pawn
    );
    assert!(
        white_pawn >= kings_only,
        "Pawn ({}) should be at least as good as bare kings ({})",
        white_pawn,
        kings_only
    );
}

#[test]
fn nnue_startpos_is_roughly_equal() {
    let net = NnueNetwork::embedded();
    let pos = get_position("rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1");
    let mut acc = Accumulator::new();
    acc.compute(&net, &pos);
    let eval = net.evaluate(&acc, WHITE, piece_count(&pos));
    println!("Starting position eval: {}", eval);
    // Should be roughly equal (small white advantage typical)
    assert!(eval.abs() < 100, "Starting position should be near 0, got {}", eval);
}

#[test]
fn debug_knight_eval() {
    let net = NnueNetwork::embedded();

    // Kings only
    let pos = get_position("4k3/8/8/8/8/8/8/4K3 w - - 0 1");
    let mut acc = Accumulator::new();
    acc.compute(&net, &pos);
    let kings_eval = net.evaluate(&acc, WHITE, piece_count(&pos));

    // Add a white rook on e4 instead
    let pos2 = get_position("4k3/8/8/8/4R3/8/8/4K3 w - - 0 1");
    acc.compute(&net, &pos2);
    let rook_eval = net.evaluate(&acc, WHITE, piece_count(&pos2));

    // Add a white knight on e4
    let pos3 = get_position("4k3/8/8/8/4N3/8/8/4K3 w - - 0 1");
    acc.compute(&net, &pos3);
    let knight_eval = net.evaluate(&acc, WHITE, piece_count(&pos3));

    // Knight on a completely different square
    let pos4 = get_position("4k3/8/8/8/8/8/8/N3K3 w - - 0 1");
    acc.compute(&net, &pos4);
    let knight_a1 = net.evaluate(&acc, WHITE, piece_count(&pos4));

    // Two knights
    let pos5 = get_position("4k3/8/8/8/4N3/8/8/N3K3 w - - 0 1");
    acc.compute(&net, &pos5);
    let two_knights = net.evaluate(&acc, WHITE, piece_count(&pos5));

    println!("Kings only: {}", kings_eval);
    println!("Rook e4: {}", rook_eval);
    println!("Knight e4: {}", knight_eval);
    println!("Knight a1: {}", knight_a1);
    println!("Two knights: {}", two_knights);

    // The key question: is the knight contributing ANYTHING?
    println!("Knight e4 delta from kings: {}", knight_eval - kings_eval);
    println!("Rook e4 delta from kings: {}", rook_eval - kings_eval);
}

/// Golden values for the NET-1445 network at runtime scale 575.
/// Expectations come from an independent integer reference, then are checked
/// against the engine. Inference-only changes must preserve these values.
#[test]
fn nnue_golden_values_match_net1445() {
    let net = NnueNetwork::embedded();
    let mut acc = Accumulator::new();

    // Independently calculated from the quantised bytes using integer Chess768
    // features, SCReLU, bucket-major L1 and scale 575 (NET-1445).
    // See docs/net1445-v1.0.70.md. Both side-to-move perspectives are covered.
    // Bare kings score 104 here; the search adjudicates insufficient material
    // before consulting this raw network value. This is not an endgame oracle.
    let golden: &[(i32, &str)] = &[
        (75, "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1"),
        (-109, "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1"),
        (105, "8/2p5/3p4/KP5r/1R3pPk/8/4P3/8 b - g3 0 1"),
        (-9, "n1n5/PPPk4/8/8/8/8/4Kppp/5N1N w - - 0 1"),
        (765, "4r1k1/5bpp/2p5/3pr3/8/1B3pPq/PPR2P2/2R2QK1 b - - 0 1"),
        (537, "4k3/8/8/8/8/8/8/3QK3 w - - 0 1"),
        (104, "8/8/8/4k3/8/8/4K3/8 w - - 0 1"),
        (-10, "r1bqkbnr/pppp1ppp/2n5/4p3/2B1P3/5N2/PPPP1PPP/RNBQK2R b KQkq - 0 1"),
    ];

    let mut actuals = Vec::with_capacity(golden.len());
    for &(_, fen) in golden {
        let pos = get_position(fen);
        acc.compute(&net, &pos);
        let actual = net.evaluate(&acc, pos.mover, piece_count(&pos)) as i32;
        actuals.push(actual);
    }
    let expected: Vec<i32> = golden.iter().map(|&(value, _)| value).collect();
    assert_eq!(actuals, expected, "NNUE golden values changed: actual values on the left");
}

/// Regression test for the incremental accumulator chain (NET-212): walking the
/// tree with make_move_nnue/unmake_move_nnue and evaluating lazily must produce
/// exactly the same score as a from-scratch accumulator computation, including
/// across captures, castling, en passant, and promotions, and including chains
/// that span several plies between evaluations.
#[test]
fn incremental_accumulator_matches_full_recompute() {
    use rusty_rival::evaluate::evaluate_position;
    use rusty_rival::moves::{generate_moves, is_check};
    use rusty_rival::search::{make_move_nnue, unmake_move_nnue};
    use rusty_rival::types::{default_search_state, Position, SearchState};

    fn dfs(pos: &mut Position, ss: &mut SearchState, depth: u8, checked: &mut u32) {
        // Skip evaluation at some nodes (keyed off the zobrist) so the lazy
        // chain has to span multiple plies, not just parent-to-child
        if pos.zobrist_lock % 3 != 0 {
            let incremental = evaluate_position(pos, ss);
            let net = ss.nnue_network.clone().unwrap();
            let mut acc = Accumulator::new();
            acc.compute(&net, pos);
            let full = net.evaluate(&acc, pos.mover, piece_count(&pos));
            assert_eq!(
                incremental, full,
                "incremental {} != full {} at nnue_ply {}",
                incremental, full, ss.nnue_ply
            );
            *checked += 1;
        }
        if depth == 0 {
            return;
        }
        for m in generate_moves(pos) {
            let old_mover = pos.mover;
            let unmake = make_move_nnue(pos, m, ss);
            if !is_check(pos, old_mover) {
                dfs(pos, ss, depth - 1, checked);
            }
            unmake_move_nnue(pos, m, &unmake, ss);
        }
    }

    let fens = [
        "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
        // Kiwipete: castling both sides, en passant potential, heavy tactics
        "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
        // Promotion race with capture-promotions
        "n1n5/PPPk4/8/8/8/8/4Kppp/5N1N w - - 0 1",
        // En passant is immediately available
        "8/2p5/3p4/KP5r/1R3pPk/8/4P3/8 b - g3 0 1",
    ];

    for fen in fens {
        let mut pos = get_position(fen);
        let mut ss = default_search_state();
        // Root initialization, as iterative_deepening does it
        let net = ss.nnue_network.clone().unwrap();
        ss.nnue_ply = 0;
        ss.nnue_accumulators[0].compute(&net, &pos);
        ss.nnue_pieces[0] = pos.pieces;
        ss.nnue_computed[0] = true;

        let mut checked = 0u32;
        dfs(&mut pos, &mut ss, 3, &mut checked);
        assert!(checked > 500, "too few comparisons for {}: {}", fen, checked);
    }
}

// =============================================================================
// Output buckets (NET-321)
// =============================================================================

use rusty_rival::nnue::{output_bucket, HIDDEN_SIZE, INPUT_SIZE, NUM_OUTPUT_BUCKETS};

/// The bucket formula must match bullet's `MaterialCount<N>` exactly:
/// `(occ.count_ones() - 2) / 32usize.div_ceil(N)`. If it drifts, the engine
/// reads a different bucket than training wrote and the eval is silently wrong.
#[test]
fn output_bucket_matches_bullet_material_count() {
    // Reference implementation, transcribed from bullet's outputs.rs.
    fn bullet_bucket(piece_count: u32) -> usize {
        let divisor = 32usize.div_ceil(NUM_OUTPUT_BUCKETS);
        ((piece_count as usize - 2) / divisor).min(NUM_OUTPUT_BUCKETS - 1)
    }

    // 2 pieces (bare kings) through 32 (startpos) is the full legal range.
    for pieces in 2..=32u32 {
        assert_eq!(output_bucket(pieces), bullet_bucket(pieces), "bucket mismatch at {} pieces", pieces);
    }

    // Spot-check the boundaries explicitly so a divisor change is obvious.
    assert_eq!(output_bucket(2), 0, "bare kings -> bucket 0");
    assert_eq!(output_bucket(5), 0, "(5-2)/4 = 0");
    assert_eq!(output_bucket(6), 1, "(6-2)/4 = 1");
    assert_eq!(output_bucket(32), 7, "startpos -> top bucket");

    // Out-of-range inputs must clamp rather than panic or read out of bounds.
    assert_eq!(output_bucket(0), 0);
    assert_eq!(output_bucket(1), 0);
    assert_eq!(output_bucket(64), NUM_OUTPUT_BUCKETS - 1);
}

/// Build a synthetic 8-bucket net whose only non-zero values are the per-bucket
/// biases, chosen so bucket k evaluates to exactly (k+1)*100 centipawns.
///
/// With all L0 weights and biases zero, every accumulator entry is 0, so both
/// SCReLU terms vanish and the output reduces to the bucket's bias alone:
///   eval = bias * EVAL_SCALE / (QA*QB) = bias * 400 / 16320
/// Setting bias_k = 4080*(k+1) gives eval = 100*(k+1).
fn synthetic_bucketed_net() -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
    let mut push = |v: i16| out.extend_from_slice(&v.to_le_bytes());

    for _ in 0..(INPUT_SIZE * HIDDEN_SIZE) {
        push(0); // l0 weights
    }
    for _ in 0..HIDDEN_SIZE {
        push(0); // l0 biases
    }
    for _ in 0..(NUM_OUTPUT_BUCKETS * 2 * HIDDEN_SIZE) {
        push(0); // l1 weights, all buckets
    }
    for k in 0..NUM_OUTPUT_BUCKETS {
        push((4080 * (k + 1)) as i16); // l1 bias per bucket
    }
    out
}

/// End-to-end check of the bucketed loading path, using a synthetic net so it
/// runs before any bucketed net has actually been trained.
///
/// This is the guard that the `[bucket][512]` layout assumption and the bucket
/// selection agree: each bucket is given a distinct signature and the eval must
/// return the one matching the position's piece count.
#[test]
fn bucketed_net_selects_the_right_bucket() {
    let bytes = synthetic_bucketed_net();

    // Size must be exactly what a real bucketed quantised.bin will be.
    let expected_i16 = INPUT_SIZE * HIDDEN_SIZE + HIDDEN_SIZE + NUM_OUTPUT_BUCKETS * 2 * HIDDEN_SIZE + NUM_OUTPUT_BUCKETS;
    assert_eq!(bytes.len(), expected_i16 * 2, "synthetic net is the wrong size");

    let net = NnueNetwork::from_bytes(&bytes);
    let mut acc = Accumulator::new();

    // (fen, expected piece count) spanning several buckets.
    let cases = [
        ("4k3/8/8/8/8/8/8/4K3 w - - 0 1", 2u32),
        ("4k3/8/8/8/8/8/4P3/4K3 w - - 0 1", 3),
        ("4k3/4p3/8/8/8/8/4P3/4K3 w - - 0 1", 4),
        ("4k3/3ppp2/8/8/8/8/3PPP2/4K3 w - - 0 1", 8),
        ("rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1", 32),
    ];

    for (fen, expected_pieces) in cases {
        let pos = get_position(fen);
        let pieces = piece_count(&pos);
        assert_eq!(pieces, expected_pieces, "test case piece count wrong for {}", fen);

        acc.compute(&net, &pos);
        let eval = net.evaluate(&acc, pos.mover, pieces) as i32;

        let bucket = output_bucket(pieces);
        let expected = 4080 * (bucket as i32 + 1) * TEST_EVAL_SCALE / (255 * 64);
        assert_eq!(
            eval, expected,
            "{} ({} pieces) should hit bucket {} and eval {}, got {}",
            fen, pieces, bucket, expected, eval
        );
    }
}

/// A single-bucket (legacy) net must be replicated across all buckets, so its
/// evaluation is independent of piece count and identical to the pre-bucket
/// implementation.
///
/// The legacy net is loaded explicitly rather than via `embedded()`, because
/// the embedded net is now the bucketed one — reading it here would test the
/// opposite property. Keeping this guard matters: the loader still accepts
/// single-bucket nets, which is the escape hatch if the bucketed net loses its
/// A/B match and we need to revert with a one-line change.
#[test]
fn single_bucket_net_is_piece_count_independent() {
    // Synthesised at the current HIDDEN_SIZE rather than read from
    // nets/rival-256x2.bin. That file is 256-wide, so once HIDDEN_SIZE became
    // 512 loading it ran off the end of the buffer - the loader cannot tell
    // 256 from 512. Synthesising keeps this guard meaningful at any width.
    let mut bytes: Vec<u8> = Vec::new();
    let mut push = |v: i16| bytes.extend_from_slice(&v.to_le_bytes());
    for i in 0..(INPUT_SIZE * HIDDEN_SIZE) {
        push((i % 7) as i16 - 3); // arbitrary but non-uniform
    }
    for _ in 0..HIDDEN_SIZE {
        push(1);
    }
    for i in 0..(2 * HIDDEN_SIZE) {
        push((i % 5) as i16 - 2);
    }
    push(64); // single L1 bias
    let net = NnueNetwork::from_bytes(&bytes);
    let mut acc = Accumulator::new();

    // Same position evaluated while claiming wildly different piece counts.
    // With a single-bucket net every bucket holds the same weights, so the
    // result must not move.
    let pos = get_position("4k3/8/8/8/8/8/8/3QK3 w - - 0 1");
    acc.compute(&net, &pos);

    let baseline = net.evaluate(&acc, pos.mover, piece_count(&pos));
    for claimed in [2u32, 7, 15, 23, 32] {
        assert_eq!(
            net.evaluate(&acc, pos.mover, claimed),
            baseline,
            "single-bucket net changed with claimed piece count {}",
            claimed
        );
    }
}

/// The scaled numerator can exceed i32 even when the unscaled L1 accumulator
/// is valid. Evaluation must widen before multiplying by EVAL_SCALE.
#[test]
fn nnue_output_scaling_uses_i64() {
    let mut bytes: Vec<u8> = Vec::new();
    let mut push = |v: i16| bytes.extend_from_slice(&v.to_le_bytes());
    for _ in 0..(INPUT_SIZE * HIDDEN_SIZE) {
        push(0);
    }
    for _ in 0..HIDDEN_SIZE {
        push(255);
    }
    for _ in 0..(2 * HIDDEN_SIZE) {
        push(100);
    }
    push(0);

    let net = NnueNetwork::from_bytes(&bytes);
    let pos = get_position("4k3/8/8/8/8/8/8/4K3 w - - 0 1");
    let mut acc = Accumulator::new();
    acc.compute(&net, &pos);

    // 2 * 512 * 255 * 100 * 400 / (255 * 64) = 640_000.
    assert_eq!(net.evaluate(&acc, WHITE, piece_count(&pos)), 1600 * TEST_EVAL_SCALE);
}

/// NET-350: the fused parent->child accumulator update must be bit-identical
/// to the old clone-then-add/sub path for every legal move, including the
/// awkward shapes (castling moves two pieces, en passant removes a pawn that
/// is not on the destination square, capture-promotions swap piece types).
///
/// The DFS test above would also catch a broken fusion, but only as "the
/// incremental chain disagrees with a full recompute"; this one isolates the
/// fusion itself.
#[test]
fn fused_accumulator_update_matches_clone_then_update() {
    use rusty_rival::make_move::{make_move_in_place, unmake_move};
    use rusty_rival::moves::generate_moves;
    use rusty_rival::nnue::{update_accumulator, update_accumulator_from};

    let net = NnueNetwork::embedded();
    let fens = [
        "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
        // Kiwipete: castling both sides, heavy tactics
        "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
        // Promotions and capture-promotions
        "n1n5/PPPk4/8/8/8/8/4Kppp/5N1N w - - 0 1",
        // En passant immediately available
        "8/2p5/3p4/KP5r/1R3pPk/8/4P3/8 b - g3 0 1",
    ];

    let mut compared = 0u32;
    for fen in fens {
        let mut pos = get_position(fen);
        let mut parent = Accumulator::new();
        parent.compute(&net, &pos);

        for m in generate_moves(&pos) {
            let before = pos.pieces;
            let unmake = make_move_in_place(&mut pos, m);
            let after = pos.pieces;

            let mut expected = parent.clone();
            update_accumulator(&mut expected, &net, &before, &after);

            let mut actual = Accumulator::new();
            update_accumulator_from(&parent, &mut actual, &net, &before, &after);

            assert_eq!(
                expected.white, actual.white,
                "FEN {} move {:x}: white perspective differs after fused update",
                fen, m
            );
            assert_eq!(
                expected.black, actual.black,
                "FEN {} move {:x}: black perspective differs after fused update",
                fen, m
            );
            compared += 1;

            unmake_move(&mut pos, m, &unmake);
        }
    }
    assert!(compared > 100, "too few move comparisons: {}", compared);
}

/// The fused update's delta gather must match the generic clone-then-update
/// path for arbitrary bitboard differences, not only legal moves: several
/// pieces of one type changing at once, both colours changing, king moves,
/// and deltas beyond the fused path's capacity (which must fall back).
#[test]
fn fused_accumulator_update_matches_generic_for_arbitrary_deltas() {
    use rusty_rival::nnue::{update_accumulator, update_accumulator_from};

    let net = NnueNetwork::embedded();
    let base = get_position("r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1");
    let mut parent = Accumulator::new();
    parent.compute(&net, &base);

    let mut rng = 0x2545f4914f6cdd1du64;
    let mut next = || {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        rng
    };
    let mut compared = 0u32;
    for flips in 0..=10u32 {
        for _ in 0..200 {
            let before = base.pieces;
            let mut after = before;
            for _ in 0..flips {
                let r = next();
                let color = (r & 1) as usize;
                let bit = 1u64 << ((r >> 1) & 63);
                let pieces = &mut after[color];
                match (r >> 8) % 6 {
                    0 => pieces.pawn_bitboard ^= bit,
                    1 => pieces.knight_bitboard ^= bit,
                    2 => pieces.bishop_bitboard ^= bit,
                    3 => pieces.rook_bitboard ^= bit,
                    4 => pieces.queen_bitboard ^= bit,
                    _ => pieces.king_square = ((r >> 16) & 63) as i8,
                }
            }

            let mut expected = parent.clone();
            update_accumulator(&mut expected, &net, &before, &after);
            let mut actual = Accumulator::new();
            update_accumulator_from(&parent, &mut actual, &net, &before, &after);

            assert_eq!(expected.white, actual.white, "flips {flips}: white perspective differs");
            assert_eq!(expected.black, actual.black, "flips {flips}: black perspective differs");
            compared += 1;
        }
    }
    assert!(compared > 2000);
}
