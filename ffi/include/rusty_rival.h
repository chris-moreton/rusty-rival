/*
 * Rusty Rival: the C ABI of the engine library (NET-2205).
 *
 * The single source of the iOS framework: the Swift package in apple/ wraps it.
 * Implemented in ffi/src/c_api.rs; keep the two in step.
 *
 * Rules every function keeps:
 * - No panic crosses this boundary: a failure inside is reported as RR_INTERNAL.
 * - Errors go to an optional RrError* out-parameter (may be NULL): code RR_OK on
 *   success, otherwise an RR_* code and a message to free with rr_error_clear.
 * - Strings and arrays the library returns belong to the caller: free them with
 *   the matching rr_*_clear / rr_*_free function. Strings passed in are UTF-8
 *   and are only borrowed for the call.
 * - An engine may be used from any thread, but only one search runs at a time:
 *   while it runs, every other engine call fails with RR_BUSY.
 * - A search's callback is called exactly once, on the search's worker thread,
 *   if and only if rr_engine_start_search returned a request id (> 0). Its
 *   pointers are valid only during the call; the context pointer must be usable
 *   from that thread.
 */
#ifndef RUSTY_RIVAL_H
#define RUSTY_RIVAL_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Error codes. */
#define RR_OK 0
#define RR_INVALID_FEN 1
#define RR_ILLEGAL_MOVE 2
#define RR_INVALID_ARGUMENT 3
#define RR_BUSY 4
#define RR_INTERNAL 5

/* Search status. */
#define RR_STATUS_MOVE 0
#define RR_STATUS_STOPPED 1
#define RR_STATUS_NO_LEGAL_MOVE 2

/* Game state, in the Java facade's order of precedence. */
#define RR_STATE_PLAYING 0
#define RR_STATE_CHECK 1
#define RR_STATE_CHECKMATE 2
#define RR_STATE_STALEMATE 3
#define RR_STATE_THREEFOLD 4
#define RR_STATE_FIFTY_MOVE 5
#define RR_STATE_INSUFFICIENT_MATERIAL 6

/* Book selection. */
#define RR_BOOK_WEIGHTED_RANDOM 0
#define RR_BOOK_BEST 1

/* Game result for ratings, from the player's side. */
#define RR_RESULT_LOSS 0
#define RR_RESULT_DRAW 1
#define RR_RESULT_WIN 2

typedef struct RrEngine RrEngine;
typedef struct RrBook RrBook;

typedef struct RrError {
    int32_t code;
    char *message;
} RrError;

typedef struct RrSearchResult {
    int32_t status;     /* RR_STATUS_* */
    char *uci_move;     /* lower-case UCI, or NULL */
    int64_t nodes;
    int32_t depth;      /* deepest completed iteration */
    int64_t elapsed_ms;
    char *score;        /* "cp 38", "mate 2", "mate -3", or NULL */
    bool is_book_move;
} RrSearchResult;

typedef struct RrPosition {
    char *fen;
    char **legal_moves;
    size_t legal_move_count;
    int32_t state;      /* RR_STATE_* */
} RrPosition;

typedef struct RrBookMove {
    char *uci_move;
    int32_t weight;
} RrBookMove;

/* result on success, error otherwise (the other is NULL). */
typedef void (*RrSearchCallback)(void *context, const RrSearchResult *result, const RrError *error);

/* General. */
const char *rr_engine_version(void); /* static: do not free */
void rr_error_clear(RrError *error);
void rr_search_result_clear(RrSearchResult *result);
void rr_position_clear(RrPosition *position);

/* Engine. */
RrEngine *rr_engine_new(int32_t hash_mb, RrError *error); /* hash 1..1024 MiB (16: the calibrated Hash); NULL on failure */
void rr_engine_free(RrEngine *engine);                    /* stops any search */
bool rr_engine_set_strength_elo(const RrEngine *engine, int32_t elo, RrError *error); /* 400..2800 */
bool rr_engine_clear_strength_limit(const RrEngine *engine, RrError *error);
bool rr_engine_new_game(const RrEngine *engine, RrError *error);       /* call for each game */
uint64_t rr_engine_game_seed(const RrEngine *engine);                    /* log it to replay a game */
bool rr_engine_set_game_seed(const RrEngine *engine, uint64_t seed, RrError *error);
bool rr_engine_set_opening_book(const RrEngine *engine, const RrBook *book, RrError *error); /* NULL removes */
bool rr_engine_set_opening_book_enabled(const RrEngine *engine, bool enabled, RrError *error);
bool rr_engine_is_opening_book_active(const RrEngine *engine);
bool rr_engine_set_opening_book_min_elo(const RrEngine *engine, int32_t elo, RrError *error);
bool rr_engine_set_opening_book_selection(const RrEngine *engine, int32_t selection, RrError *error);
bool rr_engine_inspect_position(const RrEngine *engine, const char *fen, const char *const *moves, size_t move_count,
                                bool chess960, RrPosition *out, RrError *error);
/* Returns the request id (> 0), or 0 on failure. move_time_ms 25..3600000. */
int64_t rr_engine_start_search(const RrEngine *engine, const char *fen, const char *const *moves, size_t move_count,
                               bool chess960, int64_t move_time_ms, RrSearchCallback callback, void *context,
                               RrError *error);
void rr_engine_stop(const RrEngine *engine, int64_t request_id);

/* Opening books. */
RrBook *rr_book_bundled(void);
RrBook *rr_book_from_bytes(const uint8_t *data, size_t length, RrError *error);
void rr_book_free(RrBook *book);
size_t rr_book_size(const RrBook *book);
bool rr_book_moves_for(const RrBook *book, const char *fen, RrBookMove **out, size_t *count, RrError *error);
void rr_book_moves_free(RrBookMove *moves, size_t count);

/* Player rating. */
double rr_rating_update(double player, int32_t opponent, int32_t result, int32_t games_already_rated, RrError *error);
int32_t rr_rating_opponent_elo(double player, int32_t offset, RrError *error);

#ifdef __cplusplus
}
#endif

#endif /* RUSTY_RIVAL_H */
