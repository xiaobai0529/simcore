//! PC-Indexed RPT (Reference Prediction Table) Hardware Stride + Next-Line Prefetcher.
//!
//! Implements Tien-Fu Chen & Jean-Loup Baer's classic 4-state RPT finite state machine
//! (`Init`, `Transient`, `Steady`, `NoPred`) indexed by memory-instruction `pc`, paired
//! with configurable prefetch degree (`addr + d * stride`) and optional next-line fallback.
//! Includes a set-associative shadow cache & victim filter to rigorously measure
//! **Prefetch Accuracy**, **Prefetch Coverage**, **Late/Redundant Prefetches**, and
//! **Cache Pollution**.

/// Four-state confidence FSM of a Reference Prediction Table entry (Chen & Baer, 1995).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RptState {
    /// Newly allocated entry or single stride-break recovery state (retains previous stride).
    Init,
    /// Tentative stride observed once; awaiting a matching consecutive stride to confirm.
    Transient,
    /// Stride repeated consecutively; actively emits speculative prefetches `addr + d * stride`.
    Steady,
    /// Irregular/non-strided stream detected; suppresses prefetching to avoid bus/cache pollution.
    NoPred,
}

/// Companion Next-Line prefetcher policy alongside the PC-indexed RPT stride engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NextLinePolicy {
    /// Pure RPT stride prefetcher only.
    Disabled,
    /// Issues `+1` cache line prefetch during cold sequential warm-up (`Transient` unit-line step).
    SequentialWarmup,
    /// Aggressively issues `line + line_bytes` whenever RPT emits no stride prefetches.
    AlwaysFallback,
}

/// Configuration for [`RptPrefetcher`] and its cache-pollution measurement model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PrefetchConfig {
    /// Number of entries in the PC-indexed Reference Prediction Table.
    pub rpt_entries: usize,
    /// Prefetch degree `D` (`1..=8`): emits `addr + d * stride` for `d in 1..=degree`.
    pub degree: u8,
    /// Cache line size in bytes (must be a power of two, default `64`).
    pub line_bytes: u64,
    /// Number of sets in the modeled L1 data cache.
    pub cache_sets: usize,
    /// Associativity (ways per set) of the modeled L1 data cache.
    pub cache_ways: usize,
    /// Memory fill latency (in demand-access steps) before an issued prefetch becomes timely.
    pub arrival_latency_steps: u64,
    /// Companion next-line prefetching strategy.
    pub next_line_policy: NextLinePolicy,
}

impl Default for PrefetchConfig {
    fn default() -> Self {
        Self {
            rpt_entries: 128,
            degree: 2,
            line_bytes: 64,
            cache_sets: 64,
            cache_ways: 4, // 16 KiB 4-way set-associative L1D model
            arrival_latency_steps: 1,
            next_line_policy: NextLinePolicy::SequentialWarmup,
        }
    }
}

/// Single PC-indexed entry inside the Reference Prediction Table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RptEntry {
    /// Valid bit.
    pub valid: bool,
    /// Instruction PC tag owning this entry.
    pub tag_pc: u64,
    /// Effective byte address observed on the previous execution of `tag_pc`.
    pub prev_addr: u64,
    /// Recorded signed byte stride (`curr_addr - prev_addr`).
    pub stride: i64,
    /// Current 2-bit Chen & Baer confidence state.
    pub state: RptState,
    /// Monotonic LRU timestamp for RPT replacement.
    last_touch: u64,
}

impl Default for RptEntry {
    fn default() -> Self {
        Self {
            valid: false,
            tag_pc: 0,
            prev_addr: 0,
            stride: 0,
            state: RptState::Init,
            last_touch: 0,
        }
    }
}

/// Outcome of a single memory access processed by [`RptPrefetcher::on_mem_access`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrefetchAccessOutcome {
    /// Resulting RPT state for this instruction `pc`.
    pub rpt_state: RptState,
    /// Active recorded stride in bytes for this `pc`.
    pub recorded_stride: i64,
    /// Whether the demand access hit in the prefetch-enabled cache.
    pub demand_hit: bool,
    /// Whether this demand hit consumed a previously prefetched line for the first time.
    pub prefetch_hit_useful: bool,
    /// Whether the consumed prefetched line was still in-flight (late prefetch).
    pub was_late_prefetch: bool,
    /// Speculative cache-line base addresses newly issued to memory on this access.
    pub issued_prefetch_lines: Vec<u64>,
}

/// Comprehensive hardware prefetching performance & cache-pollution telemetry.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PrefetchStats {
    /// Total demand load/store accesses observed.
    pub demand_accesses: u64,
    /// Demand hits in the prefetch-enabled cache.
    pub demand_hits: u64,
    /// Demand misses in the prefetch-enabled cache.
    pub demand_misses: u64,
    /// Demand misses in an identical shadow cache WITHOUT hardware prefetching.
    pub baseline_demand_misses: u64,
    /// Total non-redundant speculative cache-line prefetches issued to memory.
    pub issued_prefetches: u64,
    /// Issued prefetches that were subsequently demanded before eviction.
    pub useful_prefetches: u64,
    /// Useful prefetches demanded while still inside `arrival_latency_steps` (arrived late).
    pub late_prefetches: u64,
    /// Candidate prefetch addresses suppressed because the line was already cached.
    pub redundant_prefetches: u64,
    /// Prefetched lines evicted from cache without ever being demanded.
    pub unused_evicted_prefetches: u64,
    /// Demand misses directly caused by speculative prefetches evicting live demand lines.
    pub cache_pollution: u64,
}

impl PrefetchStats {
    /// **Prefetch Accuracy**: `useful_prefetches / issued_prefetches` in `[0.0, 1.0]`.
    pub fn accuracy(&self) -> f64 {
        if self.issued_prefetches == 0 {
            0.0
        } else {
            self.useful_prefetches as f64 / self.issued_prefetches as f64
        }
    }

    /// **Prefetch Coverage**: `useful_prefetches / (demand_misses + useful_prefetches)` in `[0.0, 1.0]`.
    pub fn coverage(&self) -> f64 {
        let potential_misses = self.demand_misses + self.useful_prefetches;
        if potential_misses == 0 {
            0.0
        } else {
            self.useful_prefetches as f64 / potential_misses as f64
        }
    }

    /// Net demand miss reduction relative to the no-prefetch shadow cache baseline.
    pub fn net_miss_reduction(&self) -> f64 {
        if self.baseline_demand_misses == 0 {
            0.0
        } else {
            (self.baseline_demand_misses as f64 - self.demand_misses as f64)
                / self.baseline_demand_misses as f64
        }
    }

    /// Fraction of issued prefetches that caused cache pollution (`cache_pollution / issued_prefetches`).
    pub fn pollution_rate(&self) -> f64 {
        if self.issued_prefetches == 0 {
            0.0
        } else {
            self.cache_pollution as f64 / self.issued_prefetches as f64
        }
    }

    /// Fraction of all candidate prefetches (`issued + redundant`) that were redundant.
    pub fn redundancy_rate(&self) -> f64 {
        let candidates = self.issued_prefetches + self.redundant_prefetches;
        if candidates == 0 {
            0.0
        } else {
            self.redundant_prefetches as f64 / candidates as f64
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct CacheLineSlot {
    valid: bool,
    line_addr: u64,
    last_used: u64,
    /// True if brought in by speculative prefetch and not yet touched by a demand access.
    prefetched_unused: bool,
    /// Sequence step at which memory fill completes (`demand_seq < ready_seq` => Late Prefetch).
    ready_seq: u64,
}

/// PC-Indexed RPT Stride + Next-Line Hardware Prefetcher with shadow cache pollution analyzer.
#[derive(Debug, Clone)]
pub struct RptPrefetcher {
    config: PrefetchConfig,
    line_shift: u32,
    rpt: Vec<RptEntry>,
    /// Prefetch-enabled L1D cache (`sets * ways`).
    cache: Vec<Vec<CacheLineSlot>>,
    /// Identical demand-only baseline L1D cache (`sets * ways`) for exact pollution attribution.
    baseline_cache: Vec<Vec<CacheLineSlot>>,
    /// Per-set ring of recent demand line addresses evicted specifically by speculative prefetches.
    evicted_by_prefetch: Vec<Vec<u64>>,
    step_clock: u64,
    stats: PrefetchStats,
}

impl RptPrefetcher {
    /// Creates a new [`RptPrefetcher`] with default configuration.
    pub fn new() -> Self {
        Self::with_config(PrefetchConfig::default())
    }

    /// Creates a new [`RptPrefetcher`] with custom [`PrefetchConfig`].
    pub fn with_config(mut config: PrefetchConfig) -> Self {
        if config.rpt_entries == 0 {
            config.rpt_entries = 64;
        }
        config.degree = config.degree.clamp(1, 8);
        if !config.line_bytes.is_power_of_two() || config.line_bytes < 16 {
            config.line_bytes = 64;
        }
        if config.cache_sets == 0 || !config.cache_sets.is_power_of_two() {
            config.cache_sets = 64;
        }
        config.cache_ways = config.cache_ways.max(1);

        let line_shift = config.line_bytes.trailing_zeros();
        Self {
            config,
            line_shift,
            rpt: vec![RptEntry::default(); config.rpt_entries],
            cache: vec![vec![CacheLineSlot::default(); config.cache_ways]; config.cache_sets],
            baseline_cache: vec![
                vec![CacheLineSlot::default(); config.cache_ways];
                config.cache_sets
            ],
            evicted_by_prefetch: vec![Vec::new(); config.cache_sets],
            step_clock: 0,
            stats: PrefetchStats::default(),
        }
    }

    /// Aligns an arbitrary byte address down to its cache-line boundary.
    #[inline]
    pub fn align_line(&self, addr: u64) -> u64 {
        addr & !(self.config.line_bytes - 1)
    }

    #[inline]
    fn set_index(&self, line_addr: u64) -> usize {
        ((line_addr >> self.line_shift) as usize) & (self.config.cache_sets - 1)
    }

    /// Processes a demand memory reference executed by instruction `pc` at effective address `addr`.
    ///
    /// Updates the shadow caches, transitions the Chen & Baer 4-state RPT entry for `pc`,
    /// emits speculative stride / next-line prefetches, and updates accuracy/coverage/pollution stats.
    pub fn on_mem_access(&mut self, pc: u64, addr: u64) -> PrefetchAccessOutcome {
        self.step_clock += 1;
        let now = self.step_clock;
        let demand_line = self.align_line(addr);

        // 1. Update demand-only shadow baseline cache first to know whether `demand_line`
        //    would have been a hit without prefetching.
        let baseline_hit = self.access_baseline_cache(demand_line, now);

        // 2. Access prefetch-enabled cache for the demand load/store.
        self.stats.demand_accesses += 1;
        let set_idx = self.set_index(demand_line);
        let mut demand_hit = false;
        let mut prefetch_hit_useful = false;
        let mut was_late_prefetch = false;

        if let Some(way) = self.cache[set_idx]
            .iter()
            .position(|slot| slot.valid && slot.line_addr == demand_line)
        {
            demand_hit = true;
            self.stats.demand_hits += 1;
            let slot = &mut self.cache[set_idx][way];
            slot.last_used = now;
            if slot.prefetched_unused {
                slot.prefetched_unused = false;
                prefetch_hit_useful = true;
                self.stats.useful_prefetches += 1;
                if now < slot.ready_seq {
                    was_late_prefetch = true;
                    self.stats.late_prefetches += 1;
                }
            }
        } else {
            self.stats.demand_misses += 1;
            // Cache Pollution check: `demand_line` missed, WAS evicted earlier by a prefetch,
            // AND would have hit in the baseline demand-only cache!
            if let Some(pos) = self.evicted_by_prefetch[set_idx]
                .iter()
                .position(|&ev| ev == demand_line)
            {
                self.evicted_by_prefetch[set_idx].remove(pos);
                if baseline_hit {
                    self.stats.cache_pollution += 1;
                }
            }

            // Install `demand_line` into prefetch-enabled cache.
            self.evicted_by_prefetch[set_idx].retain(|&ev| ev != demand_line);
            let victim_way = Self::pick_lru_way(&self.cache[set_idx]);
            let victim = self.cache[set_idx][victim_way];
            if victim.valid && victim.prefetched_unused {
                self.stats.unused_evicted_prefetches += 1;
            }
            self.cache[set_idx][victim_way] = CacheLineSlot {
                valid: true,
                line_addr: demand_line,
                last_used: now,
                prefetched_unused: false,
                ready_seq: now,
            };
        }

        // 3. Lookup & update Chen & Baer 4-state RPT entry for `pc`.
        let (rpt_state, recorded_stride, candidate_addrs) = self.update_rpt_and_predict(pc, addr, now);

        // 4. Filter & issue speculative cache-line prefetches.
        let mut issued_prefetch_lines = Vec::new();
        let mut seen_in_burst = Vec::new();
        for cand_addr in candidate_addrs {
            let pf_line = self.align_line(cand_addr);
            if pf_line == demand_line || seen_in_burst.contains(&pf_line) {
                continue;
            }
            seen_in_burst.push(pf_line);

            let pf_set = self.set_index(pf_line);
            let already_present = self.cache[pf_set]
                .iter()
                .any(|s| s.valid && s.line_addr == pf_line);
            if already_present {
                self.stats.redundant_prefetches += 1;
                continue;
            }

            // Issue speculative prefetch into `pf_set`.
            self.evicted_by_prefetch[pf_set].retain(|&ev| ev != pf_line);
            let victim_way = Self::pick_lru_way(&self.cache[pf_set]);
            let victim = self.cache[pf_set][victim_way];
            if victim.valid {
                if victim.prefetched_unused {
                    self.stats.unused_evicted_prefetches += 1;
                } else {
                    // Record demand-used victim so future misses can attribute Cache Pollution!
                    if !self.evicted_by_prefetch[pf_set].contains(&victim.line_addr) {
                        if self.evicted_by_prefetch[pf_set].len() >= self.config.cache_ways * 2 {
                            self.evicted_by_prefetch[pf_set].remove(0);
                        }
                        self.evicted_by_prefetch[pf_set].push(victim.line_addr);
                    }
                }
            }

            self.cache[pf_set][victim_way] = CacheLineSlot {
                valid: true,
                line_addr: pf_line,
                last_used: now,
                prefetched_unused: true,
                ready_seq: now + self.config.arrival_latency_steps + 1,
            };
            self.stats.issued_prefetches += 1;
            issued_prefetch_lines.push(pf_line);
        }

        PrefetchAccessOutcome {
            rpt_state,
            recorded_stride,
            demand_hit,
            prefetch_hit_useful,
            was_late_prefetch,
            issued_prefetch_lines,
        }
    }

    fn access_baseline_cache(&mut self, line_addr: u64, now: u64) -> bool {
        let set_idx = self.set_index(line_addr);
        if let Some(way) = self.baseline_cache[set_idx]
            .iter()
            .position(|s| s.valid && s.line_addr == line_addr)
        {
            self.baseline_cache[set_idx][way].last_used = now;
            true
        } else {
            self.stats.baseline_demand_misses += 1;
            let victim = Self::pick_lru_way(&self.baseline_cache[set_idx]);
            self.baseline_cache[set_idx][victim] = CacheLineSlot {
                valid: true,
                line_addr,
                last_used: now,
                prefetched_unused: false,
                ready_seq: now,
            };
            false
        }
    }

    fn pick_lru_way(set: &[CacheLineSlot]) -> usize {
        for (idx, slot) in set.iter().enumerate() {
            if !slot.valid {
                return idx;
            }
        }
        set.iter()
            .enumerate()
            .min_by_key(|(_, s)| s.last_used)
            .map(|(i, _)| i)
            .unwrap_or(0)
    }

    /// Executes Chen & Baer's 4-state RPT transition and generates speculative target addresses.
    fn update_rpt_and_predict(&mut self, pc: u64, addr: u64, now: u64) -> (RptState, i64, Vec<u64>) {
        if let Some(idx) = self.rpt.iter().position(|e| e.valid && e.tag_pc == pc) {
            let entry = &mut self.rpt[idx];
            let delta = (addr as i128 - entry.prev_addr as i128) as i64;
            entry.prev_addr = addr;
            entry.last_touch = now;

            // Zero delta (repeated read/write of identical address) keeps state without stride emission.
            if delta == 0 {
                return (entry.state, entry.stride, Vec::new());
            }

            match entry.state {
                RptState::Init => {
                    if delta == entry.stride && entry.stride != 0 {
                        // Inner-loop recovery after a single row-wrap jump!
                        entry.state = RptState::Steady;
                    } else {
                        entry.stride = delta;
                        entry.state = RptState::Transient;
                    }
                }
                RptState::Transient => {
                    if delta == entry.stride {
                        entry.state = RptState::Steady;
                    } else {
                        entry.stride = delta;
                        entry.state = RptState::NoPred;
                    }
                }
                RptState::Steady => {
                    if delta == entry.stride {
                        entry.state = RptState::Steady;
                    } else {
                        // Preserve `entry.stride` on single anomaly (e.g. 2D matrix row wrap)!
                        entry.state = RptState::Init;
                    }
                }
                RptState::NoPred => {
                    if delta == entry.stride {
                        entry.state = RptState::Transient;
                    } else {
                        entry.stride = delta;
                        entry.state = RptState::NoPred;
                    }
                }
            }

            let state = entry.state;
            let stride = entry.stride;
            let mut candidates = Vec::new();

            if state == RptState::Steady && stride != 0 {
                for d in 1..=(self.config.degree as i64) {
                    if let Some(target) = Self::checked_offset(addr, d.saturating_mul(stride)) {
                        candidates.push(target);
                    }
                }
            } else {
                match self.config.next_line_policy {
                    NextLinePolicy::Disabled => {}
                    NextLinePolicy::SequentialWarmup => {
                        if state == RptState::Transient
                            && stride > 0
                            && (stride as u64) <= self.config.line_bytes
                        {
                            candidates.push(addr.wrapping_add(self.config.line_bytes));
                        }
                    }
                    NextLinePolicy::AlwaysFallback => {
                        candidates.push(addr.wrapping_add(self.config.line_bytes));
                    }
                }
            }

            (state, stride, candidates)
        } else {
            // Allocate new RPT entry in `Init` state (replacing invalid or global LRU entry).
            let victim_idx = self
                .rpt
                .iter()
                .position(|e| !e.valid)
                .unwrap_or_else(|| {
                    self.rpt
                        .iter()
                        .enumerate()
                        .min_by_key(|(_, e)| e.last_touch)
                        .map(|(i, _)| i)
                        .unwrap_or(0)
                });
            self.rpt[victim_idx] = RptEntry {
                valid: true,
                tag_pc: pc,
                prev_addr: addr,
                stride: 0,
                state: RptState::Init,
                last_touch: now,
            };

            let mut candidates = Vec::new();
            if self.config.next_line_policy == NextLinePolicy::AlwaysFallback {
                candidates.push(addr.wrapping_add(self.config.line_bytes));
            }
            (RptState::Init, 0, candidates)
        }
    }

    #[inline]
    fn checked_offset(base: u64, offset: i64) -> Option<u64> {
        if offset >= 0 {
            base.checked_add(offset as u64)
        } else {
            base.checked_sub(offset.unsigned_abs())
        }
    }

    /// Looks up the current RPT table entry for `pc`, if present.
    pub fn inspect_entry(&self, pc: u64) -> Option<&RptEntry> {
        self.rpt.iter().find(|e| e.valid && e.tag_pc == pc)
    }

    /// Returns cumulative prefetch accuracy, coverage, timeliness, and pollution metrics.
    pub fn stats(&self) -> &PrefetchStats {
        &self.stats
    }
}

impl Default for RptPrefetcher {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rpt_four_state_machine_follows_chen_baer_transitions() {
        let mut pf = RptPrefetcher::with_config(PrefetchConfig {
            next_line_policy: NextLinePolicy::Disabled,
            degree: 2,
            ..PrefetchConfig::default()
        });
        let pc = 0x8000_0500u64;

        // 1st access: allocates `Init` with stride 0
        let o1 = pf.on_mem_access(pc, 0x8010_0000);
        assert_eq!(o1.rpt_state, RptState::Init);
        assert!(o1.issued_prefetch_lines.is_empty());

        // 2nd access (+128): `Init -> Transient`, records stride = 128
        let o2 = pf.on_mem_access(pc, 0x8010_0080);
        assert_eq!(o2.rpt_state, RptState::Transient);
        assert_eq!(o2.recorded_stride, 128);
        assert!(o2.issued_prefetch_lines.is_empty());

        // 3rd access (+128): `Transient -> Steady`, emits degree=2 prefetches (+128, +256)
        let o3 = pf.on_mem_access(pc, 0x8010_0100);
        assert_eq!(o3.rpt_state, RptState::Steady);
        assert_eq!(o3.issued_prefetch_lines, vec![0x8010_0180, 0x8010_0200]);

        // 4th access: row-wrap jump (+0x1000 != 128) -> `Steady -> Init`, preserving stride=128!
        let o4 = pf.on_mem_access(pc, 0x8010_1100);
        assert_eq!(o4.rpt_state, RptState::Init);
        assert_eq!(o4.recorded_stride, 128);

        // 5th access (+128 on new row): `Init -> Steady` in a single step!
        let o5 = pf.on_mem_access(pc, 0x8010_1180);
        assert_eq!(o5.rpt_state, RptState::Steady);
        assert_eq!(o5.issued_prefetch_lines, vec![0x8010_1200, 0x8010_1280]);

        // Irregular stream on another PC transitions `Init -> Transient -> NoPred`
        let pc_rand = 0x8000_0540u64;
        pf.on_mem_access(pc_rand, 0x8020_0000);
        pf.on_mem_access(pc_rand, 0x8020_0100); // Transient (256)
        let r3 = pf.on_mem_access(pc_rand, 0x8020_0740); // Mismatch -> NoPred
        assert_eq!(r3.rpt_state, RptState::NoPred);
        let r4 = pf.on_mem_access(pc_rand, 0x8020_0280); // Still irregular -> stays NoPred
        assert_eq!(r4.rpt_state, RptState::NoPred);
        assert!(r4.issued_prefetch_lines.is_empty());
    }

    #[test]
    fn rpt_achieves_over_90_percent_accuracy_and_high_coverage_on_strided_matrix_loops() {
        let mut pf = RptPrefetcher::with_config(PrefetchConfig {
            rpt_entries: 64,
            degree: 3,
            line_bytes: 64,
            cache_sets: 64,
            cache_ways: 4,
            arrival_latency_steps: 1,
            next_line_policy: NextLinePolicy::SequentialWarmup,
        });

        let pc_col_scan = 0x8000_1100u64;
        let base = 0x8040_0000u64;
        // 2D matrix traversal: 16 rows, 64 columns per row with 256-byte stride per step!
        for row in 0..16u64 {
            let row_base = base + row * 0x10_000;
            for col in 0..64u64 {
                pf.on_mem_access(pc_col_scan, row_base + col * 256);
            }
        }

        let s = pf.stats();
        assert!(
            s.accuracy() > 0.90,
            "Expected RPT stride prefetch accuracy > 90% (>85% brief target), got {:.4}",
            s.accuracy()
        );
        assert!(
            s.coverage() > 0.88,
            "Expected RPT prefetch coverage > 88%, got {:.4}",
            s.coverage()
        );
        assert!(s.net_miss_reduction() > 0.85);
    }

    #[test]
    fn rpt_supports_negative_descending_strides() {
        let mut pf = RptPrefetcher::with_config(PrefetchConfig {
            degree: 2,
            arrival_latency_steps: 0,
            next_line_policy: NextLinePolicy::Disabled,
            ..PrefetchConfig::default()
        });
        let pc_rev = 0x8000_1200u64;
        let top = 0x8080_0000u64;
        for i in 0..80u64 {
            pf.on_mem_access(pc_rev, top - i * 64);
        }
        assert!(pf.stats().accuracy() > 0.92);
        assert!(pf.stats().coverage() > 0.90);
    }

    #[test]
    fn rpt_tracks_late_redundant_and_cache_pollution_events() {
        // Tiny direct-mapped cache (4 sets, 1 way) + aggressive AlwaysFallback next-line
        // with large arrival latency to deterministically trigger Late Prefetches & Pollution!
        let mut pf = RptPrefetcher::with_config(PrefetchConfig {
            rpt_entries: 16,
            degree: 2,
            line_bytes: 64,
            cache_sets: 4,
            cache_ways: 1,
            arrival_latency_steps: 4, // Prefetch takes 4 accesses to arrive => immediate next step is Late!
            next_line_policy: NextLinePolicy::AlwaysFallback,
        });

        // First: sequential stream triggers useful but LATE prefetches (since latency=4 > 1)
        // and REDUNDANT prefetches when degree=2 overlaps already-prefetched lines!
        let pc_seq = 0x8000_2000u64;
        for i in 0..20u64 {
            pf.on_mem_access(pc_seq, 0x8000_0000 + i * 64);
        }
        assert!(pf.stats().late_prefetches > 0, "Should detect late prefetches");
        assert!(
            pf.stats().redundant_prefetches > 0,
            "Should detect redundant prefetches"
        );

        // Second: demonstrate Cache Pollution!
        // Access hot line A (`0x8100_0000`, set 0). Then access line B (`0x8100_00c0`, set 3)
        // under AlwaysFallback: Next-Line prefetches `B + 64 = 0x8100_0100` (which maps to set 0!),
        // evicting hot line A from set 0! Re-accessing hot line A now misses ONLY because of the prefetch!
        let mut poll_pf = RptPrefetcher::with_config(PrefetchConfig {
            rpt_entries: 16,
            degree: 1,
            line_bytes: 64,
            cache_sets: 4,
            cache_ways: 1,
            arrival_latency_steps: 0,
            next_line_policy: NextLinePolicy::AlwaysFallback,
        });
        poll_pf.on_mem_access(0x8000_3000, 0x8100_0000); // Loads set 0 (prefetches set 1)
        poll_pf.on_mem_access(0x8000_3004, 0x8100_00c0); // Loads set 3, prefetches 0x8100_0100 -> EVICTS set 0!
        let out = poll_pf.on_mem_access(0x8000_3008, 0x8100_0000); // Demand miss on set 0 caused by prefetch!
        assert!(!out.demand_hit);
        assert_eq!(poll_pf.stats().cache_pollution, 1);
        assert!(poll_pf.stats().pollution_rate() > 0.0);
    }

    #[test]
    fn rpt_zero_stride_mmio_or_spinlock_polling_emits_zero_prefetches() {
        let mut pf = RptPrefetcher::new();
        let spin_pc = 0x8000_0900u64;
        for _ in 0..32 {
            let o = pf.on_mem_access(spin_pc, 0x8002_0000);
            assert!(o.issued_prefetch_lines.is_empty());
        }
        assert_eq!(pf.stats().issued_prefetches, 0);
        assert_eq!(pf.inspect_entry(spin_pc).unwrap().state, RptState::Init);
    }

    #[test]
    fn rpt_lru_table_replacement_handles_overflowing_instruction_pcs() {
        let mut pf = RptPrefetcher::with_config(PrefetchConfig {
            rpt_entries: 4,
            next_line_policy: NextLinePolicy::Disabled,
            ..PrefetchConfig::default()
        });
        // Touch 6 distinct PCs in a 4-entry table -> oldest 2 (`pc0`, `pc1`) get evicted cleanly!
        for idx in 0..6u64 {
            pf.on_mem_access(0x8000_0000 + idx * 4, 0x8010_0000 + idx * 64);
        }
        assert!(pf.inspect_entry(0x8000_0000).is_none());
        assert!(pf.inspect_entry(0x8000_0004).is_none());
        assert!(pf.inspect_entry(0x8000_0014).is_some());
    }
}
