package com.netsensia.rivalchess.engine.rating;

/**
 * Player ratings for an app, as the Java engine's {@code PlayerRating}: a new player starts at
 * {@link #START}; the first {@link #PLACEMENT_GAMES} rated games use K=64, later games K=24.
 */
public final class PlayerRating {
    static {
        System.loadLibrary("rusty_rival_ffi");
    }

    public static final int START = 600;
    public static final int PLACEMENT_GAMES = 20;

    private PlayerRating() {
    }

    /**
     * The player's new rating after a game against {@code opponent}, from the player's side of
     * {@code result}. Store the unrounded value with the incremented game count.
     */
    public static double update(double player, int opponent, GameResult result, int gamesAlreadyRated) {
        if (result == null) throw new IllegalArgumentException("result is null");
        return nativeUpdate(player, opponent, result.ordinal(), gamesAlreadyRated);
    }

    /** The opponent's Elo for a player: the rating rounded, clamped to 400..2800. */
    public static int opponentElo(double player) {
        return opponentElo(player, 0);
    }

    /** The opponent's Elo for a player plus {@code offset}, rounded and clamped to 400..2800. */
    public static int opponentElo(double player, int offset) {
        return nativeOpponentElo(player, offset);
    }

    private static native double nativeUpdate(double player, int opponent, int result, int gamesAlreadyRated);

    private static native int nativeOpponentElo(double player, int offset);
}
