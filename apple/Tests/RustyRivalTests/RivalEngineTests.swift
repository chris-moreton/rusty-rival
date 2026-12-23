// The Swift API on the iOS simulator and macOS (NET-2205): the shared test
// plan, the same cases as the Android instrumented tests
// (android/rival/src/androidTest) and the C ABI test (ffi/tests/c). Cases that
// need the Java engine's own node budgets are replaced by "a level's search
// does not depend on the move time" (NET-2200).

import Foundation
import XCTest
@testable import RustyRival

final class RivalEngineTests: XCTestCase {
    let start = RivalEngine.startFEN
    var engine: RivalEngine!

    override func setUpWithError() throws {
        engine = try RivalEngine()
    }

    private func play(_ moves: [String], fen: String? = nil, chess960: Bool = false) throws -> SearchResult {
        try engine.startSearch(fen: fen ?? start, moves: moves, chess960: chess960, moveTimeMillis: 100).wait()
    }

    // MARK: RivalEngineTest

    func testATimedFullStrengthSearchGoesDeep() throws {
        let timed = try engine.startSearch(fen: start, moveTimeMillis: 800).wait()
        XCTAssertEqual(timed.status, .move)
        XCTAssertTrue(timed.depth > 1 && timed.nodes > 256, "depth \(timed.depth) nodes \(timed.nodes)")
        XCTAssertTrue(timed.score?.hasPrefix("cp ") ?? false)
        XCTAssertTrue(try engine.inspectPosition(fen: start).legalMoves.contains(timed.move!))
    }

    func testALevelUsesItsNodeBudgetWhateverTheMoveTime() throws {
        try engine.setStrengthElo(1200)
        let short = try engine.startSearch(fen: start, moveTimeMillis: 25).wait()
        let long = try engine.startSearch(fen: start, moveTimeMillis: 1000).wait()
        XCTAssertEqual(short.status, .move)
        XCTAssertEqual(short.nodes, long.nodes)
        XCTAssertEqual(short.move, long.move)
        try engine.clearStrengthLimit()
        let timed = try engine.startSearch(fen: start, moveTimeMillis: 800).wait()
        XCTAssertTrue(timed.depth > 1 && timed.nodes > 10 * short.nodes, "depth \(timed.depth) nodes \(timed.nodes)")
    }

    func testTheShortestMoveTimesStillSearch() throws {
        _ = try engine.startSearch(fen: start, moves: ["a2a3"], moveTimeMillis: 250).wait()
        for millis in [25, 50, 60] {
            let r = try engine.startSearch(fen: start, moves: ["a2a3"], moveTimeMillis: millis).wait()
            XCTAssertEqual(r.status, .move)
            XCTAssertTrue(r.depth > 1 && r.nodes > 100, "\(millis) ms: depth \(r.depth) nodes \(r.nodes)")
        }
    }

    func testStopIsBoundToOneRequestAndDoesNotLeakIntoTheNext() throws {
        for _ in 0..<8 {
            let old = try engine.startSearch(fen: start, moveTimeMillis: 30_000)
            XCTAssertThrowsError(try engine.startSearch(fen: start, moveTimeMillis: 250)) { XCTAssertBusy($0) }
            XCTAssertThrowsError(try engine.newGame()) { XCTAssertBusy($0) }
            old.stop()
            let stopped = try old.wait()
            XCTAssertEqual(stopped.status, .stopped)
            XCTAssertNil(stopped.move)
            XCTAssertTrue(old.isDone)
            let next = try engine.startSearch(fen: start, moves: ["e2e4"], moveTimeMillis: 60)
            old.stop()
            let result = try next.wait()
            XCTAssertEqual(result.status, .move)
            XCTAssertTrue(try engine.inspectPosition(fen: start, moves: ["e2e4"]).legalMoves.contains(result.move!))
        }
    }

    func testAcceptsHistoryForRepetitionAndRejectsAnIllegalPly() throws {
        let cycle = ["g1f3", "g8f6", "f3g1", "f6g8"]
        let state = try engine.inspectPosition(fen: start, moves: cycle + cycle)
        XCTAssertEqual(state.state, .threefold)
        XCTAssertTrue(state.fen.hasSuffix(" 8 5"), state.fen)
        XCTAssertEqual(try engine.inspectPosition(fen: state.fen).state, .playing)
        XCTAssertThrowsError(try engine.startSearch(fen: start, moves: cycle + ["a1a8"], moveTimeMillis: 100)) {
            XCTAssertEqual($0 as? RivalError, .illegalMove("Illegal move at ply 5: a1a8"))
        }
        XCTAssertThrowsError(try engine.inspectPosition(fen: "bad fen")) {
            guard case .invalidFEN = $0 as? RivalError else { return XCTFail("\($0)") }
        }
        XCTAssertThrowsError(try engine.setStrengthElo(2801))
        XCTAssertThrowsError(try engine.setStrengthElo(399))
        XCTAssertThrowsError(try engine.startSearch(fen: start, moveTimeMillis: 24))
        XCTAssertEqual(try engine.inspectPosition(fen: start).legalMoves.count, 20)
    }

    func testTerminalPositionsAndClaimableDraws() throws {
        for (fen, state) in [("7k/6Q1/5K2/8/8/8/8/8 b - - 0 1", GameState.checkmate), ("7k/5Q2/6K1/8/8/8/8/8 b - - 0 1", .stalemate)] {
            XCTAssertEqual(try engine.inspectPosition(fen: fen).state, state)
            let result = try play([], fen: fen)
            XCTAssertEqual(result.status, .noLegalMove)
            XCTAssertNil(result.move)
        }
        XCTAssertEqual(try engine.inspectPosition(fen: "6k1/8/8/8/8/8/8/4K3 w - - 0 9").state, .insufficientMaterial)
        let late = try engine.inspectPosition(fen: "6k1/8/8/8/8/8/8/4K2R b - - 99 42", moves: ["g8f7"])
        XCTAssertEqual(late.state, .fiftyMove)
        XCTAssertTrue(late.fen.hasSuffix(" 100 43"))
    }

    func testSameBoardSupportsBothCastlingSpellingsAndPromotionChoices() throws {
        let frc = "4k3/8/8/8/8/8/8/5K1R w H - 0 1"
        let moves = try engine.inspectPosition(fen: frc, chess960: true).legalMoves
        XCTAssertTrue(moves.contains("f1g1") && moves.contains("f1h1"))
        let after = try engine.inspectPosition(fen: frc, moves: ["f1h1"], chess960: true)
        XCTAssertEqual(after.fen, "4k3/8/8/8/8/8/8/5RK1 b - - 1 1")
        XCTAssertTrue(after.legalMoves.contains(try play(["f1h1"], fen: frc, chess960: true).move!))
        XCTAssertTrue(try engine.inspectPosition(fen: "4k3/8/8/8/8/8/8/4K2R w K - 0 1").legalMoves.contains("e1g1"))
        let promotions = try engine.inspectPosition(fen: "7k/P7/8/8/8/8/8/4K3 w - - 0 1").legalMoves.filter { $0.hasPrefix("a7a8") }.sorted()
        XCTAssertEqual(promotions, ["a7a8b", "a7a8n", "a7a8q", "a7a8r"])
    }

    // MARK: RivalEngineBookTest

    /// Published Polyglot keys: the start position and after 1.e4.
    let startKey: UInt64 = 0x463b_9618_1691_fc9c
    let e4Key: UInt64 = 0x823c_9b50_fd11_4196

    private func raw(_ m: String) -> UInt16 {
        let c = Array(m.utf8)
        let from = UInt16(c[0] - 97) + 8 * UInt16(c[1] - 49)
        let to = UInt16(c[2] - 97) + 8 * UInt16(c[3] - 49)
        return (from << 6) | to
    }

    private func book(_ entries: [(UInt64, String, UInt16)]) throws -> PolyglotBook {
        var data = Data()
        for (key, move, weight) in entries.sorted(by: { $0.0 < $1.0 }) {
            withUnsafeBytes(of: key.bigEndian) { data.append(contentsOf: $0) }
            withUnsafeBytes(of: raw(move).bigEndian) { data.append(contentsOf: $0) }
            withUnsafeBytes(of: weight.bigEndian) { data.append(contentsOf: $0) }
            withUnsafeBytes(of: UInt32(0)) { data.append(contentsOf: $0) }
        }
        return try PolyglotBook(data: data)
    }

    private func openings() throws -> PolyglotBook {
        try book([(startKey, "d2d4", 5), (e4Key, "e7e6", 9)])
    }

    func testNoBookUntilOneIsSet() throws {
        XCTAssertFalse(engine.isOpeningBookActive)
        XCTAssertFalse(try play([]).isBookMove)
    }

    func testPlaysBookMovesInstantlyThenSearchesWhenOutOfBook() throws {
        try engine.setOpeningBook(try openings())
        XCTAssertTrue(engine.isOpeningBookActive)
        for (moves, expected) in [([String](), "d2d4"), (["e2e4"], "e7e6")] {
            let r = try play(moves)
            XCTAssertEqual(r.status, .move)
            XCTAssertTrue(r.isBookMove)
            XCTAssertEqual(r.move, expected)
            XCTAssertEqual(r.nodes, 0)
            XCTAssertNil(r.score)
        }
        let out = try play(["c2c4"])
        XCTAssertFalse(out.isBookMove)
        XCTAssertTrue(out.nodes > 0)
    }

    func testCanBeSwitchedOffAndOnAndRemoved() throws {
        try engine.setOpeningBook(try openings())
        try engine.setOpeningBookEnabled(false)
        XCTAssertFalse(engine.isOpeningBookActive)
        XCTAssertFalse(try play([]).isBookMove)
        try engine.setOpeningBookEnabled(true)
        XCTAssertTrue(try play([]).isBookMove)
        try engine.setOpeningBook(nil)
        XCTAssertFalse(try play([]).isBookMove)
    }

    func testSkippedBelowTheMinimumEloUnlessTheThresholdIsLowered() throws {
        try engine.setOpeningBook(try openings())
        try engine.setStrengthElo(RivalEngine.defaultOpeningBookMinElo - 1)
        XCTAssertFalse(try play([]).isBookMove)
        try engine.setStrengthElo(RivalEngine.defaultOpeningBookMinElo)
        XCTAssertTrue(try play([]).isBookMove)
        try engine.setStrengthElo(400)
        XCTAssertFalse(try play([]).isBookMove)
        try engine.setOpeningBookMinElo(400)
        XCTAssertTrue(try play([]).isBookMove)
        try engine.clearStrengthLimit()
        try engine.setOpeningBookMinElo(2800)
        XCTAssertTrue(try play([]).isBookMove)
        XCTAssertThrowsError(try engine.setOpeningBookMinElo(399))
    }

    func testIgnoredInChess960AndForIllegalBookMoves() throws {
        try engine.setOpeningBook(try openings())
        XCTAssertFalse(try play([], chess960: true).isBookMove)
        try engine.setOpeningBook(try book([(startKey, "e2e5", 9)]))
        let r = try play([])
        XCTAssertFalse(r.isBookMove)
        XCTAssertTrue(try engine.inspectPosition(fen: start).legalMoves.contains(r.move!))
    }

    func testBestSelectionAlwaysPicksTheHeaviestMove() throws {
        try engine.setOpeningBook(try book([(startKey, "e2e4", 1), (startKey, "c2c4", 40), (startKey, "g1f3", 2)]))
        try engine.setOpeningBookSelection(.best)
        for _ in 0..<20 {
            XCTAssertEqual(try play([]).move, "c2c4")
        }
    }

    func testSettingsCannotChangeDuringASearch() throws {
        let busy = try engine.startSearch(fen: start, moves: ["c2c4"], moveTimeMillis: 30_000)
        XCTAssertThrowsError(try engine.setOpeningBook(try openings())) { XCTAssertBusy($0) }
        XCTAssertThrowsError(try engine.setOpeningBookEnabled(false)) { XCTAssertBusy($0) }
        busy.stop()
        _ = try busy.wait()
    }

    func testTheBundledBookIsSharedAndOpensTheGame() throws {
        let bundled = PolyglotBook.bundled
        XCTAssertTrue(bundled === PolyglotBook.bundled)
        XCTAssertTrue(bundled.count > 1000)
        XCTAssertEqual(try bundled.moves(for: start).count, 4)
        try engine.setOpeningBook(bundled)
        XCTAssertTrue(try play([]).isBookMove)
        XCTAssertThrowsError(try PolyglotBook(data: Data([1, 2, 3])))
        XCTAssertThrowsError(try bundled.moves(for: "not a fen"))
    }

    // MARK: Swift API

    func testTheCompletionHandlerGetsTheResultOffTheCallingThread() throws {
        final class Seen: @unchecked Sendable {
            let lock = NSLock()
            var result: SearchResult?
            var onMainThread = true
        }
        let done = expectation(description: "completion")
        let seen = Seen()
        let request = try engine.startSearch(fen: start, moves: ["e2e4", "e7e5"], moveTimeMillis: 100) { result in
            seen.lock.lock()
            seen.result = try? result.get()
            seen.onMainThread = Thread.isMainThread
            seen.lock.unlock()
            done.fulfill()
        }
        wait(for: [done], timeout: 10)
        seen.lock.lock()
        defer { seen.lock.unlock() }
        XCTAssertFalse(seen.onMainThread)
        XCTAssertEqual(seen.result?.status, .move)
        XCTAssertEqual(try request.wait(), seen.result)
    }

    func testAsyncSearchAndCancellation() async throws {
        let result = try await engine.search(fen: start, moves: ["d2d4"], moveTimeMillis: 100)
        XCTAssertEqual(result.status, .move)
        let task = Task { try await self.engine.search(fen: self.start, moveTimeMillis: 3_600_000) }
        try await Task.sleep(nanoseconds: 200_000_000)
        task.cancel()
        let stopped = try await task.value
        XCTAssertEqual(stopped.status, .stopped)
    }

    func testReleasingASearchingEngineStopsItsSearch() throws {
        var other: RivalEngine? = try RivalEngine()
        let request = try other!.startSearch(fen: start, moveTimeMillis: 3_600_000)
        let began = Date()
        other = nil
        XCTAssertEqual(try request.wait().status, .move)
        XCTAssertLessThan(Date().timeIntervalSince(began), 2)
    }

    func testManyEnginesSearchAtOnce() throws {
        let engines = try (0..<4).map { _ in try RivalEngine() }
        let requests = try engines.map { try $0.startSearch(fen: start, moveTimeMillis: 200) }
        let legal = Set(try engine.inspectPosition(fen: start).legalMoves)
        for r in requests {
            XCTAssertTrue(legal.contains(try r.wait().move!))
        }
    }

    func testPlayerRatingMatchesTheJavaFormula() throws {
        XCTAssertEqual(PlayerRating.start, 600)
        XCTAssertEqual(try PlayerRating.update(player: 600, opponent: 600, result: .win, gamesAlreadyRated: 0), 632)
        XCTAssertEqual(try PlayerRating.update(player: 600, opponent: 600, result: .draw, gamesAlreadyRated: 20), 600)
        XCTAssertThrowsError(try PlayerRating.update(player: 600, opponent: 600, result: .loss, gamesAlreadyRated: -5))
        XCTAssertEqual(try PlayerRating.opponentElo(player: 600.4), 600)
        XCTAssertEqual(try PlayerRating.opponentElo(player: 100), 400)
        XCTAssertEqual(try PlayerRating.opponentElo(player: 2700, offset: 200), 2800)
        XCTAssertEqual(try PlayerRating.opponentElo(player: 600.5, offset: 100), 701)
    }

    func testTheGameSeedCanBeReadAndSetForAReplay() throws {
        try engine.setStrengthElo(800)
        try engine.setGameSeed(99)
        XCTAssertEqual(engine.gameSeed, 99)
        let first = try engine.startSearch(fen: start, moves: ["e2e4"], moveTimeMillis: 25).wait().move
        try engine.newGame()
        XCTAssertNotEqual(engine.gameSeed, 99)
        try engine.setGameSeed(99)
        XCTAssertEqual(try engine.startSearch(fen: start, moves: ["e2e4"], moveTimeMillis: 25).wait().move, first)
    }

    func testReportsItsVersion() {
        XCTAssertNotNil(RivalEngine.version.range(of: #"^\d+\.\d+\.\d+"#, options: .regularExpression))
    }
}

func XCTAssertBusy(_ error: Error, file: StaticString = #filePath, line: UInt = #line) {
    guard case .busy = error as? RivalError else {
        return XCTFail("expected busy, got \(error)", file: file, line: line)
    }
}
