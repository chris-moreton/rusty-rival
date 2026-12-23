// The minimal "app" with the engine (NET-2205 size check): compiled together
// with apple/Sources/RustyRival and linked against the static library. Uses the
// API an app would, so dead-stripping keeps what an app keeps.
import Foundation

let engine = try! RivalEngine()
try! engine.setOpeningBook(.bundled)
try! engine.setStrengthElo(1600)
let reply = try! engine.startSearch(fen: RivalEngine.startFEN, moveTimeMillis: 100).wait()
let position = try! engine.inspectPosition(fen: RivalEngine.startFEN, moves: [reply.move ?? "e2e4"])
print(reply.move ?? "-", position.fen, (try? PlayerRating.update(player: 600, opponent: 600, result: .draw, gamesAlreadyRated: 0)) ?? 0)
