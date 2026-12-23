package com.netsensia.rivalchess.engine.rating;

/** A game's result from the player's side, as in the Java engine. */
public enum GameResult {
    LOSS(0.0), DRAW(0.5), WIN(1.0);

    private final double points;

    GameResult(double points) {
        this.points = points;
    }

    public double getPoints() {
        return points;
    }
}
