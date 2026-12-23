package com.netsensia.rivalchess.api;

import com.netsensia.rivalchess.book.PolyglotBook;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.List;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.ExecutionException;

/**
 * The Rusty Rival chess engine for an app: the same API and behaviour as the Java engine's
 * {@code com.netsensia.rivalchess.api.RivalEngine} (rivalchess-uci v41.0.0), so an app switches
 * by replacing the jar with this library.
 *
 * <p>Coordinates are lower-case UCI ({@code e2e4}, {@code a7a8q}); a Chess960 castle is written
 * king-takes-rook. One search runs at a time: while it runs, every other method throws
 * {@link IllegalStateException}. Malformed FENs, moves, Elo values and move times throw
 * {@link IllegalArgumentException}. A search runs on its own worker thread, which ends with the
 * request.
 *
 * <p>Differences from the Java engine: {@link #close()} frees the native engine at once (it is
 * also freed when the object is collected); {@link #startSearch(String, List, boolean, int,
 * SearchCallback)} delivers the result to a callback; both castling spellings are accepted in
 * both modes; strength levels are Rusty Rival's own calibration of the 400 to 2800 scale (NET-2200).
 */
public final class RivalEngine implements AutoCloseable {
    static {
        System.loadLibrary("rusty_rival_ffi");
    }

    /** The standard start position. */
    public static final String START_FEN = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";

    /** Limited-strength levels below this Elo do not use the opening book unless the app changes it. */
    public static final int DEFAULT_OPENING_BOOK_MIN_ELO = 1400;

    /** The engine's version, as {@code Rusty Rival} releases number it. */
    public static String engineVersion() {
        return nativeVersion();
    }

    public enum Status { MOVE, STOPPED, NO_LEGAL_MOVE }

    public enum State { PLAYING, CHECK, CHECKMATE, STALEMATE, THREEFOLD, FIFTY_MOVE, INSUFFICIENT_MATERIAL }

    /** The result of a search request. */
    public static final class Result {
        private final Status status;
        private final String move;
        private final long nodes;
        private final int depth;
        private final long elapsedMillis;
        private final String score;
        private final boolean bookMove;

        public Result(Status status, String move, long nodes, int depth, long elapsedMillis, String score, boolean bookMove) {
            this.status = status;
            this.move = move;
            this.nodes = nodes;
            this.depth = depth;
            this.elapsedMillis = elapsedMillis;
            this.score = score;
            this.bookMove = bookMove;
        }

        public Status getStatus() { return status; }

        /** The move for {@link Status#MOVE}, otherwise null. */
        public String getMove() { return move; }

        public long getNodes() { return nodes; }

        /** The deepest completed iteration (0 for a book move). */
        public int getDepth() { return depth; }

        public long getElapsedMillis() { return elapsedMillis; }

        /** {@code cp 38}, {@code mate 2} or {@code mate -3}; null for a book move or no completed iteration. */
        public String getScore() { return score; }

        /** True when the move came from the opening book rather than a search. */
        public boolean isBookMove() { return bookMove; }

        @Override
        public String toString() {
            return status + " " + move + " nodes=" + nodes + " depth=" + depth + " ms=" + elapsedMillis + " score=" + score
                    + (bookMove ? " book" : "");
        }
    }

    /** A position after a line of moves. */
    public static final class Position {
        private final String fen;
        private final List<String> legalMoves;
        private final State state;

        public Position(String fen, List<String> legalMoves, State state) {
            this.fen = fen;
            this.legalMoves = legalMoves;
            this.state = state;
        }

        public String getFen() { return fen; }

        /** Every legal move, as an unmodifiable list. */
        public List<String> getLegalMoves() { return legalMoves; }

        public State getState() { return state; }
    }

    /** One search request. */
    public interface Request {
        /** Requests cancellation without joining the worker. A stop after completion has no effect. */
        void stop();

        boolean isDone();

        /** Waits for the result. An internal engine failure is an {@link ExecutionException}. */
        Result await() throws InterruptedException, ExecutionException;
    }

    /** Receives a search's result on the engine's worker thread. */
    public interface SearchCallback {
        void onResult(Result result);

        /** An internal engine failure (the Java engine's {@code ExecutionException} cause). */
        void onError(RuntimeException error);
    }

    private long handle;

    /** The book set with setOpeningBook, kept reachable (the native engine holds its own reference too). */
    private PolyglotBook book;

    /**
     * An engine with a 16 MiB hash (the Hash the strength levels are calibrated at; the Java engine
     * used 8 MiB), at full strength, the opening book off.
     */
    public RivalEngine() {
        handle = nativeNew(16);
    }

    private long handle() {
        if (handle == 0) throw new IllegalStateException("The engine is closed");
        return handle;
    }

    /** Applies to subsequent searches, Elo 400 to 2800. */
    public synchronized void setStrengthElo(int elo) { nativeSetStrengthElo(handle(), elo); }

    public synchronized void clearStrengthLimit() { nativeClearStrengthLimit(handle()); }

    /**
     * Gives the engine a Polyglot opening book, or removes it with null. With a book set and enabled
     * (the default), a search in an orthodox position the book covers returns a legal book move at
     * once. Full strength and levels from {@link #setOpeningBookMinElo} upwards use it; weaker levels
     * and Chess960 games never do. One book can be shared by several engines.
     */
    public synchronized void setOpeningBook(PolyglotBook book) {
        if (book == null) {
            nativeSetOpeningBook(handle(), 0);
        } else {
            // Holding the book's monitor keeps it from being closed or collected
            // while the native engine takes its own reference to it.
            synchronized (book) {
                nativeSetOpeningBook(handle(), book.nativeHandle());
            }
        }
        this.book = book;
    }

    public synchronized void setOpeningBookEnabled(boolean enabled) { nativeSetOpeningBookEnabled(handle(), enabled); }

    /** True when a book is set and enabled. */
    public synchronized boolean isOpeningBookActive() { return nativeIsOpeningBookActive(handle()); }

    /** The lowest limited-strength Elo that uses the book, 400 to 2800 ({@link #DEFAULT_OPENING_BOOK_MIN_ELO}). */
    public synchronized void setOpeningBookMinElo(int elo) { nativeSetOpeningBookMinElo(handle(), elo); }

    public synchronized void setOpeningBookSelection(PolyglotBook.Selection selection) {
        if (selection == null) throw new NullPointerException("selection");
        nativeSetOpeningBookSelection(handle(), selection == PolyglotBook.Selection.BEST);
    }

    /**
     * Clears game-specific search memory and draws a new game seed; keeps the level and the book
     * settings. Call it for each game: a level's seeded choices come from the game seed, so games
     * without it would repeat. (As a safety net, a search with a different start FEN, or a different
     * first move from the previous search's, is also given a new seed. Takebacks keep it, except
     * that with the engine Black a different first move after taking back the first counts as a
     * new game.)
     */
    public synchronized void newGame() { nativeNewGame(handle()); }

    /**
     * The game's base seed: with the start position it decides a level's choices. Log it to replay a game.
     * The seed is 64 bits, unsigned in the engine; a Java {@code long} holds the same bits, so it may
     * read as negative. Pass it back to {@link #setGameSeed(long)} unchanged: store it as a long, or as
     * text with {@link Long#toString(long)} and {@link Long#parseLong(String)} (same bits, any API
     * level). {@code Long.toUnsignedString} / {@code parseUnsignedLong} also work, from API 26.
     */
    public synchronized long getGameSeed() { return nativeGameSeed(handle()); }

    /** Sets the game's base seed (the same 64 bits {@link #getGameSeed()} returned), to replay a game. */
    public synchronized void setGameSeed(long seed) { nativeSetGameSeed(handle(), seed); }

    /**
     * Starts a search on a worker thread. The FEN and the moves are checked before this returns.
     * Pass the game's start FEN and every move so that repetitions count.
     */
    public synchronized Request startSearch(String initialFen, List<String> moves, boolean chess960, int moveTimeMillis) {
        return startSearch(initialFen, moves, chess960, moveTimeMillis, null);
    }

    /**
     * {@link #startSearch(String, List, boolean, int)}, also calling {@code callback} with the result
     * on the worker thread once it is available (the engine is idle again by then). Exceptions
     * thrown by the callback are caught and ignored.
     */
    public synchronized Request startSearch(String initialFen, List<String> moves, boolean chess960, int moveTimeMillis,
            SearchCallback callback) {
        Job job = new Job(this, callback);
        job.id = nativeStartSearch(handle(), initialFen, toArray(moves), chess960, moveTimeMillis, job);
        return job;
    }

    /** Inspect a complete line using the same variant and legality rules as the move search. */
    public synchronized Position inspectPosition(String initialFen, List<String> moves, boolean chess960) {
        String[] out = nativeInspect(handle(), initialFen, toArray(moves), chess960);
        List<String> legal = Collections.unmodifiableList(new ArrayList<>(Arrays.asList(out).subList(2, out.length)));
        return new Position(out[0], legal, State.valueOf(out[1]));
    }

    /**
     * Stops any search and frees the native engine. A search still running completes with the best
     * move found so far (status {@link Status#MOVE}), as when its time runs out; call
     * {@link Request#stop()} first for {@link Status#STOPPED}. Further calls throw
     * {@link IllegalStateException}; closing again does nothing.
     */
    @Override
    public synchronized void close() {
        if (handle != 0) {
            nativeFree(handle);
            handle = 0;
        }
    }

    @SuppressWarnings("deprecation")
    @Override
    protected void finalize() throws Throwable {
        try {
            close();
        } finally {
            super.finalize();
        }
    }

    private synchronized void stop(long id) {
        if (handle != 0) nativeStop(handle, id);
    }

    private static String[] toArray(List<String> moves) {
        if (moves == null) throw new NullPointerException("moves");
        return moves.toArray(new String[0]);
    }

    /** A request: completed by the native worker through {@link #complete}. */
    private static final class Job implements Request {
        private final RivalEngine engine;
        private final SearchCallback callback;
        private final CountDownLatch done = new CountDownLatch(1);
        private volatile long id;
        private volatile Result result;
        private volatile RuntimeException error;

        Job(RivalEngine engine, SearchCallback callback) {
            this.engine = engine;
            this.callback = callback;
        }

        @Override
        public void stop() {
            if (done.getCount() > 0) engine.stop(id);
        }

        @Override
        public boolean isDone() {
            return done.getCount() == 0;
        }

        @Override
        public Result await() throws InterruptedException, ExecutionException {
            done.await();
            if (error != null) throw new ExecutionException(error);
            return result;
        }

        /** Called once, from native code, on the engine's worker thread. */
        @SuppressWarnings("unused")
        void complete(String status, String move, long nodes, int depth, long elapsed, String score, boolean book, String failure) {
            if (failure != null) {
                error = new RuntimeException(failure);
            } else {
                result = new Result(Status.valueOf(status), move, nodes, depth, elapsed, score, book);
            }
            done.countDown();
            if (callback != null) {
                try {
                    if (error != null) callback.onError(error);
                    else callback.onResult(result);
                } catch (Throwable ignored) {
                    // The callback's failure must not reach the engine's thread.
                }
            }
        }
    }

    private static native String nativeVersion();

    private static native long nativeNew(int hashMb);

    private static native void nativeFree(long handle);

    private static native void nativeSetStrengthElo(long handle, int elo);

    private static native void nativeClearStrengthLimit(long handle);

    private static native void nativeNewGame(long handle);

    private static native long nativeGameSeed(long handle);

    private static native void nativeSetGameSeed(long handle, long seed);

    private static native void nativeSetOpeningBook(long handle, long bookHandle);

    private static native void nativeSetOpeningBookEnabled(long handle, boolean enabled);

    private static native boolean nativeIsOpeningBookActive(long handle);

    private static native void nativeSetOpeningBookMinElo(long handle, int elo);

    private static native void nativeSetOpeningBookSelection(long handle, boolean best);

    private static native String[] nativeInspect(long handle, String fen, String[] moves, boolean chess960);

    private static native long nativeStartSearch(long handle, String fen, String[] moves, boolean chess960, int moveTimeMillis,
            Job job);

    private static native void nativeStop(long handle, long id);
}
