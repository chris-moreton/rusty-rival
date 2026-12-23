// Built in Swift 6 language mode (Package.swift), as an app on Swift 6 would
// be: calls the API from @MainActor code. With a non-@Sendable completion, a
// Swift 6 app's main-actor closure would be checked for the main actor at its
// entry and crash when the engine's worker thread called it (rival_app_reviewer
// on #141). The completion is @Sendable, so the app hops to the main actor
// itself, as here.

import XCTest
import RustyRival

@MainActor
final class GameScreen {
    var reply: SearchResult?
    let engine: RivalEngine

    init() throws {
        engine = try RivalEngine()
    }

    /// Starts a search from main-actor code, as a view model would.
    func play(_ moves: [String], whenDone: @escaping @Sendable () -> Void) throws {
        try engine.startSearch(fen: RivalEngine.startFEN, moves: moves, moveTimeMillis: 50) { result in
            // On the engine's worker thread: hop back to the main actor.
            Task { @MainActor in
                self.reply = try? result.get()
                whenDone()
            }
        }
    }

    /// The async form, from main-actor code.
    func playAsync(_ moves: [String]) async throws -> SearchResult {
        try await engine.search(fen: RivalEngine.startFEN, moves: moves, moveTimeMillis: 50)
    }
}

final class MainActorCallerTests: XCTestCase {
    @MainActor
    func testCompletionFromMainActorCode() async throws {
        let screen = try GameScreen()
        await withCheckedContinuation { (continuation: CheckedContinuation<Void, Never>) in
            do {
                try screen.play(["e2e4"]) { continuation.resume() }
            } catch {
                XCTFail("\(error)")
                continuation.resume()
            }
        }
        XCTAssertEqual(screen.reply?.status, .move)
    }

    @MainActor
    func testAsyncSearchFromMainActorCode() async throws {
        let screen = try GameScreen()
        let reply = try await screen.playAsync(["d2d4"])
        XCTAssertEqual(reply.status, .move)
    }
}
