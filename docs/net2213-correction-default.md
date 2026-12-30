# NET-2213 A04 release defaults and multiple threads

Parent: 24a7317, the frozen correction candidate. This child makes `CorrectionMode=all` and `CorrectionQsearch=true` the library and advertised UCI defaults. Options `off`, `pawn`, `all` and both qsearch values remain available. The default constructor allocates the same zeroed learner as explicitly enabling all + qsearch. No formula, key, update predicate, search consumer or worker policy changes. The package version is unchanged; tagging, merging and publishing are outside this commit.

The owner reports 4,000 confirmation games at 10+0.1, one thread, +36.6 Elo [29.8, 43.5], no forfeits; the post-run audit is pending at delivery. These results do not qualify multi-thread or ponder strength.

## Ownership and persistence

`SearchState::clone_using` calls `self.correction.clone()` (`src/types.rs`). `Correction`, its boxed `Learner`, its nested vectors and continuation vector implement deep `Clone`. Each worker gets independent storage and the same master snapshot. There is no shared correction Arc, atomic update or shared-table contention. TT and pawn cache remain shared as before; helpers may affect the main search through that existing TT, not through correction-table writes.

For every ordinary asynchronous UCI `go`, `cmd_go` first joins the previous search, then makes one worker clone for each requested thread, including thread 0. It spawns each worker after constructing its clone. The master correction tables are not mutated by those workers. On join, only `WorkerResult::Main` is passed to `absorb_learned_tables`. `Correction::absorb` swaps the boxed learner into the master (constant-time pointer exchange) if epoch, mode and qsearch agree. Helper correction learning is discarded.

`WorkerBuffers` retains the legacy history/correction storage and NNUE stacks, but **not this new learner**. Thus even a warm, recycled worker deep-copies the new correction arrays on every go. `WorkerBuffers::take` drops the unused learner; after absorption that is the former master learner for thread 0. This is the already-tested candidate policy, unchanged by making it default. A future allocation-reuse optimization should preserve copy-from-master semantics and be checked separately.

`ucinewgame` joins first, then clears correction tables and advances their epoch. Reconfiguring mode or qsearch also clears the learner; stale returned state cannot replace a different epoch/configuration, and the whole learned-table absorption is refused on incompatibility. Reducing Threads truncates the existing allocation pool; the next go creates exactly the selected number of private learners. Increasing Threads likewise copies the current master, not old helper learning. Set options while idle for reproducible matches. `begin_root` refreshes keys and clears move/key stacks for each new root; no previous root's continuation context is carried.

A non-UCI library caller searching directly on one `SearchState`, including ordinary bench's synchronous path, does not take the per-go UCI worker clone. Calling `SearchState::clone` explicitly does deep-copy correction, regardless of caller.

## Deterministic storage and copy cost (not a speed measurement)

All mode's i16 payload per state is:

- Four side-banked tables: 4 × 2 × 65,536 × 2 bytes = 1,048,576 bytes.
- One continuation table, used for both 2- and 4-ply contexts: 768 × 768 × 2 bytes = 1,179,648 bytes.
- Total: **2,228,224 bytes = 2.125 MiB**. Two contexts do not mean two continuation allocations.

| UCI Threads | New correction payload copied per go | Master + live worker payload |
|---:|---:|---:|
| 1 | 2.125 MiB | 4.250 MiB |
| 4 | 8.500 MiB | 10.625 MiB |
| 8 | 17.000 MiB | 19.125 MiB |
| 16 | 34.000 MiB | 36.125 MiB |
| 256 | 544.000 MiB | 546.125 MiB |

These totals exclude vector/box metadata, allocator rounding, key/move stacks, legacy tables, NNUE, TT, thread stacks and the rest of the engine. A complete payload copy has that many source bytes read and destination bytes written: e.g. 16 threads entails 34 MiB read plus 34 MiB written, not a claim about physical memory-bus traffic or milliseconds. All mode normally has seven heap allocations for the boxed learner, outer vector, four table buffers and continuation buffer, plus any nonempty stacks. Private copies add O(Threads) launch work and resident memory. Lookup/update work is local, constant-sized; there is no new per-node synchronization.

UCI's deadlines are calculated before clone/spawn, so this launch work consumes the available clock. Helpers are spawned progressively, so later helpers have less time left. The old UCI comment calling clone overhead minimal is not performance evidence. Do not infer wall-clock overhead from the synchronous bench or assume the one-thread gain transfers to 16 threads + ponder.

No new timing or multi-thread game run was performed for this default change. Runtime cost above one thread remains unmeasured here. A later separately authorized check should measure go-to-first-info / bestmove and clone allocation/copy time at 1/4/16 threads, cold and recycled, plus peak RSS and fixed-work throughput against the *explicitly configured* parent. This child should behave like that same all+qsearch parent; comparing it against off measures the subsystem as well as the default change.

## Existing correctness coverage

The release suite includes private clone isolation, master-only absorption, stale epoch rejection, recycled-worker synchronization, null context barriers, incremental keys and special moves. NET-372 tests exercise UCI joins at 1, 2 and 8 threads. Those are lifecycle/correctness tests, not a scalability or Elo qualification. The new default test checks allocation, nonzero learning, UCI declarations and every retained mode switch. Existing ignored tests remain ignored; the delivery records any fixture that must explicitly select the legacy learner.

## Default-dependent fixtures

The retained-root-fail-high regression uses the same FEN and every original assertion, but its node cap moves from 230,000 to 75,000: at the new default the earlier cap completes the retry. A 10k-step diagnostic found the strict Kb3-over-completed-Kb5 condition at 70k and 80k, not 60k or 90k; the new midpoint is checked by the test. This is a test trigger update, not a search-rule change.

The 168-row cross-platform strength golden table is regenerated under all + qsearch. Desktop and no-default-features x86 output must agree byte-for-byte. Forty-one rows change; the fixed positions, rungs, seeds, budgets, selector and assertions remain unchanged. The existing architecture workflow must check the new table on ARM as usual; no ARM or Mac execution is claimed here. Determinism fixtures do not recalibrate public Elo: the level parameters are untouched and their strength under the new search is not measured by these tests.
