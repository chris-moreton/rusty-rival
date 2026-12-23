package com.netsensia.rivalchess.r8check;

import com.netsensia.rivalchess.api.RivalEngine;
import com.netsensia.rivalchess.book.PolyglotBook;
import com.netsensia.rivalchess.engine.rating.GameResult;
import com.netsensia.rivalchess.engine.rating.PlayerRating;

import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicReference;

/**
 * App code that uses the whole AAR the way the Android app will, compiled and shrunk by R8 with the
 * app: search, stop, callback, inspection, the book and ratings.
 */
public final class EngineSmoke {
    private EngineSmoke() {
    }

    /** Runs the flow and returns a summary; throws AssertionError if anything is wrong. */
    public static String run() throws Exception {
        StringBuilder out = new StringBuilder();
        try (RivalEngine engine = new RivalEngine()) {
            List<String> moves = new ArrayList<>();
            moves.add("e2e4");
            RivalEngine.Result reply = engine.startSearch(RivalEngine.START_FEN, moves, false, 200).await();
            check(reply.getStatus() == RivalEngine.Status.MOVE, "search: " + reply);
            check(engine.inspectPosition(RivalEngine.START_FEN, moves, false).getLegalMoves().contains(reply.getMove()), "legal reply");
            out.append("reply ").append(reply.getMove()).append(", depth ").append(reply.getDepth()).append('\n');

            RivalEngine.Request long_ = engine.startSearch(RivalEngine.START_FEN, moves, false, 30000);
            long_.stop();
            check(long_.await().getStatus() == RivalEngine.Status.STOPPED, "stop");

            CountDownLatch called = new CountDownLatch(1);
            AtomicReference<RivalEngine.Result> got = new AtomicReference<>();
            engine.startSearch(RivalEngine.START_FEN, moves, false, 100, new RivalEngine.SearchCallback() {
                @Override
                public void onResult(RivalEngine.Result result) {
                    got.set(result);
                    called.countDown();
                }

                @Override
                public void onError(RuntimeException error) {
                    called.countDown();
                }
            });
            check(called.await(10, TimeUnit.SECONDS) && got.get() != null, "callback");

            engine.setOpeningBook(PolyglotBook.loadDefault());
            moves.clear();
            RivalEngine.Result book = engine.startSearch(RivalEngine.START_FEN, moves, false, 100).await();
            check(book.isBookMove(), "book move");
            out.append("book ").append(book.getMove()).append(" of ").append(PolyglotBook.loadDefault().movesFor(RivalEngine.START_FEN)).append('\n');

            try {
                engine.inspectPosition("bad fen", moves, false);
                check(false, "bad FEN accepted");
            } catch (IllegalArgumentException expected) {
                out.append("bad FEN refused\n");
            }
        }
        double rating = PlayerRating.update(PlayerRating.START, 600, GameResult.WIN, 0);
        check(rating == 632.0, "rating " + rating);
        out.append("rating ").append(rating).append(", engine ").append(RivalEngine.engineVersion()).append("\nok");
        return out.toString();
    }

    private static void check(boolean condition, String what) {
        if (!condition) throw new AssertionError(what);
    }
}
