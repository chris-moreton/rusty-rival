import RustyRivalFFI

/// A game's result from the player's side.
public enum GameResult: Sendable {
    case loss, draw, win

    var code: Int32 {
        switch self {
        case .loss: return RR_RESULT_LOSS
        case .draw: return RR_RESULT_DRAW
        case .win: return RR_RESULT_WIN
        }
    }
}

/// Player ratings, as the Java engine's PlayerRating: a new player starts at
/// `start`; the first `placementGames` rated games use K=64, later ones K=24.
public enum PlayerRating {
    public static let start = 600
    public static let placementGames = 20

    /// The player's new rating after a game against `opponent`. Store the
    /// unrounded value with the incremented game count.
    public static func update(player: Double, opponent: Int, result: GameResult, gamesAlreadyRated: Int) throws -> Double {
        try checked { rr_rating_update(player, Int32(clamping: opponent), result.code, Int32(clamping: gamesAlreadyRated), $0) }
    }

    /// The opponent's Elo for a player plus `offset`, rounded and clamped to 400...2800.
    public static func opponentElo(player: Double, offset: Int = 0) throws -> Int {
        Int(try checked { rr_rating_opponent_elo(player, Int32(clamping: offset), $0) })
    }
}
