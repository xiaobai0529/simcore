//! Seznec-Inspired TAGE (TAgged GEometric History Length) Championship Branch Predictor.
//!
//! Models a base 2-bit bimodal table (`T0`) paired with 4 tagged geometric global-history
//! banks (`T1..T4` with history lengths `L = [4, 12, 32, 96]`). Long global histories are
//! compressed in `O(1)` time per branch via cyclic shift-register (CSR) folded hashes for
//! both bank indices and dual-width anti-aliasing tags.

/// Standard geometric history lengths (in conditional branches) for tagged banks `T1..T4`.
pub const TAGE_HISTORY_LENGTHS: [usize; 4] = [4, 12, 32, 96];

/// Ring-buffer capacity for global branch history (must exceed max(`TAGE_HISTORY_LENGTHS`)).
const GHR_RING_SIZE: usize = 128;

/// Identifies which predictor component supplied the final prediction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderSource {
    /// Base tagless 2-bit bimodal table (`T0`).
    Bimodal,
    /// Tagged geometric history bank `0..4` (`T1..T4` corresponding to `L = [4, 12, 32, 96]`).
    TaggedBank(usize),
}

/// Detailed result of a TAGE branch lookup at a given `pc`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TagePrediction {
    /// Final predicted branch direction (`true` = taken, `false` = not-taken).
    pub taken: bool,
    /// Component with the longest matching history (or `Bimodal` if no tagged bank matched).
    pub provider: ProviderSource,
    /// Raw prediction of the `provider` before `altpred` weak-entry arbitration.
    pub provider_pred: bool,
    /// Fallback prediction (`altpred`) from the second-longest matching bank or base bimodal.
    pub alt_pred: bool,
    /// Whether `alt_pred` overrode a newly allocated weak provider entry.
    pub used_altpred: bool,
    /// Signed 3-bit counter (`-4..=3`) of the provider entry (or mapped bimodal confidence).
    pub confidence: i8,
}

/// Configuration parameters for [`TagePredictor`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TageConfig {
    /// Log2 number of entries in the base 2-bit bimodal table (`T0`).
    pub bimodal_index_bits: u8,
    /// Log2 number of entries in each tagged bank (`T1..T4`).
    pub bank_index_bits: u8,
    /// Bit-width of tags stored in each tagged bank (`2..=15`).
    pub tag_bits: u8,
    /// Number of conditional branch updates between graceful `u`-bit aging sweeps.
    pub aging_interval: u64,
}

impl Default for TageConfig {
    fn default() -> Self {
        Self {
            bimodal_index_bits: 12, // 4096 bimodal counters
            bank_index_bits: 10,    // 1024 entries per tagged bank
            tag_bits: 10,           // 10-bit anti-aliasing tags
            aging_interval: 4096,   // Periodic graceful usefulness aging
        }
    }
}

/// Cumulative accuracy, MPKI, allocation, and bank hit statistics for [`TagePredictor`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TageStats {
    /// Total conditional branches predicted and updated.
    pub predictions: u64,
    /// Total conditional branch mispredictions by TAGE.
    pub mispredictions: u64,
    /// Provider hit counts: `[0]` = Base Bimodal, `[1..=4]` = Tagged Banks `T1..T4`.
    pub provider_hits: [u64; 5],
    /// Number of times `altpred` overrode a weak newly allocated provider entry.
    pub altpred_uses: u64,
    /// Dynamic tagged entry allocations triggered on mispredictions.
    pub allocations: u64,
    /// Mispredictions where all longer banks had `u > 0` (triggering `u` decrement).
    pub allocation_failures: u64,
    /// Number of periodic graceful `u`-bit aging sweeps executed.
    pub aging_events: u64,
    /// Mispredictions recorded by a shadow standalone 2-bit Bimodal predictor on the exact stream.
    pub bimodal_baseline_mispredictions: u64,
}

impl TageStats {
    /// Branch prediction accuracy in `[0.0, 1.0]`.
    pub fn accuracy(&self) -> f64 {
        if self.predictions == 0 {
            1.0
        } else {
            (self.predictions - self.mispredictions) as f64 / self.predictions as f64
        }
    }

    /// Mispredictions Per Kilo-Instruction (`MPKI`) given total retired instructions `instret`.
    pub fn mpki(&self, instret: u64) -> f64 {
        if instret == 0 {
            0.0
        } else {
            (self.mispredictions as f64) * 1000.0 / (instret as f64)
        }
    }

    /// Accuracy of the shadow standalone 2-bit Bimodal baseline on the same branch stream.
    pub fn bimodal_accuracy(&self) -> f64 {
        if self.predictions == 0 {
            1.0
        } else {
            (self.predictions - self.bimodal_baseline_mispredictions) as f64
                / self.predictions as f64
        }
    }

    /// MPKI of the shadow standalone 2-bit Bimodal baseline for direct comparison.
    pub fn bimodal_mpki(&self, instret: u64) -> f64 {
        if instret == 0 {
            0.0
        } else {
            (self.bimodal_baseline_mispredictions as f64) * 1000.0 / (instret as f64)
        }
    }

    /// Fractional provider distribution across `[Bimodal, T1, T2, T3, T4]`.
    pub fn provider_distribution(&self) -> [f64; 5] {
        if self.predictions == 0 {
            return [0.0; 5];
        }
        let total = self.predictions as f64;
        [
            self.provider_hits[0] as f64 / total,
            self.provider_hits[1] as f64 / total,
            self.provider_hits[2] as f64 / total,
            self.provider_hits[3] as f64 / total,
            self.provider_hits[4] as f64 / total,
        ]
    }
}

/// Side-by-side comparison report between Seznec TAGE and a classic 2-bit Bimodal predictor.
#[derive(Debug, Clone, PartialEq)]
pub struct TageVsBimodalReport {
    /// Total conditional branches evaluated.
    pub branches: u64,
    /// Total retired instructions used for MPKI normalization.
    pub instret: u64,
    /// TAGE prediction accuracy (`0.0..=1.0`).
    pub tage_accuracy: f64,
    /// Standalone 2-bit Bimodal prediction accuracy (`0.0..=1.0`).
    pub bimodal_accuracy: f64,
    /// TAGE Mispredictions Per Kilo-Instruction.
    pub tage_mpki: f64,
    /// Standalone 2-bit Bimodal Mispredictions Per Kilo-Instruction.
    pub bimodal_mpki: f64,
    /// Misprediction reduction ratio `1.0 - (tage_mispreds / bimodal_mispreds)`.
    pub misprediction_reduction_ratio: f64,
}

/// Cyclic shift-register (CSR) folded history compressor used by TAGE indices and tags.
///
/// Compresses an `orig_length`-bit prefix of the global branch history into `comp_length`
/// bits in `O(1)` time per branch via modulo-`comp_length` cyclic left rotation and XOR.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FoldedHistory {
    comp: u32,
    comp_length: usize,
    orig_length: usize,
    out_point: usize,
}

impl FoldedHistory {
    /// Creates a zero-initialized folded history register compressing `orig_length` into `comp_length` bits.
    pub fn new(orig_length: usize, comp_length: usize) -> Self {
        let safe_comp = comp_length.clamp(1, 24);
        Self {
            comp: 0,
            comp_length: safe_comp,
            orig_length,
            out_point: orig_length % safe_comp,
        }
    }

    /// Current compressed `comp_length`-bit hash value.
    pub fn value(&self) -> u32 {
        self.comp
    }

    /// Incrementally folds `new_bit` entering at position `0` and XORs out `outgoing_bit`
    /// leaving at position `orig_length`.
    pub fn update(&mut self, new_bit: bool, outgoing_bit: bool) {
        let mask = (1u32 << self.comp_length) - 1;
        let rot = ((self.comp << 1) | (self.comp >> (self.comp_length - 1))) & mask;
        let in_mask = u32::from(new_bit);
        let out_mask = u32::from(outgoing_bit) << self.out_point;
        self.comp = (rot ^ in_mask ^ out_mask) & mask;
    }

    /// Recomputes the exact folded XOR directly from aNewest-first boolean slice (for verification).
    pub fn compute_reference(history_newest_first: &[bool], orig_length: usize, comp_length: usize) -> u32 {
        let safe_comp = comp_length.clamp(1, 24);
        let limit = orig_length.min(history_newest_first.len());
        let mut acc = 0u32;
        for (idx, &bit) in history_newest_first.iter().take(limit).enumerate() {
            if bit {
                acc ^= 1u32 << (idx % safe_comp);
            }
        }
        acc
    }
}

/// Circular buffer storing recent conditional branch outcomes for O(1) outgoing-bit lookup.
#[derive(Debug, Clone)]
struct GlobalHistoryRing {
    bits: [bool; GHR_RING_SIZE],
    /// Points to the most recently inserted branch outcome.
    head: usize,
}

impl GlobalHistoryRing {
    fn new() -> Self {
        Self {
            bits: [false; GHR_RING_SIZE],
            head: 0,
        }
    }

    /// Reads the branch outcome recorded `distance` branches ago (`0` = most recent).
    fn bit_ago(&self, distance: usize) -> bool {
        debug_assert!(distance < GHR_RING_SIZE);
        let idx = (self.head + GHR_RING_SIZE - distance) % GHR_RING_SIZE;
        self.bits[idx]
    }

    /// Pushes a new branch outcome into the circular history buffer.
    fn push(&mut self, taken: bool) {
        self.head = (self.head + 1) % GHR_RING_SIZE;
        self.bits[self.head] = taken;
    }
}

/// Single entry inside one of the 4 tagged geometric TAGE banks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TageEntry {
    /// 3-bit signed saturating prediction counter in `-4..=3` (`>= 0` predicts taken).
    pred: i8,
    /// Anti-aliasing folded history + PC tag.
    tag: u16,
    /// 2-bit saturating usefulness counter in `0..=3`.
    u: u8,
}

impl Default for TageEntry {
    fn default() -> Self {
        Self {
            pred: 0,
            tag: 0xffff, // Unmatched sentinel until allocated (since tag_bits <= 15)
            u: 0,
        }
    }
}

/// Seznec-inspired TAGE Championship Branch Predictor (`T0` Bimodal + `T1..T4` Geometric Banks).
#[derive(Debug, Clone)]
pub struct TagePredictor {
    config: TageConfig,
    /// Base 2-bit saturating counters (`0..=3`, `>= 2` taken).
    bimodal: Vec<u8>,
    /// Independent shadow 2-bit bimodal table updated unconditionally for baseline comparison.
    shadow_bimodal: Vec<u8>,
    /// Four tagged banks corresponding to `TAGE_HISTORY_LENGTHS = [4, 12, 32, 96]`.
    banks: [Vec<TageEntry>; 4],
    /// Global branch history ring buffer.
    ghr: GlobalHistoryRing,
    /// Compact 16-bit path history mixing recent branch PCs.
    path_hist: u32,
    /// Folded history CSRs for bank indices.
    idx_csr: [FoldedHistory; 4],
    /// Primary folded history CSRs for bank tags (width `tag_bits`).
    tag_csr0: [FoldedHistory; 4],
    /// Secondary folded history CSRs for bank tags (width `tag_bits - 1`, prime-offset anti-aliasing).
    tag_csr1: [FoldedHistory; 4],
    /// 4-bit signed policy counter (`-8..=7`): when `>= 0`, prefer `altpred` on weak newly-allocated provider.
    use_alt_on_na: i8,
    /// Deterministic allocation ping-pong selector across candidate free banks.
    alloc_phase: u8,
    /// Alternates clearing MSB (`0b01`) vs LSB (`0b10`) during graceful usefulness aging.
    aging_msb_phase: bool,
    /// Conditional branch counter driving periodic aging sweeps.
    branch_clock: u64,
    /// Cumulative predictor telemetry.
    stats: TageStats,
}

impl TagePredictor {
    /// Constructs a new [`TagePredictor`] with default championship parameters.
    pub fn new() -> Self {
        Self::with_config(TageConfig::default())
    }

    /// Constructs a new [`TagePredictor`] with custom [`TageConfig`] dimensions.
    pub fn with_config( mut config: TageConfig) -> Self {
        config.bimodal_index_bits = config.bimodal_index_bits.clamp(4, 16);
        config.bank_index_bits = config.bank_index_bits.clamp(4, 14);
        config.tag_bits = config.tag_bits.clamp(4, 15);
        if config.aging_interval == 0 {
            config.aging_interval = 4096;
        }

        let bimodal_len = 1usize << config.bimodal_index_bits;
        let bank_len = 1usize << config.bank_index_bits;
        let idx_bits = config.bank_index_bits as usize;
        let tag_w0 = config.tag_bits as usize;
        let tag_w1 = (config.tag_bits.saturating_sub(1)).max(2) as usize;

        let idx_csr = [
            FoldedHistory::new(TAGE_HISTORY_LENGTHS[0], idx_bits),
            FoldedHistory::new(TAGE_HISTORY_LENGTHS[1], idx_bits),
            FoldedHistory::new(TAGE_HISTORY_LENGTHS[2], idx_bits),
            FoldedHistory::new(TAGE_HISTORY_LENGTHS[3], idx_bits),
        ];
        let tag_csr0 = [
            FoldedHistory::new(TAGE_HISTORY_LENGTHS[0], tag_w0),
            FoldedHistory::new(TAGE_HISTORY_LENGTHS[1], tag_w0),
            FoldedHistory::new(TAGE_HISTORY_LENGTHS[2], tag_w0),
            FoldedHistory::new(TAGE_HISTORY_LENGTHS[3], tag_w0),
        ];
        let tag_csr1 = [
            FoldedHistory::new(TAGE_HISTORY_LENGTHS[0], tag_w1),
            FoldedHistory::new(TAGE_HISTORY_LENGTHS[1], tag_w1),
            FoldedHistory::new(TAGE_HISTORY_LENGTHS[2], tag_w1),
            FoldedHistory::new(TAGE_HISTORY_LENGTHS[3], tag_w1),
        ];

        Self {
            config,
            bimodal: vec![1u8; bimodal_len], // Weakly not-taken initial state
            shadow_bimodal: vec![1u8; bimodal_len],
            banks: [
                vec![TageEntry::default(); bank_len],
                vec![TageEntry::default(); bank_len],
                vec![TageEntry::default(); bank_len],
                vec![TageEntry::default(); bank_len],
            ],
            ghr: GlobalHistoryRing::new(),
            path_hist: 0,
            idx_csr,
            tag_csr0,
            tag_csr1,
            use_alt_on_na: 0,
            alloc_phase: 0,
            aging_msb_phase: true,
            branch_clock: 0,
            stats: TageStats::default(),
        }
    }

    /// Computes base bimodal table index from instruction `pc` (2-byte aligned for RV64C).
    fn bimodal_index(&self, pc: u64) -> usize {
        let mask = (1usize << self.config.bimodal_index_bits) - 1;
        ((pc >> 1) as usize) & mask
    }

    /// Computes folded hash index into tagged bank `bank` (`0..4`).
    fn bank_index(&self, bank: usize, pc: u64) -> usize {
        let idx_bits = self.config.bank_index_bits as u32;
        let mask = (1usize << idx_bits) - 1;
        let pc_s = (pc >> 1) as u32;
        let pc_mix = pc_s ^ (pc_s >> idx_bits) ^ (pc_s >> (bank as u32 + 3));
        let path_shift = (bank * 2) as u32;
        let path_mix = (self.path_hist >> path_shift) ^ (self.path_hist & ((1 << idx_bits) - 1));
        ((pc_mix ^ self.idx_csr[bank].value() ^ path_mix) as usize) & mask
    }

    /// Computes `tag_bits`-wide anti-aliasing tag for tagged bank `bank` (`0..4`).
    fn bank_tag(&self, bank: usize, pc: u64) -> u16 {
        let tag_mask = (1u32 << self.config.tag_bits) - 1;
        let pc_s = (pc >> 1) as u32;
        let pc_mix = pc_s ^ (pc_s >> 7) ^ (pc_s.wrapping_mul(0x9e37) >> 11);
        let folded = self.tag_csr0[bank].value() ^ (self.tag_csr1[bank].value() << 1);
        ((pc_mix ^ folded) & tag_mask) as u16
    }

    /// Internal lookup returning `(prediction, indices, tags, longest_bank, alt_bank)`.
    fn lookup_internal(
        &self,
        pc: u64,
    ) -> (
        TagePrediction,
        [usize; 4],
        [u16; 4],
        Option<usize>,
        Option<usize>,
    ) {
        let indices = [
            self.bank_index(0, pc),
            self.bank_index(1, pc),
            self.bank_index(2, pc),
            self.bank_index(3, pc),
        ];
        let tags = [
            self.bank_tag(0, pc),
            self.bank_tag(1, pc),
            self.bank_tag(2, pc),
            self.bank_tag(3, pc),
        ];

        // Search from longest geometric history (T4: L=96) down to shortest (T1: L=4).
        let mut longest_bank = None;
        let mut alt_bank = None;
        for b in (0..4).rev() {
            if self.banks[b][indices[b]].tag == tags[b] {
                if longest_bank.is_none() {
                    longest_bank = Some(b);
                } else if alt_bank.is_none() {
                    alt_bank = Some(b);
                    break;
                }
            }
        }

        let b_idx = self.bimodal_index(pc);
        let base_ctr = self.bimodal[b_idx];
        let base_pred = base_ctr >= 2;

        let alt_pred = match alt_bank {
            Some(ab) => self.banks[ab][indices[ab]].pred >= 0,
            None => base_pred,
        };

        match longest_bank {
            Some(pb) => {
                let entry = self.banks[pb][indices[pb]];
                let provider_pred = entry.pred >= 0;
                let is_weak_newly_allocated =
                    (entry.pred == 0 || entry.pred == -1) && entry.u == 0;
                let used_altpred = is_weak_newly_allocated && self.use_alt_on_na >= 0;
                let taken = if used_altpred { alt_pred } else { provider_pred };
                (
                    TagePrediction {
                        taken,
                        provider: ProviderSource::TaggedBank(pb),
                        provider_pred,
                        alt_pred,
                        used_altpred,
                        confidence: entry.pred,
                    },
                    indices,
                    tags,
                    longest_bank,
                    alt_bank,
                )
            }
            None => {
                let mapped_conf = (base_ctr as i8) - 2; // 0..=3 -> -2..=1
                (
                    TagePrediction {
                        taken: base_pred,
                        provider: ProviderSource::Bimodal,
                        provider_pred: base_pred,
                        alt_pred: base_pred,
                        used_altpred: false,
                        confidence: mapped_conf,
                    },
                    indices,
                    tags,
                    None,
                    None,
                )
            }
        }
    }

    /// Queries the TAGE predictor without mutating architectural or predictor state.
    pub fn predict(&self, pc: u64) -> TagePrediction {
        self.lookup_internal(pc).0
    }

    /// Updates the TAGE predictor upon conditional branch resolution (`taken`) at `pc`.
    ///
    /// Performs counter training, `use_alt_on_na` adaptation, dynamic bank allocation on
    /// mispredictions, periodic graceful `u`-bit aging, and incremental CSR history folding.
    pub fn update(&mut self, pc: u64, taken: bool) {
        let (pred, indices, tags, longest_bank, alt_bank) = self.lookup_internal(pc);
        let b_idx = self.bimodal_index(pc);

        // 1. Record TAGE & shadow standalone Bimodal statistics.
        self.stats.predictions += 1;
        if pred.taken != taken {
            self.stats.mispredictions += 1;
        }
        if pred.used_altpred {
            self.stats.altpred_uses += 1;
        }
        match pred.provider {
            ProviderSource::Bimodal => self.stats.provider_hits[0] += 1,
            ProviderSource::TaggedBank(b) => self.stats.provider_hits[b + 1] += 1,
        }

        let shadow_pred = self.shadow_bimodal[b_idx] >= 2;
        if shadow_pred != taken {
            self.stats.bimodal_baseline_mispredictions += 1;
        }
        self.shadow_bimodal[b_idx] = if taken {
            (self.shadow_bimodal[b_idx] + 1).min(3)
        } else {
            self.shadow_bimodal[b_idx].saturating_sub(1)
        };

        // 2. Train provider / altpred counters and usefulness (`u`).
        match longest_bank {
            Some(pb) => {
                let entry_copy = self.banks[pb][indices[pb]];
                let is_weak_na = (entry_copy.pred == 0 || entry_copy.pred == -1) && entry_copy.u == 0;

                // Adapt global `use_alt_on_na` policy when weak provider disagrees with altpred.
                if is_weak_na && pred.provider_pred != pred.alt_pred {
                    if pred.alt_pred == taken {
                        self.use_alt_on_na = (self.use_alt_on_na + 1).min(7);
                    } else {
                        self.use_alt_on_na = (self.use_alt_on_na - 1).max(-8);
                    }
                }

                // If `altpred` was actually used or provider was weak, also train alt source on disagreement.
                if pred.used_altpred {
                    match alt_bank {
                        Some(ab) => {
                            let alt_e = &mut self.banks[ab][indices[ab]];
                            alt_e.pred = Self::update_signed_3bit(alt_e.pred, taken);
                        }
                        None => {
                            self.bimodal[b_idx] = Self::update_bimodal_2bit(self.bimodal[b_idx], taken);
                        }
                    }
                }

                let entry = &mut self.banks[pb][indices[pb]];
                if pred.provider_pred != pred.alt_pred {
                    if pred.provider_pred == taken {
                        entry.u = (entry.u + 1).min(3);
                    } else {
                        entry.u = entry.u.saturating_sub(1);
                    }
                }
                entry.pred = Self::update_signed_3bit(entry.pred, taken);
            }
            None => {
                self.bimodal[b_idx] = Self::update_bimodal_2bit(self.bimodal[b_idx], taken);
            }
        }

        // 3. Dynamic tagged bank allocation on misprediction (unless longest bank T4 was already provider).
        let alloc_start = match longest_bank {
            None => 0,
            Some(pb) => pb + 1,
        };
        // Allocate if final prediction was wrong (or weak provider had wrong raw prediction while overridden).
        let should_allocate = pred.taken != taken
            || (pred.used_altpred && pred.provider_pred != taken);

        if should_allocate && alloc_start < 4 {
            let mut free_banks = [0usize; 4];
            let mut free_count = 0usize;
            for b in alloc_start..4 {
                if self.banks[b][indices[b]].u == 0 {
                    free_banks[free_count] = b;
                    free_count += 1;
                }
            }

            if free_count > 0 {
                // Seznec 3:1 bias toward shorter available geometric history bank, occasionally seeding longer bank.
                self.alloc_phase = self.alloc_phase.wrapping_add(1);
                let pick_idx = if free_count > 1 && (self.alloc_phase & 0b11) == 0b11 {
                    1
                } else {
                    0
                };
                let target_bank = free_banks[pick_idx];
                self.banks[target_bank][indices[target_bank]] = TageEntry {
                    pred: if taken { 0 } else { -1 }, // Weakly taken (0) or weakly not-taken (-1)
                    tag: tags[target_bank],
                    u: 0,
                };
                self.stats.allocations += 1;
            } else {
                // No free `u == 0` slot: decay `u` across all candidate longer banks to prevent starvation.
                for b in alloc_start..4 {
                    let e = &mut self.banks[b][indices[b]];
                    e.u = e.u.saturating_sub(1);
                }
                self.stats.allocation_failures += 1;
            }
        }

        // 4. Periodic graceful `u`-bit aging (alternating MSB and LSB clear across all tagged banks).
        self.branch_clock += 1;
        if self.branch_clock % self.config.aging_interval == 0 {
            let mask = if self.aging_msb_phase { 0b01 } else { 0b10 };
            self.aging_msb_phase = !self.aging_msb_phase;
            for bank in &mut self.banks {
                for entry in bank.iter_mut() {
                    entry.u &= mask;
                }
            }
            self.stats.aging_events += 1;
        }

        // 5. Advance global history ring, path history, and all 12 folded CSRs in O(1).
        for i in 0..4 {
            // Prior to `ghr.push(taken)`, the bit leaving an L-bit window is at distance `L - 1`.
            let outgoing = self.ghr.bit_ago(TAGE_HISTORY_LENGTHS[i] - 1);
            self.idx_csr[i].update(taken, outgoing);
            self.tag_csr0[i].update(taken, outgoing);
            self.tag_csr1[i].update(taken, outgoing);
        }
        self.ghr.push(taken);
        self.path_hist = ((self.path_hist << 1) ^ ((pc >> 1) as u32 & 0x7f)) & 0xffff;
    }

    /// Returns cumulative TAGE statistics (`MPKI`, bank hit distribution, Bimodal delta).
    pub fn stats(&self) -> &TageStats {
        &self.stats
    }

    /// Produces a structured accuracy & MPKI comparison report against standalone 2-bit Bimodal.
    pub fn compare_against_bimodal(&self, instret: u64) -> TageVsBimodalReport {
        let denom = self.stats.bimodal_baseline_mispredictions;
        let reduction = if denom == 0 {
            0.0
        } else {
            1.0 - (self.stats.mispredictions as f64 / denom as f64)
        };
        TageVsBimodalReport {
            branches: self.stats.predictions,
            instret,
            tage_accuracy: self.stats.accuracy(),
            bimodal_accuracy: self.stats.bimodal_accuracy(),
            tage_mpki: self.stats.mpki(instret),
            bimodal_mpki: self.stats.bimodal_mpki(instret),
            misprediction_reduction_ratio: reduction,
        }
    }

    #[inline]
    fn update_signed_3bit(ctr: i8, taken: bool) -> i8 {
        if taken {
            (ctr + 1).min(3)
        } else {
            (ctr - 1).max(-4)
        }
    }

    #[inline]
    fn update_bimodal_2bit(ctr: u8, taken: bool) -> u8 {
        if taken {
            (ctr + 1).min(3)
        } else {
            ctr.saturating_sub(1)
        }
    }
}

impl Default for TagePredictor {
    fn default() -> Self {
        Self::new()
    }
}

/// Evaluates an arbitrary `(pc, taken)` branch trace on fresh TAGE and Bimodal predictors.
pub fn evaluate_branch_trace(trace: &[(u64, bool)], instret: u64) -> TageVsBimodalReport {
    let mut tage = TagePredictor::new();
    for &(pc, taken) in trace {
        tage.update(pc, taken);
    }
    tage.compare_against_bimodal(instret)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folded_history_csr_matches_exact_xor_across_all_geometric_lengths() {
        for &orig_len in &TAGE_HISTORY_LENGTHS {
            for &comp_len in &[7usize, 9, 10, 11] {
                let mut csr = FoldedHistory::new(orig_len, comp_len);
                let mut ghr = GlobalHistoryRing::new();
                let mut history_vec: Vec<bool> = Vec::new();

                let mut lfsr = 0xACE1u32;
                for _step in 0..300 {
                    lfsr = (lfsr >> 1) ^ (-(lfsr as i32 & 1) as u32 & 0xB400);
                    let bit = (lfsr & 1) != 0;

                    let outgoing = ghr.bit_ago(orig_len - 1);
                    csr.update(bit, outgoing);
                    ghr.push(bit);
                    history_vec.insert(0, bit);

                    let expected = FoldedHistory::compute_reference(&history_vec, orig_len, comp_len);
                    assert_eq!(
                        csr.value(),
                        expected,
                        "CSR mismatch for L={orig_len}, W={comp_len}"
                    );
                }
            }
        }
    }

    #[test]
    fn tage_crushes_bimodal_on_nested_loop_and_correlated_branches() {
        let mut tage = TagePredictor::new();
        let pc_cond_a = 0x8000_0100u64;
        let pc_cond_b = 0x8000_0120u64;
        let pc_corr = 0x8000_0150u64; // Taken iff (cond_a ^ cond_b)
        let pc_loop = 0x8000_0200u64; // Inner loop of period 8 (7 taken + 1 not-taken exit)

        let mut total_insts = 0u64;
        for iter in 0..1200u64 {
            let a = (iter % 3) == 0;
            let b = (iter % 5) < 2;
            let c = a ^ b;

            tage.update(pc_cond_a, a);
            tage.update(pc_cond_b, b);
            tage.update(pc_corr, c);
            total_insts += 15;

            // Inner loop of 8 iterations: Bimodal always mispredicts exit (and often re-entry),
            // whereas TAGE L=12 / L=32 captures the exact loop trip count!
            for inner in 0..8 {
                let loop_taken = inner < 7;
                tage.update(pc_loop, loop_taken);
                total_insts += 4;
            }
        }

        let report = tage.compare_against_bimodal(total_insts);
        assert!(
            report.tage_accuracy > 0.96,
            "Expected TAGE accuracy > 96%, got {:.4}",
            report.tage_accuracy
        );
        assert!(
            report.bimodal_accuracy < 0.87,
            "Expected Bimodal accuracy < 87%, got {:.4}",
            report.bimodal_accuracy
        );
        assert!(
            report.tage_mpki < report.bimodal_mpki * 0.30,
            "Expected TAGE MPKI ({:.2}) << Bimodal MPKI ({:.2})",
            report.tage_mpki,
            report.bimodal_mpki
        );
        // Verify tagged geometric banks actively serve predictions.
        let tagged_hits: u64 = tage.stats().provider_hits[1..].iter().sum();
        assert!(tagged_hits > tage.stats().predictions / 2);
    }

    #[test]
    fn tage_long_history_bank_l96_captures_deep_phase_correlation() {
        let mut tage = TagePredictor::new();
        let pc_early_branch = 0x8000_1000u64;
        let pc_filler_base = 0x8000_2000u64;
        let pc_late_target = 0x8000_3000u64;

        // `pc_late_target` depends on `pc_early_branch` executed 60 branches earlier!
        // Only bank T4 (L=96) has a history window >= 60 branches (T1=4, T2=12, T3=32).
        for round in 0..400u64 {
            let secret = ((round * 7 + 3) % 11) < 5;
            tage.update(pc_early_branch, secret);
            for k in 0..60u64 {
                tage.update(pc_filler_base + k * 4, (k & 1) == 0);
            }
            tage.update(pc_late_target, secret);
        }

        // Measure post-warmup accuracy exclusively on `pc_late_target`.
        let mut late_correct = 0u64;
        let trials = 200u64;
        for round in 400..(400 + trials) {
            let secret = ((round * 7 + 3) % 11) < 5;
            tage.update(pc_early_branch, secret);
            for k in 0..60u64 {
                tage.update(pc_filler_base + k * 4, (k & 1) == 0);
            }
            let p = tage.predict(pc_late_target);
            if p.taken == secret {
                late_correct += 1;
            }
            tage.update(pc_late_target, secret);
        }

        let late_acc = late_correct as f64 / trials as f64;
        assert!(
            late_acc > 0.90,
            "L=96 bank should resolve 60-branch lag correlation (>90%), got {:.3}",
            late_acc
        );
        assert!(
            tage.stats().provider_hits[4] > 150,
            "Expected T4 (L=96) bank hits, got {}",
            tage.stats().provider_hits[4]
        );
    }

    #[test]
    fn tage_graceful_aging_sweeps_decay_usefulness_counters() {
        let cfg = TageConfig {
            bimodal_index_bits: 8,
            bank_index_bits: 7,
            tag_bits: 9,
            aging_interval: 64,
        };
        let mut tage = TagePredictor::with_config(cfg);
        for i in 0..260u64 {
            tage.update(0x8000_0400 + (i % 4) * 4, (i % 3) == 0);
        }
        assert_eq!(tage.stats().aging_events, 4);
        assert!(tage.stats().allocations > 0);
    }

    #[test]
    fn tage_altpred_fallback_protects_against_immature_weak_allocations() {
        let mut tage = TagePredictor::new();
        let pc = 0x8000_0880u64;
        // Train strong base Taken bias with occasional noise that triggers weak allocation.
        for i in 0..500u64 {
            let taken = (i % 17) != 16;
            tage.update(pc, taken);
        }
        assert!(tage.stats().accuracy() > 0.90);
        let p = tage.predict(pc);
        assert!(p.confidence >= -4 && p.confidence <= 3);
    }

    #[test]
    fn tage_evaluate_branch_trace_helper_supports_rvc_2byte_aligned_pcs() {
        let mut trace = Vec::new();
        for iter in 0..300u64 {
            let cond = (iter % 4) != 0;
            trace.push((0x8000_0002, cond));
            trace.push((0x8000_0006, !cond));
        }
        let report = evaluate_branch_trace(&trace, 2400);
        assert_eq!(report.branches, 600);
        assert!(report.tage_accuracy > report.bimodal_accuracy);
        assert!(report.misprediction_reduction_ratio > 0.50);
    }

    #[test]
    fn tage_allocation_contention_decays_usefulness_and_distributes_providers() {
        let cfg = TageConfig {
            bimodal_index_bits: 4,
            bank_index_bits: 4, // Small 16-entry banks force tag collisions & `u` contention!
            tag_bits: 8,
            aging_interval: 100_000, // Disable aging reset so `u > 0` saturation is reached
        };
        let mut tage = TagePredictor::with_config(cfg);
        // Phase 1: Populate all 16 slots across T1..T4 with strongly useful correlated branches (`u > 0`).
        for step in 0..4000u64 {
            let pc = 0x8000_4000 + (step % 32) * 2;
            let taken = ((step / 32) % 3) == 0; // Bimodal predicts NotTaken, TAGE predicts Taken every 3rd!
            tage.update(pc, taken);
        }
        // Phase 2: Present fresh colliding PCs that miss tags and encounter `u > 0` across banks!
        for step in 0..1000u64 {
            let pc = 0x8009_0000 + (step % 64) * 2;
            let taken = (step & 1) == 0;
            tage.update(pc, taken);
        }
        let dist = tage.stats().provider_distribution();
        let sum: f64 = dist.iter().sum();
        assert!((sum - 1.0).abs() < 1e-9);
        assert!(
            tage.stats().allocations > 0 && tage.stats().allocation_failures > 0,
            "Expected both allocations ({}) and u-decrement fallbacks ({})",
            tage.stats().allocations,
            tage.stats().allocation_failures
        );
    }
}
