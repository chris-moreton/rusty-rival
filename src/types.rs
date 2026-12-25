use crate::engine_constants::{
    CORRECTION_HISTORY_SIZE, HASH_ENTRY_BYTES, MAX_DEPTH, MAX_QUIESCE_DEPTH, NUM_KILLER_MOVES, NUM_PAWN_HASH_ENTRIES,
};
use crate::move_constants::{BK_CASTLE, BQ_CASTLE, CASTLE_RIGHT_MASKS, START_POS, WK_CASTLE, WQ_CASTLE};
use crate::nnue;
use arrayvec::ArrayVec;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Instant;

pub type Square = i8;
pub type Bitboard = u64;
pub type Move = u32;
pub const MAX_MOVES: usize = 256;
pub type MoveList = ArrayVec<Move, MAX_MOVES>;
pub type MagicMovesArray = [[Bitboard; 4096]; 64];
pub type Mover = i8;
pub type Bound = Score;
pub type Window = (Bound, Bound);
pub type Score = i32;
pub type HashLock = u128;
pub type HashIndex = u32;

#[repr(u8)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StopReason {
    None = 0,
    Predictor = 1,
    MaxSoft = 2,
    HardDeadline = 3,
    External = 4,
    NodeLimit = 5,
    SoftDeadline = 6,
}

pub fn set_stop_reason(reason: &AtomicU8, value: StopReason) {
    let _ = reason.compare_exchange(StopReason::None as u8, value as u8, Ordering::Relaxed, Ordering::Relaxed);
}
/// Lockless shared transposition table.
///
/// Each entry is three relaxed AtomicU64 words: two data words plus a
/// checksum word (`key ^ data1 ^ data2`, where key is the high 64 bits of
/// the 128-bit zobrist lock - the low bits pick the index). A torn read or
/// write makes the checksum mismatch on probe, so racing threads can never
/// smuggle a foreign move, score or bound through: no locks, no UB, and no
/// need to trust unverified entries.
pub struct SharedHashTable {
    data: Box<[[AtomicU64; 3]]>,
    num_entries: usize,
    version: AtomicU32,
}

const HASH_WORD_CHECK: usize = 0;
const HASH_WORD_MOVE_SCORE: usize = 1; // mv in low 32 bits, score in high 32
const HASH_WORD_META: usize = 2; // height 0..8, bound 8..10, version 16..48, static_eval 48..64

/// Sentinel stored in the static-eval field when no static eval is known.
/// `i16::MIN` is unreachable as a real eval, so it doubles as "absent" without
/// costing an extra bit. Entries written before this field existed decode as 0,
/// which is a legal eval - hence the version check on read is *not* enough on
/// its own and every writer must set the field explicitly.
pub const STATIC_EVAL_NONE: Score = i16::MIN as Score;

#[inline(always)]
fn hash_entry_key(lock: HashLock) -> u64 {
    (lock >> 64) as u64
}

impl SharedHashTable {
    /// Create a new hash table with the default size
    pub fn new() -> Self {
        Self::new_with_mb(128) // Default 128 MB
    }

    /// Create a new hash table with specified size in megabytes
    pub fn new_with_mb(mb: usize) -> Self {
        let raw_entries = ((mb * 1024 * 1024) / HASH_ENTRY_BYTES as usize).max(1);
        // Round DOWN to a power of two so the index can use a mask instead of a
        // modulo. `next_power_of_two() >> 1` gets this wrong when raw_entries is
        // already a power of two - it returns the value unchanged, then halves
        // it - throwing away half the requested memory. With 24-byte entries
        // that happens for Hash = 3*2^k MB: 3, 6, 12, 24, 48 and 96, the last
        // of which is the default (NET-374).
        let num_entries = 1usize << raw_entries.ilog2();
        Self::new_with_entries(num_entries)
    }

    /// Create a new hash table with specified number of entries (must be power of 2)
    pub fn new_with_entries(num_entries: usize) -> Self {
        debug_assert!(num_entries.is_power_of_two(), "Hash table size must be power of 2");
        let data: Vec<[AtomicU64; 3]> = std::iter::repeat_with(|| [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)])
            .take(num_entries)
            .collect();
        SharedHashTable {
            data: data.into_boxed_slice(),
            num_entries,
            version: AtomicU32::new(1),
        }
    }

    /// Get the number of entries in the hash table
    #[inline(always)]
    pub fn len(&self) -> usize {
        self.num_entries
    }

    /// Get the bitmask for indexing (num_entries - 1, since size is power of 2)
    #[inline(always)]
    pub fn mask(&self) -> u64 {
        (self.num_entries - 1) as u64
    }

    /// Check if the hash table is empty
    #[inline(always)]
    pub fn is_empty(&self) -> bool {
        self.num_entries == 0
    }

    /// Get the size of the hash table in megabytes
    pub fn size_mb(&self) -> usize {
        (self.num_entries * HASH_ENTRY_BYTES as usize) / (1024 * 1024)
    }

    /// Current search generation, shared by all threads (bumped once per `go`)
    #[inline(always)]
    pub fn version(&self) -> u32 {
        self.version.load(Ordering::Relaxed)
    }

    /// Advance the search generation - call once per `go`, from one thread
    pub fn bump_version(&self) {
        self.version.fetch_add(1, Ordering::Relaxed);
    }

    /// Permille of the table written during the current search generation,
    /// estimated from the first 1,000 slots, for `info hashfull` (NET-1244).
    /// Same sampling as Stockfish; entries left over from earlier searches
    /// do not count, so the figure says how much of the table this search
    /// has claimed rather than how much is merely non-zero.
    pub fn hashfull(&self) -> u32 {
        let sample = self.num_entries.min(1000);
        if sample == 0 {
            return 0;
        }
        let version = self.version();
        let used = (0..sample)
            .filter(|&index| {
                let (_, entry_version, occupied) = self.entry_meta(index);
                occupied && entry_version == version
            })
            .count();
        (used * 1000 / sample) as u32
    }

    /// Probe for the given lock. Returns the decoded entry only when the
    /// checksum confirms an untorn entry written for this exact lock.
    #[inline(always)]
    pub fn probe(&self, index: usize, lock: HashLock) -> Option<HashEntry> {
        self.probe_with_meta(index, lock).0
    }

    /// Read an entry and its replacement metadata from the same three words.
    /// Metadata is advisory even on a foreign key or checksum mismatch; only
    /// the checked entry may supply search bounds, moves or evaluations.
    #[inline(always)]
    pub fn probe_with_meta(&self, index: usize, lock: HashLock) -> (Option<HashEntry>, (u8, u32, bool)) {
        let words = &self.data[index];
        let check = words[HASH_WORD_CHECK].load(Ordering::Relaxed);
        let move_score = words[HASH_WORD_MOVE_SCORE].load(Ordering::Relaxed);
        let meta = words[HASH_WORD_META].load(Ordering::Relaxed);
        let entry_meta = (meta as u8, (meta >> 16) as u32, (check | move_score | meta) != 0);
        if check ^ move_score ^ meta != hash_entry_key(lock) || !entry_meta.2 {
            return (None, entry_meta);
        }
        let bound = match (meta >> 8) & 0x3 {
            0 => BoundType::Exact,
            1 => BoundType::Lower,
            _ => BoundType::Upper,
        };
        (
            Some(HashEntry {
                score: (move_score >> 32) as u32 as Score,
                version: (meta >> 16) as u32,
                height: meta as u8,
                mv: move_score as u32 as Move,
                bound,
                lock,
                static_eval: (meta >> 48) as u16 as i16 as Score,
            }),
            entry_meta,
        )
    }

    /// Height/version/occupancy of whatever occupies the slot (no key check) -
    /// used for the replacement decision. Torn values only ever influence
    /// which entry gets overwritten, never correctness.
    #[inline(always)]
    pub fn entry_meta(&self, index: usize) -> (u8, u32, bool) {
        let words = &self.data[index];
        let check = words[HASH_WORD_CHECK].load(Ordering::Relaxed);
        let move_score = words[HASH_WORD_MOVE_SCORE].load(Ordering::Relaxed);
        let meta = words[HASH_WORD_META].load(Ordering::Relaxed);
        (meta as u8, (meta >> 16) as u32, (check | move_score | meta) != 0)
    }

    /// Encode and store an entry (entry.lock supplies the checksum key)
    #[inline(always)]
    pub fn store(&self, index: usize, entry: HashEntry) {
        let move_score = entry.mv as u64 | ((entry.score as u32 as u64) << 32);
        let bound_bits = match entry.bound {
            BoundType::Exact => 0u64,
            BoundType::Lower => 1u64,
            BoundType::Upper => 2u64,
        };
        // Clamp rather than wrap: a mate-magnitude eval would otherwise alias to
        // a small value and silently poison every pruning margin that reads it.
        let static_eval = entry.static_eval.clamp(i16::MIN as Score, i16::MAX as Score) as i16;
        let meta = entry.height as u64 | (bound_bits << 8) | ((entry.version as u64) << 16) | ((static_eval as u16 as u64) << 48);
        let words = &self.data[index];
        words[HASH_WORD_CHECK].store(hash_entry_key(entry.lock) ^ move_score ^ meta, Ordering::Relaxed);
        words[HASH_WORD_MOVE_SCORE].store(move_score, Ordering::Relaxed);
        words[HASH_WORD_META].store(meta, Ordering::Relaxed);
    }

    /// Prefetch a hash entry into CPU cache
    /// Call this after making a move to hide memory latency
    #[inline(always)]
    pub fn prefetch(&self, index: usize) {
        #[cfg(target_arch = "x86_64")]
        {
            use std::arch::x86_64::{_mm_prefetch, _MM_HINT_T0};
            unsafe {
                let ptr = &self.data[index] as *const [AtomicU64; 3] as *const i8;
                _mm_prefetch(ptr, _MM_HINT_T0);
                _mm_prefetch(&self.data[index][2] as *const AtomicU64 as *const i8, _MM_HINT_T0);
            }
        }
        #[cfg(target_arch = "x86")]
        {
            use std::arch::x86::{_mm_prefetch, _MM_HINT_T0};
            unsafe {
                let ptr = &self.data[index] as *const [AtomicU64; 3] as *const i8;
                _mm_prefetch(ptr, _MM_HINT_T0);
                _mm_prefetch(&self.data[index][2] as *const AtomicU64 as *const i8, _MM_HINT_T0);
            }
        }
        // No-op on other architectures (ARM, etc.)
        #[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
        {
            let _ = index;
        }
    }

    /// Clear the hash table (used by ucinewgame)
    pub fn clear(&self) {
        for words in self.data.iter() {
            words[HASH_WORD_CHECK].store(0, Ordering::Relaxed);
            words[HASH_WORD_MOVE_SCORE].store(0, Ordering::Relaxed);
            words[HASH_WORD_META].store(0, Ordering::Relaxed);
        }
        self.version.store(1, Ordering::Relaxed);
    }
}

impl Default for SharedHashTable {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for SharedHashTable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SharedHashTable({} entries, {} MB)", self.num_entries, self.size_mb())
    }
}

/// Pawn hash entry: two relaxed atomic words, `key ^ score` and `score`.
///
/// The previous version was a plain `{u64, i32}` written through an UnsafeCell
/// with non-atomic stores, justified by "data races just cause cache misses".
/// That was false, and it was UB (NET-374). Two writers interleaving could
/// leave writer A's key paired with writer B's score, and the reader would
/// then VERIFY that pair and return a wrong pawn score for a key it believes
/// it matched - silent eval corruption under Threads > 1, not a cache miss.
///
/// The XOR check is the same trick SharedHashTable uses: a torn pair fails
/// `key == word0 ^ word1` and simply reads as a miss.
#[derive(Default)]
pub struct PawnHashEntry {
    key_xor_score: AtomicU64,
    score: AtomicU64,
}

// Pawn hash table - smaller dedicated cache for pawn structure evaluation
pub struct PawnHashTable {
    data: Box<[PawnHashEntry]>,
}

impl PawnHashTable {
    pub fn new() -> Self {
        PawnHashTable {
            data: std::iter::repeat_with(PawnHashEntry::default)
                .take(NUM_PAWN_HASH_ENTRIES)
                .collect::<Vec<_>>()
                .into_boxed_slice(),
        }
    }

    #[inline(always)]
    pub fn get(&self, key: HashLock) -> Option<Score> {
        let index = (key as usize) % NUM_PAWN_HASH_ENTRIES;
        let key_lower = key as u64;
        let entry = &self.data[index];
        let check = entry.key_xor_score.load(Ordering::Relaxed);
        let score = entry.score.load(Ordering::Relaxed);
        // A torn write fails this and reads as a miss, which is correct and
        // costs only a recomputation
        if check ^ score == key_lower {
            Some(score as u32 as Score)
        } else {
            None
        }
    }

    #[inline(always)]
    pub fn set(&self, key: HashLock, score: Score) {
        let index = (key as usize) % NUM_PAWN_HASH_ENTRIES;
        let key_lower = key as u64;
        let score_bits = score as u32 as u64;
        let entry = &self.data[index];
        entry.key_xor_score.store(key_lower ^ score_bits, Ordering::Relaxed);
        entry.score.store(score_bits, Ordering::Relaxed);
    }

    #[inline(always)]
    pub fn prefetch(&self, key: HashLock) {
        let index = (key as usize) % NUM_PAWN_HASH_ENTRIES;
        #[cfg(target_arch = "x86_64")]
        {
            use std::arch::x86_64::{_mm_prefetch, _MM_HINT_T0};
            // SAFETY: prefetching a valid address within our allocation
            unsafe {
                let ptr = &self.data[index] as *const PawnHashEntry as *const i8;
                _mm_prefetch(ptr, _MM_HINT_T0);
            }
        }
        #[cfg(target_arch = "x86")]
        {
            use std::arch::x86::{_mm_prefetch, _MM_HINT_T0};
            unsafe {
                let ptr = &self.data[index] as *const PawnHashEntry as *const i8;
                _mm_prefetch(ptr, _MM_HINT_T0);
            }
        }
        // On other architectures, prefetch is a no-op
        #[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
        {
            let _ = index;
        }
    }

    pub fn clear(&self) {
        for entry in self.data.iter() {
            entry.key_xor_score.store(0, Ordering::Relaxed);
            entry.score.store(0, Ordering::Relaxed);
        }
    }
}

impl Default for PawnHashTable {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for PawnHashTable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PawnHashTable({} entries)", NUM_PAWN_HASH_ENTRIES)
    }
}

pub const MAX_PV_LENGTH: usize = 64;
pub type PV = ArrayVec<Move, MAX_PV_LENGTH>;
pub type PathScore = (PV, Score);

/// Create a PV with a single move
#[inline(always)]
pub fn pv_single(m: Move) -> PV {
    let mut pv = PV::new();
    pv.push(m);
    pv
}

/// Create a PV with a move prepended to an existing PV
#[inline(always)]
pub fn pv_prepend(m: Move, rest: &PV) -> PV {
    let mut pv = PV::new();
    pv.push(m);
    pv.try_extend_from_slice(rest).ok();
    pv
}

pub type MoveScore = (Move, Score);
pub type MoveScoreList = Vec<MoveScore>;
pub type MoveScoreArray = ArrayVec<MoveScore, MAX_MOVES>;
pub type PositionHistory = Vec<HashLock>;
pub type HistoryScore = i16;
pub type ScorePair = (Score, Score);

/// Information needed to unmake a move
#[derive(Copy, Clone)]
pub struct UnmakeInfo {
    pub castle_flags: u8,
    pub en_passant_square: Square,
    pub half_moves: u16,
    pub zobrist_lock: HashLock,
    pub pawn_key: u64,
    pub captured_piece: u8, // 0 = none, 1-5 = pawn/knight/bishop/rook/queen
}

#[derive(Debug, Clone)]
pub struct UciState {
    pub fen: String,
    pub debug: bool,
    pub registered_name: String,
    pub wtime: u64,
    pub btime: u64,
    pub winc: u64,
    pub binc: u64,
    pub moves_to_go: u64,
    pub depth: u64,
    pub nodes: u64,
    pub mate: bool,
    pub move_time: u64,
    pub infinite: bool,
    pub quit: bool,
    pub threads: usize,
    pub ponder_enabled: bool,
    pub move_overhead: u64,
    /// `UCI_Chess960`: castling is written and read as king-takes-rook. Move
    /// generation does not depend on it; Chess960 castling is always legal
    /// from a FEN that asks for it.
    pub chess960: bool,
    /// `OwnBook` (NET-2201): answer from the opening book when the rules
    /// allow. Off by default, so play (Lichess included) is unchanged unless
    /// it is turned on.
    pub own_book: bool,
    /// `BookFile`: a Polyglot book that replaces the bundled one; `None`
    /// means the bundled book.
    pub book_file: Option<Arc<crate::book::PolyglotBook>>,
    /// `UCI_AnalyseMode`: analysis never plays a book move.
    pub analyse_mode: bool,
    /// `UCI_LimitStrength` (NET-2200): play at a level instead of full strength.
    pub limit_strength: bool,
    /// `UCI_Elo`: the level, 400..=2800.
    pub uci_elo: i32,
    /// `Rival_LimitParams`: raw calibration controls overriding `UCI_Elo`.
    pub limit_params: Option<crate::strength::Level>,
    /// `Rival_LimitSeed`: the base seed each game's seed is derived from.
    pub limit_base_seed: u64,
    /// This game's seed, derived at its first limited search; cleared by `ucinewgame`.
    pub limit_game_seed: Option<u64>,
    /// The base seed this game's seed came from: `Rival_LimitSeed`, or one
    /// drawn at random when that is 0.
    pub limit_game_base: Option<u64>,
    /// Limited moves this game decided by the root scan alone, and with a completed depth.
    pub limit_scan_moves: Arc<std::sync::atomic::AtomicU32>,
    pub limit_searched_moves: Arc<std::sync::atomic::AtomicU32>,
}

pub fn default_uci_state() -> UciState {
    UciState {
        fen: START_POS.to_string(),
        debug: false,
        registered_name: "Rusty Rival".parse().unwrap(),
        wtime: u64::MAX,
        btime: u64::MAX,
        winc: 0,
        binc: 0,
        moves_to_go: 0,
        depth: u64::MAX,
        nodes: 0,
        mate: false,
        move_time: u64::MAX,
        infinite: false,
        quit: false,
        threads: 1,
        ponder_enabled: false,
        move_overhead: 10,
        chess960: false,
        own_book: false,
        book_file: None,
        analyse_mode: false,
        limit_strength: false,
        uci_elo: crate::strength::DEFAULT_ELO,
        limit_params: None,
        limit_base_seed: 0,
        limit_game_seed: None,
        limit_game_base: None,
        limit_scan_moves: Arc::new(std::sync::atomic::AtomicU32::new(0)),
        limit_searched_moves: Arc::new(std::sync::atomic::AtomicU32::new(0)),
    }
}

/// Holds handles to running search threads
pub struct SearchHandle {
    pub stop: Arc<AtomicBool>,
    pub pondering: Arc<AtomicBool>,
    pub ponder_soft_ms: Arc<AtomicU64>,
    pub ponder_hard_ms: Arc<AtomicU64>,
    /// Set by `ponderhit` and by `stop_and_wait` (stop, a new go, ucinewgame,
    /// quit). A clockless ponder search that finishes early holds its
    /// bestmove until then (NET-2203). Only that waiting thread reads it: the
    /// search never does, so it cannot change how any search runs.
    pub ponder_released: Arc<AtomicBool>,
    pub handles: Vec<JoinHandle<Option<WorkerResult>>>,
}

impl SearchHandle {
    /// Signal the search to stop and wait for all threads to finish
    /// Stop the search, join every thread, and move thread 0's learned tables
    /// into the master state (NET-372).
    ///
    /// The master is a required argument rather than an optional follow-up
    /// step: before this, joining discarded the thread's state entirely, so
    /// every `go` began from cold history and the cross-move carry-over the
    /// persistent-SearchState design intends never happened at any thread
    /// count. Taking `master` here means a join site cannot forget the
    /// write-back, because there is no way to join without one.
    pub fn stop_and_wait(self, master: &mut SearchState) {
        self.ponder_released.store(true, Ordering::Relaxed);
        set_stop(&self.stop, true);
        for handle in self.handles {
            let buffers = match handle.join() {
                Ok(Some(WorkerResult::Main(mut learned))) => {
                    master.absorb_learned_tables(&mut learned);
                    WorkerBuffers::take(*learned)
                }
                Ok(Some(WorkerResult::Helper(buffers))) => buffers,
                // A panicked search returns neither learned state nor storage.
                _ => continue,
            };
            if master.worker_buffers.len() < master.worker_buffer_limit {
                master.worker_buffers.push(buffers);
            }
        }
    }
}

/// The main worker alone returns learning. Helpers return private storage.
pub enum WorkerResult {
    Main(Box<SearchState>),
    Helper(WorkerBuffers),
}

/// Owned allocation capacity only. No TT, network, position history, clock or
/// stop flag is retained by this pool. Each box is overwritten before reuse.
#[derive(Debug)]
pub struct WorkerBuffers {
    counter: Box<[[[[i16; 64]; 6]; 64]; 12]>,
    followup: Box<[[[[i16; 64]; 6]; 64]; 6]>,
    correction: Box<[[i16; CORRECTION_HISTORY_SIZE]; 2]>,
    history: Box<[[[HistoryScore; 64]; 64]; 12]>,
    accumulators: Vec<nnue::Accumulator>,
    pieces: Vec<[Pieces; 2]>,
    computed: Vec<bool>,
}

impl WorkerBuffers {
    pub(crate) fn take(state: SearchState) -> Self {
        Self {
            counter: state.countermove_history,
            followup: state.followup_history,
            correction: state.correction_history,
            history: state.history_moves,
            accumulators: state.nnue_accumulators,
            pieces: state.nnue_pieces,
            computed: state.nnue_computed,
        }
    }

    #[cfg(feature = "uci")]
    fn copy_from_master(&mut self, master: &SearchState) {
        self.counter.copy_from_slice(&master.countermove_history[..]);
        self.followup.copy_from_slice(&master.followup_history[..]);
        self.correction.copy_from_slice(&master.correction_history[..]);
        self.history.copy_from_slice(&master.history_moves[..]);
        // Only the UCI worker path reuses these stacks. ID computes its root
        // accumulator and pieces; each subsequent make sets that ply's pieces
        // and invalidates its accumulator before evaluation can read it.
        self.computed.fill(false);
    }
}

#[derive(Debug)]
pub struct SearchState {
    worker_buffers: Vec<WorkerBuffers>,
    worker_buffer_limit: usize,
    pub current_best: PathScore,
    /// Completed root fail-high selected when its wider retry was interrupted.
    /// Kept separate so current_best and last_completed_depth remain exact
    /// results of a fully completed iteration. Used for the returned move/PV.
    pub interrupted_best: Option<PathScore>,
    pub root_moves: MoveScoreList,
    pub start_time: Instant,
    pub end_time: Instant,
    pub iterative_depth: u8,
    pub last_completed_depth: u8,
    pub hash_table: Arc<SharedHashTable>,
    pub pawn_hash_table: Arc<PawnHashTable>,
    pub killer_moves: [[Move; NUM_KILLER_MOVES]; MAX_DEPTH as usize],
    pub mate_killer: [Move; MAX_DEPTH as usize],
    pub countermoves: [[Move; 64]; 12],                       // [piece_12][to_square] -> best countermove
    pub countermove_history: Box<[[[[i16; 64]; 6]; 64]; 12]>, // [prev_piece_12][prev_to][curr_piece_6][curr_to]
    pub followup_history: Box<[[[[i16; 64]; 6]; 64]; 6]>,     // [our_prev_piece_6][our_prev_to][curr_piece_6][curr_to]
    pub capture_history: [[[i16; 64]; 6]; 6],                 // [attacker_piece_6][victim_piece_6][to_square]
    pub ply_move: [Move; MAX_DEPTH as usize],                 // Track move at each ply for countermove lookup
    pub eval_stack: [Score; MAX_DEPTH as usize],              // Static eval per ply (-Score::MAX when in check)
    pub correction: crate::correction::Correction,
    pub correction_history: Box<[[i16; CORRECTION_HISTORY_SIZE]; 2]>, // [side][pawn_key % SIZE] -> eval correction
    pub history_moves: Box<[[[HistoryScore; 64]; 64]; 12]>,
    pub nodes: u64,
    pub nodes_limit: u64,
    pub show_info: bool,
    pub hash_hits_exact: u64,
    // Move-ordering quality (NET-493). Every beta cutoff, and how many of them
    // came from the first move tried at that node. The ratio is the standard
    // measure of ordering quality: a well-ordered search cuts on move 1 the
    // large majority of the time, because a node that needed six tries wasted
    // five subtrees. Counted at the single choke point `cutoff_unmake`.
    pub cutoffs: u64,
    pub cutoffs_first_move: u64,
    // Which ordering heuristic produced the cutting move, and how deep into the
    // move list it sat (NET-493). `cutoffs_first_move` says 11.5% of cutoffs
    // need more than one try; these say *which* heuristic is failing to put the
    // right move first, which is the difference between a TT replacement
    // problem and a history-ranking one.
    // kind:  0=TT  1=capture  2=promotion  3=killer  4=distant killer
    //        5=countermove  6=other quiet
    // Mirrors the precedence in move_scores.rs::score_move, so the count says
    // which heuristic got the move searched first rather than merely which
    // descriptions it happens to match.
    pub cutoff_by_kind: [u64; 7],
    // index: 0=move 1  1=move 2  2=move 3  3=moves 4-6  4=move 7+
    pub cutoff_by_index: [u64; 5],
    // Transposition table effectiveness (NET-493). A poor hit rate re-searches
    // subtrees already solved, at every depth - a constant factor that neither
    // the branching factor nor the ordering stats can see.
    pub tt_probes: u64,
    pub tt_hits: u64,        // probe returned an entry for this position
    pub tt_deep_enough: u64, // ...and its stored depth was >= the depth we need
    // Slot was occupied by a DIFFERENT position: pressure on the replacement policy.
    pub tt_slot_taken: u64,
    // PVS / LMR re-search accounting (NET-493). Work that is invisible to both
    // the branching factor and the cutoff histogram: a node that needs three
    // searches instead of one costs 3x and shows up in neither.
    pub scout_searches: u64,      // null-window scout searches attempted
    pub research_lmr_full: u64,   // reduced scout failed high -> full depth, null window (NET-1194)
    pub research_full_depth: u64, // ...and that failed too at a PV node -> full depth, full window
    pub research_pvs: u64,        // unreduced scout failed high at a PV node -> full window
    // Width at nodes that did NOT produce a beta cutoff (NET-493). Every other
    // metric describes nodes that cut off; this describes the rest, where every
    // move is searched unless pruned or reduced.
    //
    // NOT the alpha-beta definition of an "all-node": this is post-hoc "the move
    // loop completed without a cutoff", so it includes PV nodes and excludes
    // forward-pruned fail-low nodes. Named accordingly after review.
    //
    // Counted immediately before each child search, NOT from legal_move_count,
    // which increments before alpha/LMP pruning and so overcounts (thanks to
    // Codex for that catch).
    pub children_searched: u64,
    pub no_cutoff_nodes: u64,    // main-search nodes that finished the loop with no cutoff
    pub no_cutoff_children: u64, // children searched at those nodes
    // Quiescence nodes only (NET-493). `nodes` counts both, so main-search nodes
    // are `nodes - qnodes`. Splitting them separates the two causes of our
    // oversized tree: a growth-rate problem shows in the effective branching
    // factor, a constant-factor problem shows here.
    pub qnodes: u64,
    pub pv: HashMap<Move, PathScore>,
    pub hash_clashes: u64,
    pub history: PositionHistory,
    /// Earliest real-game history entry visible to repetition detection.
    /// Temporarily advanced while searching below a synthetic null move.
    pub(crate) repetition_history_start: usize,
    pub multi_pv: u8,
    /// UCI_ShowWDL: add `wdl W D L` to scored info lines (NET-2203).
    pub show_wdl: bool,
    pub contempt: Score,
    pub ignore_root_move: Move,
    pub search_moves: Option<Vec<Move>>,
    pub stop: Arc<AtomicBool>,
    pub stop_reason: Arc<AtomicU8>,
    /// Deepest ply reached in the current iteration, search and quiesce
    /// together, for `info seldepth` (NET-1244). Reset per iteration.
    pub sel_depth: u8,
    /// `sel_depth` as it stood when the last iteration completed, so the
    /// final line printed after a hard stop describes the iteration it
    /// reports rather than the interrupted one (Codex review of NET-1244).
    pub completed_sel_depth: u8,
    /// This thread's node count already added to `shared_nodes`. The delta
    /// is flushed every 1,000 nodes from `check_time!` so `info nodes` and
    /// `nps` cover every thread at every line, instead of stepping once per
    /// iteration (NET-1244).
    pub synced_nodes: u64,
    pub shared_nodes: Arc<AtomicU64>,
    pub thread_id: usize,
    pub soft_time_limit: Instant,
    pub original_soft_time_limit: Instant,
    // Ceiling for cumulative soft-limit extensions (NET-339). Lives on SearchState
    // (not a local in iterative_deepening) so the ponderhit conversion in
    // check_time! can rebase it on the REAL budget instead of the 24h ponder
    // placeholder (NET-362).
    pub max_soft_time_limit: Instant,
    pub best_move_stability: u8,
    pub prev_best_move: Move,
    pub prev_score: Score,
    /// Nodes this thread spent under each root move since the search began
    /// (NET-1759 TMNODE): every `start_search` child search, including
    /// aspiration retries and the root scout-then-research pair, is attributed
    /// to its root move. Cleared at the start of each search; thread 0 reads its
    /// own counts for the node-fraction time-management factor.
    pub root_move_nodes: Vec<(Move, u64)>,
    /// Origin of the soft budget for node-fraction scaling (NET-1759 TMNODE):
    /// `start_time` for a normal search, the ponderhit instant once check_time!
    /// rebases the real budget on it. `start_time` itself stays the elapsed-time
    /// origin for info/nps output.
    pub budget_origin: Instant,
    pub time_management_active: bool,
    /// False when the clock is too short for the uninterruptible root
    /// tablebase lookup (`TM_ROOT_TB_MIN_CLOCK_MS`).
    pub root_tb_probe_allowed: bool,
    pub pondering: Arc<AtomicBool>,
    pub ponder_soft_ms: Arc<AtomicU64>,
    pub ponder_hard_ms: Arc<AtomicU64>,
    pub is_ponder_search: bool,
    pub ponder_applied: bool,
    pub eval_noise: Score, // Max noise in centipawns (0 = disabled, e.g. 15 = ±15cp)
    pub use_nnue: bool,
    pub nnue_network: Option<Arc<nnue::NnueNetwork>>,
    pub nnue_accumulators: Vec<nnue::Accumulator>,
    pub nnue_pieces: Vec<[Pieces; 2]>,
    pub nnue_computed: Vec<bool>,
    /// Reusable per-ply buffers for search()'s node-local lists; see `NodeScratch`.
    pub node_scratch: NodeScratch,
    pub nnue_ply: usize,
    // Search-width diagnostics (NET-1155) live at the end deliberately: normal
    // builds compile out every write, and appending them preserves the layout
    // and cache offsets of all production SearchState fields above.
    // Child kinds: 0=quiet, 1=capture, 2=promotion (capture-promotions included).
    pub children_by_kind: [u64; 3],
    // Depth buckets: 0-2, 3-5, 6-9, 10-15, 16+.
    pub children_by_depth: [u64; 5],
    // Node buckets: 0=full-window, 1=scout/null-window.
    pub children_by_node_type: [u64; 2],
    pub no_cutoff_children_by_kind: [u64; 3],
    pub cutoff_node_children_by_kind: [u64; 3],
    // Prune reasons: 0=SEE, 1=alpha/futility, 2=LMP, 3=of which rejected before make (NET-1188).
    pub pruned_by_reason: [u64; 4],
    // LMR classes (NET-1194): 0=quiet, 1=capture from the good-capture stage
    // or a check evasion, 2=capture from the SEE-losing stage, 3=promotion.
    // Eligible counts every candidate that went through the formula.
    pub lmr_eligible_by_kind: [u64; 4],
    pub lmr_applied_by_kind: [u64; 4],
    pub lmr_researched_by_kind: [u64; 4],
    // NET-1194: per class, the extra-reduction histogram (lmr = R - 1; buckets 0..=4, 5 = 5+), the
    // reductions applied at searched index 2-3, and the sum of the raw history
    // term over every decision (mean = sum / eligible).
    pub lmr_reduction_hist: [[u64; 6]; 4],
    pub lmr_applied_early: [u64; 4],
    pub lmr_history_sum: [i64; 4],
    // Per class: histogram of the history quotient (<=-3 .. >=3) and how often
    // the raw descent hit the lower (r < 1) or upper (r > depth - 1) clamp.
    pub lmr_quotient_hist: [[u64; 7]; 4],
    pub lmr_clamp_hits: [[u64; 2]; 4],
    // Extension types: 0=check, 1=seventh-rank pawn, 2=passed pawn, 3=singular.
    pub extension_children: [u64; 4],
    // NET-1239: singular verification searches, and how many ended in a
    // multicut return or a negative extension of the hash move.
    pub singular_verifications: u64,
    pub singular_multicuts: u64,
    pub singular_negative_extensions: u64,
}

impl SearchState {
    /// The result the last search chose to play: a completed root fail-high
    /// retained when its wider aspiration retry was interrupted (a lower
    /// bound, NET-1291), otherwise the exact result of the last completed
    /// iteration. `current_best` stays the exact one; consumers that need an
    /// exact score for a label (datagen) read that directly.
    pub fn selected_result(&self) -> &PathScore {
        self.interrupted_best.as_ref().unwrap_or(&self.current_best)
    }

    /// Move thread 0's learned move-ordering and correction tables into this
    /// (master) state, so the next `go` starts from what the last search
    /// learned instead of from zero (NET-372).
    ///
    /// ONLY learned tables move. Deliberately untouched:
    ///   - `hash_table`, `stop`, `shared_nodes`, `pondering` - Arc-shared or
    ///     per-search ownership; replacing them would detach the master from
    ///     the live search or clobber a fresh flag with a stale one
    ///   - node/cutoff/TT counters - per-search statistics, not learning
    ///   - `pv`, `root_moves`, `current_best` - results of one search
    ///   - clocks and time-management fields - per-search budget
    ///
    /// The four `Box`ed tables are swapped rather than copied: they are the
    /// large ones (~1.45MB together) and swapping moves a pointer instead of
    /// memcpying on every `go`. `countermoves` and `capture_history` are small
    /// inline arrays and are copied.
    ///
    /// What actually persists, therefore: history_moves, countermove_history,
    /// followup_history, capture_history, countermoves and correction_history.
    /// NOT killers - see the note in the body.
    pub fn absorb_learned_tables(&mut self, from: &mut SearchState) {
        // Options may have changed while an old UCI worker was finishing.
        if !self.correction.compatible(&from.correction) {
            return;
        }
        std::mem::swap(&mut self.history_moves, &mut from.history_moves);
        std::mem::swap(&mut self.countermove_history, &mut from.countermove_history);
        std::mem::swap(&mut self.followup_history, &mut from.followup_history);
        std::mem::swap(&mut self.correction_history, &mut from.correction_history);
        self.correction.absorb(&mut from.correction);
        self.countermoves = from.countermoves;
        self.capture_history = from.capture_history;
        // killer_moves and mate_killer are deliberately NOT merged. Absorbing
        // them would be dead work: iterative_deepening calls clear_killers
        // unconditionally at the start of every search (search.rs), so anything
        // written here is wiped before the next search can read it. Whether
        // killers SHOULD persist is a separate behavioural experiment - it
        // means removing that per-search reset, which changes play and needs
        // its own match.
    }
}

impl Clone for SearchState {
    fn clone(&self) -> Self {
        self.clone_using(None)
    }
}

// The UCI layer's multi-threaded search uses these; an embedding without it
// searches on one thread in the state itself.
#[cfg(feature = "uci")]
impl SearchState {
    pub(crate) fn limit_worker_buffers(&mut self, n: usize) {
        self.worker_buffer_limit = n;
        self.worker_buffers.truncate(n);
    }

    pub(crate) fn clone_for_uci_worker(&mut self) -> Self {
        let mut buffers = self.worker_buffers.pop();
        if let Some(storage) = &mut buffers {
            storage.copy_from_master(self);
        }
        self.clone_using(buffers)
    }
}

impl SearchState {
    fn clone_using(&self, storage: Option<WorkerBuffers>) -> Self {
        let storage = storage.unwrap_or_else(|| WorkerBuffers {
            counter: self.countermove_history.clone(),
            followup: self.followup_history.clone(),
            correction: self.correction_history.clone(),
            history: self.history_moves.clone(),
            accumulators: self.nnue_accumulators.clone(),
            pieces: self.nnue_pieces.clone(),
            computed: self.nnue_computed.clone(),
        });
        SearchState {
            worker_buffers: Vec::new(),
            worker_buffer_limit: 0,
            current_best: self.current_best.clone(),
            interrupted_best: self.interrupted_best.clone(),
            root_moves: self.root_moves.clone(),
            start_time: self.start_time,
            end_time: self.end_time,
            iterative_depth: self.iterative_depth,
            last_completed_depth: self.last_completed_depth,
            // Share the hash table via Arc - no 128MB copy!
            hash_table: Arc::clone(&self.hash_table),
            pawn_hash_table: Arc::clone(&self.pawn_hash_table),
            killer_moves: self.killer_moves,
            mate_killer: self.mate_killer,
            countermoves: self.countermoves,
            countermove_history: storage.counter,
            followup_history: storage.followup,
            capture_history: self.capture_history,
            ply_move: self.ply_move,
            eval_stack: self.eval_stack,
            correction: self.correction.clone(),
            correction_history: storage.correction,
            history_moves: storage.history,
            nodes: self.nodes,
            nodes_limit: self.nodes_limit,
            show_info: self.show_info,
            hash_hits_exact: self.hash_hits_exact,
            // Per-thread counters: a cloned helper thread starts its own tally
            // rather than inheriting the parent's, so a multi-threaded bench
            // does not double-count the main thread's cutoffs.
            cutoffs: 0,
            cutoffs_first_move: 0,
            cutoff_by_kind: [0; 7],
            cutoff_by_index: [0; 5],
            tt_probes: 0,
            tt_hits: 0,
            tt_deep_enough: 0,
            tt_slot_taken: 0,
            scout_searches: 0,
            research_lmr_full: 0,
            research_full_depth: 0,
            research_pvs: 0,
            children_searched: 0,
            no_cutoff_nodes: 0,
            no_cutoff_children: 0,
            children_by_kind: [0; 3],
            children_by_depth: [0; 5],
            children_by_node_type: [0; 2],
            no_cutoff_children_by_kind: [0; 3],
            cutoff_node_children_by_kind: [0; 3],
            pruned_by_reason: [0; 4],
            lmr_eligible_by_kind: [0; 4],
            lmr_applied_by_kind: [0; 4],
            lmr_researched_by_kind: [0; 4],
            lmr_reduction_hist: [[0; 6]; 4],
            lmr_applied_early: [0; 4],
            lmr_history_sum: [0; 4],
            lmr_quotient_hist: [[0; 7]; 4],
            lmr_clamp_hits: [[0; 2]; 4],
            extension_children: [0; 4],
            singular_verifications: 0,
            singular_multicuts: 0,
            singular_negative_extensions: 0,
            qnodes: 0,
            pv: self.pv.clone(),
            hash_clashes: self.hash_clashes,
            history: self.history.clone(),
            repetition_history_start: self.repetition_history_start,
            multi_pv: self.multi_pv,
            show_wdl: self.show_wdl,
            contempt: self.contempt,
            ignore_root_move: self.ignore_root_move,
            search_moves: self.search_moves.clone(),
            stop: Arc::clone(&self.stop),
            stop_reason: Arc::clone(&self.stop_reason),
            sel_depth: self.sel_depth,
            completed_sel_depth: self.completed_sel_depth,
            synced_nodes: self.synced_nodes,
            shared_nodes: Arc::clone(&self.shared_nodes),
            thread_id: self.thread_id,
            soft_time_limit: self.soft_time_limit,
            original_soft_time_limit: self.original_soft_time_limit,
            max_soft_time_limit: self.max_soft_time_limit,
            best_move_stability: self.best_move_stability,
            prev_best_move: self.prev_best_move,
            root_move_nodes: Vec::new(),
            budget_origin: self.budget_origin,
            prev_score: self.prev_score,
            time_management_active: self.time_management_active,
            root_tb_probe_allowed: self.root_tb_probe_allowed,
            pondering: Arc::clone(&self.pondering),
            ponder_soft_ms: Arc::clone(&self.ponder_soft_ms),
            ponder_hard_ms: Arc::clone(&self.ponder_hard_ms),
            is_ponder_search: self.is_ponder_search,
            ponder_applied: self.ponder_applied,
            eval_noise: self.eval_noise,
            use_nnue: self.use_nnue,
            nnue_network: self.nnue_network.clone(),
            nnue_accumulators: storage.accumulators,
            nnue_pieces: storage.pieces,
            nnue_computed: storage.computed,
            // Scratch buffers hold no state between nodes; each clone owns fresh ones
            node_scratch: NodeScratch::new(),
            nnue_ply: self.nnue_ply,
        }
    }
}

/// Reusable per-ply buffers for the node-local lists in `search()`.
///
/// Constructing an empty 1-3 KiB `ArrayVec` compiles to a full zero-fill, and
/// `search()` built several per node. These `Vec`s keep their capacity instead.
///
/// Ownership: at a node, `search()` moves the buffers for its `ply` out with
/// `std::mem::take` (an empty `Vec` is three words: no zero-fill, no
/// allocation), clears them, uses them as plain locals, and moves them back
/// before each return. No frame holds a reference into the pool across a
/// recursive call, so re-entry cannot alias: a same-ply re-entry would find an
/// empty `Vec` and allocate, and a missed move-back only loses capacity. List
/// contents and order are exactly what the former `ArrayVec`s held. Each
/// `SearchState` (one per search thread) owns its own pool; nothing is shared.
#[derive(Debug)]
pub struct NodeScratch {
    pub searched_quiets: Vec<Vec<Move>>,
    pub searched_captures: Vec<Vec<MoveScore>>,
    pub bad_captures: Vec<Vec<(Move, Score, Score)>>,
    /// quiesce()'s generated list and its scored copy, one pair per ply
    /// (indexed by the u8 ply, so every ply has a slot). They stay `ArrayVec`s
    /// but live in boxes moved out and back, so the 1 KiB + 2 KiB lists are
    /// not re-created (zero-filled) at every quiescence node. `None` while a
    /// frame owns the buffer.
    pub qsearch_moves: Vec<Option<Box<MoveList>>>,
    pub qsearch_scores: Vec<Option<Box<MoveScoreArray>>>,
    /// search()'s generated capture, quiet or evasion list. One slot is
    /// enough: each staged generation takes it, filters and scores it, and
    /// puts it back with no search call in between, so no two frames ever
    /// hold it at once (a nested take would simply get a new box).
    pub search_moves: Option<Box<MoveList>>,
}

impl NodeScratch {
    pub fn new() -> Self {
        // search() only reaches the list code for ply < MAX_DEPTH
        let plies = MAX_DEPTH as usize + 1;
        NodeScratch {
            searched_quiets: vec![Vec::new(); plies],
            searched_captures: vec![Vec::new(); plies],
            bad_captures: vec![Vec::new(); plies],
            qsearch_moves: (0..=u8::MAX as usize).map(|_| None).collect(),
            qsearch_scores: (0..=u8::MAX as usize).map(|_| None).collect(),
            search_moves: None,
        }
    }
}

/// Moves a pooled boxed buffer out of its slot, emptied. An empty slot (first
/// use at that ply, or a frame already holding it) gets a new box; ownership
/// moves, so two frames can never share one buffer.
#[inline(always)]
pub fn take_pooled<T: Default + PooledClear>(slot: &mut Option<Box<T>>) -> Box<T> {
    let mut buffer = slot.take().unwrap_or_default();
    buffer.pooled_clear();
    buffer
}

/// `clear()` for the pooled buffer types.
pub trait PooledClear {
    fn pooled_clear(&mut self);
}

impl<T, const N: usize> PooledClear for ArrayVec<T, N> {
    #[inline(always)]
    fn pooled_clear(&mut self) {
        self.clear();
    }
}

impl Default for NodeScratch {
    fn default() -> Self {
        Self::new()
    }
}

pub fn default_search_state() -> SearchState {
    search_state_with_hash_table(SharedHashTable::new())
}

/// A fresh search state whose transposition table is `mb` megabytes (rounded
/// down to a power-of-two entry count, as `setoption name Hash` does). An
/// embedding app uses this rather than `default_search_state` followed by a
/// resize, which would first allocate and fill the 128 MB default.
pub fn search_state_with_hash_mb(mb: usize) -> SearchState {
    search_state_with_hash_table(SharedHashTable::new_with_mb(mb))
}

fn search_state_with_hash_table(hash_table: SharedHashTable) -> SearchState {
    SearchState {
        worker_buffers: Vec::new(),
        worker_buffer_limit: 0,
        current_best: (PV::new(), 0),
        interrupted_best: None,
        root_moves: vec![],
        start_time: Instant::now(),
        end_time: Instant::now(),
        iterative_depth: 0,
        last_completed_depth: 0,
        hash_table: Arc::new(hash_table),
        pawn_hash_table: Arc::new(PawnHashTable::new()),
        killer_moves: [[0, 0]; MAX_DEPTH as usize],
        mate_killer: [0; MAX_DEPTH as usize],
        countermoves: [[0; 64]; 12],
        countermove_history: Box::new([[[[0; 64]; 6]; 64]; 12]),
        followup_history: Box::new([[[[0; 64]; 6]; 64]; 6]),
        capture_history: [[[0; 64]; 6]; 6],
        ply_move: [0; MAX_DEPTH as usize],
        eval_stack: [-Score::MAX; MAX_DEPTH as usize],
        correction: crate::correction::Correction::default(),
        correction_history: Box::new([[0; CORRECTION_HISTORY_SIZE]; 2]),
        history_moves: Box::new([[[0; 64]; 64]; 12]),
        nodes: 0,
        nodes_limit: u64::MAX,
        show_info: true,
        hash_hits_exact: 0,
        cutoffs: 0,
        cutoffs_first_move: 0,
        cutoff_by_kind: [0; 7],
        cutoff_by_index: [0; 5],
        tt_probes: 0,
        tt_hits: 0,
        tt_deep_enough: 0,
        tt_slot_taken: 0,
        scout_searches: 0,
        research_lmr_full: 0,
        research_full_depth: 0,
        research_pvs: 0,
        children_searched: 0,
        no_cutoff_nodes: 0,
        no_cutoff_children: 0,
        children_by_kind: [0; 3],
        children_by_depth: [0; 5],
        children_by_node_type: [0; 2],
        no_cutoff_children_by_kind: [0; 3],
        cutoff_node_children_by_kind: [0; 3],
        pruned_by_reason: [0; 4],
        lmr_eligible_by_kind: [0; 4],
        lmr_applied_by_kind: [0; 4],
        lmr_researched_by_kind: [0; 4],
        lmr_reduction_hist: [[0; 6]; 4],
        lmr_applied_early: [0; 4],
        lmr_history_sum: [0; 4],
        lmr_quotient_hist: [[0; 7]; 4],
        lmr_clamp_hits: [[0; 2]; 4],
        extension_children: [0; 4],
        singular_verifications: 0,
        singular_multicuts: 0,
        singular_negative_extensions: 0,
        qnodes: 0,
        pv: HashMap::new(),
        hash_clashes: 0,
        history: vec![],
        repetition_history_start: 0,
        multi_pv: 1,
        show_wdl: false,
        contempt: 0,
        ignore_root_move: 0,
        search_moves: None,
        stop: Arc::new(AtomicBool::new(false)),
        stop_reason: Arc::new(AtomicU8::new(StopReason::None as u8)),
        sel_depth: 0,
        completed_sel_depth: 0,
        synced_nodes: 0,
        shared_nodes: Arc::new(AtomicU64::new(0)),
        thread_id: 0,
        soft_time_limit: Instant::now(),
        original_soft_time_limit: Instant::now(),
        max_soft_time_limit: Instant::now(),
        best_move_stability: 0,
        prev_best_move: 0,
        prev_score: 0,
        root_move_nodes: Vec::new(),
        budget_origin: Instant::now(),
        time_management_active: false,
        root_tb_probe_allowed: true,
        pondering: Arc::new(AtomicBool::new(false)),
        ponder_soft_ms: Arc::new(AtomicU64::new(0)),
        ponder_hard_ms: Arc::new(AtomicU64::new(0)),
        is_ponder_search: false,
        ponder_applied: false,
        eval_noise: 0,
        use_nnue: true,
        nnue_network: Some(nnue::NnueNetwork::shared()),
        // Sized for the deepest possible chain: search ply + quiesce recursion
        nnue_accumulators: (0..(MAX_DEPTH as usize + MAX_QUIESCE_DEPTH as usize + 2))
            .map(|_| nnue::Accumulator::new())
            .collect(),
        nnue_pieces: vec![[Pieces::default(); 2]; MAX_DEPTH as usize + MAX_QUIESCE_DEPTH as usize + 2],
        nnue_computed: vec![false; MAX_DEPTH as usize + MAX_QUIESCE_DEPTH as usize + 2],
        nnue_ply: 0,
        node_scratch: NodeScratch::new(),
    }
}

/// Helper to check if stop flag is set
#[inline(always)]
pub fn is_stopped(stop: &Arc<AtomicBool>) -> bool {
    stop.load(Ordering::Relaxed)
}

/// Helper to set the stop flag
#[inline(always)]
pub fn set_stop(stop: &Arc<AtomicBool>, value: bool) {
    stop.store(value, Ordering::Relaxed);
}

pub struct EvaluateCache {
    pub piece_count: u8,
    pub white_pawn_files: Option<u8>,
    pub black_pawn_files: Option<u8>,
    pub white_pawn_attacks: Option<Bitboard>,
    pub black_pawn_attacks: Option<Bitboard>,
    pub white_passed_knights: Option<Bitboard>,
    pub black_passed_knights: Option<Bitboard>,
    pub white_guarded_passed_knights: Option<Bitboard>,
    pub black_guarded_passed_knights: Option<Bitboard>,
}

pub fn default_evaluate_cache() -> EvaluateCache {
    EvaluateCache {
        piece_count: 0,
        white_pawn_files: None,
        black_pawn_files: None,
        white_pawn_attacks: None,
        black_pawn_attacks: None,
        white_passed_knights: None,
        black_passed_knights: None,
        white_guarded_passed_knights: None,
        black_guarded_passed_knights: None,
    }
}

#[derive(Debug, Copy, Clone)]
pub struct HashEntry {
    pub score: Score,
    pub version: u32,
    pub height: u8,
    pub mv: Move,
    pub bound: BoundType,
    pub lock: HashLock,
    /// Raw static eval of the position (NNUE output, *before* correction
    /// history), or `STATIC_EVAL_NONE`. Cached so a TT hit can skip the NNUE
    /// forward pass - the dominant per-node cost. Depth-independent, so it is
    /// usable even when the entry's height is too shallow for a score cutoff.
    pub static_eval: Score,
}

#[macro_export]
macro_rules! opponent {
    ($a:expr) => {
        $a ^ 1
    };
}

#[macro_export]
macro_rules! unset_lsb {
    ($a:expr) => {
        $a &= $a - 1
    };
}

#[macro_export]
macro_rules! get_and_unset_lsb {
    ($a:expr) => {{
        let lsb = $a.trailing_zeros() as Square;
        $a &= $a - 1;
        lsb
    }};
}

#[macro_export]
macro_rules! get_lsb {
    ($a:expr) => {{
        let lsb = $a.trailing_zeros() as Square;
        lsb
    }};
}

pub const WHITE: Mover = 0;
pub const BLACK: Mover = 1;

#[derive(Debug, PartialEq, Copy, Clone)]
pub enum Piece {
    Pawn,
    King,
    Queen,
    Bishop,
    Knight,
    Rook,
    Empty,
}

#[derive(Debug, PartialEq)]
pub enum BoundType {
    Exact,
    Lower,
    Upper,
}

impl Clone for BoundType {
    fn clone(&self) -> Self {
        *self
    }
}

impl Copy for BoundType {}

#[inline(always)]
pub fn unset_white_castles(position: &mut Position) {
    position.castle_flags &= !(WK_CASTLE | WQ_CASTLE)
}

#[inline(always)]
pub fn unset_black_castles(position: &mut Position) {
    position.castle_flags &= !(BK_CASTLE | BQ_CASTLE)
}

#[inline(always)]
pub fn is_wk_castle_available(position: &Position) -> bool {
    position.castle_flags & WK_CASTLE != 0
}
#[inline(always)]
pub fn is_wq_castle_available(position: &Position) -> bool {
    position.castle_flags & WQ_CASTLE != 0
}
#[inline(always)]
pub fn is_bk_castle_available(position: &Position) -> bool {
    position.castle_flags & BK_CASTLE != 0
}
#[inline(always)]
pub fn is_bq_castle_available(position: &Position) -> bool {
    position.castle_flags & BQ_CASTLE != 0
}

#[derive(Debug, Copy, Clone, Default)]
pub struct Pieces {
    pub pawn_bitboard: Bitboard,
    pub knight_bitboard: Bitboard,
    pub bishop_bitboard: Bitboard,
    pub queen_bitboard: Bitboard,
    pub king_square: Square,
    pub rook_bitboard: Bitboard,
    pub all_pieces_bitboard: Bitboard,
    /// Start squares of this colour's castling rooks, `[king side, queen side]`
    /// (NET-1762). Fixed for a game. Kept here rather than in `Position` so it
    /// sits in `Pieces`' existing tail padding (six bitboards plus the king
    /// square leave seven spare bytes): neither struct grows. Not part of
    /// `Pieces` equality, which the NNUE snapshot check relies on.
    pub castle_rook_squares: [Square; 2],
}

impl PartialEq for Pieces {
    #[inline(always)]
    fn eq(&self, other: &Self) -> bool {
        self.pawn_bitboard == other.pawn_bitboard
            && self.knight_bitboard == other.knight_bitboard
            && self.bishop_bitboard == other.bishop_bitboard
            && self.queen_bitboard == other.queen_bitboard
            && self.king_square == other.king_square
            && self.rook_bitboard == other.rook_bitboard
            && self.all_pieces_bitboard == other.all_pieces_bitboard
    }
}

#[derive(Debug, Copy, Clone)]
pub struct Position {
    pub pieces: [Pieces; 2],
    pub mover: Mover,
    pub en_passant_square: Square,
    pub castle_flags: u8,
    pub half_moves: u16,
    pub move_number: u16,
    pub zobrist_lock: u128,
    /// Zobrist key over pawn placement only, maintained incrementally
    /// (NET-356). Equals `pawn_zobrist_key(position) as u64` at all times -
    /// built from the low halves of the same tables so correction-history
    /// indices are bit-identical to the old per-node recomputation.
    pub pawn_key: u64,
    /// True when castling cannot use the orthodox fast paths (NET-1762): some
    /// side holds a right whose king is not on its e-file start square or
    /// whose rook does not start on its corner. Set once by `get_position`;
    /// fixed for a game. When false the castling code is the v1.0.78 code
    /// (constant squares, masks and keys), so standard chess pays for Chess960
    /// with one test of this flag on the castling paths alone. Uses the byte
    /// of tail padding `Position` already had, so the struct does not grow.
    pub castling_960: bool,
}

impl Position {
    /// Start square of the castling rook for castle index `index`
    /// (`CASTLE_INDEX_*` order: white king side, white queen side, black
    /// king side, black queen side).
    #[inline(always)]
    pub fn castle_rook_square(&self, index: usize) -> Square {
        self.pieces[index >> 1].castle_rook_squares[index & 1]
    }

    /// All four castling rook start squares, in `CASTLE_INDEX_*` order.
    #[inline(always)]
    pub fn castle_rook_squares(&self) -> [Square; 4] {
        let [white, black] = [self.pieces[0].castle_rook_squares, self.pieces[1].castle_rook_squares];
        [white[0], white[1], black[0], black[1]]
    }
}

// NET-1762 keeps Chess960's castling data in padding these structs already
// had, so neither grows: v1.0.78's `Pieces` was 56 bytes (six bitboards and the
// king square) and `Position` 144 (16-byte aligned for the u128 key). These
// are compile-time checks, not assumptions; `examples/layout_probe.rs` prints
// the field offsets for comparison with a v1.0.78 build.
const _: () = assert!(std::mem::size_of::<Pieces>() == 56 && std::mem::align_of::<Pieces>() == 8);
// 64-bit targets only: 32-bit ARM (armv7, the Android armeabi-v7a ABI) aligns
// u128 to 8 bytes, so the struct is laid out differently there by design.
#[cfg(target_pointer_width = "64")]
const _: () = assert!(std::mem::size_of::<Position>() == 144 && std::mem::align_of::<Position>() == 16);

impl PartialEq for Position {
    fn eq(&self, other: &Self) -> bool {
        self.pieces[0] == other.pieces[0]
            && self.pieces[1] == other.pieces[1]
            && self.mover == other.mover
            && self.en_passant_square == other.en_passant_square
            && self.castle_flags == other.castle_flags
            && self.half_moves == other.half_moves
            && self.move_number == other.move_number
            // A castling rook's identity only matters while its right exists
            && (0..4).all(|i| self.castle_flags & CASTLE_RIGHT_MASKS[i] == 0 || self.castle_rook_square(i) == other.castle_rook_square(i))
    }
}

#[cfg(test)]
mod combined_probe_tests {
    use super::*;

    #[test]
    fn combined_probe_keeps_foreign_metadata_without_returning_foreign_scores() {
        let table = SharedHashTable::new_with_mb(1);
        let lock = (0x12345678u128 << 64) | 7;
        assert_eq!(table.probe_with_meta(0, lock).1, (0, 0, false));
        assert!(table.probe_with_meta(0, lock).0.is_none());
        for bound in [BoundType::Exact, BoundType::Lower, BoundType::Upper] {
            table.store(
                0,
                HashEntry {
                    score: -9999,
                    version: 0xfedcba98,
                    height: 123,
                    mv: 0x81234567,
                    bound,
                    lock,
                    static_eval: STATIC_EVAL_NONE,
                },
            );
            let (entry, metadata) = table.probe_with_meta(0, lock);
            assert_eq!(metadata, (123, 0xfedcba98, true));
            let entry = entry.unwrap();
            assert_eq!(entry.score, -9999);
            assert_eq!(entry.mv, 0x81234567);
            assert_eq!(entry.bound, bound);
            assert_eq!(entry.static_eval, STATIC_EVAL_NONE);
            let (foreign, foreign_meta) = table.probe_with_meta(0, lock ^ (1u128 << 100));
            assert!(foreign.is_none());
            assert_eq!(foreign_meta, metadata);
        }
    }

    #[test]
    fn combined_probe_rejects_each_corrupted_word() {
        let table = SharedHashTable::new_with_mb(1);
        let lock = 0x12345678u128 << 64;
        for word in 0..3 {
            table.store(
                0,
                HashEntry {
                    score: 42,
                    version: 17,
                    height: 6,
                    mv: 1234,
                    bound: BoundType::Lower,
                    lock,
                    static_eval: -73,
                },
            );
            table.data[0][word].fetch_xor(1 << 20, Ordering::Relaxed);
            let (entry, meta) = table.probe_with_meta(0, lock);
            assert!(entry.is_none(), "word {word}");
            assert_eq!(meta, table.entry_meta(0));
        }
        table.clear();
        assert!(table.probe_with_meta(0, lock).0.is_none());
        assert_eq!(table.probe_with_meta(0, lock).1, (0, 0, false));
    }
}

// The UCI layer's worker-buffer recycling: built with the `uci` feature only.
#[cfg(all(test, feature = "uci"))]
mod worker_buffer_tests {
    use super::*;

    #[test]
    fn recycled_storage_observes_only_the_new_master() {
        let mut master = default_search_state();
        master.limit_worker_buffers(2);
        let mut old = master.clone_for_uci_worker();
        old.history_moves[1][2][3] = 55;
        old.countermove_history[1][2][3][4] = 66;
        old.followup_history[1][2][3][4] = 77;
        old.correction_history[1][2] = 88;
        old.nnue_accumulators[2].white[0] = 999;
        old.nnue_computed.fill(true);
        let history_ptr = old.history_moves.as_ptr();
        let nnue_ptr = old.nnue_accumulators.as_ptr();
        master.worker_buffers.push(WorkerBuffers::take(old));

        master.hash_table = Arc::new(SharedHashTable::new_with_entries(4096));
        master.correction_history[1][2] = -7;
        master.history_moves[1][2][3] = 11;
        master.thread_id = 23;
        let new = master.clone_for_uci_worker();
        assert_eq!(new.history_moves.as_ptr(), history_ptr);
        assert_eq!(new.nnue_accumulators.as_ptr(), nnue_ptr);
        assert_eq!(new.history_moves[1][2][3], 11);
        assert_eq!(new.correction_history[1][2], -7);
        assert_eq!(new.countermove_history[1][2][3][4], 0);
        assert_eq!(new.followup_history[1][2][3][4], 0);
        assert!(new.nnue_computed.iter().all(|&computed| !computed));
        assert!(Arc::ptr_eq(&master.hash_table, &new.hash_table));
        assert_eq!(new.thread_id, 23);
        assert!(new.worker_buffers.is_empty());
        assert!(master.worker_buffers.is_empty());
    }

    #[test]
    fn recycled_worker_uses_current_private_correction() {
        use crate::correction::{Bound, Mode, Sample};
        let p = crate::fen::get_position(crate::move_constants::START_POS);
        let mut master = default_search_state();
        master.limit_worker_buffers(1);
        master.correction.configure(Mode::All, false);
        let mut old = master.clone_for_uci_worker();
        old.correction.train(
            &p,
            Sample {
                bound: Bound::Exact,
                depth: 10,
                score: 100,
                raw: 0,
                corrected: 0,
                in_check: false,
                stopped: false,
                excluded: false,
                legal: true,
                capture: false,
                promotion: false,
            },
        );
        assert!(old.correction.entries(&p)[0] > 0);
        master.worker_buffers.push(WorkerBuffers::take(old));
        master.correction.configure(Mode::Pawn, true);
        let new = master.clone_for_uci_worker();
        assert_eq!(new.correction.mode, Mode::Pawn);
        assert!(new.correction.qsearch);
        assert_eq!(new.correction.entries(&p), [0; 6]);
    }

    #[test]
    fn reducing_threads_discards_excess_storage_and_clones_never_inherit_the_pool() {
        let mut master = default_search_state();
        let one = WorkerBuffers::take(master.clone());
        let two = WorkerBuffers::take(master.clone());
        master.worker_buffers.extend([one, two]);
        master.limit_worker_buffers(1);
        assert_eq!(master.worker_buffers.len(), 1);
        assert!(master.clone().worker_buffers.is_empty());
        assert_eq!(master.worker_buffers.len(), 1);
    }
}
