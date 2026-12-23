// Rusty Rival for Swift (NET-2205): the app API over the library's C ABI
// (ffi/include/rusty_rival.h), with the Java facade's behaviour.
//
// One search runs at a time per engine: while it runs, every other call
// throws RivalError.busy. A search runs on the engine's own worker thread;
// results come back to a completion handler on that thread, through async
// `search`, or through SearchRequest.wait().

import Foundation
import RustyRivalFFI

/// An engine failure, with the engine's message.
public enum RivalError: Error, Equatable, Sendable, CustomStringConvertible {
    /// The FEN is malformed or describes an impossible position.
    case invalidFEN(String)
    /// A move is malformed or not legal where it is played.
    case illegalMove(String)
    /// A setting or limit is out of range.
    case invalidArgument(String)
    /// The engine is searching: wait for the request to finish first.
    case busy(String)
    /// The engine failed inside. It is still usable.
    case internalError(String)

    public var description: String {
        switch self {
        case .invalidFEN(let m), .illegalMove(let m), .invalidArgument(let m), .busy(let m), .internalError(let m):
            return m
        }
    }

    init(code: Int32, message: String) {
        switch code {
        case RR_INVALID_FEN: self = .invalidFEN(message)
        case RR_ILLEGAL_MOVE: self = .illegalMove(message)
        case RR_INVALID_ARGUMENT: self = .invalidArgument(message)
        case RR_BUSY: self = .busy(message)
        default: self = .internalError(message)
        }
    }
}

/// Calls a C function that reports through an RrError, and throws it.
@discardableResult
func checked<T>(_ body: (UnsafeMutablePointer<RrError>) -> T) throws -> T {
    var error = RrError(code: RR_OK, message: nil)
    let value = body(&error)
    if error.code != RR_OK {
        let code = error.code
        let message = error.message.map { String(cString: $0) } ?? "error \(code)"
        rr_error_clear(&error)
        throw RivalError(code: code, message: message)
    }
    return value
}

/// Runs `body` with the strings as a C array of C strings.
func withCStrings<R>(_ strings: [String], _ body: (UnsafePointer<UnsafePointer<CChar>?>?, Int) throws -> R) rethrows -> R {
    let copies = strings.map { strdup($0) }
    defer { copies.forEach { free($0) } }
    let pointers: [UnsafePointer<CChar>?] = copies.map { $0.map { UnsafePointer($0) } }
    return try pointers.withUnsafeBufferPointer { buffer in
        try body(buffer.baseAddress, strings.count)
    }
}

/// The result of a search request.
public struct SearchResult: Equatable, Sendable {
    public enum Status: Equatable, Sendable {
        /// The engine chose a move.
        case move
        /// The request was stopped before its result was published: no move.
        case stopped
        /// The side to move has no legal move (checkmate or stalemate).
        case noLegalMove
    }

    public let status: Status
    /// The move in lower-case UCI coordinates, for `.move` only.
    public let move: String?
    public let nodes: Int64
    /// The deepest completed iteration (0 for a book move).
    public let depth: Int
    public let elapsedMillis: Int64
    /// `cp 38`, `mate 2` or `mate -3`; nil for a book move or no completed iteration.
    public let score: String?
    /// True when the move came from the opening book.
    public let isBookMove: Bool

    init(_ r: RrSearchResult) {
        switch r.status {
        case RR_STATUS_MOVE: status = .move
        case RR_STATUS_STOPPED: status = .stopped
        default: status = .noLegalMove
        }
        move = r.uci_move.map { String(cString: $0) }
        nodes = r.nodes
        depth = Int(r.depth)
        elapsedMillis = r.elapsed_ms
        score = r.score.map { String(cString: $0) }
        isBookMove = r.is_book_move
    }
}

/// How a position stands, in the Java facade's order of precedence.
public enum GameState: Equatable, Sendable {
    case playing, check, checkmate, stalemate, threefold, fiftyMove, insufficientMaterial

    init(_ code: Int32) {
        switch code {
        case RR_STATE_CHECK: self = .check
        case RR_STATE_CHECKMATE: self = .checkmate
        case RR_STATE_STALEMATE: self = .stalemate
        case RR_STATE_THREEFOLD: self = .threefold
        case RR_STATE_FIFTY_MOVE: self = .fiftyMove
        case RR_STATE_INSUFFICIENT_MATERIAL: self = .insufficientMaterial
        default: self = .playing
        }
    }
}

/// A position after a line of moves.
public struct Position: Equatable, Sendable {
    public let fen: String
    /// Every legal move in lower-case UCI coordinates.
    public let legalMoves: [String]
    public let state: GameState
}

/// One search request.
public final class SearchRequest: @unchecked Sendable {
    /// Weak: a request must not keep its engine alive. Releasing the engine
    /// frees it and stops its search, after which stop() has nothing to do.
    private weak var engine: RivalEngine?
    private let id: Int64
    private let box: ResultBox

    init(engine: RivalEngine, id: Int64, box: ResultBox) {
        self.engine = engine
        self.id = id
        self.box = box
    }

    /// Asks this request's search to stop. Its result is then `.stopped` with
    /// no move. Does nothing once the result is published.
    public func stop() {
        engine?.stop(id)
    }

    /// True once the result is available.
    public var isDone: Bool { box.isDone }

    /// Waits for the result (blocks the calling thread).
    public func wait() throws -> SearchResult {
        try box.wait().get()
    }
}

/// Holds a request's result; completed once by the C callback.
final class ResultBox: @unchecked Sendable {
    private let condition = NSCondition()
    private var result: Result<SearchResult, RivalError>?
    private let completion: (@Sendable (Result<SearchResult, RivalError>) -> Void)?

    init(completion: (@Sendable (Result<SearchResult, RivalError>) -> Void)?) {
        self.completion = completion
    }

    var isDone: Bool {
        condition.lock()
        defer { condition.unlock() }
        return result != nil
    }

    func complete(_ value: Result<SearchResult, RivalError>) {
        condition.lock()
        result = value
        condition.broadcast()
        condition.unlock()
        completion?(value)
    }

    func wait() -> Result<SearchResult, RivalError> {
        condition.lock()
        defer { condition.unlock() }
        while result == nil {
            condition.wait()
        }
        return result!
    }
}

/// The C callback: completes the request's box, then releases it.
private let searchCallback: RrSearchCallback = { context, result, error in
    guard let context = context else { return }
    let box = Unmanaged<ResultBox>.fromOpaque(context).takeRetainedValue()
    if let result = result {
        box.complete(.success(SearchResult(result.pointee)))
    } else if let error = error {
        let message = error.pointee.message.map { String(cString: $0) } ?? "error"
        box.complete(.failure(RivalError(code: error.pointee.code, message: message)))
    } else {
        box.complete(.failure(.internalError("no result")))
    }
}

/// The Rusty Rival chess engine.
public final class RivalEngine: @unchecked Sendable {
    /// The standard start position.
    public static let startFEN = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1"
    /// Limited-strength levels below this Elo do not use the opening book unless the app changes it.
    public static let defaultOpeningBookMinElo = 1400
    /// The engine's version.
    public static var version: String { String(cString: rr_engine_version()) }

    private let handle: OpaquePointer

    /// The hash size every app engine uses: the Hash the strength levels are
    /// calibrated at, so a level plays exactly as measured.
    public static let hashMB = 16

    /// An engine with a 16 MiB hash, at full strength, the opening book off.
    public init() throws {
        handle = try checked { rr_engine_new(Int32(RivalEngine.hashMB), $0) }!
    }

    deinit {
        rr_engine_free(handle)
    }

    /// Plays at `elo` (400 to 2800) from the next search on.
    public func setStrengthElo(_ elo: Int) throws {
        try checked { rr_engine_set_strength_elo(handle, Int32(clamping: elo), $0) }
    }

    /// Plays at full strength from the next search on.
    public func clearStrengthLimit() throws {
        try checked { rr_engine_clear_strength_limit(handle, $0) }
    }

    /// Forgets the last game and draws a new game seed; keeps the level and
    /// the book settings. Call it for each game: a level's seeded choices come
    /// from the game seed. (As a safety net, a search with a different start
    /// FEN, or a different first move from the previous search's, also gets a
    /// new seed. Takebacks keep it, except that with the engine Black a
    /// different first move after taking back the first counts as a new game.)
    public func newGame() throws {
        try checked { rr_engine_new_game(handle, $0) }
    }

    /// The game's base seed: with the start position it decides a level's
    /// choices. Log it to replay a game.
    public var gameSeed: UInt64 { rr_engine_game_seed(handle) }

    /// Sets the game's base seed, to replay a game.
    public func setGameSeed(_ seed: UInt64) throws {
        try checked { rr_engine_set_game_seed(handle, seed, $0) }
    }

    /// Sets the opening book, or removes it with nil.
    public func setOpeningBook(_ book: PolyglotBook?) throws {
        try checked { rr_engine_set_opening_book(handle, book?.handle, $0) }
    }

    public func setOpeningBookEnabled(_ enabled: Bool) throws {
        try checked { rr_engine_set_opening_book_enabled(handle, enabled, $0) }
    }

    /// True when a book is set and enabled.
    public var isOpeningBookActive: Bool { rr_engine_is_opening_book_active(handle) }

    /// The lowest limited-strength Elo (400 to 2800) that uses the book.
    public func setOpeningBookMinElo(_ elo: Int) throws {
        try checked { rr_engine_set_opening_book_min_elo(handle, Int32(clamping: elo), $0) }
    }

    public func setOpeningBookSelection(_ selection: PolyglotBook.Selection) throws {
        let code: Int32 = selection == .best ? RR_BOOK_BEST : RR_BOOK_WEIGHTED_RANDOM
        try checked { rr_engine_set_opening_book_selection(handle, code, $0) }
    }

    /// The position reached by `moves` from `fen`: FEN, legal moves and state.
    public func inspectPosition(fen: String, moves: [String] = [], chess960: Bool = false) throws -> Position {
        var out = RrPosition(fen: nil, legal_moves: nil, legal_move_count: 0, state: 0)
        try withCStrings(moves) { pointers, count in
            try checked { rr_engine_inspect_position(handle, fen, pointers, count, chess960, &out, $0) }
        }
        defer { rr_position_clear(&out) }
        var legal: [String] = []
        legal.reserveCapacity(out.legal_move_count)
        for i in 0..<out.legal_move_count {
            if let m = out.legal_moves?[i] { legal.append(String(cString: m)) }
        }
        return Position(fen: out.fen.map { String(cString: $0) } ?? "", legalMoves: legal, state: GameState(out.state))
    }

    /// Starts searching the position reached by `moves` from `fen` for about
    /// `moveTimeMillis` (25 to 3,600,000). The FEN and moves are checked before
    /// this returns. `completion` is `@Sendable`: it runs on the engine's
    /// worker thread, so main-actor code hops back itself (for example with
    /// `Task { @MainActor in ... }`). `completion`, if given, gets the result on the engine's
    /// worker thread.
    @discardableResult
    public func startSearch(
        fen: String,
        moves: [String] = [],
        chess960: Bool = false,
        moveTimeMillis: Int,
        completion: (@Sendable (Result<SearchResult, RivalError>) -> Void)? = nil
    ) throws -> SearchRequest {
        let box = ResultBox(completion: completion)
        let context = Unmanaged.passRetained(box).toOpaque()
        do {
            let id = try withCStrings(moves) { pointers, count in
                try checked {
                    rr_engine_start_search(handle, fen, pointers, count, chess960, Int64(moveTimeMillis), searchCallback, context, $0)
                }
            }
            return SearchRequest(engine: self, id: id, box: box)
        } catch {
            // The callback is never called when the start fails.
            Unmanaged<ResultBox>.fromOpaque(context).release()
            throw error
        }
    }

    /// Searches and returns the result. Cancelling the task stops the search:
    /// it then returns normally, with status `.stopped` (or `.move` if the
    /// search had already finished), and does not throw CancellationError.
    public func search(fen: String, moves: [String] = [], chess960: Bool = false, moveTimeMillis: Int) async throws -> SearchResult {
        let holder = RequestHolder()
        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<SearchResult, Error>) in
                do {
                    let request = try startSearch(fen: fen, moves: moves, chess960: chess960, moveTimeMillis: moveTimeMillis) { result in
                        continuation.resume(with: result.mapError { $0 as Error })
                    }
                    holder.set(request)
                } catch {
                    continuation.resume(throwing: error)
                }
            }
        } onCancel: {
            holder.stop()
        }
    }

    func stop(_ id: Int64) {
        rr_engine_stop(handle, id)
    }
}

/// The request of an async search, for its cancellation handler.
final class RequestHolder: @unchecked Sendable {
    private let lock = NSLock()
    private var request: SearchRequest?
    private var cancelled = false

    func set(_ request: SearchRequest) {
        lock.lock()
        self.request = request
        let stopNow = cancelled
        lock.unlock()
        if stopNow { request.stop() }
    }

    func stop() {
        lock.lock()
        cancelled = true
        let request = self.request
        lock.unlock()
        request?.stop()
    }
}
