// The built module in Node, through the page's loader: one whole game between
// two levels, checked move by move, and the rating arithmetic.
//
//   node wasm/tests/node/smoke.mjs <path to rusty_rival_wasm.wasm>
import assert from "node:assert/strict";
import fs from "node:fs";
import { EngineError, loadRustyRival, START_FEN } from "../../js/rusty-rival.mjs";

const path = process.argv[2];
if (!path) throw new Error("usage: smoke.mjs <rusty_rival_wasm.wasm>");
const engine = await loadRustyRival(fs.readFileSync(path));

const { version } = engine.command("version");
assert.match(version, /^\d+\.\d+\.\d+$/);

assert.throws(() => engine.command("inspect", "not a fen", []), (e) => e instanceof EngineError && e.kind === "fen");
assert.throws(() => engine.command("fly"), (e) => e instanceof EngineError && e.kind === "argument");

function play(seed) {
  engine.command("newgame");
  engine.command(`seed ${seed}`);
  const moves = [];
  const sans = [];
  let state = "playing";
  let slowest = 0;
  for (let ply = 0; ply < 400; ply++) {
    engine.command(ply % 2 === 0 ? "strength 800" : "strength 1300");
    const before = engine.command("inspect", START_FEN, moves);
    state = before.state;
    if (["checkmate", "stalemate", "threefold", "fifty", "insufficient"].includes(state)) break;
    const started = performance.now();
    const found = engine.command("go 1000", START_FEN, moves);
    slowest = Math.max(slowest, performance.now() - started);
    assert.equal(found.status, "move");
    assert.ok(before.legal.split(" ").includes(found.move), `legal move ${found.move}`);
    assert.ok(Number(found.nodes) <= 8000, "a level is its node budget");
    moves.push(found.move);
    sans.push(engine.command("san", START_FEN, moves).san);
  }
  return { moves, sans, state, slowest };
}

const first = play(2163001);
assert.ok(first.moves.length >= 10);
assert.notEqual(first.state, "playing", "the game ended");
assert.deepEqual(play(2163001).moves, first.moves, "the same seed plays the same game");

// Full strength: a timed search, here a short one.
engine.command("newgame");
engine.command("strength full");
engine.command("book off");
const full = engine.command("go 200", START_FEN, ["e2e4", "e7e5"]);
assert.equal(full.status, "move");
assert.ok(Number(full.depth) >= 1);
engine.command("book on");
assert.equal(engine.command("go 200", START_FEN, []).book, "true");

assert.equal(engine.command("rating 600 600 win 0").rating, "632");
assert.equal(engine.command("opponent 150 0").elo, "400");

console.log(
  `ok: engine ${version}; ${first.moves.length} plies, ended ${first.state}; slowest level move ${first.slowest.toFixed(1)} ms; ` +
    `full strength 200 ms reached depth ${full.depth} (${full.nodes} nodes)`,
);
console.log(first.sans.join(" "));
// Compared in CI with `cargo run --example level_game` on the host.
console.log(`moves: ${first.moves.join(" ")}`);
