package com.netsensia.rivalchess.sizecheck;

import com.netsensia.rivalchess.api.RivalEngine;
import com.netsensia.rivalchess.book.PolyglotBook;
import com.netsensia.rivalchess.engine.rating.GameResult;
import com.netsensia.rivalchess.engine.rating.PlayerRating;

import java.util.Collections;

/** Uses every part of the API an app would, so R8 keeps what an app keeps. */
final class Probe {
    static String run() {
        try (RivalEngine engine = new RivalEngine()) {
            engine.setOpeningBook(PolyglotBook.loadDefault());
            engine.setStrengthElo(1600);
            String move = engine.startSearch(RivalEngine.START_FEN, Collections.<String>emptyList(), false, 100).await().getMove();
            String fen = engine.inspectPosition(RivalEngine.START_FEN, Collections.singletonList(move), false).getFen();
            return move + " " + fen + " " + PlayerRating.update(600, 600, GameResult.DRAW, 0);
        } catch (Exception e) {
            return e.toString();
        }
    }
}
