//! One game between two levels through the command interface, on the host.
//! Prints `moves: ...`, the line `tests/node/smoke.mjs` prints for the same
//! game in the WebAssembly module: CI compares the two, so the module is
//! known to choose the moves the native engine chooses.

use rusty_rival_wasm::command;

const START: &str = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";

fn value(answer: &str, key: &str) -> String {
    assert!(answer.starts_with("ok"), "{}", answer);
    let prefix = format!("{}=", key);
    answer
        .lines()
        .find_map(|l| l.strip_prefix(&prefix))
        .unwrap_or_else(|| panic!("no {} in {}", key, answer))
        .to_string()
}

fn main() {
    command("newgame");
    command("seed 2163001");
    let mut moves: Vec<String> = Vec::new();
    for ply in 0..400 {
        command(if ply % 2 == 0 { "strength 800" } else { "strength 1300" });
        let line = moves.join(" ");
        let state = value(&command(&format!("inspect\n{}\n{}", START, line)), "state");
        if state != "playing" && state != "check" {
            break;
        }
        moves.push(value(&command(&format!("go 1000\n{}\n{}", START, line)), "move"));
    }
    println!("moves: {}", moves.join(" "));
}
