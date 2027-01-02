//! Parity dump for the king-bucket net (NET-2174, NET-2213).
//! Usage: cargo run --release --example kb4_parity -- NET.bin < fens.txt
//!        ... -- --embedded < fens.txt   (the net built into the engine)
//!        ... -- --scale                 (prints the output scale QB of this build)
//! Prints one line per FEN: cp, then the sorted features of each perspective.
#[cfg(feature = "legacy-net")]
fn main() {
    eprintln!("kb4_parity needs the king-bucket net: build without the legacy-net feature");
    std::process::exit(2);
}

#[cfg(not(feature = "legacy-net"))]
fn main() {
    use rusty_rival::{
        fen::get_position,
        nnue::{debug_features, Accumulator, NnueNetwork},
    };
    use std::io::{self, BufRead};

    let path = std::env::args().nth(1).expect("usage: kb4_parity NET.bin < fens");
    if path == "--scale" {
        println!("{}", rusty_rival::nnue::OUTPUT_SCALE);
        return;
    }
    let net = if path == "--embedded" {
        NnueNetwork::embedded()
    } else {
        NnueNetwork::from_bytes(&std::fs::read(path).expect("read net"))
    };
    for line in io::stdin().lock().lines() {
        let fen = line.unwrap();
        if fen.trim().is_empty() {
            continue;
        }
        let p = get_position(&fen);
        let mut acc = Accumulator::new();
        acc.compute(&net, &p);
        let count: u32 = p.pieces.iter().map(|x| x.all_pieces_bitboard.count_ones()).sum();
        let f = |v: Vec<usize>| v.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",");
        println!(
            "{} {} {}",
            net.evaluate(&acc, p.mover, count),
            f(debug_features(&p.pieces, 0)),
            f(debug_features(&p.pieces, 1))
        );
    }
}
