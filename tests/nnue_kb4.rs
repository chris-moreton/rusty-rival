#![cfg(not(feature = "legacy-net"))]
//! Experimental king-bucket net (NET-2174): the lazy incremental accumulator
//! chain must equal a from-scratch computation at every node, including when a
//! king crosses a bucket or mirror boundary, castles, or is driven across the
//! d/e files.
use rusty_rival::evaluate::evaluate_position;
use rusty_rival::fen::get_position;
use rusty_rival::moves::{generate_moves, is_check};
use rusty_rival::nnue::{king_ctx, Accumulator};
use rusty_rival::search::{make_move_nnue, unmake_move_nnue};
use rusty_rival::types::{default_search_state, Position, SearchState};

#[derive(Default)]
struct Stats {
    checked: u64,
    ctx_changes: u64,
    castles_seen: u64,
}

fn piece_count(position: &Position) -> u32 {
    position.pieces.iter().map(|p| p.all_pieces_bitboard.count_ones()).sum()
}

fn dfs(pos: &mut Position, ss: &mut SearchState, depth: u8, stats: &mut Stats) {
    // Skip evaluation at some nodes so the lazy chain spans several plies.
    if pos.zobrist_lock % 3 != 0 || depth == 0 {
        let incremental = evaluate_position(pos, ss);
        let net = ss.nnue_network.clone().unwrap();
        let mut acc = Accumulator::new();
        acc.compute(&net, pos);
        let full = net.evaluate(&acc, pos.mover, piece_count(pos));
        assert_eq!(
            incremental, full,
            "incremental {} != full {} at nnue_ply {}",
            incremental, full, ss.nnue_ply
        );
        stats.checked += 1;
    }
    if depth == 0 {
        return;
    }
    for m in generate_moves(pos) {
        let old_mover = pos.mover as usize;
        let king_before = pos.pieces[old_mover].king_square;
        let rooks_before = pos.pieces[old_mover].rook_bitboard;
        let unmake = make_move_nnue(pos, m, ss);
        if !is_check(pos, old_mover as i8) {
            let king_after = pos.pieces[old_mover].king_square;
            if king_ctx(old_mover, king_before) != king_ctx(old_mover, king_after) {
                stats.ctx_changes += 1;
            }
            if king_before != king_after && rooks_before != pos.pieces[old_mover].rook_bitboard {
                stats.castles_seen += 1;
            }
            dfs(pos, ss, depth - 1, stats);
        }
        unmake_move_nnue(pos, m, &unmake, ss);
    }
}

#[test]
fn kb4_incremental_matches_full_recompute() {
    let cases: [(&str, u8); 9] = [
        ("rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1", 3),
        // Kiwipete: castling both sides for both colours
        ("r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1", 3),
        ("r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R b KQkq - 0 1", 3),
        // Promotion race with capture-promotions
        ("n1n5/PPPk4/8/8/8/8/4Kppp/5N1N w - - 0 1", 3),
        // En passant is immediately available
        ("8/2p5/3p4/KP5r/1R3pPk/8/4P3/8 b - g3 0 1", 4),
        // Kings on the d/e files in the open: mirror crossings both ways
        ("8/8/3k4/8/8/4K3/8/8 w - - 0 1", 5),
        ("4k3/pppppppp/8/8/8/8/PPPPPPPP/3K4 w - - 0 1", 4),
        // Kings walking up the board through every rank bucket
        ("8/8/8/2k5/5K2/8/3PP3/8 b - - 0 1", 5),
        // King captures while crossing a boundary
        ("8/8/8/3pk3/3PK3/8/8/8 w - - 0 1", 5),
    ];
    let mut stats = Stats::default();
    for (fen, depth) in cases {
        let mut pos = get_position(fen);
        let mut ss = default_search_state();
        dfs(&mut pos, &mut ss, depth, &mut stats);
    }
    println!(
        "checked {} ctx_changes {} castles {}",
        stats.checked, stats.ctx_changes, stats.castles_seen
    );
    assert!(stats.checked > 100_000);
    assert!(stats.ctx_changes > 1_000);
    assert!(stats.castles_seen > 50);
}

/// `build.rs` refuses to build on a different net file; this checks that the
/// file name and hash it enforces are the ones the engine source states.
#[test]
fn embedded_net_is_the_pinned_file() {
    let root = env!("CARGO_MANIFEST_DIR");
    let build = std::fs::read_to_string(format!("{root}/build.rs")).unwrap();
    let source = std::fs::read_to_string(format!("{root}/src/nnue_kb4.rs")).unwrap();
    let hash = rusty_rival::nnue::EMBEDDED_NET_SHA256;
    assert_eq!(hash.len(), 64);
    assert!(build.contains(&format!("const NET_SHA256: &str = \"{hash}\";")));
    let name = build
        .lines()
        .find_map(|line| line.strip_prefix("const NET_FILE: &str = \""))
        .and_then(|rest| rest.strip_suffix("\";"))
        .expect("NET_FILE in build.rs");
    assert!(source.contains(&format!("include_bytes!(\"../{name}\")")));
    assert_eq!(rusty_rival::nnue::OUTPUT_SCALE, 256);
}
