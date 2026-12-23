import Foundation
import RustyRivalFFI

/// A Polyglot opening book held in memory. Immutable: one book can be shared
/// by several engines and threads.
public final class PolyglotBook: @unchecked Sendable {
    /// How to choose between several book moves.
    public enum Selection: Sendable {
        /// At random, in proportion to each move's weight.
        case weightedRandom
        /// Always the move with the highest weight.
        case best
    }

    /// One book move and its Polyglot weight.
    public struct Entry: Equatable, Sendable {
        public let move: String
        public let weight: Int
    }

    let handle: OpaquePointer

    private init(handle: OpaquePointer) {
        self.handle = handle
    }

    /// The book bundled with the engine (Rival's own Lichess book), loaded once.
    public static let bundled: PolyglotBook = PolyglotBook(handle: rr_book_bundled()!)

    /// A book from Polyglot data; throws `invalidArgument` if it is not a sorted Polyglot book.
    public convenience init(data: Data) throws {
        let handle = try data.withUnsafeBytes { bytes in
            try checked { rr_book_from_bytes(bytes.bindMemory(to: UInt8.self).baseAddress, bytes.count, $0) }
        }
        self.init(handle: handle!)
    }

    /// A book from a Polyglot file.
    public convenience init(contentsOf url: URL) throws {
        try self.init(data: Data(contentsOf: url))
    }

    deinit {
        rr_book_free(handle)
    }

    /// The number of entries.
    public var count: Int { rr_book_size(handle) }

    /// The book moves for a position, highest weight first.
    public func moves(for fen: String) throws -> [Entry] {
        var out: UnsafeMutablePointer<RrBookMove>?
        var count = 0
        try checked { rr_book_moves_for(handle, fen, &out, &count, $0) }
        defer { rr_book_moves_free(out, count) }
        return (0..<count).compactMap { i in
            guard let m = out?[i], let move = m.uci_move else { return nil }
            return Entry(move: String(cString: move), weight: Int(m.weight))
        }
    }
}
