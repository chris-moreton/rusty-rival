package com.netsensia.rivalchess.book;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;

/**
 * A Polyglot opening book held in memory, as in the Java engine's
 * {@code com.netsensia.rivalchess.book.PolyglotBook}. A book is immutable: one book can be shared
 * by several engines and threads.
 */
public final class PolyglotBook implements AutoCloseable {
    static {
        System.loadLibrary("rusty_rival_ffi");
    }

    /** How to choose between several book moves. */
    public enum Selection {
        /** At random, in proportion to each move's weight. */
        WEIGHTED_RANDOM,
        /** Always the move with the highest weight. */
        BEST
    }

    /** One book move and its Polyglot weight. */
    public static final class Entry {
        private final String move;
        private final int weight;

        public Entry(String move, int weight) {
            this.move = move;
            this.weight = weight;
        }

        public String getMove() { return move; }

        public int getWeight() { return weight; }

        @Override
        public String toString() { return move + " (" + weight + ")"; }
    }

    private static PolyglotBook bundled;

    /** The native book; 0 once closed. Engines that use the book hold their own reference to it. */
    private long handle;

    private PolyglotBook(long handle) {
        this.handle = handle;
    }

    /** The book bundled with the engine (Rival's own Lichess book), loaded once and shared. */
    public static synchronized PolyglotBook loadDefault() throws IOException {
        if (bundled == null) bundled = new PolyglotBook(nativeBundled());
        return bundled;
    }

    /** Reads a Polyglot book. Throws IllegalArgumentException if the data is not a sorted Polyglot book. */
    public static PolyglotBook load(InputStream input) throws IOException {
        try (InputStream in = input) {
            ByteArrayOutputStream out = new ByteArrayOutputStream();
            byte[] buffer = new byte[64 * 1024];
            int read;
            while ((read = in.read(buffer)) >= 0) out.write(buffer, 0, read);
            return fromBytes(out.toByteArray());
        }
    }

    public static PolyglotBook load(File file) throws IOException {
        return load(new FileInputStream(file));
    }

    /** Throws IllegalArgumentException if the data is not a sorted Polyglot book. */
    public static PolyglotBook fromBytes(byte[] data) {
        if (data == null) throw new NullPointerException("data");
        return new PolyglotBook(nativeFromBytes(data));
    }

    /** The number of entries. */
    public synchronized int getSize() {
        return nativeSize(nativeHandle());
    }

    /** The book moves for a position, highest weight first; IllegalArgumentException for a bad FEN. */
    public synchronized List<Entry> movesFor(String fen) {
        String[] flat = nativeMovesFor(nativeHandle(), fen);
        List<Entry> entries = new ArrayList<>(flat.length / 2);
        for (int i = 0; i + 1 < flat.length; i += 2) entries.add(new Entry(flat[i], Integer.parseInt(flat[i + 1])));
        return Collections.unmodifiableList(entries);
    }

    /**
     * Internal, for {@code RivalEngine}: the native handle. Call it holding this book's monitor.
     * Not part of the Java engine's API.
     */
    public synchronized long nativeHandle() {
        if (handle == 0) throw new IllegalStateException("The book is closed");
        return handle;
    }

    /**
     * Frees this book's memory. Engines already using it keep their own reference, so they go on
     * using it. Closing again does nothing; {@link #loadDefault()}'s shared book ignores close.
     */
    @Override
    public synchronized void close() {
        if (handle != 0 && this != bundled) {
            nativeFree(handle);
            handle = 0;
        }
    }

    /** A fallback only: an unclosed book is freed when it is collected. */
    @SuppressWarnings("deprecation")
    @Override
    protected void finalize() throws Throwable {
        try {
            close();
        } finally {
            super.finalize();
        }
    }

    private static native long nativeBundled();

    private static native long nativeFromBytes(byte[] data);

    private static native void nativeFree(long handle);

    private static native int nativeSize(long handle);

    private static native String[] nativeMovesFor(long handle, String fen);
}
