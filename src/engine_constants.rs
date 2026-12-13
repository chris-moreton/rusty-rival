use crate::types::{Score, ScorePair};

pub const DEBUG: bool = false;

pub const PAWN_VALUE_PAIR: ScorePair = (117, 233);
pub const KNIGHT_VALUE_PAIR: ScorePair = (590, 636);
pub const BISHOP_VALUE_PAIR: ScorePair = (666, 673);
pub const ROOK_VALUE_PAIR: ScorePair = (1035, 1152);
pub const QUEEN_VALUE_PAIR: ScorePair = (2049, 2357);

pub const PAWN_VALUE_AVERAGE: Score = (PAWN_VALUE_PAIR.0 + PAWN_VALUE_PAIR.1) / 2;
pub const KNIGHT_VALUE_AVERAGE: Score = (KNIGHT_VALUE_PAIR.0 + KNIGHT_VALUE_PAIR.1) / 2;
pub const BISHOP_VALUE_AVERAGE: Score = (BISHOP_VALUE_PAIR.0 + BISHOP_VALUE_PAIR.1) / 2;
pub const ROOK_VALUE_AVERAGE: Score = (ROOK_VALUE_PAIR.0 + ROOK_VALUE_PAIR.1) / 2;
pub const QUEEN_VALUE_AVERAGE: Score = (QUEEN_VALUE_PAIR.0 + QUEEN_VALUE_PAIR.1) / 2;

pub const STARTING_MATERIAL: Score =
    PAWN_VALUE_AVERAGE * 16 + KNIGHT_VALUE_AVERAGE * 4 + BISHOP_VALUE_AVERAGE * 4 + ROOK_VALUE_AVERAGE * 4 + QUEEN_VALUE_AVERAGE * 2;

pub const UCI_MILLIS_REDUCTION: u128 = 5;

pub const BETA_PRUNE_MARGIN_PER_DEPTH: Score = 87; // SPSA tuned, Run 20
pub const BETA_PRUNE_MAX_DEPTH: u8 = 15; // SPSA tuned, Run 20

pub const NUM_KILLER_MOVES: usize = 2;

pub const NULL_MOVE_MIN_DEPTH: u8 = 4; // SPSA tuned, Run 19

// NET-2039 (NMPR arm): 2 -> 3. The base had never been raised: NET-1160 added
// only the eval-scaled term and kept 2 so that below-beta null searches could
// still detect threats, a use that ended when LMR_THREAT_TERM was switched off.
// Peers use 4 (Ethereal, Berserk).
pub const NULL_MOVE_REDUCE_DEPTH_BASE: u8 = 5;

// Threat extension: if null move search returns a score this much below alpha,
// the opponent has a significant threat that warrants deeper search
// Using 400 to be more selective - only trigger for major threats (like losing a piece)
pub const THREAT_EXTENSION_MARGIN: Score = 406; // SPSA tuned, Run 20

// SEE pruning: skip bad captures at low depths
// At depth N, skip captures with SEE < -SEE_PRUNE_MARGIN * N
// This prunes obviously losing captures like QxP when the pawn is defended
pub const SEE_PRUNE_MAX_DEPTH: u8 = 7; // SPSA tuned, Run 20
pub const SEE_PRUNE_MARGIN: Score = 26; // SPSA tuned, Run 20

// Probcut: at high depth, do a shallow search with raised beta
// If it fails high, the position is probably winning and can be cut
// Only searches captures with SEE >= 0 to verify tactical soundness
pub const PROBCUT_MIN_DEPTH: u8 = 11; // SPSA tuned, Run 20
pub const PROBCUT_MARGIN: Score = 67; // SPSA tuned, Run 20
pub const PROBCUT_DEPTH_REDUCTION: u8 = 6; // SPSA tuned, Run 20

// Multi-cut: at high depth, if multiple moves fail high at shallow depth,
// assume the position is good and return a beta cutoff
pub const MULTICUT_MIN_DEPTH: u8 = 19;
pub const MULTICUT_DEPTH_REDUCTION: u8 = 11; // SPSA tuned, Run 20
pub const MULTICUT_MOVES_TO_TRY: u8 = 14; // SPSA tuned, Run 20
pub const MULTICUT_REQUIRED_CUTOFFS: u8 = 8; // SPSA tuned, Run 20

// Singular extension: if the hash move is significantly better than all
// alternatives, extend its search by 1 ply. This catches critical forcing
// sequences. A half-depth search excluding the hash move is run against a
// window just below the TT score; if every alternative fails low, the hash
// move is "singular" and gets extended.
// NET-1193: the singular extension has never functioned before the NET-1187
// exclusion fix, so these gates were never really tested. Peer-aligned seed:
// Stash extends from depth 7, Ethereal from about 8, Stockfish from 4-6; all
// anchor the verification window on the TT score and verify at about half
// depth.
pub const SINGULAR_EXTENSION_MIN_DEPTH: u8 = 7;
// TT entry must be at least this close to the current depth
pub const SINGULAR_EXTENSION_DEPTH_MARGIN: u8 = 2;
// Verification window: tt_score - SINGULAR_EXTENSION_MARGIN_MULTIPLIER * depth
pub const SINGULAR_EXTENSION_MARGIN_MULTIPLIER: Score = 1;
// NET-1239: consume the verification result when the hash move turns out NOT
// to be singular. Multicut: the alternatives already reach singular_beta >=
// beta without the hash move, so several moves appear to beat beta and the
// node returns singular_beta unsearched (Ethereal, Stash, Stockfish). Negative
// extension: the alternatives beat singular_beta but singular_beta < beta while
// the TT score itself is >= beta, so the hash move is one of several good moves
// and is searched one ply shallower (Ethereal/Stash -1).
//
// Measured 2026-09-10 against v1.0.62 at 1+0.01: multicut alone +8.3 +/- 9.3,
// both +6.2 +/- 9.3 (then +4.5 +/- 5.3 on [0, +5]), negative extension alone
// +9.8 +/- 9.3 and then +12.1 +/- 7.9 with H1 accepted on [0, +5]. Only the
// negative extension ships; multicut stays behind its switch.
pub const SINGULAR_MULTICUT: bool = false;
pub const SINGULAR_NEGATIVE_EXTENSION: bool = true;

// Late Move Pruning (LMP): skip late quiet moves at low depths
// After searching N moves at depth D, skip remaining quiet moves entirely
// Index by depth: [depth 0, depth 1, ... depth LMP_MAX_DEPTH]
//
// Depths 1-3 are the SPSA-tuned values (Run 20) and are deliberately left alone.
// Depths 4-8 extend LMP into a range that previously did no move-count pruning
// at all; they follow the standard `3 + depth^2` curve. Rationale: at 1s/1thread
// the shallow tree was measured at ~95k nodes to depth 6 (Stockfish: 451), i.e.
// the tree is bloated exactly where LMP was switched off.
pub const LMP_MAX_DEPTH: u8 = 8;
pub const LMP_MOVE_THRESHOLDS: [u8; 9] = [0, 8, 7, 11, 22, 34, 46, 45, 60]; // SPSA tuned, round 11 (NET-2110)

// Razoring: at very shallow depth, if the static eval is far below alpha, verify
// with a quiescence search and fail low immediately if that confirms it. Distinct
// from ALPHA_PRUNE_MARGINS, which skips individual late quiet moves inside the
// move loop; razoring skips the whole subtree before any move is generated.
// Index by depth: [unused, depth 1, depth 2, depth 3]
// Razoring verifies with quiescence before failing low, but quiescence only
// sees captures and checks - it cannot see a quiet mating move. A node where a
// sacrifice starts therefore looks hopeless to both the static eval and the
// verification search, and gets pruned.
//
// This was masked for years: the root gave every child a full window, so
// razoring was off along the entire principal variation. Root PVS (NET-610)
// removed that mask and the engine immediately stopped seeing the mate in
// tests/search.rs::it_finds_a_mate_in_3 position 4 (Re1! Rxe1 Rxe1 Rc1 Qg2#,
// which loses material before it mates). Measured at depth 3 the razor margin
// is 620, wide enough to swallow the whole combination.
//
// Depth 3 -> 1 is what makes root PVS safe. Depth 2 also passes the mate tests
// but costs more nodes than the baseline, so it is not a middle ground.
pub const RAZOR_MAX_DEPTH: u8 = 1;
pub const RAZOR_MARGINS: [Score; 4] = [0, 134, 400, 620];

// Fractional extensions: use fixed-point arithmetic with 4 units = 1 ply
// This allows multiple factors to combine (e.g., check + pawn push)
pub const FRAC_EXT_CHECK: u8 = 4; // 1.0 ply for check
pub const FRAC_EXT_PAWN_PUSH: u8 = 2; // 0.5 ply for pawn push to 7th
pub const FRAC_EXT_UNIT: u8 = 4; // Units per ply

pub const MAX_DEPTH: u8 = 250;

pub const MAX_QUIESCE_DEPTH: u8 = 100;

// True size of one TT entry: three u64 words (2 data + 1 checksum)
pub const HASH_ENTRY_BYTES: u64 = 24;
// Startup default, and the value advertised by `uci` for the Hash option
pub const HASH_SIZE_MB: u64 = 128;

// Pawn hash table: 16K entries, each entry is 20 bytes (16 byte key + 4 byte score)
pub const NUM_PAWN_HASH_ENTRIES: usize = 16384;
// SPSA tuned: base=70, per_depth=54 (Run 20)
pub const ALPHA_PRUNE_MARGINS: [Score; 8] = [64, 132, 201, 241, 272, 300, 394, 372];

// Delta pruning (quiescence): skip a capture when the static eval plus the full
// captured piece value plus this margin still cannot reach alpha.
//
// Lived as a function-local const in `quiesce.rs` until NET-404. It reads the
// NNUE evaluation, so it has to be tunable, and the SPSA builder only rewrites
// this file.
pub const DELTA_MARGIN: Score = 159;

// Aspiration windows: radius around the previous iteration's score, widened one
// rung each time the search fails high or low. Past the last rung the window
// opens to +/-MAX_WINDOW.
//
// Also moved here from `search.rs` by NET-404, for the same reason.
pub const ASPIRATION_RADIUS: [Score; 6] = [14, 50, 100, 200, 400, 800];

// =============================================================================
// MOVE ORDERING CONSTANTS (SPSA tunable)
// =============================================================================

// Score thresholds for different move types (SPSA tuned, Run 9 iter 116)
pub const MOVE_SCORE_MATE_KILLER: Score = 1440;
pub const MOVE_SCORE_KILLER_1: Score = 1431;
pub const MOVE_SCORE_KILLER_2: Score = 682;
pub const MOVE_SCORE_HISTORY_MAX: Score = 637;
pub const MOVE_SCORE_DISTANT_KILLER_1: Score = 132;
pub const MOVE_SCORE_DISTANT_KILLER_2: Score = 179;
pub const MOVE_SCORE_COUNTERMOVE: Score = 254;
pub const MOVE_SCORE_PAWN_PUSH_7TH: Score = 336;
pub const MOVE_SCORE_PAWN_PUSH_6TH: Score = 38;

// History table divisors (scale i16 history to score range) (SPSA tuned, Run 9 iter 116)
pub const COUNTERMOVE_HISTORY_DIVISOR: i32 = 333;
pub const FOLLOWUP_HISTORY_DIVISOR: i32 = 696;
pub const CAPTURE_HISTORY_DIVISOR: i32 = 558;

// Gravity cap for all history tables: entry += bonus - entry * |bonus| / HISTORY_MAX
// keeps every table bounded within roughly [-HISTORY_MAX, HISTORY_MAX]
pub const HISTORY_MAX: i32 = 16384;

// Correction history: per-side tables keyed by pawn-structure hash that learn
// the systematic gap between static eval and resolved search scores
pub const CORRECTION_HISTORY_SIZE: usize = 16384; // power of two (indexed by key & (SIZE-1))
pub const CORRECTION_HISTORY_GRAIN: i32 = 262; // stored units per centipawn
pub const CORRECTION_HISTORY_MAX: i32 = 16267; // entry cap = +/-64cp of correction
pub const CORRECTION_HISTORY_WEIGHT_MAX: i32 = 19; // EMA weight cap (of 256)

// Scales butterfly history into move-ordering scores (16384 / 26 ~= 624, the
// previous MOVE_SCORE_HISTORY_MAX weight)
pub const HISTORY_DIVISOR: i32 = 32;

pub const TICKER_MILLIS: u16 = 500;

// LMR structure (NET-1194). A move is a reduction candidate from the second
// searched child at incoming depth > LMR_MIN_DEPTH. The old move-count gate
// (LMR_LEGAL_MOVES_BEFORE_ATTEMPT = 3) and the absolute exemptions for
// killers, checking moves, extended moves and captures are gone, replaced by
// +/-1 terms and a continuous history term in search.rs.
pub const LMR_MIN_DEPTH: u8 = 2; // SPSA tuned, Run 20

// Continuous history terms on the shared [-HISTORY_MAX, HISTORY_MAX] gravity
// scale (Ethereal's divisors; its tables use the same 16384 gravity). The quiet
// term sums butterfly, countermove and follow-up history, so it spans about
// +/-3 * HISTORY_MAX and can move the descent by several plies before the
// [1, depth - 1] clamp. These replaced the four +/-1 threshold constants
// (7826 / -2178 butterfly, 8237 / -9943 continuation) that NET-1240 measured
// firing on 0.5% and 46.6% of decisions after NET-1192.
pub const LMR_QUIET_HISTORY_DIVISOR: i32 = 9106;
pub const LMR_CAPTURE_HISTORY_DIVISOR: i32 = 4952;
// Captures and non-queen promotions start from a flat descent of 3 (two plies
// below the unreduced child) and buy it back with capture history and a
// gives-check bonus, as in Ethereal's Step 18B.
pub const LMR_CAPTURE_BASE: i32 = 3;

// NET-1194 component switches. The full bundle lost its first SPRT (-39 +/- 26
// Elo at 1+0.01, 2026-09-08); the arms recorded on the ticket found that the
// tactical reductions were the damage (arm A, captures off: +5.5 +/- 7.6,
// inconclusive) and that giving plies back anywhere else hurt (threat term,
// in-check exemption, old gates). Arm E - captures off AND no PV-node
// discount - passed: +11 +/- 10 Elo, H1 accepted at 3,230 games. Defaults are
// arm E; the switches stay so the other components can be re-tested in one
// line (a milder capture base is the obvious follow-up).
pub const LMR_TACTICAL: bool = false; // reduce captures and underpromotions
pub const LMR_IN_CHECK: bool = true; // reduce at in-check (check-extended) nodes
pub const LMR_FROM_SECOND_MOVE: bool = true; // candidates from the second searched child, else the fourth
pub const LMR_SOFT_EXEMPTIONS: bool = true; // killers and checking quiets get -1, else they are exempt
pub const LMR_THREAT_TERM: bool = false; // pre-bundle -1 when the null move failed by more than a piece
pub const LMR_PV_FLAG: bool = false; // +1 only at scout nodes; off applies it everywhere, as the dead PV branch on main did

// Precomputed ln values * 1000 for integers 1-63 (ln(0) undefined, use 0)
// ln(1)=0, ln(2)=693, ln(3)=1099, ln(4)=1386, etc.
// Used by both LMR table and mobility table generation.
const LN_TABLE: [u32; 64] = [
    0, 0, 693, 1099, 1386, 1609, 1792, 1946, 2079, 2197, 2303, 2398, 2485, 2565, 2639, 2708, 2773, 2833, 2890, 2944, 2996, 3045, 3091,
    3135, 3178, 3219, 3258, 3296, 3332, 3367, 3401, 3434, 3466, 3497, 3526, 3555, 3584, 3611, 3638, 3664, 3689, 3714, 3738, 3761, 3784,
    3807, 3829, 3850, 3871, 3892, 3912, 3932, 3951, 3970, 3989, 4007, 4025, 4043, 4060, 4078, 4094, 4111, 4127, 4143,
];

// LMR reduction table: indexed by [depth][move_count]
// Formula: floor(0.75 + ln(depth) * ln(move_count) / 2.5)
// More conservative than Stockfish's formula to avoid over-pruning
// Precomputed for depths 0-63 and move counts 0-63
//
// Since NET-1194 the table value is the total descent `R` in Ethereal's
// convention: the child is searched at `depth + extension - R`, so R == 1 is
// the ordinary depth - 1 child and the extra reduction is R - 1. search.rs
// adds +1 at non-PV nodes, so a late quiet at a scout node reduces exactly as
// it did before (by the table value) while a PV node reduces one ply less.
// The LMR reduction schedule: `reduction = BASE + ln(depth) * ln(moves) / DIVISOR`.
//
// These two numbers shape the whole table and had never been measured until
// NET-603 - they were literals buried in the `const fn` below. They matter: a
// single LMR gate change moved the bench tree 38%, where NET-404 moved ten
// eval-scaled margins 25-30% and changed nothing measurable.
//
// Scaled by 1000 because the table is built in a `const fn` with integer maths.
// A LARGER divisor means SHALLOWER reductions.
pub const LMR_BASE_X1000: u32 = 840; // 0.75
pub const LMR_DIVISOR_X1000: u32 = 2686; // 2.5

// The table's own gates. The depth gate matches LMR_MIN_DEPTH (depth > 2); the
// move gate is the second searched child. NET-1194 lowered it from 4 - NET-603
// noted it had never moved with the SPSA-tuned attempt gate.
pub const LMR_TABLE_MIN_DEPTH: usize = 3;
pub const LMR_TABLE_MIN_MOVES: usize = 2;

pub const LMR_TABLE: [[u8; 64]; 64] = generate_lmr_table(LMR_BASE_X1000, LMR_DIVISOR_X1000);

// Takes the two schedule inputs as arguments so the `tune` feature can rebuild
// the table at run time with other values.
pub const fn generate_lmr_table(base_x1000: u32, divisor_x1000: u32) -> [[u8; 64]; 64] {
    let mut table = [[0u8; 64]; 64];
    let mut depth = 0usize;
    while depth < 64 {
        let mut move_count = 0usize;
        while move_count < 64 {
            if depth >= LMR_TABLE_MIN_DEPTH && move_count >= LMR_TABLE_MIN_MOVES {
                // reduction = BASE + ln(depth) * ln(move_count) / DIVISOR
                // LN_TABLE holds ln(x) * 1000, so the product is scaled by 1e6.
                let ln_d = LN_TABLE[depth];
                let ln_m = LN_TABLE[move_count];
                let reduction = (base_x1000 + (ln_d * ln_m) / divisor_x1000) / 1000;
                table[depth][move_count] = reduction as u8;
            }
            move_count += 1;
        }
        depth += 1;
    }
    table
}

/// Get LMR reduction for given depth and move count
#[inline(always)]
pub fn lmr_reduction(depth: u8, move_count: u8) -> u8 {
    let d = (depth as usize).min(63);
    let m = (move_count as usize).min(63);
    #[cfg(feature = "tune")]
    {
        crate::tune::lmr_table_entry(d, m)
    }
    #[cfg(not(feature = "tune"))]
    {
        LMR_TABLE[d][m]
    }
}

/// Generate a mobility bonus table using logarithmic curve: f(x) = base + scale/100 * ln(1+x)
/// Uses LN_TABLE (ln values * 1000) for const fn compatibility.
const fn generate_mobility_table<const N: usize>(base: Score, scale_x100: i32) -> [Score; N] {
    let mut table = [0i32; N];
    let mut i = 0;
    while i < N {
        let ln_val = LN_TABLE[i + 1] as i32; // ln(i+1) * 1000
        let scaled = scale_x100 * ln_val; // scale_x100 * ln_val (units: 100_000)
        table[i] = base
            + if scaled >= 0 {
                (scaled + 50000) / 100000
            } else {
                (scaled - 50000) / 100000
            };
        i += 1;
    }
    table
}

pub const SCOUT_MINIMUM_DISTANCE_FROM_LEAF: u8 = 2;

// Mobility curve parameters: f(x) = base + scale/100 * ln(1+x)
// Generated via generate_mobility_table const fn from LN_TABLE
pub const BISHOP_MOBILITY_BASE: Score = -15;
pub const BISHOP_MOBILITY_SCALE_X100: i32 = 1059; // SPSA tuned, Run 14
pub const VALUE_BISHOP_MOBILITY: [Score; 14] = generate_mobility_table::<14>(BISHOP_MOBILITY_BASE, BISHOP_MOBILITY_SCALE_X100);
pub const VALUE_BISHOP_PAIR_FEWER_PAWNS_BONUS: Score = 4; // SPSA tuned, Run 14
pub const VALUE_BISHOP_PAIR: Score = 5; // SPSA tuned, Run 20
pub const VALUE_GUARDED_PASSED_PAWN: Score = 25;
// Rook behind passed pawn (Tarrasch rule): rooks are strongest supporting passed pawns from behind
// As the pawn advances, the rook's scope increases; and it protects the pawn's advance
pub const VALUE_ROOK_BEHIND_PASSED_PAWN: Score = 37; // SPSA tuned, Run 20
pub const VALUE_KNIGHT_OUTPOST: Score = 18; // SPSA tuned, Run 20
pub const VALUE_PASSED_PAWN_BONUS: [Score; 6] = [18, 14, 14, 39, 70, 88]; // SPSA tuned, Run 12
                                                                          // Bonus for connected passed pawns (two passed pawns on adjacent files)
                                                                          // They're very dangerous as they support each other toward promotion
pub const VALUE_CONNECTED_PASSED_PAWNS: [Score; 6] = [10, 22, 27, 39, 76, 87]; // SPSA tuned, Run 12
pub const VALUE_BACKWARD_PAWN_PENALTY: Score = 27; // SPSA tuned, Run 20
pub const DOUBLED_PAWN_PENALTY: Score = 26; // SPSA tuned, Run 20
pub const ISOLATED_PAWN_PENALTY: Score = 11; // SPSA tuned, Run 20

pub const VALUE_ROOKS_ON_SAME_FILE: Score = 8; // SPSA tuned, Run 20
pub const ROOKS_ON_SEVENTH_RANK_BONUS: Score = 20; // SPSA tuned, Run 20
pub const KING_THREAT_BONUS_KNIGHT: Score = 10; // SPSA tuned, Run 12
pub const KING_THREAT_BONUS_QUEEN: Score = 14; // SPSA tuned, Run 12
pub const KING_THREAT_BONUS_BISHOP: Score = 12;
pub const KING_THREAT_BONUS_ROOK: Score = 9; // SPSA tuned, Run 12

pub const PAWN_ADJUST_MAX_MATERIAL: Score = (QUEEN_VALUE_AVERAGE + ROOK_VALUE_AVERAGE) as Score;
pub const VALUE_KING_CANNOT_CATCH_PAWN: Score = 418; // SPSA tuned, Run 12
pub const VALUE_KING_CANNOT_CATCH_PAWN_PIECES_REMAIN: Score = 425; // SPSA tuned, Run 12

pub const VALUE_KING_DISTANCE_PASSED_PAWN_MULTIPLIER: Score = 2; // SPSA tuned, Run 12

// King supporting own passed pawns in endgame
// Bonus for friendly king being close to its own passed pawns
// Formula: (7 - distance) * rank_index * multiplier / 4
// More valuable for advanced pawns (higher rank_index)
pub const VALUE_KING_SUPPORTS_PASSED_PAWN: Score = 6; // SPSA tuned, Run 12

pub const KNIGHT_FORK_THREAT_SCORE: Score = 5;

pub const ROOK_OPEN_FILE_BONUS: Score = 28; // SPSA tuned, Run 20
pub const ROOK_SEMI_OPEN_FILE_BONUS: Score = 22; // SPSA tuned, Run 20

// Queen mobility bonus based on number of squares available (0-27)
pub const QUEEN_MOBILITY_BASE: Score = -10; // SPSA tuned, Run 14
pub const QUEEN_MOBILITY_SCALE_X100: i32 = 743; // SPSA tuned, Run 14
pub const VALUE_QUEEN_MOBILITY: [Score; 28] = generate_mobility_table::<28>(QUEEN_MOBILITY_BASE, QUEEN_MOBILITY_SCALE_X100);

// King centralization bonus for endgames - extra bonus beyond PST when material is low
// This encourages the king to actively participate in the endgame
// Indexed by king square (same layout as PST: h1=0, a8=63)
// Values increased to make king activity more impactful
pub const VALUE_KING_ENDGAME_CENTRALIZATION: [Score; 64] = [
    0, 4, 8, 12, 12, 8, 4, 0, // rank 1
    4, 8, 16, 24, 24, 16, 8, 4, // rank 2
    8, 16, 32, 40, 40, 32, 16, 8, // rank 3
    12, 24, 40, 48, 48, 40, 24, 12, // rank 4
    12, 24, 40, 48, 48, 40, 24, 12, // rank 5
    8, 16, 32, 40, 40, 32, 16, 8, // rank 6
    4, 8, 16, 24, 24, 16, 8, 4, // rank 7
    0, 4, 8, 12, 12, 8, 4, 0, // rank 8
];

// Material threshold below which we apply extra king centralization bonus
// This triggers when queens are off or material is significantly reduced
// Roughly no queens + at most one rook per side = ~2100, or queen + minor = ~2800
pub const ENDGAME_MATERIAL_THRESHOLD: Score = QUEEN_VALUE_AVERAGE + KNIGHT_VALUE_AVERAGE;

// King activity: bonus for king attacking enemy pieces in endgames
// Attacking minor pieces (bishops/knights) is valuable as it restricts them
pub const VALUE_KING_ATTACKS_MINOR: Score = 28; // SPSA tuned, Run 12
                                                // Attacking rooks is also valuable
pub const VALUE_KING_ATTACKS_ROOK: Score = 9; // SPSA tuned, Run 12

// King mobility: bonus per safe square the king can move to in endgames
// A king with more safe squares is more active and flexible
// This helps identify when moving the king improves its activity
pub const VALUE_KING_MOBILITY: Score = 9; // SPSA tuned, Run 12

// Bishop vs Knight imbalance
// Bishops are stronger in open positions (fewer pawns), knights in closed positions (more pawns)
// With 16 pawns (max), knights get bonus; with 0 pawns, bishops get bonus
// The bonus is per minor piece imbalance (e.g., having 2 bishops vs 2 knights)
// At 8 pawns (average), imbalance is neutral
pub const BISHOP_KNIGHT_IMBALANCE_BONUS: Score = 20; // SPSA tuned, Run 14

// Trapped piece penalties
// Pieces that are trapped (very limited mobility) lose significant value
pub const TRAPPED_BISHOP_PENALTY: Score = 100; // SPSA tuned, Run 20
pub const TRAPPED_ROOK_PENALTY: Score = 50; // SPSA tuned, Run 20

// Space evaluation: bonus per safe square controlled in opponent's territory
// More important in closed positions with many pawns
pub const SPACE_BONUS_PER_SQUARE: Score = 14; // SPSA tuned, Run 20

// Blocked passed pawn: penalty when enemy king guards the promotion square
// A passed pawn that can never promote should lose most of its bonus
// This should be larger than the passed pawn bonus for that rank
pub const BLOCKED_PASSED_PAWN_PENALTY: Score = 54; // SPSA tuned, Run 12

// Knight blockade: penalty when enemy knight controls the promotion square
// Similar to king blockade but slightly smaller since knight can be driven away
// Applied per blocked passed pawn
pub const KNIGHT_BLOCKADE_PENALTY: Score = 51; // SPSA tuned, Run 12

// General knight activity: bonus for knights attacking enemy pawns
// This applies in all positions, not just Q vs N+pawns
pub const KNIGHT_ATTACKS_PAWN_GENERAL_BONUS: Score = 3; // SPSA tuned, Run 14

// Time management constants
pub const TM_SOFT_FACTOR: f64 = 0.6;
// Moves assumed to remain when the GUI sends no `movestogo` (NET-2039, TMDIV
// arm). The clock share per move is 1 / (this + 1) before the soft factor.
//
// With the previous value of 30 the engine finished the median 10 s + 0.1 s
// game with 4.2 s of its 10 s base clock unused, 94% of games with more than a
// quarter of it, and never fell below 5% (3,000 NET-1759 confirmation games).
// A shorter horizon spends that reserve in the opening and middlegame. At low
// clock the increment and the TM_HARD_MAX_FRACTION cap dominate either way.
pub const TM_DEFAULT_MOVES_TO_GO: u64 = 20;
pub const TM_HARD_FACTOR: f64 = 2.5;
pub const TM_HARD_MAX_FRACTION: f64 = 0.25;
/// Low-clock guard (NET-2039): the soft and hard budget floors are
/// `TM_BUDGET_FLOOR_MS`, reduced to remaining/40 and remaining/20 when the clock
/// is too short to afford it, so the floor cannot overspend the clock.
pub const TM_BUDGET_FLOOR_MS: u64 = 10;
pub const TM_LOW_CLOCK_SOFT_DIVISOR: u64 = 40;
pub const TM_LOW_CLOCK_HARD_DIVISOR: u64 = 20;
/// Root tablebase shortcut guard (NET-2039): with less than this many
/// milliseconds on the clock the root Syzygy lookup is skipped and the normal
/// search plays the move under the low-clock budgets. The lookup reads the
/// tablebase files and cannot be interrupted; lookups of 45 to 788 ms were
/// measured on a busy host, and at 5+0 they lost won endings on time.
/// Above this clock the lookup runs with a deadline
/// (`TM_ROOT_TB_FALLBACK_RESERVE_MS`).
pub const TM_ROOT_TB_MIN_CLOCK_MS: u64 = 250;
/// Root tablebase lookup deadline. The lookup cannot be interrupted, so it has
/// a deadline: the hard limit less a reserve for searching the move normally
/// if the tables have not answered. The reserve is this many milliseconds, or
/// half of the time to the hard limit when that is less. The hard limit is at
/// most `TM_HARD_MAX_FRACTION` of the clock, so a slow lookup can no longer
/// outlast the clock.
pub const TM_ROOT_TB_FALLBACK_RESERVE_MS: u64 = 50;
pub const TM_STABILITY_THRESHOLD: u8 = 4;
pub const TM_SCORE_DROP_THRESHOLD: Score = 50;
pub const TM_SCORE_DROP_EXTEND: f64 = 1.5;
pub const TM_INSTABILITY_EXTEND: f64 = 1.3;
pub const TM_MIN_DEPTH_FOR_TM: u8 = 5;

// Predictive iteration cutoff (NET-339).
//
// The soft limit can only be tested between iterations: once an iteration has
// started, nothing but the hard limit stops it. So starting an iteration that
// cannot finish inside the soft budget silently promotes that move to the hard
// budget, which is TM_HARD_FACTOR/TM_SOFT_FACTOR = ~4.2x larger. Measured on
// v1.0.48 at 60+0.6, the median move cost 2.41x its soft limit for exactly this
// reason, and roughly one move in six ran to the full hard limit.
//
// Before starting iteration N+1 we therefore predict its cost as the measured
// cost of iteration N multiplied by this factor, and decline to start it if the
// prediction lands past the soft limit. The multiplier is an effective
// branching factor: the search tree grows geometrically, so iteration N+1
// typically costs 1.5-3x iteration N once the tree is past the shallow depths.
pub const TM_ITERATION_GROWTH: f64 = 1.8;

// Ceiling on the cumulative soft-limit extension (NET-339).
//
// TM_INSTABILITY_EXTEND and TM_SCORE_DROP_EXTEND are applied once per iteration
// and each only clamped against end_time, so on a position where the best move
// keeps changing they compound geometrically and saturate the soft limit at the
// hard limit - which is TM_HARD_FACTOR/TM_SOFT_FACTOR = ~4.2x the intended
// budget. Measured: moves costing exactly 4.17x soft, i.e. the whole hard
// ceiling, which at 60+0.6 is 6.1s of a 60s game on a single move.
//
// An unstable position genuinely deserves more time, so the extensions stay -
// but bounded in total, relative to the ORIGINAL soft budget rather than
// creeping up to the emergency ceiling.
pub const TM_MAX_EXTENSION_FACTOR: f64 = 2.0;

// Node-fraction time management (NET-1759, TMNODE arm).
//
// After each completed iteration the soft budget is scaled by the share of the
// search that went into the current best root move. A move that absorbed most
// of the nodes is settled and can be played sooner; a move holding a small
// share means the search is still undecided and deserves more of the budget.
//
//   factor = clamp((TM_NODE_BASE - fraction) * TM_NODE_SCALE,
//                  TM_NODE_FACTOR_MIN, TM_NODE_FACTOR_MAX)
//
// This is the (1.5 - f) * 1.35 form used by Berserk, Obsidian and Clover; it is
// 1.0 at f = 0.7593 (1.5 - 1/1.35), 2.0 (capped) with no concentration and
// 0.675 when every node went to the best move. The distribution of f in Rival
// games is unmeasured, so the effect on average time use is unknown; the arm
// is tested by games, not by a time-use target. With no node information
// (total 0) the factor is 1.0.
// The scaled limit is still clamped to the NET-339 extension ceiling and the
// hard limit, and only applies to clock-derived budgets (soft < hard), never to
// movetime/exact budgets. Frozen for NET-1759; not tuned.
pub const TM_NODE_FRACTION: bool = true;
pub const TM_NODE_BASE: f64 = 1.5;
pub const TM_NODE_SCALE: f64 = 1.35;
pub const TM_NODE_FACTOR_MIN: f64 = 0.5;
pub const TM_NODE_FACTOR_MAX: f64 = 2.0;
