//! Multi-level Cache (`L1-I`, `L1-D`, Unified `L2`) and Sv39 `TLB` Teaching Profiler (`cache.rs`).
//!
//! Models realistic set-associative LRU instruction/data/unified caches with write-back +
//! write-allocate semantics alongside a 32-entry LRU Translation Lookaside Buffer (`TlbProfiler`)
//! so students can observe spatial/temporal locality, conflict misses, dirty writebacks, and
//! `sfence.vma` TLB shootdown effects in real time.

use crate::BusAccessKind;

/// Geometry parameters of a set-associative cache.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CacheConfig {
    /// Number of associative sets (`>= 1`).
    pub sets: usize,
    /// Number of ways (lines) per set (`>= 1`).
    pub ways: usize,
    /// Cache line block size in bytes (`>= 1`, typically `64`).
    pub line_bytes: usize,
}

impl CacheConfig {
    /// Creates a new cache geometry configuration.
    pub const fn new(sets: usize, ways: usize, line_bytes: usize) -> Self {
        Self {
            sets: if sets == 0 { 1 } else { sets },
            ways: if ways == 0 { 1 } else { ways },
            line_bytes: if line_bytes == 0 { 1 } else { line_bytes },
        }
    }

    /// Default L1 Instruction Cache: 16 KiB (`64` sets × `4` ways × `64` B).
    pub const fn default_l1i() -> Self {
        Self::new(64, 4, 64)
    }

    /// Default L1 Data Cache: 16 KiB (`64` sets × `4` ways × `64` B).
    pub const fn default_l1d() -> Self {
        Self::new(64, 4, 64)
    }

    /// Default Unified L2 Cache: 128 KiB (`256` sets × `8` ways × `64` B).
    pub const fn default_l2() -> Self {
        Self::new(256, 8, 64)
    }

    /// Returns total data storage capacity in bytes (`sets * ways * line_bytes`).
    #[inline]
    pub const fn capacity_bytes(&self) -> usize {
        self.sets * self.ways * self.line_bytes
    }
}

/// Cumulative hit/miss/eviction/writeback counters for a cache or TLB structure.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CacheStats {
    /// Total lookup operations performed.
    pub accesses: u64,
    /// Number of lookups satisfied directly (`accesses - misses`).
    pub hits: u64,
    /// Number of lookups that missed and required refill.
    pub misses: u64,
    /// Number of valid entries evicted due to capacity/conflict pressure.
    pub evictions: u64,
    /// Number of dirty lines written back to the next memory hierarchy level upon eviction.
    pub writebacks: u64,
}

impl CacheStats {
    /// Returns the hit ratio in `[0.0, 1.0]` (`0.0` when `accesses == 0`).
    #[inline]
    pub fn hit_rate(&self) -> f64 {
        if self.accesses == 0 {
            0.0
        } else {
            (self.hits as f64) / (self.accesses as f64)
        }
    }

    /// Returns the miss ratio in `[0.0, 1.0]` (`0.0` when `accesses == 0`).
    #[inline]
    pub fn miss_rate(&self) -> f64 {
        if self.accesses == 0 {
            0.0
        } else {
            (self.misses as f64) / (self.accesses as f64)
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct CacheLine {
    valid: bool,
    dirty: bool,
    tag: u64,
    last_used: u64,
}

/// Set-associative write-back, write-allocate LRU cache simulator.
#[derive(Debug, Clone)]
pub struct SetAssocCache {
    /// Cache geometry.
    pub config: CacheConfig,
    /// Cumulative access statistics.
    pub stats: CacheStats,
    sets: Vec<Vec<CacheLine>>,
    clock: u64,
}

impl SetAssocCache {
    /// Creates an empty set-associative LRU cache with the specified `config`.
    pub fn new(config: CacheConfig) -> Self {
        let cfg = CacheConfig::new(config.sets, config.ways, config.line_bytes);
        let sets = vec![vec![CacheLine::default(); cfg.ways]; cfg.sets];
        Self {
            config: cfg,
            stats: CacheStats::default(),
            sets,
            clock: 0,
        }
    }

    /// Accesses `paddr` (`is_write = true` for stores/writebacks), returning `(hit, evicted_dirty_paddr)`.
    pub fn access(&mut self, paddr: u64, is_write: bool) -> (bool, Option<u64>) {
        self.clock = self.clock.wrapping_add(1);
        self.stats.accesses += 1;

        let line_bytes = self.config.line_bytes as u64;
        let num_sets = self.config.sets as u64;
        let line_addr = paddr / line_bytes;
        let set_idx = (line_addr % num_sets) as usize;
        let tag = line_addr / num_sets;

        let set = &mut self.sets[set_idx];
        for way in set.iter_mut() {
            if way.valid && way.tag == tag {
                self.stats.hits += 1;
                way.last_used = self.clock;
                if is_write {
                    way.dirty = true;
                }
                return (true, None);
            }
        }

        // Cache miss: fill an invalid way if available, otherwise evict the LRU way.
        self.stats.misses += 1;
        if let Some(free_way) = set.iter_mut().find(|w| !w.valid) {
            *free_way = CacheLine {
                valid: true,
                dirty: is_write,
                tag,
                last_used: self.clock,
            };
            return (false, None);
        }

        // Evict true-LRU victim (smallest `last_used` timestamp)
        let victim_idx = set
            .iter()
            .enumerate()
            .min_by_key(|(_, w)| w.last_used)
            .map(|(i, _)| i)
            .unwrap_or(0);

        let victim = set[victim_idx];
        self.stats.evictions += 1;
        let evicted_dirty_addr = if victim.dirty {
            self.stats.writebacks += 1;
            let victim_line_addr = victim.tag * num_sets + (set_idx as u64);
            Some(victim_line_addr * line_bytes)
        } else {
            None
        };

        set[victim_idx] = CacheLine {
            valid: true,
            dirty: is_write,
            tag,
            last_used: self.clock,
        };

        (false, evicted_dirty_addr)
    }

    /// Invalidates all cache lines (without clearing statistics).
    pub fn invalidate_all(&mut self) {
        for set in &mut self.sets {
            for way in set {
                *way = CacheLine::default();
            }
        }
    }

    /// Clears performance counters while keeping cached state intact.
    pub fn reset_stats(&mut self) {
        self.stats = CacheStats::default();
    }
}

/// Default number of entries in the simulated Sv39 TLB (`32`).
pub const DEFAULT_TLB_ENTRIES: usize = 32;

#[derive(Debug, Clone, Copy, Default)]
struct TlbEntry {
    valid: bool,
    vpn: u64,
    asid: u16,
    last_used: u64,
}

/// 32-entry fully-associative LRU Translation Lookaside Buffer (`TLB`) profiler.
#[derive(Debug, Clone)]
pub struct TlbProfiler {
    /// Cumulative TLB lookup/hit/miss/eviction statistics.
    pub stats: CacheStats,
    entries: Vec<TlbEntry>,
    clock: u64,
}

impl Default for TlbProfiler {
    fn default() -> Self {
        Self::new()
    }
}

impl TlbProfiler {
    /// Creates a 32-entry fully-associative LRU TLB profiler.
    pub fn new() -> Self {
        Self::with_entries(DEFAULT_TLB_ENTRIES)
    }

    /// Creates a fully-associative LRU TLB profiler with `capacity` entries (`>= 1`).
    pub fn with_entries(capacity: usize) -> Self {
        let cap = capacity.max(1);
        Self {
            stats: CacheStats::default(),
            entries: vec![TlbEntry::default(); cap],
            clock: 0,
        }
    }

    /// Returns the total entry capacity of this TLB.
    #[inline]
    pub fn capacity(&self) -> usize {
        self.entries.len()
    }

    /// Records an Sv39 TLB lookup for `(vpn, asid)`.
    ///
    /// Returns `true` on a TLB hit, or `false` on a TLB miss (automatically inserting `(vpn, asid)`
    /// via LRU replacement to model hardware/PTW TLB refill).
    pub fn record_tlb_lookup(&mut self, vpn: u64, asid: u16) -> bool {
        self.clock = self.clock.wrapping_add(1);
        self.stats.accesses += 1;

        for entry in &mut self.entries {
            if entry.valid && entry.vpn == vpn && entry.asid == asid {
                self.stats.hits += 1;
                entry.last_used = self.clock;
                return true;
            }
        }

        self.stats.misses += 1;
        if let Some(free) = self.entries.iter_mut().find(|e| !e.valid) {
            *free = TlbEntry {
                valid: true,
                vpn,
                asid,
                last_used: self.clock,
            };
            return false;
        }

        self.stats.evictions += 1;
        let victim_idx = self
            .entries
            .iter()
            .enumerate()
            .min_by_key(|(_, e)| e.last_used)
            .map(|(i, _)| i)
            .unwrap_or(0);
        self.entries[victim_idx] = TlbEntry {
            valid: true,
            vpn,
            asid,
            last_used: self.clock,
        };
        false
    }

    /// Flushes all entries in the TLB (`sfence.vma zero, zero`).
    pub fn flush_tlb(&mut self) {
        for entry in &mut self.entries {
            entry.valid = false;
        }
    }

    /// Selectively flushes TLB entries matching `vpn` and/or `asid` (`sfence.vma rs1, rs2`).
    pub fn flush_selective(&mut self, vpn: Option<u64>, asid: Option<u16>) {
        for entry in &mut self.entries {
            if !entry.valid {
                continue;
            }
            let vpn_match = vpn.map_or(true, |v| entry.vpn == v);
            let asid_match = asid.map_or(true, |a| entry.asid == a);
            if vpn_match && asid_match {
                entry.valid = false;
            }
        }
    }

    /// Resets TLB hit/miss statistics without invalidating resident translations.
    pub fn reset_stats(&mut self) {
        self.stats = CacheStats::default();
    }
}

/// Combined L1-I + L1-D + Unified L2 + Sv39 TLB hierarchy profiler attached to [`SystemBus`](crate::SystemBus).
#[derive(Debug, Clone)]
pub struct CacheProfiler {
    /// Level-1 Instruction Cache (`Fetch` accesses).
    pub l1i: SetAssocCache,
    /// Level-1 Data Cache (`Load` and `Store` accesses).
    pub l1d: SetAssocCache,
    /// Unified Level-2 Cache (services L1-I/L1-D misses and L1-D dirty writebacks).
    pub l2: SetAssocCache,
    /// 32-entry Sv39 Translation Lookaside Buffer profiler.
    pub tlb: TlbProfiler,
}

impl Default for CacheProfiler {
    fn default() -> Self {
        Self::new()
    }
}

impl CacheProfiler {
    /// Creates a `CacheProfiler` with default teaching hierarchy geometries
    /// (16 KiB 4-way L1-I, 16 KiB 4-way L1-D, 128 KiB 8-way Unified L2, 32-entry LRU TLB).
    pub fn new() -> Self {
        Self::with_configs(
            CacheConfig::default_l1i(),
            CacheConfig::default_l1d(),
            CacheConfig::default_l2(),
            DEFAULT_TLB_ENTRIES,
        )
    }

    /// Creates a `CacheProfiler` with custom cache geometries and TLB capacity.
    pub fn with_configs(
        l1i: CacheConfig,
        l1d: CacheConfig,
        l2: CacheConfig,
        tlb_entries: usize,
    ) -> Self {
        Self {
            l1i: SetAssocCache::new(l1i),
            l1d: SetAssocCache::new(l1d),
            l2: SetAssocCache::new(l2),
            tlb: TlbProfiler::with_entries(tlb_entries),
        }
    }

    /// Records a physical DRAM access through the L1-I / L1-D -> Unified L2 hierarchy.
    ///
    /// Returns `true` if the access hit in L1 (`L1-I` for `Fetch`, `L1-D` for `Load`/`Store`).
    pub fn record_access(&mut self, paddr: u64, kind: BusAccessKind) -> bool {
        match kind {
            BusAccessKind::Fetch => {
                let (l1_hit, _) = self.l1i.access(paddr, false);
                if !l1_hit {
                    let _ = self.l2.access(paddr, false);
                }
                l1_hit
            }
            BusAccessKind::Load => {
                let (l1_hit, wb_addr) = self.l1d.access(paddr, false);
                if !l1_hit {
                    if let Some(dirty_addr) = wb_addr {
                        let _ = self.l2.access(dirty_addr, true);
                    }
                    let _ = self.l2.access(paddr, false);
                }
                l1_hit
            }
            BusAccessKind::Store => {
                let (l1_hit, wb_addr) = self.l1d.access(paddr, true);
                if !l1_hit {
                    if let Some(dirty_addr) = wb_addr {
                        let _ = self.l2.access(dirty_addr, true);
                    }
                    let _ = self.l2.access(paddr, false);
                }
                l1_hit
            }
        }
    }

    /// Delegates an Sv39 TLB lookup `(vpn, asid)` to [`TlbProfiler::record_tlb_lookup`].
    #[inline]
    pub fn record_tlb_lookup(&mut self, vpn: u64, asid: u16) -> bool {
        self.tlb.record_tlb_lookup(vpn, asid)
    }

    /// Flushes all Sv39 TLB entries (`sfence.vma`).
    #[inline]
    pub fn flush_tlb(&mut self) {
        self.tlb.flush_tlb();
    }

    /// Invalidates all L1-I lines (`fence.i`).
    #[inline]
    pub fn flush_icache(&mut self) {
        self.l1i.invalidate_all();
    }

    /// Resets hit/miss/eviction/writeback counters across L1-I, L1-D, L2, and TLB.
    pub fn reset_stats(&mut self) {
        self.l1i.reset_stats();
        self.l1d.reset_stats();
        self.l2.reset_stats();
        self.tlb.reset_stats();
    }

    /// Invalidates all caches and TLB entries and zeroes all counters.
    pub fn reset(&mut self) {
        self.l1i.invalidate_all();
        self.l1d.invalidate_all();
        self.l2.invalidate_all();
        self.tlb.flush_tlb();
        self.reset_stats();
    }
}
