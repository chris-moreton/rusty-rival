package com.netsensia.rivalchess;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertThrows;
import static org.junit.Assert.assertTrue;
import static org.junit.Assert.fail;

import androidx.test.ext.junit.runners.AndroidJUnit4;

import com.netsensia.rivalchess.api.RivalEngine;
import com.netsensia.rivalchess.api.RivalEngine.Result;
import com.netsensia.rivalchess.api.RivalEngine.State;
import com.netsensia.rivalchess.api.RivalEngine.Status;
import com.netsensia.rivalchess.book.PolyglotBook;
import com.netsensia.rivalchess.engine.rating.GameResult;
import com.netsensia.rivalchess.engine.rating.PlayerRating;

import org.junit.After;
import org.junit.Test;
import org.junit.runner.RunWith;

import java.nio.ByteBuffer;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.HashSet;
import java.util.List;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.ExecutionException;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicReference;

/**
 * The AAR on a device or emulator (NET-2204): the Java engine's RivalEngineTest and
 * RivalEngineBookTest cases through the Java API and JNI, plus what only the Rust library adds.
 * Strength levels are NET-2200's: the Java test's 256-node budget at 1200 is replaced by "the same
 * node count whatever the move time".
 */
@RunWith(AndroidJUnit4.class)
public class RivalEngineInstrumentedTest {
    private static final String START = RivalEngine.START_FEN;
    private final RivalEngine engine = new RivalEngine();

    @After
    public void close() {
        engine.close();
    }

    private static List<String> moves(String... m) {
        return new ArrayList<>(Arrays.asList(m));
    }

    private Result play(List<String> line) throws Exception {
        return engine.startSearch(START, line, false, 100).await();
    }

    // -------------------------------------------------------------- RivalEngineTest

    @Test
    public void aTimedFullStrengthSearchGoesDeep() throws Exception {
        Result timed = engine.startSearch(START, moves(), false, 800).await();
        assertEquals(Status.MOVE, timed.getStatus());
        assertTrue("depth=" + timed.getDepth() + ", nodes=" + timed.getNodes(), timed.getDepth() > 1 && timed.getNodes() > 256);
        assertTrue(timed.getScore(), timed.getScore().startsWith("cp "));
        assertTrue(engine.inspectPosition(START, moves(), false).getLegalMoves().contains(timed.getMove()));
    }

    @Test
    public void aLevelUsesItsNodeBudgetWhateverTheMoveTime() throws Exception {
        engine.setStrengthElo(1200);
        Result shortTime = engine.startSearch(START, moves(), false, 25).await();
        Result longTime = engine.startSearch(START, moves(), false, 1000).await();
        for (Result r : Arrays.asList(shortTime, longTime)) {
            assertEquals(Status.MOVE, r.getStatus());
            assertTrue(engine.inspectPosition(START, moves(), false).getLegalMoves().contains(r.getMove()));
        }
        assertEquals(shortTime.getNodes(), longTime.getNodes());
        assertEquals(shortTime.getMove(), longTime.getMove());
        engine.clearStrengthLimit();
        Result timed = engine.startSearch(START, moves(), false, 800).await();
        assertTrue("depth=" + timed.getDepth() + ", nodes=" + timed.getNodes(),
                timed.getDepth() > 1 && timed.getNodes() > 10 * shortTime.getNodes());
    }

    @Test
    public void theShortestMoveTimesStillSearch() throws Exception {
        engine.startSearch(START, moves("a2a3"), false, 250).await();
        for (int millis : new int[] {25, 50, 60}) {
            Result r = engine.startSearch(START, moves("a2a3"), false, millis).await();
            assertEquals(Status.MOVE, r.getStatus());
            assertTrue(millis + " ms: " + r, r.getDepth() > 1 && r.getNodes() > 100);
        }
    }

    @Test
    public void stopIsBoundToOneRequestAndDoesNotLeakIntoTheNext() throws Exception {
        for (int i = 0; i < 8; i++) {
            RivalEngine.Request old = engine.startSearch(START, moves(), false, 30_000);
            assertThrows(IllegalStateException.class, () -> engine.startSearch(START, moves(), false, 250));
            assertThrows(IllegalStateException.class, engine::newGame);
            old.stop();
            assertEquals(Status.STOPPED, old.await().getStatus());
            assertNull(old.await().getMove());
            assertTrue(old.isDone());
            RivalEngine.Request next = engine.startSearch(START, moves("e2e4"), false, 60);
            old.stop();
            Result result = next.await();
            assertEquals(Status.MOVE, result.getStatus());
            assertTrue(engine.inspectPosition(START, moves("e2e4"), false).getLegalMoves().contains(result.getMove()));
        }
    }

    @Test
    public void acceptsHistoryForRepetitionAndRejectsAnIllegalPly() {
        List<String> twice = moves("g1f3", "g8f6", "f3g1", "f6g8", "g1f3", "g8f6", "f3g1", "f6g8");
        RivalEngine.Position state = engine.inspectPosition(START, twice, false);
        assertEquals(State.THREEFOLD, state.getState());
        assertTrue(state.getFen(), state.getFen().endsWith(" 8 5"));
        assertEquals(State.PLAYING, engine.inspectPosition(state.getFen(), moves(), false).getState());
        assertThrows(IllegalArgumentException.class, () -> engine.startSearch(START, moves("g1f3", "g8f6", "f3g1", "f6g8", "a1a8"), false, 100));
        assertThrows(IllegalArgumentException.class, () -> engine.inspectPosition("bad fen", moves(), false));
        assertThrows(IllegalArgumentException.class, () -> engine.setStrengthElo(2801));
        assertThrows(IllegalArgumentException.class, () -> engine.setStrengthElo(399));
        assertThrows(IllegalArgumentException.class, () -> engine.startSearch(START, moves(), false, 24));
        assertEquals(20, engine.inspectPosition(START, moves(), false).getLegalMoves().size());
    }

    @Test
    public void terminalPositionsAndClaimableDraws() throws Exception {
        String[][] cases = {{"7k/6Q1/5K2/8/8/8/8/8 b - - 0 1", "CHECKMATE"}, {"7k/5Q2/6K1/8/8/8/8/8 b - - 0 1", "STALEMATE"}};
        for (String[] c : cases) {
            assertEquals(State.valueOf(c[1]), engine.inspectPosition(c[0], moves(), false).getState());
            Result result = engine.startSearch(c[0], moves(), false, 100).await();
            assertEquals(Status.NO_LEGAL_MOVE, result.getStatus());
            assertNull(result.getMove());
        }
        assertEquals(State.INSUFFICIENT_MATERIAL, engine.inspectPosition("6k1/8/8/8/8/8/8/4K3 w - - 0 9", moves(), false).getState());
        RivalEngine.Position late = engine.inspectPosition("6k1/8/8/8/8/8/8/4K2R b - - 99 42", moves("g8f7"), false);
        assertEquals(State.FIFTY_MOVE, late.getState());
        assertTrue(late.getFen().endsWith(" 100 43"));
    }

    @Test
    public void sameBoardSupportsBothCastlingSpellingsAndPromotionChoices() throws Exception {
        String frc = "4k3/8/8/8/8/8/8/5K1R w H - 0 1";
        assertTrue(engine.inspectPosition(frc, moves(), true).getLegalMoves().containsAll(Arrays.asList("f1g1", "f1h1")));
        RivalEngine.Position after = engine.inspectPosition(frc, moves("f1h1"), true);
        assertEquals("4k3/8/8/8/8/8/8/5RK1 b - - 1 1", after.getFen());
        assertTrue(after.getLegalMoves().contains(engine.startSearch(frc, moves("f1h1"), true, 100).await().getMove()));
        assertTrue(engine.inspectPosition("4k3/8/8/8/8/8/8/4K2R w K - 0 1", moves(), false).getLegalMoves().contains("e1g1"));
        List<String> promotions = new ArrayList<>();
        for (String m : engine.inspectPosition("7k/P7/8/8/8/8/8/4K3 w - - 0 1", moves(), false).getLegalMoves()) {
            if (m.startsWith("a7a8")) promotions.add(m);
        }
        Collections.sort(promotions);
        assertEquals(Arrays.asList("a7a8b", "a7a8n", "a7a8q", "a7a8r"), promotions);
    }

    // --------------------------------------------------------- RivalEngineBookTest

    /** Published Polyglot keys: the start position, after 1.e4, and after 1.e4 d5. */
    private static final long START_KEY = 0x463b96181691fc9cL;
    private static final long E4_KEY = 0x823c9b50fd114196L;

    /** A raw Polyglot move from coordinates such as "d2d4". */
    private static int raw(String m) {
        int from = (m.charAt(0) - 'a') + 8 * (m.charAt(1) - '1');
        int to = (m.charAt(2) - 'a') + 8 * (m.charAt(3) - '1');
        return (from << 6) | to;
    }

    /** A book from (key, move, weight) entries, sorted by unsigned key. */
    private static PolyglotBook book(Object[][] entries) {
        List<Object[]> sorted = new ArrayList<>(Arrays.asList(entries));
        // Unsigned order (Long.compareUnsigned needs API 26; the tests run on API 21 too).
        Collections.sort(sorted, (a, b) -> Long.compare((Long) a[0] ^ Long.MIN_VALUE, (Long) b[0] ^ Long.MIN_VALUE));
        ByteBuffer out = ByteBuffer.allocate(16 * sorted.size());
        for (Object[] e : sorted) {
            out.putLong((Long) e[0]).putShort((short) raw((String) e[1])).putShort((short) (int) (Integer) e[2]).putInt(0);
        }
        return PolyglotBook.fromBytes(out.array());
    }

    private PolyglotBook openings() {
        return book(new Object[][] {{START_KEY, "d2d4", 5}, {E4_KEY, "e7e6", 9}});
    }

    @Test
    public void noBookUntilOneIsSet() throws Exception {
        assertFalse(engine.isOpeningBookActive());
        assertFalse(play(moves()).isBookMove());
    }

    @Test
    public void playsBookMovesInstantlyThenSearchesWhenOutOfBook() throws Exception {
        engine.setOpeningBook(openings());
        assertTrue(engine.isOpeningBookActive());
        for (Object[] c : new Object[][] {{moves(), "d2d4"}, {moves("e2e4"), "e7e6"}}) {
            @SuppressWarnings("unchecked")
            Result r = play((List<String>) c[0]);
            assertEquals(Status.MOVE, r.getStatus());
            assertTrue(r.isBookMove());
            assertEquals(c[1], r.getMove());
            assertEquals(0L, r.getNodes());
            assertNull(r.getScore());
        }
        Result out = play(moves("c2c4"));
        assertFalse(out.isBookMove());
        assertTrue(out.getNodes() > 0);
    }

    @Test
    public void canBeSwitchedOffAndOnAndRemoved() throws Exception {
        engine.setOpeningBook(openings());
        engine.setOpeningBookEnabled(false);
        assertFalse(engine.isOpeningBookActive());
        assertFalse(play(moves()).isBookMove());
        engine.setOpeningBookEnabled(true);
        assertTrue(play(moves()).isBookMove());
        engine.setOpeningBook(null);
        assertFalse(play(moves()).isBookMove());
    }

    @Test
    public void skippedBelowTheMinimumEloUnlessTheThresholdIsLowered() throws Exception {
        engine.setOpeningBook(openings());
        engine.setStrengthElo(RivalEngine.DEFAULT_OPENING_BOOK_MIN_ELO - 1);
        assertFalse(play(moves()).isBookMove());
        engine.setStrengthElo(RivalEngine.DEFAULT_OPENING_BOOK_MIN_ELO);
        assertTrue(play(moves()).isBookMove());
        engine.setStrengthElo(400);
        assertFalse(play(moves()).isBookMove());
        engine.setOpeningBookMinElo(400);
        assertTrue(play(moves()).isBookMove());
        engine.clearStrengthLimit();
        engine.setOpeningBookMinElo(2800);
        assertTrue(play(moves()).isBookMove());
        assertThrows(IllegalArgumentException.class, () -> engine.setOpeningBookMinElo(399));
    }

    @Test
    public void ignoredInChess960AndForIllegalBookMoves() throws Exception {
        engine.setOpeningBook(openings());
        assertFalse(engine.startSearch(START, moves(), true, 100).await().isBookMove());
        engine.setOpeningBook(book(new Object[][] {{START_KEY, "e2e5", 9}}));
        Result r = play(moves());
        assertFalse(r.isBookMove());
        assertTrue(engine.inspectPosition(START, moves(), false).getLegalMoves().contains(r.getMove()));
    }

    @Test
    public void bestSelectionAlwaysPicksTheHeaviestMove() throws Exception {
        engine.setOpeningBook(book(new Object[][] {{START_KEY, "e2e4", 1}, {START_KEY, "c2c4", 40}, {START_KEY, "g1f3", 2}}));
        engine.setOpeningBookSelection(PolyglotBook.Selection.BEST);
        for (int i = 0; i < 20; i++) assertEquals("c2c4", play(moves()).getMove());
    }

    @Test
    public void settingsCannotChangeDuringASearch() throws Exception {
        RivalEngine.Request busy = engine.startSearch(START, moves("c2c4"), false, 30_000);
        assertThrows(IllegalStateException.class, () -> engine.setOpeningBook(openings()));
        assertThrows(IllegalStateException.class, () -> engine.setOpeningBookEnabled(false));
        busy.stop();
        busy.await();
    }

    @Test
    public void theBundledBookIsSharedAndOpensTheGame() throws Exception {
        PolyglotBook bundled = PolyglotBook.loadDefault();
        assertTrue(bundled == PolyglotBook.loadDefault());
        assertTrue(bundled.getSize() > 1000);
        assertEquals(4, bundled.movesFor(START).size());
        engine.setOpeningBook(bundled);
        Result r = play(moves());
        assertTrue(r.isBookMove());
        assertThrows(IllegalArgumentException.class, () -> PolyglotBook.fromBytes(new byte[] {1, 2, 3}));
        assertThrows(IllegalArgumentException.class, () -> bundled.movesFor("not a fen"));
    }

    // ------------------------------------------------------------ Rust library only

    @Test
    public void theCallbackGetsTheResultOnTheWorkerThread() throws Exception {
        CountDownLatch called = new CountDownLatch(1);
        AtomicReference<Result> got = new AtomicReference<>();
        AtomicReference<Thread> thread = new AtomicReference<>();
        RivalEngine.Request request = engine.startSearch(START, moves("e2e4", "e7e5"), false, 100, new RivalEngine.SearchCallback() {
            @Override
            public void onResult(Result result) {
                got.set(result);
                thread.set(Thread.currentThread());
                called.countDown();
            }

            @Override
            public void onError(RuntimeException error) {
                fail(error.toString());
            }
        });
        assertTrue(called.await(10, TimeUnit.SECONDS));
        assertTrue(thread.get() != Thread.currentThread());
        assertEquals(Status.MOVE, got.get().getStatus());
        assertTrue(got.get() == request.await());
    }

    @Test
    public void aThrowingCallbackDoesNotHurtTheEngine() throws Exception {
        for (int i = 0; i < 5; i++) {
            RivalEngine.Request r = engine.startSearch(START, moves(), false, 50, new RivalEngine.SearchCallback() {
                @Override
                public void onResult(Result result) {
                    throw new IllegalStateException("thrown by the app's callback");
                }

                @Override
                public void onError(RuntimeException error) {
                }
            });
            assertEquals(Status.MOVE, r.await().getStatus());
        }
        assertEquals(Status.MOVE, play(moves("d2d4")).getStatus());
    }

    @Test
    public void closingStopsTheSearchAndRefusesLaterCalls() throws Exception {
        RivalEngine other = new RivalEngine();
        RivalEngine.Request r = other.startSearch(START, moves(), false, 3_600_000);
        long t = System.nanoTime();
        other.close();
        assertEquals(Status.MOVE, r.await().getStatus());
        assertTrue(System.nanoTime() - t < 2_000_000_000L);
        assertThrows(IllegalStateException.class, other::newGame);
        other.close();
    }

    @Test
    public void manyEnginesSearchAtOnce() throws Exception {
        List<RivalEngine> engines = new ArrayList<>();
        List<RivalEngine.Request> requests = new ArrayList<>();
        for (int i = 0; i < 4; i++) {
            RivalEngine e = new RivalEngine();
            engines.add(e);
            requests.add(e.startSearch(START, moves(), false, 200));
        }
        HashSet<String> legal = new HashSet<>(engine.inspectPosition(START, moves(), false).getLegalMoves());
        for (RivalEngine.Request r : requests) assertTrue(legal.contains(r.await().getMove()));
        for (RivalEngine e : engines) e.close();
    }

    @Test
    public void playerRatingMatchesTheJavaFormula() {
        assertEquals(600, PlayerRating.START);
        double[][] cases = {{600, 600, 2, 0}, {600, 1200, 0, 5}, {1500.5, 1400, 1, 20}, {2100, 400, 2, 100}};
        for (double[] c : cases) {
            GameResult result = GameResult.values()[(int) c[2]];
            double expected = 1.0 / (1.0 + StrictMath.pow(10.0, (c[1] - c[0]) / 400.0));
            int k = c[3] < 20 ? 64 : 24;
            assertEquals(c[0] + k * (result.getPoints() - expected), PlayerRating.update(c[0], (int) c[1], result, (int) c[3]), 0.0);
        }
        assertEquals(600, PlayerRating.opponentElo(600.4));
        assertEquals(400, PlayerRating.opponentElo(100));
        assertEquals(2800, PlayerRating.opponentElo(2700, 200));
        assertEquals(701, PlayerRating.opponentElo(600.5, 100));
    }

    @Test
    public void aLongGameFitsInOneNativeCall() throws Exception {
        // 600 plies: before Android 8 a native call may hold only 512 JNI local
        // references, so the move list must not cost one (or three) per move.
        List<String> line = new ArrayList<>();
        for (int i = 0; i < 150; i++) line.addAll(Arrays.asList("g1f3", "g8f6", "f3g1", "f6g8"));
        RivalEngine.Position p = engine.inspectPosition(START, line, false);
        // 600 plies without a capture or pawn move: fifty moves comes before threefold.
        assertEquals(State.FIFTY_MOVE, p.getState());
        assertTrue(p.getFen(), p.getFen().endsWith(" 600 301"));
        Result r = engine.startSearch(START, line, false, 50).await();
        assertEquals(Status.MOVE, r.getStatus());
    }

    @Test
    public void aClosedBookIsRefusedButAnEngineKeepsUsingIt() throws Exception {
        PolyglotBook book = openings();
        engine.setOpeningBook(book);
        book.close();
        book.close();
        assertThrows(IllegalStateException.class, book::getSize);
        assertTrue(play(moves()).isBookMove());
        PolyglotBook.loadDefault().close();
        assertTrue(PolyglotBook.loadDefault().getSize() > 1000);
    }

    @Test
    public void nullArgumentsAndBadCountsThrowAsInJava() {
        assertThrows(NullPointerException.class, () -> engine.inspectPosition(START, null, false));
        assertThrows(NullPointerException.class, () -> engine.setOpeningBookSelection(null));
        assertThrows(NullPointerException.class, () -> PolyglotBook.fromBytes(null));
        assertThrows(NullPointerException.class, () -> PlayerRating.update(600, 600, null, 0));
        assertThrows(IllegalArgumentException.class, () -> PlayerRating.update(600, 600, GameResult.LOSS, -5));
    }

    @Test
    public void theGameSeedCanBeReadAndSetForAReplay() throws Exception {
        engine.setStrengthElo(800);
        engine.setGameSeed(99);
        assertEquals(99L, engine.getGameSeed());
        String first = engine.startSearch(START, moves("e2e4"), false, 25).await().getMove();
        engine.newGame();
        assertTrue(engine.getGameSeed() != 99L);
        engine.setGameSeed(99);
        assertEquals(first, engine.startSearch(START, moves("e2e4"), false, 25).await().getMove());
    }

    @Test
    public void reportsItsVersion() {
        assertNotNull(RivalEngine.engineVersion());
        assertTrue(RivalEngine.engineVersion().matches("\\d+\\.\\d+\\.\\d+.*"));
    }

    @Test
    public void anInternalFailureIsAnExecutionException() {
        // No input makes the engine fail; this only pins the declared type of await().
        try {
            engine.startSearch(START, moves(), false, 25).await();
        } catch (ExecutionException | InterruptedException e) {
            fail(e.toString());
        }
    }
}
