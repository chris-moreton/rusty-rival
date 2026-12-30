//! NET-2213 A04. Frozen rules: handoff 08 / units-update-spec-2.md.
//! Scores outside this module remain Rival cp; TT evals stay raw.
use crate::hash::ZOBRIST_KEYS_PIECES;
use crate::search::MATE_START;
use crate::types::{Move, Pieces, Position};
use crate::utils::{from_square_part, to_square_part};

pub const SIZE: usize = 65536;
const FEATURES: usize = 768;
const LIMIT: i64 = 1024;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    Off,
    Pawn,
    #[default]
    All,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bound {
    Exact,
    Lower,
    Upper,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Keys {
    pub pawn: u64,
    pub minor: u64,
    pub nonpawn: [u64; 2],
}
fn boards(p: &Pieces) -> [u64; 6] {
    [
        p.pawn_bitboard,
        p.knight_bitboard,
        p.rook_bitboard,
        p.bishop_bitboard,
        1u64 << p.king_square,
        p.queen_bitboard,
    ]
}
impl Keys {
    pub fn refresh(p: &Position) -> Self {
        let mut k = Self::default();
        for (c, pieces) in p.pieces.iter().enumerate() {
            for (t, mut b) in boards(pieces).into_iter().enumerate() {
                while b != 0 {
                    let sq = b.trailing_zeros() as usize;
                    b &= b - 1;
                    k.toggle(c, t, sq);
                }
            }
        }
        k
    }
    fn toggle(&mut self, c: usize, t: usize, sq: usize) {
        let salt = ZOBRIST_KEYS_PIECES[c][t][sq] as u64;
        if t == 0 {
            self.pawn ^= salt;
        } else {
            self.nonpawn[c] ^= salt;
        }
        if t == 1 || t == 3 {
            self.minor ^= salt;
        }
    }
    fn changed(&mut self, before: &[Pieces; 2], after: &[Pieces; 2]) {
        for c in 0..2 {
            for (t, (a, b)) in boards(&before[c]).into_iter().zip(boards(&after[c])).enumerate() {
                let mut changed = a ^ b;
                while changed != 0 {
                    let sq = changed.trailing_zeros() as usize;
                    changed &= changed - 1;
                    self.toggle(c, t, sq);
                }
            }
        }
    }
}

#[derive(Clone, Debug)]
struct Learner {
    tables: Vec<Vec<i16>>,
    cont: Vec<i16>,
    keys: Keys,
    key_stack: Vec<Keys>,
    moves: Vec<Option<usize>>,
    #[cfg(feature = "correction-diagnostics")]
    diagnostic: Diagnostic,
}
#[derive(Clone, Debug)]
pub struct Correction {
    pub mode: Mode,
    pub qsearch: bool,
    epoch: u64,
    learner: Option<Box<Learner>>,
}

impl Default for Correction {
    fn default() -> Self {
        let mut correction = Self {
            mode: Mode::default(),
            qsearch: true,
            epoch: 0,
            learner: None,
        };
        // Allocate the same zeroed private learner as an explicit all + qsearch
        // configuration. Library and UCI searches share these release defaults.
        correction.clear();
        correction
    }
}

/// Tests, verifier and diagnostics use the same explicit admission description.
#[derive(Clone, Copy, Debug)]
pub struct Sample {
    pub bound: Bound,
    pub depth: u8,
    pub score: i32,
    pub raw: i32,
    pub corrected: i32,
    pub in_check: bool,
    pub stopped: bool,
    pub excluded: bool,
    pub legal: bool,
    pub capture: bool,
    pub promotion: bool,
}
impl Sample {
    pub fn admissible(self) -> bool {
        !self.in_check
            && !self.stopped
            && !self.excluded
            && self.legal
            && !self.capture
            && !self.promotion
            && [self.score, self.raw, self.corrected]
                .iter()
                .all(|&x| (x as i64).abs() < MATE_START as i64)
            && match self.bound {
                Bound::Exact => true,
                Bound::Lower => self.score > self.corrected,
                Bound::Upper => self.score < self.corrected,
            }
    }
}
/// All signed divisions in Rust truncate toward zero, including negative bonuses.
pub fn bonus(s: Sample) -> i64 {
    let residual = (s.score as i64 - s.corrected as i64) * 304 / 100;
    let k = if s.bound == Bound::Upper { 18 } else { 12 };
    ((residual * s.depth as i64 * k / 128).clamp(-256, 256)) * 1061 / 1024
}
pub fn gravity(entry: i16, b: i64) -> i16 {
    let b = b.clamp(-LIMIT, LIMIT);
    (entry as i64 + b - entry as i64 * b.abs() / LIMIT) as i16
}
pub fn correction_cp(e: [i16; 6]) -> i32 {
    let [p, m, w, b, c2, c4] = e.map(i64::from);
    ((15341 * p + 10569 * m + 12906 * (w + b) + 8761 * (c2 + c4)) / 131072 * 100 / 304) as i32
}
pub fn corrected(raw: i32, delta: i32) -> i32 {
    (raw as i64 + delta as i64).clamp(-(MATE_START as i64) + 1, MATE_START as i64 - 1) as i32
}
impl Correction {
    #[inline(always)]
    pub fn enabled(&self) -> bool {
        self.mode != Mode::Off
    }
    pub fn configure(&mut self, mode: Mode, qsearch: bool) -> bool {
        if self.mode == mode && self.qsearch == qsearch {
            return false;
        }
        self.mode = mode;
        self.qsearch = qsearch;
        self.clear();
        true
    }
    pub fn clear(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.learner = if self.enabled() {
            Some(Box::new(Learner {
                tables: (0..if self.mode == Mode::All { 4 } else { 1 }).map(|_| vec![0; 2 * SIZE]).collect(),
                cont: if self.mode == Mode::All {
                    vec![0; FEATURES * FEATURES]
                } else {
                    Vec::new()
                },
                keys: Keys::default(),
                key_stack: Vec::with_capacity(256),
                moves: Vec::with_capacity(256),
                #[cfg(feature = "correction-diagnostics")]
                diagnostic: Diagnostic::default(),
            }))
        } else {
            None
        };
    }
    pub fn compatible(&self, other: &Self) -> bool {
        (self.epoch, self.mode, self.qsearch) == (other.epoch, other.mode, other.qsearch)
    }
    pub fn absorb(&mut self, other: &mut Self) {
        if (self.epoch, self.mode, self.qsearch) == (other.epoch, other.mode, other.qsearch) {
            std::mem::swap(&mut self.learner, &mut other.learner);
        }
    }
    pub fn begin_root(&mut self, p: &Position) {
        if let Some(l) = &mut self.learner {
            l.keys = Keys::refresh(p);
            l.key_stack.clear();
            l.moves.clear();
        }
    }
    pub fn before_move(&mut self, p: &Position) {
        if let Some(l) = &mut self.learner {
            if l.key_stack.is_empty() {
                l.keys = Keys::refresh(p);
            }
            l.key_stack.push(l.keys);
        }
    }
    pub fn after_move(&mut self, before: &[Pieces; 2], p: &Position, mv: Move) {
        if let Some(l) = &mut self.learner {
            l.keys.changed(before, &p.pieces);
            let c = 1 - p.mover as usize;
            let to = if from_square_part(mv) == before[c].king_square {
                p.pieces[c].king_square as usize
            } else {
                to_square_part(mv) as usize
            };
            let t = boards(&p.pieces[c])
                .iter()
                .position(|b| b & (1u64 << to) != 0)
                .expect("moved piece at destination");
            l.moves.push(Some((6 * c + t) * 64 + to));
            #[cfg(feature = "correction-diagnostics")]
            assert_eq!(l.keys, Keys::refresh(p), "incremental correction keys");
        }
    }
    pub fn push_null(&mut self, p: &Position) {
        self.before_move(p);
        if let Some(l) = &mut self.learner {
            l.moves.push(None);
        }
    }
    pub fn unmake(&mut self) {
        if let Some(l) = &mut self.learner {
            l.keys = l.key_stack.pop().expect("correction make/unmake pairing");
            l.moves.pop().expect("correction move stack");
        }
    }
    pub fn keys(&self, p: &Position) -> Keys {
        self.learner.as_ref().map_or_else(
            || Keys::refresh(p),
            |l| if l.key_stack.is_empty() { Keys::refresh(p) } else { l.keys },
        )
    }
    pub fn context_indices(&self) -> [Option<usize>; 2] {
        let Some(l) = &self.learner else { return [None, None] };
        let n = l.moves.len();
        [2, 4].map(|back| {
            if n < back || l.moves[n - back..].iter().any(Option::is_none) {
                None
            } else {
                Some(l.moves[n - back].unwrap() * FEATURES + l.moves[n - 1].unwrap())
            }
        })
    }
    fn indices(&self, p: &Position) -> [usize; 4] {
        let k = self.keys(p);
        let side = p.mover as usize * SIZE;
        [k.pawn, k.minor, k.nonpawn[0], k.nonpawn[1]].map(|key| side + (key as usize & (SIZE - 1)))
    }
    pub fn entries(&self, p: &Position) -> [i16; 6] {
        let Some(l) = &self.learner else { return [0; 6] };
        let indices = self.indices(p);
        let mut e = [0; 6];
        for (i, t) in l.tables.iter().enumerate() {
            e[i] = t[indices[i]];
        }
        if self.mode == Mode::All {
            for (i, j) in self.context_indices().into_iter().enumerate() {
                if let Some(j) = j {
                    e[4 + i] = l.cont[j];
                }
            }
        }
        e
    }
    #[inline]
    pub fn value(&self, p: &Position) -> i32 {
        correction_cp(self.entries(p))
    }
    pub fn train(&mut self, p: &Position, s: Sample) {
        if !self.enabled() || !s.admissible() {
            return;
        }
        let indices = self.indices(p);
        let contexts = self.context_indices();
        let all = self.mode == Mode::All;
        let l = self.learner.as_mut().unwrap();
        #[cfg(feature = "correction-diagnostics")]
        l.diagnostic.record(p, s);
        let b = bonus(s);
        let bonuses = [b, b * 150 / 128, b * 186 / 128, b * 186 / 128, b * 130 / 128, b * 70 / 128];
        for (i, t) in l.tables.iter_mut().enumerate() {
            t[indices[i]] = gravity(t[indices[i]], bonuses[i]);
            #[cfg(feature = "correction-diagnostics")]
            {
                l.diagnostic.updates[i] += u64::from(bonuses[i] != 0);
            }
        }
        if all {
            for (i, j) in contexts.into_iter().enumerate() {
                if let Some(j) = j {
                    l.cont[j] = gravity(l.cont[j], bonuses[4 + i]);
                    #[cfg(feature = "correction-diagnostics")]
                    {
                        l.diagnostic.updates[4 + i] += u64::from(bonuses[4 + i] != 0);
                    }
                }
            }
        }
    }
    #[cfg(feature = "correction-diagnostics")]
    pub fn diagnostic_json(&self) -> String {
        self.learner.as_ref().map_or_else(|| "null".into(), |l| l.diagnostic.json())
    }
}

#[cfg(feature = "correction-diagnostics")]
#[derive(Clone, Debug, Default)]
struct Diagnostic {
    seen: std::collections::HashSet<u128>,
    updates: [u64; 6],
    // fresh/revisited x exact/lower/upper: count, base SSE, corrected SSE.
    sums: [[[u64; 3]; 3]; 2],
}
#[cfg(feature = "correction-diagnostics")]
impl Diagnostic {
    fn record(&mut self, p: &Position, s: Sample) {
        let revisited = usize::from(!self.seen.insert(p.zobrist_lock));
        let kind = match s.bound {
            Bound::Exact => 0,
            Bound::Lower => 1,
            Bound::Upper => 2,
        };
        let err = |e: i32| {
            let r = s.score as i64 - e as i64;
            match s.bound {
                Bound::Exact => r,
                Bound::Lower => r.max(0),
                Bound::Upper => r.min(0),
            }
        };
        let a = err(s.raw);
        let b = err(s.corrected);
        let x = &mut self.sums[revisited][kind];
        x[0] += 1;
        x[1] += (a * a) as u64;
        x[2] += (b * b) as u64;
    }
    fn json(&self) -> String {
        format!(
            "{{\"updates\":{:?},\"fresh_revisited_exact_lower_upper\":{:?},\"trained_positions\":{}}}",
            self.updates,
            self.sums,
            self.seen.len()
        )
    }
}
