//! Multi-Core SMP MESI Snooping Cache Coherency Simulator (`mesi.rs`).
//! 多核对称多处理（SMP，1..=8 核）MESI 窥探总线一级数据缓存（L1D）一致性协议模拟器：
//! 完整建模 Invalid / Shared / Exclusive / Modified 四态转换、BusRd / BusRdX / BusUpgr 总线事务、
//! Cache-to-Cache 干预转发（Intervention）、脏行写回（Writeback）、远程失效（Invalidation）以及
//! 64B 缓存行乒乓颠簸（Ping-Pong）与伪共享（False Sharing）硬件检测。

use std::collections::HashMap;
use std::fmt;
use std::fmt::Write as _;

/// Standard cache line size in bytes (64B).
/// 标准缓存行大小（64 字节）。
pub const CACHE_LINE_BYTES: u64 = 64;

/// Maximum number of SMP processor cores supported by [`MesiCoherencySim`].
/// 支持的最大 SMP 处理器核心数（8 核）。
pub const MAX_SMP_CORES: usize = 8;

/// Illinois MESI cache line coherency state.
/// MESI 缓存行一致性协议状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MesiState {
    /// Cache line is not present or has been invalidated (`I`).
    /// 无效态（Invalid）。
    #[default]
    Invalid,
    /// Cache line is clean and potentially replicated in other cores' caches (`S`).
    /// 共享干净态（Shared）。
    Shared,
    /// Cache line is clean and held exclusively by this core (`E`); silent `E -> M` upgrade on write.
    /// 独占干净态（Exclusive）：本地写可静默升级为 M 态而无需总线事务。
    Exclusive,
    /// Cache line is dirty and held exclusively by this core (`M`); must intervene/writeback on snoop.
    /// 独占修改脏态（Modified）：唯一拥有最新数据，被窥探或替换时需写回/干预。
    Modified,
}

impl MesiState {
    /// Single-character state code (`'I'`, `'S'`, `'E'`, `'M'`).
    /// 返回单字符状态缩写。
    pub fn as_char(&self) -> char {
        match self {
            MesiState::Invalid => 'I',
            MesiState::Shared => 'S',
            MesiState::Exclusive => 'E',
            MesiState::Modified => 'M',
        }
    }

    /// Canonical state name.
    /// 返回标准状态名称字符串。
    pub fn as_str(&self) -> &'static str {
        match self {
            MesiState::Invalid => "Invalid",
            MesiState::Shared => "Shared",
            MesiState::Exclusive => "Exclusive",
            MesiState::Modified => "Modified",
        }
    }

    /// Returns `true` if the cache line holds valid data (`S`, `E`, or `M`).
    /// 判断缓存行是否有效。
    pub fn is_valid(&self) -> bool {
        !matches!(self, MesiState::Invalid)
    }

    /// Returns `true` if the cache line is dirty (`Modified`).
    /// 判断缓存行是否为脏行。
    pub fn is_dirty(&self) -> bool {
        matches!(self, MesiState::Modified)
    }
}

impl fmt::Display for MesiState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Snooping coherence bus transaction broadcast by a processor core.
/// 窥探一致性总线事务类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BusTransaction {
    /// Silent local L1 hit (`PrRd` on `S/E/M` or `PrWr` on `E/M`).
    /// 本地命中（无需总线广播）。
    None,
    /// Bus Read (`BusRd`): broadcast on a read miss (`Invalid -> Exclusive` or `Shared`).
    /// 总线读请求（读缺失触发）。
    BusRd,
    /// Bus Read-Exclusive / Read-For-Ownership (`BusRdX`): broadcast on a write miss (`Invalid -> Modified`).
    /// 总线独占读请求（写缺失触发，使其他核副本失效）。
    BusRdX,
    /// Bus Upgrade (`BusUpgr`): broadcast on a write hit to `Shared` (`Shared -> Modified`) to invalidate peers.
    /// 总线升级请求（命中共享行执行写操作触发，仅发送失效信号而不重传数据块）。
    BusUpgr,
}

/// Detailed trace outcome returned by [`MesiCoherencySim::access`].
/// 单次处理器访存在 MESI 窥探协议下产生的详细事件记录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoherencyEvent {
    /// Requesting hardware thread (`0..num_cores`).
    /// 发起访存的硬件线程编号（Hart ID）。
    pub hart_id: usize,
    /// Full physical byte address accessed.
    /// 访存物理地址。
    pub paddr: u64,
    /// 64-byte aligned cache line base address (`paddr & !63`).
    /// 64B 对齐的缓存行基地址。
    pub line_addr: u64,
    /// Byte offset within the 64-byte cache line (`0..64`).
    /// 64B 缓存行内字节偏移量（`0..64`）。
    pub line_offset: u8,
    /// `true` for processor write (`PrWr`), `false` for processor read (`PrRd`).
    /// 是否为写访存。
    pub is_write: bool,
    /// State of `line_addr` in `hart_id`'s L1D prior to this access.
    /// 访存前本核该缓存行的 MESI 状态。
    pub prev_state: MesiState,
    /// State of `line_addr` in `hart_id`'s L1D after this access completes.
    /// 访存后本核该缓存行的 MESI 状态。
    pub new_state: MesiState,
    /// `true` if satisfied locally with zero bus traffic (`BusTransaction::None`).
    /// 是否为无需总线事务的纯本地命中。
    pub local_hit: bool,
    /// Snooping bus transaction issued on this access.
    /// 触发的总线窥探事务。
    pub bus_tx: BusTransaction,
    /// Number of remote cores whose cached copies were invalidated (`S/E/M -> I`).
    /// 本次事务导致远程核心缓存行失效的数量。
    pub remote_invalidations: u8,
    /// Remote `hart_id` that supplied data via cache-to-cache intervention (from `M` or `E`), if any.
    /// 执行 Cache-to-Cache 干预转发的远程核心编号（若存在）。
    pub intervention_from: Option<usize>,
    /// `true` if a dirty (`Modified`) line was written back to main memory (via snoop flush or LRU eviction).
    /// 是否触发了脏缓存行写回主存。
    pub writeback: bool,
    /// `true` if write ownership bounced from another core to `hart_id` (`ping_pong_events`).
    /// 是否检测到多核写所有权乒乓切换（Ping-Pong）。
    pub ping_pong: bool,
    /// `true` if `ping_pong` occurred because two different cores wrote *different* byte offsets in the same 64B line!
    /// 是否检测到伪共享（不同核心交替写入同一 64B 缓存行的不同字节偏移！）。
    pub false_sharing: bool,
    /// Estimated memory access latency in processor cycles (`1` L1 hit, `8` BusUpgr, `15` intervention, `40` DRAM).
    /// 估算访存延迟周期数。
    pub latency_cycles: u16,
}

/// Cumulative multi-core MESI coherency and bus traffic counters.
/// 多核 MESI 缓存一致性与窥探总线流量统计指标。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MesiStats {
    /// Total processor load/store accesses across all cores.
    /// 所有核心的总访存次数。
    pub total_accesses: u64,
    /// Accesses satisfied purely locally without bus transactions (`PrRd` on `S/E/M`, `PrWr` on `E/M`).
    /// 零总线开销的纯本地命中次数。
    pub local_hits: u64,
    /// Total `BusRd` transactions issued on read misses.
    /// 总线读事务（`BusRd`）次数。
    pub bus_rd: u64,
    /// Total `BusRdX` transactions issued on write misses.
    /// 总线独占读事务（`BusRdX`）次数。
    pub bus_rdx: u64,
    /// Total `BusUpgr` transactions issued on writes to `Shared` lines.
    /// 总线写升级事务（`BusUpgr`）次数。
    pub bus_upgr: u64,
    /// Total remote cache line invalidations across snooping peers.
    /// 远程核心缓存行被动失效总次数。
    pub invalidations: u64,
    /// Total cache-to-cache interventions supplied by a remote `Modified` or `Exclusive` owner.
    /// 远程 `M`/`E` 拥有者执行 Cache-to-Cache 干预供数总次数。
    pub interventions: u64,
    /// Total dirty (`Modified`) line writebacks to main memory (snoop flush + dirty LRU eviction).
    /// 脏行写回主存总次数（含窥探降级写回与本地 LRU 脏替换写回）。
    pub writebacks: u64,
    /// Total cross-core write-ownership bounce / ping-pong events (both true spinlock & false sharing).
    /// 跨核缓存行写所有权乒乓颠簸事件总数。
    pub ping_pong_events: u64,
}

impl MesiStats {
    /// Local silent hit rate (`local_hits / total_accesses`, `1.0` when `total_accesses == 0`).
    /// 计算本地无总线事务命中率。
    pub fn hit_rate(&self) -> f64 {
        if self.total_accesses == 0 {
            1.0
        } else {
            self.local_hits as f64 / self.total_accesses as f64
        }
    }

    /// Total snooping bus transactions (`bus_rd + bus_rdx + bus_upgr`).
    /// 计算总窥探总线事务数。
    pub fn bus_transactions(&self) -> u64 {
        self.bus_rd + self.bus_rdx + self.bus_upgr
    }
}

/// Per-cache-line false-sharing & ping-pong diagnostic hotspot entry.
/// 单个 64B 缓存行的伪共享与乒乓颠簸热点诊断报告项。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FalseSharingHotspot {
    /// 64B aligned physical base address of the contended cache line.
    /// 发生争用的 64B 对齐缓存行物理基地址。
    pub line_addr: u64,
    /// Total cross-core write ownership bounces on this line.
    /// 该缓存行发生跨核写所有权乒乓的总次数。
    pub ping_pong_count: u64,
    /// Subset of bounces where distinct byte offsets in the 64B line were written by different cores.
    /// 该缓存行发生伪共享（不同核写不同行内偏移）的次数。
    pub false_sharing_count: u64,
    /// Bitmask of harts (`bit h => hart h`) that have written to this cache line.
    /// 曾写入过该缓存行的核心位掩码。
    pub writer_harts_mask: u8,
}

#[derive(Debug, Clone, Copy, Default)]
struct CacheWay {
    state: MesiState,
    tag: u64,
    line_addr: u64,
    lru_tick: u64,
}

#[derive(Debug, Clone)]
struct PrivateL1Cache {
    num_sets: usize,
    ways: usize,
    set_mask: usize,
    set_shift: u32,
    entries: Vec<CacheWay>,
    clock: u64,
}

impl PrivateL1Cache {
    fn new(sets_per_core: usize, ways: usize) -> Self {
        let num_sets = sets_per_core.max(1).next_power_of_two();
        let ways = ways.max(1);
        let set_mask = num_sets - 1;
        let set_shift = num_sets.trailing_zeros();
        Self {
            num_sets,
            ways,
            set_mask,
            set_shift,
            entries: vec![CacheWay::default(); num_sets * ways],
            clock: 0,
        }
    }

    #[inline]
    fn decompose(&self, line_addr: u64) -> (usize, u64) {
        let line_num = line_addr >> 6;
        let set_idx = (line_num as usize) & self.set_mask;
        let tag = line_num >> self.set_shift;
        (set_idx, tag)
    }

    fn probe_state(&self, line_addr: u64) -> MesiState {
        let (set_idx, tag) = self.decompose(line_addr);
        let base = set_idx * self.ways;
        for w in 0..self.ways {
            let e = &self.entries[base + w];
            if e.state.is_valid() && e.tag == tag {
                return e.state;
            }
        }
        MesiState::Invalid
    }

    fn touch_and_set(&mut self, line_addr: u64, new_state: MesiState) -> bool {
        let (set_idx, tag) = self.decompose(line_addr);
        let base = set_idx * self.ways;
        self.clock = self.clock.wrapping_add(1);
        for w in 0..self.ways {
            let e = &mut self.entries[base + w];
            if e.state.is_valid() && e.tag == tag {
                e.state = new_state;
                e.lru_tick = self.clock;
                return true;
            }
        }
        false
    }

    /// Snoops `line_addr` from a remote core without updating local LRU recency.
    fn snoop_transition(&mut self, line_addr: u64, target_state: MesiState) -> MesiState {
        let (set_idx, tag) = self.decompose(line_addr);
        let base = set_idx * self.ways;
        for w in 0..self.ways {
            let e = &mut self.entries[base + w];
            if e.state.is_valid() && e.tag == tag {
                let old = e.state;
                e.state = target_state;
                return old;
            }
        }
        MesiState::Invalid
    }

    /// Allocates `line_addr` in `new_state`, returning `true` if a `Modified` victim was evicted (writeback).
    fn allocate(&mut self, line_addr: u64, new_state: MesiState) -> bool {
        let (set_idx, tag) = self.decompose(line_addr);
        let base = set_idx * self.ways;
        self.clock = self.clock.wrapping_add(1);

        // Reuse if already present
        for w in 0..self.ways {
            let e = &mut self.entries[base + w];
            if e.state.is_valid() && e.tag == tag {
                e.state = new_state;
                e.line_addr = line_addr;
                e.lru_tick = self.clock;
                return false;
            }
        }

        // Select an Invalid way first, otherwise evict the LRU way.
        let mut victim_way = 0;
        let mut oldest_tick = u64::MAX;
        for w in 0..self.ways {
            let e = &self.entries[base + w];
            if !e.state.is_valid() {
                victim_way = w;
                break;
            }
            if e.lru_tick < oldest_tick {
                oldest_tick = e.lru_tick;
                victim_way = w;
            }
        }

        let dirty_eviction = self.entries[base + victim_way].state == MesiState::Modified;
        self.entries[base + victim_way] = CacheWay {
            state: new_state,
            tag,
            line_addr,
            lru_tick: self.clock,
        };
        dirty_eviction
    }

    fn clear(&mut self) {
        self.entries.fill(CacheWay::default());
        self.clock = 0;
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct LineWriteHistory {
    last_writer_hart: Option<usize>,
    last_write_offset: u8,
    writer_harts_mask: u8,
    ping_pong_count: u64,
    false_sharing_count: u64,
}

/// Cycle-level multi-core (`1..=8`) SMP private L1D MESI snooping cache coherency simulator.
/// 多核（`1..=8` 核）SMP 私有 L1 数据缓存 MESI 窥探一致性模拟器。
#[derive(Debug, Clone)]
pub struct MesiCoherencySim {
    num_cores: usize,
    sets_per_core: usize,
    ways: usize,
    caches: Vec<PrivateL1Cache>,
    line_history: HashMap<u64, LineWriteHistory>,
    stats: MesiStats,
    total_false_sharing_events: u64,
}

impl MesiCoherencySim {
    /// Creates a new [`MesiCoherencySim`] for `num_cores` (`1..=8`) SMP cores, each equipped with a
    /// private set-associative LRU L1 data cache of `sets_per_core` sets and `ways` ways (64B lines).
    ///
    /// 创建具有 `num_cores`（`1..=8`）个核心的 SMP MESI 缓存一致性模拟器，每核配备独立的组相联 LRU L1D（64B 行）。
    pub fn new(num_cores: usize, sets_per_core: usize, ways: usize) -> Self {
        assert!(
            (1..=MAX_SMP_CORES).contains(&num_cores),
            "MesiCoherencySim supports 1..={} SMP cores, got {}",
            MAX_SMP_CORES,
            num_cores
        );
        let prototype = PrivateL1Cache::new(sets_per_core, ways);
        let resolved_sets = prototype.num_sets;
        let resolved_ways = prototype.ways;
        Self {
            num_cores,
            sets_per_core: resolved_sets,
            ways: resolved_ways,
            caches: vec![prototype; num_cores],
            line_history: HashMap::new(),
            stats: MesiStats::default(),
            total_false_sharing_events: 0,
        }
    }

    /// Creates an SMP MESI simulator with standard 16 KiB 4-way set-associative L1D caches per core
    /// (`64` sets x `4` ways x `64B` = `16 KiB`).
    ///
    /// 使用默认每核 16 KiB 四路组相联 L1D 参数构建多核 MESI 模拟器。
    pub fn default_smp(num_cores: usize) -> Self {
        Self::new(num_cores, 64, 4)
    }

    /// Returns the number of simulated SMP cores (`1..=8`).
    /// 返回模拟的 SMP 核心数量。
    pub fn num_cores(&self) -> usize {
        self.num_cores
    }

    /// Returns the number of cache sets per private L1D cache.
    /// 返回每核私有 L1D 的组数。
    pub fn sets_per_core(&self) -> usize {
        self.sets_per_core
    }

    /// Returns the associativity (`ways`) per private L1D cache.
    /// 返回每核私有 L1D 的相联度（路数）。
    pub fn ways(&self) -> usize {
        self.ways
    }

    /// Queries the current [`MesiState`] of `paddr`'s 64B cache line in `hart_id`'s L1D without side effects.
    /// 无副作用查询指定核心私有 L1D 中某物理地址所在 64B 缓存行的当前 MESI 状态。
    pub fn line_state(&self, hart_id: usize, paddr: u64) -> MesiState {
        assert!(hart_id < self.num_cores, "hart_id out of range");
        self.caches[hart_id].probe_state(paddr & !(CACHE_LINE_BYTES - 1))
    }

    /// Returns the [`MesiState`] vector across all `0..num_cores` cores for `paddr`'s 64B cache line.
    /// 返回所有核心在指定物理地址所在 64B 缓存行上的 MESI 状态数组。
    pub fn core_states(&self, paddr: u64) -> Vec<MesiState> {
        let line_addr = paddr & !(CACHE_LINE_BYTES - 1);
        self.caches
            .iter()
            .map(|c| c.probe_state(line_addr))
            .collect()
    }

    /// Returns cumulative MESI coherence and bus statistics.
    /// 获取累计 MESI 一致性与总线统计指标。
    pub fn stats(&self) -> &MesiStats {
        &self.stats
    }

    /// Returns the subset of [`MesiStats::ping_pong_events`] caused specifically by false sharing
    /// (different cores writing different byte offsets within the same 64B cache line).
    ///
    /// 返回由伪共享（不同核心交替写同一 64B 行的不同偏移）触发的事件总次数。
    pub fn false_sharing_events(&self) -> u64 {
        self.total_false_sharing_events
    }

    /// Returns up to `top_n` most heavily contended 64B cache lines sorted by `ping_pong_count`.
    /// 返回按乒乓争用次数降序排列的前 `top_n` 个热点 64B 缓存行诊断报告。
    pub fn false_sharing_hotspots(&self, top_n: usize) -> Vec<FalseSharingHotspot> {
        let mut list: Vec<FalseSharingHotspot> = self
            .line_history
            .iter()
            .filter(|(_, h)| h.ping_pong_count > 0)
            .map(|(&line_addr, h)| FalseSharingHotspot {
                line_addr,
                ping_pong_count: h.ping_pong_count,
                false_sharing_count: h.false_sharing_count,
                writer_harts_mask: h.writer_harts_mask,
            })
            .collect();
        list.sort_by(|a, b| {
            b.ping_pong_count
                .cmp(&a.ping_pong_count)
                .then_with(|| a.line_addr.cmp(&b.line_addr))
        });
        list.truncate(top_n);
        list
    }

    /// Resets all private L1D caches, line write histories, and coherence counters.
    /// 重置所有核心私有缓存、行写历史追踪与一致性统计计数器。
    pub fn reset(&mut self) {
        for cache in &mut self.caches {
            cache.clear();
        }
        self.line_history.clear();
        self.stats = MesiStats::default();
        self.total_false_sharing_events = 0;
    }

    /// Simulates a single processor memory read (`is_write == false`) or write (`is_write == true`)
    /// from `hart_id` to physical address `paddr`, executing full snooping MESI transitions.
    ///
    /// 模拟核心 `hart_id` 对物理地址 `paddr` 发起的一次读/写访存，执行完整窥探总线 MESI 状态机转换。
    pub fn access(&mut self, hart_id: usize, paddr: u64, is_write: bool) -> CoherencyEvent {
        assert!(
            hart_id < self.num_cores,
            "hart_id {} out of range 0..{}",
            hart_id,
            self.num_cores
        );

        self.stats.total_accesses += 1;
        let line_addr = paddr & !(CACHE_LINE_BYTES - 1);
        let line_offset = (paddr & (CACHE_LINE_BYTES - 1)) as u8;
        let prev_state = self.caches[hart_id].probe_state(line_addr);

        let mut local_hit = false;
        let mut bus_tx = BusTransaction::None;
        let mut remote_invalidations: u8 = 0;
        let mut intervention_from: Option<usize> = None;
        let mut writeback = false;
        let mut ping_pong = false;
        let mut false_sharing = false;
        let new_state: MesiState;

        if !is_write {
            // ==================== Processor Read (`PrRd`) ====================
            match prev_state {
                MesiState::Modified | MesiState::Exclusive | MesiState::Shared => {
                    // Silent local L1 read hit; state remains unchanged.
                    local_hit = true;
                    self.stats.local_hits += 1;
                    self.caches[hart_id].touch_and_set(line_addr, prev_state);
                    new_state = prev_state;
                }
                MesiState::Invalid => {
                    // Read miss -> broadcast `BusRd` on snooping bus.
                    bus_tx = BusTransaction::BusRd;
                    self.stats.bus_rd += 1;

                    let mut any_peer_had_line = false;
                    for peer in 0..self.num_cores {
                        if peer == hart_id {
                            continue;
                        }
                        let peer_state = self.caches[peer].probe_state(line_addr);
                        match peer_state {
                            MesiState::Modified => {
                                any_peer_had_line = true;
                                intervention_from = Some(peer);
                                self.stats.interventions += 1;
                                // Modified owner flushes dirty data to memory & requester, downgrading M -> S.
                                writeback = true;
                                self.stats.writebacks += 1;
                                self.caches[peer].snoop_transition(line_addr, MesiState::Shared);
                            }
                            MesiState::Exclusive => {
                                any_peer_had_line = true;
                                intervention_from = Some(peer);
                                self.stats.interventions += 1;
                                // Exclusive owner downgrades E -> S.
                                self.caches[peer].snoop_transition(line_addr, MesiState::Shared);
                            }
                            MesiState::Shared => {
                                any_peer_had_line = true;
                            }
                            MesiState::Invalid => {}
                        }
                    }

                    new_state = if any_peer_had_line {
                        MesiState::Shared
                    } else {
                        MesiState::Exclusive
                    };
                    if self.caches[hart_id].allocate(line_addr, new_state) {
                        writeback = true;
                        self.stats.writebacks += 1;
                    }
                }
            }
        } else {
            // ==================== Processor Write (`PrWr`) ====================
            match prev_state {
                MesiState::Modified => {
                    // Silent write hit in Modified (`M -> M`).
                    local_hit = true;
                    self.stats.local_hits += 1;
                    self.caches[hart_id].touch_and_set(line_addr, MesiState::Modified);
                    new_state = MesiState::Modified;
                }
                MesiState::Exclusive => {
                    // Silent upgrade (`E -> M`) with zero bus traffic!
                    local_hit = true;
                    self.stats.local_hits += 1;
                    self.caches[hart_id].touch_and_set(line_addr, MesiState::Modified);
                    new_state = MesiState::Modified;
                }
                MesiState::Shared => {
                    // Write to Shared line -> broadcast `BusUpgr` to invalidate remote sharers (`S -> M`).
                    bus_tx = BusTransaction::BusUpgr;
                    self.stats.bus_upgr += 1;

                    for peer in 0..self.num_cores {
                        if peer == hart_id {
                            continue;
                        }
                        let old_peer =
                            self.caches[peer].snoop_transition(line_addr, MesiState::Invalid);
                        if old_peer.is_valid() {
                            remote_invalidations += 1;
                            self.stats.invalidations += 1;
                        }
                    }

                    self.caches[hart_id].touch_and_set(line_addr, MesiState::Modified);
                    new_state = MesiState::Modified;
                }
                MesiState::Invalid => {
                    // Write miss -> broadcast `BusRdX` (Read-For-Ownership) (`I -> M`).
                    bus_tx = BusTransaction::BusRdX;
                    self.stats.bus_rdx += 1;

                    for peer in 0..self.num_cores {
                        if peer == hart_id {
                            continue;
                        }
                        let old_peer =
                            self.caches[peer].snoop_transition(line_addr, MesiState::Invalid);
                        match old_peer {
                            MesiState::Modified => {
                                intervention_from = Some(peer);
                                self.stats.interventions += 1;
                                writeback = true;
                                self.stats.writebacks += 1;
                                remote_invalidations += 1;
                                self.stats.invalidations += 1;
                            }
                            MesiState::Exclusive => {
                                intervention_from = Some(peer);
                                self.stats.interventions += 1;
                                remote_invalidations += 1;
                                self.stats.invalidations += 1;
                            }
                            MesiState::Shared => {
                                remote_invalidations += 1;
                                self.stats.invalidations += 1;
                            }
                            MesiState::Invalid => {}
                        }
                    }

                    new_state = MesiState::Modified;
                    if self.caches[hart_id].allocate(line_addr, MesiState::Modified) {
                        writeback = true;
                        self.stats.writebacks += 1;
                    }
                }
            }

            // Detect cross-core write ping-pong & false sharing on 64B cache line!
            let hist = self.line_history.entry(line_addr).or_default();
            if remote_invalidations > 0 || prev_state == MesiState::Shared {
                if let Some(prev_writer) = hist.last_writer_hart {
                    if prev_writer != hart_id {
                        ping_pong = true;
                        self.stats.ping_pong_events += 1;
                        hist.ping_pong_count += 1;
                        if hist.last_write_offset != line_offset {
                            false_sharing = true;
                            self.total_false_sharing_events += 1;
                            hist.false_sharing_count += 1;
                        }
                    }
                }
            }
            hist.last_writer_hart = Some(hart_id);
            hist.last_write_offset = line_offset;
            hist.writer_harts_mask |= 1u8 << hart_id;
        }

        let latency_cycles: u16 = match bus_tx {
            BusTransaction::None => 1,
            BusTransaction::BusUpgr => 8,
            BusTransaction::BusRd | BusTransaction::BusRdX => {
                if intervention_from.is_some() {
                    15
                } else {
                    40
                }
            }
        };

        CoherencyEvent {
            hart_id,
            paddr,
            line_addr,
            line_offset,
            is_write,
            prev_state,
            new_state,
            local_hit,
            bus_tx,
            remote_invalidations,
            intervention_from,
            writeback,
            ping_pong,
            false_sharing,
            latency_cycles,
        }
    }

    /// Renders an ASCII multi-core MESI state matrix for the specified cache line addresses.
    /// 将给定物理地址集合在各核心私有 L1D 上的 MESI 状态渲染为可视化 ASCII 矩阵表。
    pub fn render_coherency_table(&self, addrs: &[u64]) -> String {
        let mut out = String::new();
        let _ = writeln!(
            out,
            "SimCore SMP MESI Matrix (cores={}, accesses={}, hit_rate={:.1}%, ping_pong={}, false_sharing={})",
            self.num_cores,
            self.stats.total_accesses,
            self.stats.hit_rate() * 100.0,
            self.stats.ping_pong_events,
            self.total_false_sharing_events,
        );
        let _ = write!(out, "{:<14} |", "CacheLine(64B)");
        for h in 0..self.num_cores {
            let _ = write!(out, " H{h} ");
        }
        let _ = writeln!(out, "| PingPong  FalseShare");

        let _ = write!(out, "{:-<14}-+", "");
        for _ in 0..self.num_cores {
            let _ = write!(out, "----");
        }
        let _ = writeln!(out, "+---------------------");

        for &addr in addrs {
            let line = addr & !(CACHE_LINE_BYTES - 1);
            let _ = write!(out, "0x{:012x} |", line);
            for cache in self.caches.iter().take(self.num_cores) {
                let st = cache.probe_state(line);
                let _ = write!(out, "  {} ", st.as_char());
            }
            let (pp, fs) = self
                .line_history
                .get(&line)
                .map(|h| (h.ping_pong_count, h.false_sharing_count))
                .unwrap_or((0, 0));
            let _ = writeln!(out, "| {:>8}  {:>10}", pp, fs);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies the fundamental MESI Single-Writer / Multiple-Reader (SWMR) invariant across all cores.
    fn assert_mesi_invariant(sim: &MesiCoherencySim, paddr: u64) {
        let states = sim.core_states(paddr);
        let m_count = states.iter().filter(|&&s| s == MesiState::Modified).count();
        let e_count = states
            .iter()
            .filter(|&&s| s == MesiState::Exclusive)
            .count();
        let s_count = states.iter().filter(|&&s| s == MesiState::Shared).count();

        assert!(m_count <= 1, "At most 1 core can be Modified: {states:?}");
        assert!(e_count <= 1, "At most 1 core can be Exclusive: {states:?}");
        if m_count == 1 {
            assert_eq!(e_count + s_count, 0, "Modified must be exclusive: {states:?}");
        }
        if e_count == 1 {
            assert_eq!(m_count + s_count, 0, "Exclusive must have 0 sharers: {states:?}");
        }
    }

    #[test]
    fn test_4core_mesi_textbook_state_walkthrough() {
        let mut sim = MesiCoherencySim::default_smp(4);
        let addr = 0x8000_1000;

        // 1. Core 0 cold read -> Exclusive (BusRd, no peer has line)
        let ev1 = sim.access(0, addr, false);
        assert_eq!(ev1.prev_state, MesiState::Invalid);
        assert_eq!(ev1.new_state, MesiState::Exclusive);
        assert_eq!(ev1.bus_tx, BusTransaction::BusRd);
        assert_eq!(
            sim.core_states(addr),
            vec![
                MesiState::Exclusive,
                MesiState::Invalid,
                MesiState::Invalid,
                MesiState::Invalid
            ]
        );
        assert_mesi_invariant(&sim, addr);

        // 2. Core 0 silent write upgrade E -> M (ZERO bus transactions!)
        let ev2 = sim.access(0, addr, true);
        assert_eq!(ev2.prev_state, MesiState::Exclusive);
        assert_eq!(ev2.new_state, MesiState::Modified);
        assert!(ev2.local_hit);
        assert_eq!(ev2.bus_tx, BusTransaction::None);
        assert_eq!(sim.stats().bus_upgr, 0);
        assert_eq!(sim.stats().bus_rdx, 0);
        assert_mesi_invariant(&sim, addr);

        // 3. Core 1 read -> BusRd; Core 0 intervenes & flushes M -> S, Core 1 becomes Shared!
        let ev3 = sim.access(1, addr, false);
        assert_eq!(ev3.bus_tx, BusTransaction::BusRd);
        assert_eq!(ev3.intervention_from, Some(0));
        assert!(ev3.writeback);
        assert_eq!(
            sim.core_states(addr),
            vec![
                MesiState::Shared,
                MesiState::Shared,
                MesiState::Invalid,
                MesiState::Invalid
            ]
        );
        assert_mesi_invariant(&sim, addr);

        // 4. Core 2 read -> BusRd; joins Shared set!
        let _ = sim.access(2, addr, false);
        assert_eq!(
            sim.core_states(addr),
            vec![
                MesiState::Shared,
                MesiState::Shared,
                MesiState::Shared,
                MesiState::Invalid
            ]
        );

        // 5. Core 1 write -> BusUpgr; invalidates Core 0 & Core 2 (2 invalidations!), Core 1 S -> M!
        let ev5 = sim.access(1, addr, true);
        assert_eq!(ev5.bus_tx, BusTransaction::BusUpgr);
        assert_eq!(ev5.remote_invalidations, 2);
        assert_eq!(
            sim.core_states(addr),
            vec![
                MesiState::Invalid,
                MesiState::Modified,
                MesiState::Invalid,
                MesiState::Invalid
            ]
        );
        assert_mesi_invariant(&sim, addr);

        // 6. Core 3 write -> BusRdX; Core 1 intervenes, flushes, and invalidates M -> I, Core 3 I -> M!
        let ev6 = sim.access(3, addr, true);
        assert_eq!(ev6.bus_tx, BusTransaction::BusRdX);
        assert_eq!(ev6.intervention_from, Some(1));
        assert!(ev6.writeback);
        assert_eq!(ev6.remote_invalidations, 1);
        assert_eq!(
            sim.core_states(addr),
            vec![
                MesiState::Invalid,
                MesiState::Invalid,
                MesiState::Invalid,
                MesiState::Modified
            ]
        );
        assert_mesi_invariant(&sim, addr);

        // Verify conservation law: total_accesses == local_hits + bus_rd + bus_rdx + bus_upgr
        let st = sim.stats();
        assert_eq!(
            st.total_accesses,
            st.local_hits + st.bus_rd + st.bus_rdx + st.bus_upgr
        );
    }

    #[test]
    fn test_false_sharing_vs_cache_line_padded_counters_4core() {
        // Unpadded array `u64 counters[4]` packed in ONE 64B line (`0x8000_2000 + hart * 8`)
        let mut unpadded = MesiCoherencySim::default_smp(4);
        // Padded array `#[repr(align(64))] Counter` on SEPARATE 64B lines (`0x8000_3000 + hart * 64`)
        let mut padded = MesiCoherencySim::default_smp(4);

        for _round in 0..25 {
            for hart in 0..4usize {
                let bad_addr = 0x8000_2000 + (hart as u64) * 8;
                let good_addr = 0x8000_3000 + (hart as u64) * 64;

                let _ = unpadded.access(hart, bad_addr, false);
                let ev_bad = unpadded.access(hart, bad_addr, true);
                if _round > 0 || hart > 0 {
                    assert!(ev_bad.ping_pong);
                    assert!(ev_bad.false_sharing);
                }

                let _ = padded.access(hart, good_addr, false);
                let ev_good = padded.access(hart, good_addr, true);
                assert!(!ev_good.ping_pong);
                assert!(!ev_good.false_sharing);
            }
        }

        // Unpadded suffers massive ping-pong, invalidations, and false-sharing!
        assert_eq!(unpadded.stats().ping_pong_events, 99);
        assert_eq!(unpadded.false_sharing_events(), 99);
        assert!(unpadded.stats().invalidations >= 99);

        let hotspots = unpadded.false_sharing_hotspots(5);
        assert_eq!(hotspots.len(), 1);
        assert_eq!(hotspots[0].line_addr, 0x8000_2000);
        assert_eq!(hotspots[0].writer_harts_mask, 0b1111);

        // Padded has ZERO ping-pong, ZERO invalidations, and >95% silent L1 local hits!
        assert_eq!(padded.stats().ping_pong_events, 0);
        assert_eq!(padded.false_sharing_events(), 0);
        assert_eq!(padded.stats().invalidations, 0);
        assert!(padded.stats().hit_rate() > 0.95);
    }

    #[test]
    fn test_spinlock_true_sharing_ping_pong_without_false_sharing() {
        let mut sim = MesiCoherencySim::default_smp(4);
        let lock_addr = 0x8000_5000; // All cores contend on exact byte offset 0!

        for round in 0..16usize {
            let hart = round % 4;
            let ev = sim.access(hart, lock_addr, true);
            if round > 0 {
                assert!(ev.ping_pong, "Spinlock handoff bounces cache line");
                assert!(
                    !ev.false_sharing,
                    "Same offset 0 is true sharing, NOT false sharing"
                );
            }
        }

        assert_eq!(sim.stats().ping_pong_events, 15);
        assert_eq!(sim.false_sharing_events(), 0);
    }

    #[test]
    fn test_dirty_lru_eviction_triggers_writeback() {
        // Tiny 1-set, 2-way L1 cache per core to test deterministic LRU dirty writeback
        let mut sim = MesiCoherencySim::new(2, 1, 2);

        // Core 0 writes two distinct 64B lines mapping to Set 0 -> fills both ways in Modified state
        let _ = sim.access(0, 0x8000_0000, true);
        let _ = sim.access(0, 0x8000_0040, true);
        assert_eq!(sim.stats().writebacks, 0);

        // Touch 0x8000_0000 so 0x8000_0040 becomes the LRU victim
        let _ = sim.access(0, 0x8000_0000, false);

        // Allocate third line 0x8000_0080 -> evicts dirty 0x8000_0040, causing writeback!
        let ev = sim.access(0, 0x8000_0080, false);
        assert!(ev.writeback);
        assert_eq!(sim.stats().writebacks, 1);
        assert_eq!(sim.line_state(0, 0x8000_0040), MesiState::Invalid);
        assert_eq!(sim.line_state(0, 0x8000_0000), MesiState::Modified);
        assert_eq!(sim.line_state(0, 0x8000_0080), MesiState::Exclusive);
    }

    #[test]
    fn test_8core_randomized_stress_mesi_swmr_invariant() {
        let mut sim = MesiCoherencySim::new(8, 4, 2);
        let mut rng: u64 = 0x1234_5678_9ABC_DEF0;

        for _ in 0..1500 {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;

            let hart = (rng as usize) % 8;
            let line_idx = (rng >> 8) % 12; // 12 lines across 4 sets * 2 ways => frequent evictions!
            let offset = ((rng >> 16) % 8) * 8;
            let is_write = ((rng >> 24) & 1) != 0;
            let paddr = 0x8000_0000 + line_idx * 64 + offset;

            let _ = sim.access(hart, paddr, is_write);
            assert_mesi_invariant(&sim, paddr);
        }

        let st = sim.stats();
        assert_eq!(
            st.total_accesses,
            st.local_hits + st.bus_rd + st.bus_rdx + st.bus_upgr
        );
        let table = sim.render_coherency_table(&[0x8000_0000, 0x8000_0040]);
        assert!(table.contains("SimCore SMP MESI Matrix"));
    }

    #[test]
    fn test_capacity_evicted_line_migration_not_flagged_as_false_sharing() {
        let mut sim = MesiCoherencySim::new(2, 1, 1);

        // Core 0 writes line A (offset 0), then evicts it via reading conflicting line B.
        let _ = sim.access(0, 0x8000_0000, true);
        let evict_ev = sim.access(0, 0x8000_0040, false);
        assert!(evict_ev.writeback);
        assert_eq!(sim.line_state(0, 0x8000_0000), MesiState::Invalid);

        // Core 1 writes line A (offset 8) from DRAM: no live peer line invalidated -> NOT ping-pong / false sharing!
        let cold_write = sim.access(1, 0x8000_0008, true);
        assert_eq!(cold_write.remote_invalidations, 0);
        assert!(!cold_write.ping_pong);
        assert!(!cold_write.false_sharing);
        assert_eq!(sim.stats().ping_pong_events, 0);
        assert_eq!(sim.false_sharing_events(), 0);

        // Core 0 writes line A (offset 0) while Core 1 holds it Modified -> live BusRdX invalidation & false sharing!
        let live_bounce = sim.access(0, 0x8000_0000, true);
        assert_eq!(live_bounce.remote_invalidations, 1);
        assert!(live_bounce.ping_pong);
        assert!(live_bounce.false_sharing);
        assert_eq!(sim.stats().ping_pong_events, 1);
        assert_eq!(sim.false_sharing_events(), 1);
    }
}
