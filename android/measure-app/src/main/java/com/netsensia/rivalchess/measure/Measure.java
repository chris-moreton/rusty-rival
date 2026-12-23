package com.netsensia.rivalchess.measure;

import android.os.Build;
import android.os.Debug;
import android.os.SystemClock;

import com.netsensia.rivalchess.api.RivalEngine;

import java.io.BufferedReader;
import java.io.FileReader;
import java.util.Collections;
import java.util.List;
import java.util.Locale;

/**
 * The measurements (NET-2204/2205 real-device step). The same positions and steps as the iOS
 * app (apple/RivalMeasure.swiftpm), so the two phones' results compare directly.
 */
final class Measure {
    /** Opening, middlegame, tactical and endgame positions (from the engine's bench set). */
    static final String[] FENS = {
        "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
        "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
        "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1",
        "r3k2r/Pppp1ppp/1b3nbN/nP6/BBP1P3/q4N2/Pp1P2PP/R2Q1RK1 w kq - 0 1",
        "2r3k1/pp2bppp/4pn2/3q4/3P4/2N1PN2/PP3PPP/2RQ1RK1 b - - 0 1",
        "r1bqk2r/1ppp1ppp/p1n2n2/2b1p3/B3P3/2N2N2/PPPP1PPP/R1BQ1RK1 w kq - 0 1",
        "8/7R/1pqp1k2/p3p3/P1n1P3/1Q3P2/2Pr4/1KB5 w - - 2 42",
        "8/8/8/8/5kp1/P7/8/1K1N4 w - - 0 1",
    };
    static final int[] LEVELS = {400, 1200, 2000, 2800};
    static final int FULL_STRENGTH_MS = 1000;

    interface Progress {
        void line(String text);
    }

    private static final List<String> NO_MOVES = Collections.emptyList();

    static String run(Progress progress) throws Exception {
        StringBuilder out = new StringBuilder();
        Progress both = text -> {
            out.append(text).append('\n');
            progress.line(text);
        };
        long started = SystemClock.elapsedRealtime();
        both.line("Rival measure (Android)");
        both.line("device: " + Build.MANUFACTURER + " " + Build.MODEL + ", Android " + Build.VERSION.RELEASE
                + " (API " + Build.VERSION.SDK_INT + "), ABI " + Build.SUPPORTED_ABIS[0]
                + ", cores " + Runtime.getRuntime().availableProcessors());
        both.line("peak_rss_before_kb: " + peakRssKb());

        // The first engine's construction, which also loads the native library
        // (once per process). Not the app's own process start.
        long t0 = SystemClock.elapsedRealtimeNanos();
        RivalEngine engine = new RivalEngine();
        long cold = SystemClock.elapsedRealtimeNanos() - t0;
        both.line("engine: " + RivalEngine.engineVersion());
        both.line(String.format(Locale.ROOT, "first_engine_construction_ms: %.1f (loads the native library)", cold / 1e6));
        both.line("peak_rss_after_construction_kb: " + peakRssKb());

        try {
            // First search: full strength, 1 s, from the start position.
            t0 = SystemClock.elapsedRealtimeNanos();
            RivalEngine.Result first = engine.startSearch(FENS[0], NO_MOVES, false, FULL_STRENGTH_MS).await();
            long firstWall = SystemClock.elapsedRealtimeNanos() - t0;
            both.line(String.format(Locale.ROOT, "first_search: wall %.0f ms, engine %d ms, depth %d, nodes %d, move %s",
                    firstWall / 1e6, first.getElapsedMillis(), first.getDepth(), first.getNodes(), first.getMove()));
            // One engine, one search, no newGame yet: the memory one engine needs.
            both.line("peak_rss_one_engine_kb: " + peakRssKb() + " (one engine after a full-strength search)");

            // Full strength: nodes per second over the position set.
            long nodes = 0;
            long millis = 0;
            for (int i = 0; i < FENS.length; i++) {
                engine.newGame();
                RivalEngine.Result r = engine.startSearch(FENS[i], NO_MOVES, false, FULL_STRENGTH_MS).await();
                nodes += r.getNodes();
                millis += r.getElapsedMillis();
                both.line(String.format(Locale.ROOT, "full_strength[%d]: depth %d, nodes %d, %d ms, %s", i, r.getDepth(),
                        r.getNodes(), r.getElapsedMillis(), r.getMove()));
            }
            both.line(String.format(Locale.ROOT, "full_strength_nps: %d (%d nodes in %d ms)", nodes * 1000 / Math.max(1, millis), nodes, millis));
            both.line("peak_rss_after_full_strength_kb: " + peakRssKb() + " (newGame builds a fresh search state each time)");

            // Levels: a level is a node budget, so its time per move is what the phone takes.
            for (int elo : LEVELS) {
                engine.newGame();
                engine.setStrengthElo(elo);
                long wall = 0;
                long levelNodes = 0;
                long maxWall = 0;
                for (String fen : FENS) {
                    t0 = SystemClock.elapsedRealtimeNanos();
                    RivalEngine.Result r = engine.startSearch(fen, NO_MOVES, false, FULL_STRENGTH_MS).await();
                    long w = SystemClock.elapsedRealtimeNanos() - t0;
                    wall += w;
                    maxWall = Math.max(maxWall, w);
                    levelNodes += r.getNodes();
                }
                both.line(String.format(Locale.ROOT, "level_%d: mean %.1f ms, max %.1f ms, mean nodes %d", elo,
                        wall / 1e6 / FENS.length, maxWall / 1e6, levelNodes / FENS.length));
            }
            engine.clearStrengthLimit();
            both.line("peak_rss_after_levels_kb: " + peakRssKb() + " (levels follow the provisional Elo table)");
        } finally {
            engine.close();
        }

        // A second engine's construction, last, so the peaks above are one engine's.
        t0 = SystemClock.elapsedRealtimeNanos();
        RivalEngine second = new RivalEngine();
        long warm = SystemClock.elapsedRealtimeNanos() - t0;
        second.close();
        both.line(String.format(Locale.ROOT, "second_engine_construction_ms: %.1f", warm / 1e6));
        both.line("peak_rss_kb: " + peakRssKb() + " (whole process, VmHWM, at the end)");
        both.line("native_heap_kb: " + Debug.getNativeHeapSize() / 1024);
        both.line(String.format(Locale.ROOT, "total_s: %.1f", (SystemClock.elapsedRealtime() - started) / 1000.0));
        both.line("done");
        return out.toString();
    }

    /** The process's peak resident set (VmHWM), in kB; -1 if unreadable. */
    static long peakRssKb() {
        try (BufferedReader r = new BufferedReader(new FileReader("/proc/self/status"))) {
            String line;
            while ((line = r.readLine()) != null) {
                if (line.startsWith("VmHWM:")) return Long.parseLong(line.replaceAll("[^0-9]", ""));
            }
        } catch (Exception ignored) {
            // fall through
        }
        return -1;
    }

    private Measure() {
    }
}
