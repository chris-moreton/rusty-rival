/*
 * The C ABI (ffi/include/rusty_rival.h) from C, on any host: the shared test
 * plan's cases that the Swift and Java tests also run (NET-2205). Build and run
 * with ffi/tests/c/run.sh.
 */
#include "rusty_rival.h"

#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

static int failures = 0;
#define CHECK(cond)                                                                \
    do {                                                                           \
        if (!(cond)) {                                                             \
            fprintf(stderr, "FAILED %s:%d: %s\n", __FILE__, __LINE__, #cond);    \
            failures++;                                                            \
        }                                                                          \
    } while (0)

static const char *START = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";

/* A search waiter: the callback copies the result and signals. */
typedef struct {
    pthread_mutex_t lock;
    pthread_cond_t done_cond;
    int done;
    int status;
    int error_code;
    char move[16];
    char score[32];
    int64_t nodes;
    int32_t depth;
    bool book;
    pthread_t thread;
} Waiter;

static void waiter_init(Waiter *w) {
    memset(w, 0, sizeof *w);
    pthread_mutex_init(&w->lock, NULL);
    pthread_cond_init(&w->done_cond, NULL);
    w->status = -1;
}

static void on_done(void *context, const RrSearchResult *result, const RrError *error) {
    Waiter *w = context;
    pthread_mutex_lock(&w->lock);
    if (result) {
        w->status = result->status;
        if (result->uci_move) snprintf(w->move, sizeof w->move, "%s", result->uci_move);
        if (result->score) snprintf(w->score, sizeof w->score, "%s", result->score);
        w->nodes = result->nodes;
        w->depth = result->depth;
        w->book = result->is_book_move;
    } else {
        w->error_code = error->code;
    }
    w->thread = pthread_self();
    w->done = 1;
    pthread_cond_broadcast(&w->done_cond);
    pthread_mutex_unlock(&w->lock);
}

static void waiter_wait(Waiter *w) {
    pthread_mutex_lock(&w->lock);
    while (!w->done) pthread_cond_wait(&w->done_cond, &w->lock);
    pthread_mutex_unlock(&w->lock);
}

static int64_t search(RrEngine *e, Waiter *w, const char *fen, const char *const *moves, size_t n, bool chess960,
                      int64_t ms) {
    waiter_init(w);
    RrError err = {0};
    int64_t id = rr_engine_start_search(e, fen, moves, n, chess960, ms, on_done, w, &err);
    if (id == 0) {
        fprintf(stderr, "start failed: %d %s\n", err.code, err.message ? err.message : "");
        rr_error_clear(&err);
    }
    return id;
}

static int contains(const RrPosition *p, const char *move) {
    for (size_t i = 0; i < p->legal_move_count; i++)
        if (strcmp(p->legal_moves[i], move) == 0) return 1;
    return 0;
}

static void test_search_and_inspect(RrEngine *e) {
    Waiter w;
    CHECK(search(e, &w, START, NULL, 0, false, 300) > 0);
    waiter_wait(&w);
    CHECK(w.status == RR_STATUS_MOVE);
    CHECK(w.depth > 1 && w.nodes > 256);
    CHECK(strncmp(w.score, "cp ", 3) == 0);
    CHECK(!pthread_equal(w.thread, pthread_self()));

    RrPosition p;
    RrError err = {0};
    CHECK(rr_engine_inspect_position(e, START, NULL, 0, false, &p, &err));
    CHECK(p.legal_move_count == 20 && p.state == RR_STATE_PLAYING);
    CHECK(contains(&p, w.move));
    rr_position_clear(&p);
}

static void test_stop_and_busy(RrEngine *e) {
    for (int i = 0; i < 5; i++) {
        Waiter w, w2;
        int64_t id = search(e, &w, START, NULL, 0, false, 30000);
        CHECK(id > 0);
        RrError err = {0};
        CHECK(!rr_engine_new_game(e, &err) && err.code == RR_BUSY);
        rr_error_clear(&err);
        CHECK(rr_engine_start_search(e, START, NULL, 0, false, 100, on_done, &w2, &err) == 0 && err.code == RR_BUSY);
        rr_error_clear(&err);
        rr_engine_stop(e, id);
        waiter_wait(&w);
        CHECK(w.status == RR_STATUS_STOPPED && w.move[0] == 0);
        const char *e4[] = {"e2e4"};
        CHECK(search(e, &w2, START, e4, 1, false, 60) > 0);
        rr_engine_stop(e, id); /* the old id: must not touch the new search */
        waiter_wait(&w2);
        CHECK(w2.status == RR_STATUS_MOVE);
    }
}

static void test_validation_and_states(RrEngine *e) {
    RrPosition p;
    RrError err = {0};
    const char *cycle[] = {"g1f3", "g8f6", "f3g1", "f6g8", "g1f3", "g8f6", "f3g1", "f6g8"};
    CHECK(rr_engine_inspect_position(e, START, cycle, 8, false, &p, &err));
    CHECK(p.state == RR_STATE_THREEFOLD);
    CHECK(strstr(p.fen, " 8 5") != NULL);
    rr_position_clear(&p);

    const char *bad[] = {"g1f3", "a1a8"};
    CHECK(!rr_engine_inspect_position(e, START, bad, 2, false, &p, &err) && err.code == RR_ILLEGAL_MOVE);
    CHECK(err.message && strcmp(err.message, "Illegal move at ply 2: a1a8") == 0);
    rr_error_clear(&err);
    CHECK(!rr_engine_inspect_position(e, "bad fen", NULL, 0, false, &p, &err) && err.code == RR_INVALID_FEN);
    rr_error_clear(&err);
    CHECK(!rr_engine_set_strength_elo(e, 399, &err) && err.code == RR_INVALID_ARGUMENT);
    rr_error_clear(&err);
    Waiter w;
    CHECK(rr_engine_start_search(e, START, NULL, 0, false, 24, on_done, &w, &err) == 0 && err.code == RR_INVALID_ARGUMENT);
    rr_error_clear(&err);

    CHECK(rr_engine_inspect_position(e, "7k/6Q1/5K2/8/8/8/8/8 b - - 0 1", NULL, 0, false, &p, &err));
    CHECK(p.state == RR_STATE_CHECKMATE && p.legal_move_count == 0 && p.legal_moves == NULL);
    rr_position_clear(&p);
    CHECK(search(e, &w, "7k/5Q2/6K1/8/8/8/8/8 b - - 0 1", NULL, 0, false, 100) > 0);
    waiter_wait(&w);
    CHECK(w.status == RR_STATUS_NO_LEGAL_MOVE && w.move[0] == 0);

    const char *castle[] = {"f1h1"};
    CHECK(rr_engine_inspect_position(e, "4k3/8/8/8/8/8/8/5K1R w H - 0 1", castle, 1, true, &p, &err));
    CHECK(strcmp(p.fen, "4k3/8/8/8/8/8/8/5RK1 b - - 1 1") == 0);
    rr_position_clear(&p);
}

static void test_book(RrEngine *e) {
    RrBook *bundled = rr_book_bundled();
    CHECK(bundled && rr_book_size(bundled) > 1000);
    RrBookMove *moves;
    size_t n;
    RrError err = {0};
    CHECK(rr_book_moves_for(bundled, START, &moves, &n, &err) && n == 4);
    CHECK(strcmp(moves[0].uci_move, "e2e4") == 0 && moves[0].weight > 0);
    rr_book_moves_free(moves, n);
    CHECK(!rr_engine_is_opening_book_active(e));
    CHECK(rr_engine_set_opening_book(e, bundled, &err));
    rr_book_free(bundled); /* the engine keeps its own reference */
    CHECK(rr_engine_is_opening_book_active(e));
    Waiter w;
    CHECK(search(e, &w, START, NULL, 0, false, 100) > 0);
    waiter_wait(&w);
    CHECK(w.book && w.nodes == 0 && w.score[0] == 0);
    CHECK(rr_engine_set_opening_book_enabled(e, false, &err));
    CHECK(search(e, &w, START, NULL, 0, false, 100) > 0);
    waiter_wait(&w);
    CHECK(!w.book);
    uint8_t junk[3] = {1, 2, 3};
    CHECK(rr_book_from_bytes(junk, 3, &err) == NULL && err.code == RR_INVALID_ARGUMENT);
    rr_error_clear(&err);
    CHECK(rr_engine_set_opening_book(e, NULL, &err));
}

static void test_game_seed(RrEngine *e) {
    RrError err = {0};
    CHECK(rr_engine_set_game_seed(e, 12345, &err));
    CHECK(rr_engine_game_seed(e) == 12345);
    CHECK(rr_engine_new_game(e, &err));
    CHECK(rr_engine_game_seed(e) != 12345);
}

static void test_rating(void) {
    RrError err = {0};
    CHECK(rr_rating_update(600, 600, RR_RESULT_WIN, 0, &err) == 632.0);
    CHECK(rr_rating_opponent_elo(600.4, 0, &err) == 600);
    CHECK(rr_rating_opponent_elo(2700, 200, &err) == 2800);
    CHECK(rr_rating_update(600, 600, 7, 0, &err) == 600 && err.code == RR_INVALID_ARGUMENT);
    rr_error_clear(&err);
    CHECK(rr_rating_update(600, 600, RR_RESULT_LOSS, -5, &err) == 600 && err.code == RR_INVALID_ARGUMENT);
    rr_error_clear(&err);
}

static void test_free_while_searching(void) {
    RrError err = {0};
    RrEngine *e = rr_engine_new(8, &err);
    CHECK(e != NULL);
    Waiter w;
    CHECK(search(e, &w, START, NULL, 0, false, 3600000) > 0);
    struct timespec a, b;
    clock_gettime(CLOCK_MONOTONIC, &a);
    rr_engine_free(e);
    waiter_wait(&w); /* the callback still comes, once */
    clock_gettime(CLOCK_MONOTONIC, &b);
    CHECK(w.status == RR_STATUS_MOVE);
    CHECK(b.tv_sec - a.tv_sec < 3);
}

int main(void) {
    RrError err = {0};
    CHECK(rr_engine_new(0, &err) == NULL && err.code == RR_INVALID_ARGUMENT);
    rr_error_clear(&err);
    RrEngine *e = rr_engine_new(8, &err);
    CHECK(e != NULL && err.code == RR_OK);
    printf("Rusty Rival %s\n", rr_engine_version());
    test_search_and_inspect(e);
    test_stop_and_busy(e);
    test_validation_and_states(e);
    test_book(e);
    test_rating();
    test_game_seed(e);
    rr_engine_free(e);
    test_free_while_searching();
    if (failures) {
        fprintf(stderr, "%d check(s) failed\n", failures);
        return 1;
    }
    printf("C ABI: all checks passed\n");
    return 0;
}
