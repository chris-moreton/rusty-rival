//! NNUE evaluation, EXPERIMENTAL king-bucket variant (NET-2174, feature `kb4`).
//!
//! Inputs: 4 horizontally mirrored king buckets x 768 (layout kb4hm-v1, codex
//! handoff push-2027/02-trainer3/layout.json). Everything after the feature
//! transformer is the same as `nnue.rs`. Not built by default.
//!
//! Architecture: (768 → 512)x2 → 8 with SCReLU activation
//! - 768 inputs: Chess768 piece-square features (64 squares × 6 pieces × 2 colors)
//! - 512 hidden neurons, dual perspective (side-to-move + not-side-to-move)
//! - 8 material-count output buckets
//!
//! The network weights are quantized to i16 and embedded in the binary.
//! Accumulators are incrementally updated using bitboard diffs.

use crate::types::{Mover, Pieces, Position, Score};
use std::fmt;
use std::sync::{Arc, OnceLock};

// Network dimensions
/// Four mirrored king buckets of 768 piece-square inputs each (layout kb4hm-v1).
pub const INPUT_SIZE: usize = KING_BUCKETS * 768;
/// King input buckets after horizontal mirroring.
pub const KING_BUCKETS: usize = 4;
/// Hidden layer width. **Must match the embedded net** — the loader's format
/// detection distinguishes single-bucket from bucketed, *not* 256 from 512, so
/// a 512-wide net read with this set to 256 loads without error and evaluates
/// garbage. Change this and `EMBEDDED_NET` together (NET-324).
pub const HIDDEN_SIZE: usize = 512;

/// Number of output buckets, selected by material count (NET-321).
///
/// A single-bucket net is loaded as 8 identical buckets, so the inference path
/// is uniform and a pre-bucket net evaluates bit-identically to before.
pub const NUM_OUTPUT_BUCKETS: usize = 8;

/// Bucket divisor. Must match bullet's `MaterialCount<N>`, which uses
/// `32usize.div_ceil(N)` — verified against pinned bullet rev 7bc395f3 in
/// `crates/bullet_lib/src/game/outputs.rs`.
const OUTPUT_BUCKET_DIVISOR: u32 = 4; // 32.div_ceil(8)

/// Select the output bucket for a position, reproducing bullet's formula:
/// `(occ.count_ones() - 2) / 32.div_ceil(N)`.
///
/// This MUST match the trainer exactly. If it doesn't, the engine reads a
/// different bucket's weights than training wrote, and the net evaluates
/// plausibly but wrongly — it will load fine and produce sane-looking numbers.
#[inline(always)]
pub fn output_bucket(piece_count: u32) -> usize {
    // saturating_sub guards a malformed position with fewer than two pieces;
    // min() guards a 33+ piece position. Neither occurs in legal play, but a
    // panic or out-of-bounds read in the hottest path is not worth the risk.
    ((piece_count.saturating_sub(2) / OUTPUT_BUCKET_DIVISOR) as usize).min(NUM_OUTPUT_BUCKETS - 1)
}

// Quantization constants (must match training config)
const QA: i32 = 255; // L0 weight/bias and accumulator scale
/// L1 (output) weight scale. The output bias is stored at scale `QA * QB`.
///
/// Set at build time by `RIVAL_KB4_QB`; 64 when unset, which is bullet's
/// historical export and every kb4 net up to kb4-512-600. It must equal the
/// scale the net file named by `RIVAL_KB4_NET` was exported with: the file
/// format carries no scale, so a mismatch loads without error and evaluates
/// every position too large or too small by the ratio of the two scales.
///
/// Why it is configurable (NET-2213, 2 January 2027): at 1/64 the rounding of
/// the output weights alone moved kb4-512-600 by 11.6 cp RMS from the trained
/// float net, with a fixed offset per material bucket of -15 to +10 cp. The
/// same checkpoint exported at 1/256 is within 6 cp RMS.
const QB: i32 = match option_env!("RIVAL_KB4_QB") {
    Some(text) => parse_output_scale(text),
    None => 64,
};

/// Parse `RIVAL_KB4_QB` at compile time: a power of two from 64 to 1024.
/// Anything else is a compile error, not a silently wrong evaluation.
const fn parse_output_scale(text: &str) -> i32 {
    let bytes = text.as_bytes();
    assert!(
        !bytes.is_empty() && bytes.len() <= 4,
        "RIVAL_KB4_QB must be 64, 128, 256, 512 or 1024"
    );
    let mut value: i32 = 0;
    let mut i = 0;
    while i < bytes.len() {
        assert!(bytes[i].is_ascii_digit(), "RIVAL_KB4_QB must be 64, 128, 256, 512 or 1024");
        value = value * 10 + (bytes[i] - b'0') as i32;
        i += 1;
    }
    assert!(
        value >= 64 && value <= 1024 && value & (value - 1) == 0,
        "RIVAL_KB4_QB must be 64, 128, 256, 512 or 1024"
    );
    value
}

/// The output scale this binary was built with, for tools and tests.
pub const OUTPUT_SCALE: i32 = QB;
const EVAL_SCALE: i32 = 575; // Converts network output to centipawns

/// Embedded network weights (trained with bullet, quantised.bin format).
///
/// NET-1445 full-corpus WDL25 network, seed 198273616, 600 superbatches
/// over 512,363,260 Stockfish depth-9 records. The historical blanket result
/// flip is retained; target blend is 25% result and 75% teacher score.
/// The runtime output scale is 575 (training scale 400).
///
/// The filename retains its historical net1095 spelling for path compatibility;
/// its contents are the new NET-1445 network, not net1095. SHA-256:
/// `efb2a47d2aece73939066679f0445ea3d542ed36faff6a9b4134b62aa50e743c`.
/// See `docs/net1445-v1.0.70.md` for provenance and qualification limits.
///
/// ⚠ **Every other net in `nets/` is incompatible with this build.** They were
/// all trained against the inverted WDL label that the transposed L1 indexing
/// in `evaluate()` used to cancel out. Now that the indexing is correct, those
/// nets evaluate *backwards*: swapping this `include_bytes!` to any of them
/// yields an engine that plays to lose, and it will pass every structural check
/// on the way — `check_net`'s sign checks are the only thing that catches it.
/// They are kept only as a record of the experiments that produced them.
///
/// To train a replacement, the corpus must carry a **white-relative** score and
/// a **white-relative** result. `bulletformat` flips both for black to move; it
/// does not want side-to-move-relative input, despite what the field order
/// suggests. The corpus in S3 is not stored that way and needs its result field
/// flipped first — see NET-400 for the transform and the verification.
// EXPERIMENTAL (NET-2174): the net is named at build time, never defaulted.
const EMBEDDED_NET: &[u8] = include_bytes!(env!("RIVAL_KB4_NET"));

// =============================================================================
// Network
// =============================================================================

/// Quantised NNUE network weights, loaded once at startup.
pub struct NnueNetwork {
    /// L0 weights indexed as [feature][neuron] for cache-friendly incremental updates.
    /// Each feature's `HIDDEN_SIZE` weights are contiguous in memory.
    l0_weights: Box<[[i16; HIDDEN_SIZE]; INPUT_SIZE]>,
    /// L0 biases: initial accumulator values before any features are added.
    l0_biases: [i16; HIDDEN_SIZE],
    /// L1 weights, one `2 * HIDDEN_SIZE`-wide row per output bucket (bucket-major).
    ///
    /// Within a row: first `HIDDEN_SIZE` are side-to-move, the second half are
    /// not-side-to-move, matching the trainer's `stm.concat(ntm)` layout.
    ///
    /// ## Two layout facts that will bite a retrain if ignored
    ///
    /// 1. **Bucket-major is what bullet writes** *only because* the trainer's
    ///    `l1w` save entry has `.transpose()`. Derived from pinned rev 7bc395f3:
    ///    `new_affine` builds `Shape::new(out, in)` = (8, 1024), and
    ///    `transpose_impl` writes `new_buf[cols*i + j] = weights[rows*j + i]`,
    ///    i.e. `[bucket][1024]`. Drop the `.transpose()` and this silently
    ///    becomes `[1024][bucket]`.
    /// 2. **The perspective halves are STM-first**, matching the trainer's
    ///    `stm.concat(ntm)`: indices `0..HIDDEN_SIZE` are STM and the second
    ///    half are NTM. `nnue_eval_signs_are_correct` guards this convention
    ///    and fails loudly if a retrained net has its halves transposed.
    l1_weights: Box<[[i16; 2 * HIDDEN_SIZE]; NUM_OUTPUT_BUCKETS]>,
    /// L1 bias per bucket (scale QA*QB).
    l1_biases: [i16; NUM_OUTPUT_BUCKETS],
}

impl fmt::Debug for NnueNetwork {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "NnueNetwork({}x{})", INPUT_SIZE, HIDDEN_SIZE)
    }
}

impl NnueNetwork {
    /// Load the embedded network.
    pub fn embedded() -> Self {
        Self::from_bytes(EMBEDDED_NET)
    }

    /// The embedded network, parsed once per process and shared by every
    /// search state. The weights are read-only after loading, so engine
    /// instances in one process share them safely and none pays the parse
    /// (about 800 KB) again.
    pub fn shared() -> Arc<Self> {
        static SHARED: OnceLock<Arc<NnueNetwork>> = OnceLock::new();
        SHARED.get_or_init(|| Arc::new(Self::embedded())).clone()
    }

    /// Load network from raw quantised.bin bytes.
    ///
    /// Accepts **both output formats at the compiled `HIDDEN_SIZE`** and
    /// normalises to the bucketed representation:
    ///
    /// * single-bucket: `l0w[768][H] + l0b[H] + l1w[2H] + l1b[1]`
    /// * 8-bucket:      `l0w[768][H] + l0b[H] + l1w[8][2H] + l1b[8]`
    ///
    /// A single-bucket net at the current width is replicated into all 8
    /// buckets. Width is a compile-time property: a 256-wide file is
    /// deliberately rejected by this 512-wide build rather than ambiguously
    /// parsed as another format.
    ///
    /// All values are little-endian i16. l0_weights is stored as [768][H]
    /// during loading for cache-friendly feature-indexed access.
    ///
    /// Note the format is detected by size rather than matched exactly: the
    /// shipped net carries 62 trailing bytes beyond what is read (bullet
    /// padding), so an equality check would be brittle.
    pub fn from_bytes(data: &[u8]) -> Self {
        // Reject a net whose width doesn't match HIDDEN_SIZE before reading a
        // single byte. The format detection below distinguishes single-bucket
        // from bucketed, but NOT 256-wide from 512-wide: a mismatched net either
        // runs off the end of the buffer (panic with an opaque index message) or,
        // if the file happens to be larger, is read as plausible garbage and
        // silently evaluates nonsense. Both are far worse than failing here.
        // Strict size: exactly the kb4hm-v1 export, or that plus bullet's
        // padding to a 64-byte boundary (repeating ASCII "bullet").
        let need = 2 * (INPUT_SIZE * HIDDEN_SIZE + HIDDEN_SIZE + NUM_OUTPUT_BUCKETS * 2 * HIDDEN_SIZE + NUM_OUTPUT_BUCKETS);
        let padded = need.div_ceil(64) * 64;
        assert!(
            data.len() == need || (data.len() == padded && data[need..].iter().all(|b| b"bullet".contains(b))),
            "kb4 NNUE net has the wrong size for HIDDEN_SIZE={}: got {} bytes, need {} (or {} padded)",
            HIDDEN_SIZE,
            data.len(),
            need,
            padded
        );

        let mut offset = 0;
        let mut l0_weights: Box<[[i16; HIDDEN_SIZE]; INPUT_SIZE]> = vec![[0i16; HIDDEN_SIZE]; INPUT_SIZE]
            .into_boxed_slice()
            .try_into()
            .expect("l0 size");
        for row in l0_weights.iter_mut() {
            for item in row.iter_mut() {
                *item = read_i16(data, &mut offset);
            }
        }
        let mut l0_biases = [0i16; HIDDEN_SIZE];
        for item in l0_biases.iter_mut() {
            *item = read_i16(data, &mut offset);
        }
        let mut l1_weights = Box::new([[0i16; 2 * HIDDEN_SIZE]; NUM_OUTPUT_BUCKETS]);
        let mut l1_biases = [0i16; NUM_OUTPUT_BUCKETS];
        for bucket in l1_weights.iter_mut() {
            for item in bucket.iter_mut() {
                *item = read_i16(data, &mut offset);
            }
        }
        for item in l1_biases.iter_mut() {
            *item = read_i16(data, &mut offset);
        }
        debug_assert_eq!(offset, need);

        let net = NnueNetwork {
            l0_weights,
            l0_biases,
            l1_weights,
            l1_biases,
        };
        net.assert_no_output_overflow();
        net
    }

    /// Guard the i32 accumulation in `evaluate()` at LOAD time (NET-374).
    ///
    /// `output` sums 2*HIDDEN_SIZE terms of `(s*s/QA) * w` where `s*s/QA <= QA`,
    /// so the worst case is `2 * HIDDEN_SIZE * QA * max|w|`. With the shipped
    /// net that is nowhere near i32::MAX, but nothing checked it: a retrained
    /// net with larger L1 weights would silently wrap (or panic in debug) and
    /// produce garbage evaluations with no other symptom. Scaling is widened
    /// to i64, and the second bound ensures the final result still fits Score.
    ///
    /// Done at load rather than in the loop because `evaluate()` is the hottest
    /// path in the engine and this costs nothing there.
    fn assert_no_output_overflow(&self) {
        let max_w = self
            .l1_weights
            .iter()
            .flat_map(|bucket| bucket.iter())
            .map(|w| (*w as i64).abs())
            .max()
            .unwrap_or(0);
        let max_bias = self.l1_biases.iter().map(|b| (*b as i64).abs()).max().unwrap_or(0);
        let worst = 2 * HIDDEN_SIZE as i64 * QA as i64 * max_w + max_bias;
        assert!(
            worst <= i32::MAX as i64,
            "NNUE L1 weights can overflow the i32 accumulator in evaluate(): worst case {} > {}. \
             Widen the accumulator to i64 or requantise the net.",
            worst,
            i32::MAX
        );
        assert!(
            worst.saturating_mul(EVAL_SCALE as i64) <= i32::MAX as i64 * QA as i64 * QB as i64,
            "NNUE scaled output can exceed Score: worst case {} with EVAL_SCALE {}.",
            worst,
            EVAL_SCALE
        );
    }

    /// Evaluate the position using the current accumulator.
    ///
    /// Returns a score in centipawns from the side-to-move's perspective.
    /// Uses SCReLU activation: clamp(x, 0, QA)² with quantized arithmetic.
    ///
    /// `piece_count` is the total number of pieces on the board and selects the
    /// output bucket. It must be the same count bullet used when training — see
    /// [`output_bucket`]. With a single-bucket net every bucket holds identical
    /// weights, so the value is irrelevant and the result is unchanged.
    ///
    /// The per-element `/QA` looks like it would be slow, but on aarch64 LLVM
    /// already lowers this whole loop to 8-wide i16 NEON with the division as a
    /// multiply-high plus shift, 4x unrolled. Verified by disassembly (NET-320);
    /// do not "optimise" it into explicit SIMD without measuring first.
    #[inline]
    pub fn evaluate(&self, acc: &Accumulator, stm: Mover, piece_count: u32) -> Score {
        let (stm_acc, ntm_acc) = if stm == 0 {
            (&acc.white, &acc.black)
        } else {
            (&acc.black, &acc.white)
        };

        let bucket = output_bucket(piece_count);
        let l1_weights = &self.l1_weights[bucket];

        #[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
        let mut output = unsafe { evaluate_hidden_avx2(stm_acc, ntm_acc, l1_weights) };

        #[cfg(not(all(target_arch = "x86_64", target_feature = "avx2")))]
        let mut output: i32 = {
            let mut output = 0;
            for i in 0..HIDDEN_SIZE {
                let s = (stm_acc[i] as i32).clamp(0, QA);
                let n = (ntm_acc[i] as i32).clamp(0, QA);
                // SCReLU: squared clipped ReLU, divided by QA to prevent overflow
                //
                // L1 layout: STM first [0..512], NTM second [512..1024]. These two
                // indices were transposed until v1.0.53 (NET-400). Swapping the two
                // perspectives of a dual-perspective net *negates* its output, and
                // does so symmetrically - a position and its colour mirror still
                // agreed - so nothing in the test suite caught it. What masked it in
                // play was that the training corpus had its WDL label inverted too,
                // and the two errors cancelled.
                //
                // The cancellation was not free: bullet blends the target 75% result
                // / 25% score, and only the result half was inverted, so a quarter of
                // every training target fought the other three. Correcting both ends
                // together was worth +198 +/-7 Elo over 3000 games.
                output += s * s / QA * l1_weights[i] as i32;
                output += n * n / QA * l1_weights[HIDDEN_SIZE + i] as i32;
            }
            output
        };

        // Add bias (already in scale QA*QB) and convert to centipawns
        output += self.l1_biases[bucket] as i32;
        (output as i64 * EVAL_SCALE as i64 / (QA * QB) as i64) as Score
    }
}

/// AVX2 SCReLU dot product, 16 neurons per vector.
///
/// For `n=x*x` and a clipped activation `x` in 0..=255, `floor(n/255)` is
/// exactly `((n + 1) * 257) >> 16`. The addition fits in u16, and unsigned
/// multiply-high performs the product and shift in one instruction. The
/// result is again an i16 in 0..=255, ready for `_mm256_madd_epi16` with signed
/// L1 weights.
#[cfg(all(target_arch = "x86_64", target_feature = "avx2"))]
#[inline(always)]
unsafe fn evaluate_hidden_avx2(stm: &[i16; HIDDEN_SIZE], ntm: &[i16; HIDDEN_SIZE], weights: &[i16; 2 * HIDDEN_SIZE]) -> i32 {
    use std::arch::x86_64::*;

    debug_assert_eq!(HIDDEN_SIZE % 16, 0);
    let zero = _mm256_setzero_si256();
    let one = _mm256_set1_epi16(1);
    let reciprocal = _mm256_set1_epi16(257);
    let max = _mm256_set1_epi16(QA as i16);
    let mut sum = _mm256_setzero_si256();

    for i in (0..HIDDEN_SIZE).step_by(16) {
        let s = _mm256_loadu_si256(stm.as_ptr().add(i).cast());
        let n = _mm256_loadu_si256(ntm.as_ptr().add(i).cast());
        let s = _mm256_min_epi16(_mm256_max_epi16(s, zero), max);
        let n = _mm256_min_epi16(_mm256_max_epi16(n, zero), max);
        let s = _mm256_mullo_epi16(s, s);
        let n = _mm256_mullo_epi16(n, n);
        let s = _mm256_mulhi_epu16(_mm256_add_epi16(s, one), reciprocal);
        let n = _mm256_mulhi_epu16(_mm256_add_epi16(n, one), reciprocal);
        let sw = _mm256_loadu_si256(weights.as_ptr().add(i).cast());
        let nw = _mm256_loadu_si256(weights.as_ptr().add(HIDDEN_SIZE + i).cast());
        sum = _mm256_add_epi32(sum, _mm256_madd_epi16(s, sw));
        sum = _mm256_add_epi32(sum, _mm256_madd_epi16(n, nw));
    }

    let mut lanes = [0i32; 8];
    _mm256_storeu_si256(lanes.as_mut_ptr().cast(), sum);
    lanes.into_iter().sum()
}

#[cfg(all(test, target_arch = "x86_64", target_feature = "avx2"))]
mod avx2_tests {
    use super::*;

    #[test]
    fn avx2_normalization_matches_scalar_lane_by_lane() {
        // Isolate each activation's contribution to prevent incorrect lanes
        // cancelling in a whole-vector dot-product comparison. Exercise both
        // perspectives and negative weights, including values outside clipping.
        let mut stm = [0i16; HIDDEN_SIZE];
        let mut ntm = [0i16; HIDDEN_SIZE];
        let mut weights = [0i16; 2 * HIDDEN_SIZE];
        for (i, x) in (0..=255i16).chain([i16::MIN, -1, 256, i16::MAX]).enumerate() {
            let lane = i % HIDDEN_SIZE;
            let clipped = i32::from(x).clamp(0, QA);
            for perspective in 0..2 {
                if perspective == 0 {
                    stm[lane] = x;
                } else {
                    ntm[lane] = x;
                }
                weights[perspective * HIDDEN_SIZE + lane] = -127;
                assert_eq!(
                    unsafe { evaluate_hidden_avx2(&stm, &ntm, &weights) },
                    clipped * clipped / QA * -127,
                    "x={x}, perspective={perspective}"
                );
                stm[lane] = 0;
                ntm[lane] = 0;
                weights[perspective * HIDDEN_SIZE + lane] = 0;
            }
        }
    }

    #[test]
    fn avx2_hidden_eval_matches_scalar_for_all_clipped_inputs() {
        let mut stm = [0i16; HIDDEN_SIZE];
        let mut ntm = [0i16; HIDDEN_SIZE];
        let mut weights = [0i16; 2 * HIDDEN_SIZE];
        for i in 0..HIDDEN_SIZE {
            // Cover every clipped value twice, plus both clamp boundaries.
            stm[i] = (i % 256) as i16;
            ntm[i] = if i == 0 {
                -123
            } else if i == 1 {
                999
            } else {
                255 - (i % 256) as i16
            };
            weights[i] = (i as i16 % 257) - 128;
            weights[HIDDEN_SIZE + i] = 113 - (i as i16 % 227);
        }

        let mut expected = 0i32;
        for i in 0..HIDDEN_SIZE {
            let s = (stm[i] as i32).clamp(0, QA);
            let n = (ntm[i] as i32).clamp(0, QA);
            expected += s * s / QA * weights[i] as i32;
            expected += n * n / QA * weights[HIDDEN_SIZE + i] as i32;
        }

        let actual = unsafe { evaluate_hidden_avx2(&stm, &ntm, &weights) };
        assert_eq!(actual, expected);
    }
}

#[inline(always)]
fn read_i16(data: &[u8], offset: &mut usize) -> i16 {
    let val = i16::from_le_bytes([data[*offset], data[*offset + 1]]);
    *offset += 2;
    val
}

// =============================================================================
// King context (layout kb4hm-v1)
// =============================================================================

/// A perspective's king context: which input bucket its features use, and
/// whether every square is mirrored horizontally.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct KingCtx {
    /// `bucket * 768`.
    base: usize,
    /// 7 when the perspective's king is on files e-h (mirror), else 0.
    mirror: u8,
}

/// Bucket by rank (1..8) and folded file (a..d), in standard coordinates after
/// orienting the king to its own side and mirroring files e-h onto d-a.
const KB_MAP: [[u8; 4]; 8] = [
    [0, 0, 1, 1],
    [0, 0, 1, 1],
    [2, 2, 2, 2],
    [2, 2, 2, 2],
    [3, 3, 3, 3],
    [3, 3, 3, 3],
    [3, 3, 3, 3],
    [3, 3, 3, 3],
];

/// Oriented standard square (a1=0) of a Rival square (h1=0) for a perspective:
/// white XOR 7 (file flip only), black XOR 63 (file flip and vertical flip).
#[inline(always)]
fn oriented(perspective: usize, rival_sq: i8) -> u8 {
    (rival_sq as u8) ^ if perspective == 0 { 7 } else { 63 }
}

/// The king context of `perspective` (0 = white, 1 = black) given that side's
/// own king square in Rival coordinates.
#[inline(always)]
pub fn king_ctx(perspective: usize, rival_king_sq: i8) -> KingCtx {
    let sq = oriented(perspective, rival_king_sq) as usize;
    let file = sq & 7;
    let rank = sq >> 3;
    let (mirror, folded) = if file >= 4 { (7u8, 7 - file) } else { (0u8, file) };
    KingCtx {
        base: KB_MAP[rank][folded] as usize * 768,
        mirror,
    }
}

/// Feature index of one piece for one perspective in that perspective's context.
#[inline(always)]
fn feature(perspective: usize, ctx: KingCtx, piece_color: usize, piece_type: usize, rival_sq: i8) -> usize {
    let relative_color = if perspective == 0 { piece_color } else { 1 - piece_color };
    ctx.base + relative_color * 384 + piece_type * 64 + (oriented(perspective, rival_sq) ^ ctx.mirror) as usize
}

/// Sorted active feature indices of one perspective (parity checks only).
pub fn debug_features(pieces: &[Pieces; 2], perspective: usize) -> Vec<usize> {
    let ctx = king_ctx(perspective, pieces[perspective].king_square);
    let mut out = Vec::with_capacity(32);
    for (color, side) in pieces.iter().enumerate() {
        for &(bb, piece_type) in &bitboard_piece_types(side) {
            let mut bitboard = bb;
            while bitboard != 0 {
                let sq = bitboard.trailing_zeros() as i8;
                bitboard &= bitboard - 1;
                out.push(feature(perspective, ctx, color, piece_type, sq));
            }
        }
        out.push(feature(perspective, ctx, color, 5, side.king_square));
    }
    out.sort_unstable();
    out
}

// =============================================================================
// Accumulator
// =============================================================================

/// Hidden layer values for both perspectives. Incrementally updated as pieces move.
#[derive(Clone, Debug)]
pub struct Accumulator {
    pub white: [i16; HIDDEN_SIZE],
    pub black: [i16; HIDDEN_SIZE],
}

impl Default for Accumulator {
    fn default() -> Self {
        Self::new()
    }
}

impl Accumulator {
    /// Create a zeroed accumulator (must be initialized before use).
    pub fn new() -> Self {
        Accumulator {
            white: [0; HIDDEN_SIZE],
            black: [0; HIDDEN_SIZE],
        }
    }

    /// Compute both perspectives from scratch.
    pub fn compute(&mut self, net: &NnueNetwork, position: &Position) {
        refresh_perspective(&mut self.white, net, &position.pieces, 0);
        refresh_perspective(&mut self.black, net, &position.pieces, 1);
    }
}

#[inline(always)]
fn add_row(dst: &mut [i16; HIDDEN_SIZE], row: &[i16; HIDDEN_SIZE]) {
    for j in 0..HIDDEN_SIZE {
        dst[j] = dst[j].wrapping_add(row[j]);
    }
}

#[inline(always)]
fn sub_row(dst: &mut [i16; HIDDEN_SIZE], row: &[i16; HIDDEN_SIZE]) {
    for j in 0..HIDDEN_SIZE {
        dst[j] = dst[j].wrapping_sub(row[j]);
    }
}

/// Rebuild one perspective from the board: biases plus every piece's row in
/// that perspective's own king context.
pub fn refresh_perspective(dst: &mut [i16; HIDDEN_SIZE], net: &NnueNetwork, pieces: &[Pieces; 2], perspective: usize) {
    let ctx = king_ctx(perspective, pieces[perspective].king_square);
    *dst = net.l0_biases;
    for (color, side) in pieces.iter().enumerate() {
        for &(bb, piece_type) in &bitboard_piece_types(side) {
            let mut bitboard = bb;
            while bitboard != 0 {
                let sq = bitboard.trailing_zeros() as i8;
                bitboard &= bitboard - 1;
                add_row(dst, &net.l0_weights[feature(perspective, ctx, color, piece_type, sq)]);
            }
        }
        add_row(dst, &net.l0_weights[feature(perspective, ctx, color, 5, side.king_square)]);
    }
}

// =============================================================================
// Incremental updates via bitboard diff
// =============================================================================

/// Update an accumulator in place from the boards before and after a move.
/// Provably correct generic path: both perspectives are rebuilt from `after`.
pub fn update_accumulator(acc: &mut Accumulator, net: &NnueNetwork, _pieces_before: &[Pieces; 2], pieces_after: &[Pieces; 2]) {
    refresh_perspective(&mut acc.white, net, pieces_after, 0);
    refresh_perspective(&mut acc.black, net, pieces_after, 1);
}

/// Ceiling on feature changes from one move (castling: 2 removed + 2 added).
const MAX_FEATURE_DELTA: usize = 4;

/// Fused accumulator update: compute `dst` directly from `src` in ONE pass.
/// Wrapping arithmetic makes the result independent of the order of features.
#[inline(never)]
fn fuse_features<const A: usize, const S: usize>(
    dst: &mut [i16; HIDDEN_SIZE],
    src: &[i16; HIDDEN_SIZE],
    add: [&[i16; HIDDEN_SIZE]; A],
    sub: [&[i16; HIDDEN_SIZE]; S],
) {
    for j in 0..HIDDEN_SIZE {
        let mut v = src[j];
        for a in add.iter() {
            v = v.wrapping_add(a[j]);
        }
        for s in sub.iter() {
            v = v.wrapping_sub(s[j]);
        }
        dst[j] = v;
    }
}

/// One changed piece: (colour, chess768 piece type, Rival square).
type Change = (usize, usize, i8);

/// Build a child accumulator from its parent.
///
/// Each perspective is handled on its own. If the move changed that
/// perspective's king context (its own king crossed a bucket or mirror
/// boundary, castling included) the perspective is rebuilt from the board
/// after the move. Otherwise the changed pieces are applied as deltas in the
/// unchanged context. A king move inside one context is an ordinary delta.
pub fn update_accumulator_from(
    parent: &Accumulator,
    child: &mut Accumulator,
    net: &NnueNetwork,
    pieces_before: &[Pieces; 2],
    pieces_after: &[Pieces; 2],
) {
    let mut adds: [Change; MAX_FEATURE_DELTA] = [(0, 0, 0); MAX_FEATURE_DELTA];
    let mut subs: [Change; MAX_FEATURE_DELTA] = [(0, 0, 0); MAX_FEATURE_DELTA];
    let mut n_add = 0usize;
    let mut n_sub = 0usize;
    let mut overflowed = false;

    'gather: for color in 0..2usize {
        let before = bitboard_piece_types(&pieces_before[color]);
        let after = bitboard_piece_types(&pieces_after[color]);
        for i in 0..5 {
            let (bb_before, piece_type) = before[i];
            let mut changed = bb_before ^ after[i].0;
            while changed != 0 {
                let sq = changed.trailing_zeros() as i8;
                changed &= changed - 1;
                if bb_before & (1u64 << sq) != 0 {
                    if n_sub == MAX_FEATURE_DELTA {
                        overflowed = true;
                        break 'gather;
                    }
                    subs[n_sub] = (color, piece_type, sq);
                    n_sub += 1;
                } else {
                    if n_add == MAX_FEATURE_DELTA {
                        overflowed = true;
                        break 'gather;
                    }
                    adds[n_add] = (color, piece_type, sq);
                    n_add += 1;
                }
            }
        }
        let king_before = pieces_before[color].king_square;
        let king_after = pieces_after[color].king_square;
        if king_before != king_after {
            if n_sub == MAX_FEATURE_DELTA || n_add == MAX_FEATURE_DELTA {
                overflowed = true;
                break 'gather;
            }
            subs[n_sub] = (color, 5, king_before);
            n_sub += 1;
            adds[n_add] = (color, 5, king_after);
            n_add += 1;
        }
    }

    let w = &net.l0_weights;
    for perspective in 0..2usize {
        let (dst, src) = if perspective == 0 {
            (&mut child.white, &parent.white)
        } else {
            (&mut child.black, &parent.black)
        };
        let ctx = king_ctx(perspective, pieces_after[perspective].king_square);
        if overflowed || ctx != king_ctx(perspective, pieces_before[perspective].king_square) {
            refresh_perspective(dst, net, pieces_after, perspective);
            continue;
        }
        let f = |c: Change| &w[feature(perspective, ctx, c.0, c.1, c.2)];
        match (n_add, n_sub) {
            // Quiet move (also promotion: one piece type out, another in)
            (1, 1) => fuse_features(dst, src, [f(adds[0])], [f(subs[0])]),
            // Capture, en passant, capture-promotion
            (1, 2) => fuse_features(dst, src, [f(adds[0])], [f(subs[0]), f(subs[1])]),
            // Castling seen from the side whose king did not change context
            (2, 2) => fuse_features(dst, src, [f(adds[0]), f(adds[1])], [f(subs[0]), f(subs[1])]),
            _ => {
                *dst = *src;
                for &c in &subs[..n_sub] {
                    sub_row(dst, f(c));
                }
                for &c in &adds[..n_add] {
                    add_row(dst, f(c));
                }
            }
        }
    }
}

/// Map piece bitboards to (bitboard, chess768_piece_type) pairs.
/// Note: Pieces struct has queen before rook, but Chess768 has rook=3, queen=4.
#[inline(always)]
fn bitboard_piece_types(pieces: &Pieces) -> [(u64, usize); 5] {
    [
        (pieces.pawn_bitboard, 0),
        (pieces.knight_bitboard, 1),
        (pieces.bishop_bitboard, 2),
        (pieces.rook_bitboard, 3),
        (pieces.queen_bitboard, 4),
    ]
}
