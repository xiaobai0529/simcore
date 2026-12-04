//! Hardware Branch Predictor Suite (`branch.rs`).
//! 硬件分支预测器套件：支持静态预测（AlwaysNotTaken / BTFNT）、动态单级饱和计数器（Bimodal）、
//! 全局历史异或预测（GShare）以及局域历史+全局历史混合锦标赛预测器（Tournament），
//! 并集成四路组相联 BTB（Branch Target Buffer，分支目标缓冲）与 16 项循环 RAS（Return Address Stack，返回地址栈）。

use std::collections::VecDeque;
use std::fmt;

/// Hardware branch direction predictor algorithm kind.
/// 硬件分支方向预测算法类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PredictorKind {
    /// Static predictor: always predicts conditional branches as not-taken (`PC + len`).
    /// 静态预测：所有条件分支一律预测不跳转。
    AlwaysNotTaken,
    /// Static predictor: Backward Taken, Forward Not-Taken (`target < pc => taken`).
    /// 静态预测：向后跳转预测发生（适合循环回边），向前跳转预测不发生。
    Btfnt,
    /// Dynamic 1-level 2-bit saturating counter table indexed by `PC >> 1`.
    /// 动态单级双比特饱和计数器表（Bimodal / 2-bit BHT）。
    Bimodal,
    /// Dynamic correlating predictor XORing Global History Register (`GHR`) with `PC >> 1`.
    /// 动态全局相关预测器：将全局分支历史寄存器（GHR）与 PC 异或索引 PHT。
    #[default]
    GShare,
    /// Hybrid Alpha-21264-style Tournament predictor combining a 2-level Local History
    /// predictor, a Global GShare predictor, and a per-PC 2-bit Meta/Choice table.
    /// 混合锦标赛预测器（Alpha 21264 风格）：融合两级局域历史预测器、全局 GShare 预测器与元选择器表。
    Tournament,
}

impl PredictorKind {
    /// Returns the canonical lowercase identifier for CLI/JSON configuration.
    /// 返回用于命令行与配置序列化的标准名称。
    pub fn as_str(&self) -> &'static str {
        match self {
            PredictorKind::AlwaysNotTaken => "always-not-taken",
            PredictorKind::Btfnt => "btfnt",
            PredictorKind::Bimodal => "bimodal",
            PredictorKind::GShare => "gshare",
            PredictorKind::Tournament => "tournament",
        }
    }

    /// Parses a predictor name case-insensitively.
    /// 不区分大小写解析预测器名称。
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "always-not-taken" | "always_not_taken" | "not-taken" | "nt" => {
                Some(PredictorKind::AlwaysNotTaken)
            }
            "btfnt" | "static-btfnt" => Some(PredictorKind::Btfnt),
            "bimodal" | "2bit" => Some(PredictorKind::Bimodal),
            "gshare" => Some(PredictorKind::GShare),
            "tournament" | "hybrid" => Some(PredictorKind::Tournament),
            _ => None,
        }
    }
}

impl fmt::Display for PredictorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Cumulative branch prediction, BTB, and RAS performance counters.
/// 分支预测器、BTB 与 RAS 的累计性能统计指标。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BranchStats {
    /// Total control-flow predictions issued (`CondBranch` + `Jump`).
    /// 总控制流预测次数。
    pub predictions: u64,
    /// Total conditional branch predictions (`is_cond == true`).
    /// 条件分支指令总数。
    pub cond_branches: u64,
    /// Total direction or target mispredictions resolved in `update`.
    /// 预测失误总次数（含方向错误或目标地址错误）。
    pub mispredictions: u64,
    /// Branch Target Buffer lookup hits.
    /// BTB 命中次数。
    pub btb_hits: u64,
    /// Branch Target Buffer lookup misses.
    /// BTB 缺失次数。
    pub btb_misses: u64,
    /// Return Address Stack accurate return target hits.
    /// RAS 返回地址栈命中次数。
    pub ras_hits: u64,
    /// Return Address Stack misses (empty stack or circular overflow mismatch).
    /// RAS 返回地址栈缺失次数（空栈下溢或深层递归循环覆盖失配）。
    pub ras_misses: u64,
}

impl BranchStats {
    /// Overall control-flow prediction accuracy in `[0.0, 1.0]`.
    /// Returns `1.0` when `predictions == 0`.
    /// 计算总体控制流预测准确率（范围 `0.0..=1.0`，无预测样本时返回 `1.0`）。
    pub fn accuracy(&self) -> f64 {
        if self.predictions == 0 {
            1.0
        } else {
            let correct = self.predictions.saturating_sub(self.mispredictions);
            correct as f64 / self.predictions as f64
        }
    }

    /// Overall prediction accuracy as a percentage in `[0.0, 100.0]`.
    /// 返回百分比形式的预测准确率（`0.0..=100.0`）。
    pub fn accuracy_pct(&self) -> f64 {
        self.accuracy() * 100.0
    }

    /// BTB hit rate in `[0.0, 1.0]`.
    /// 计算 BTB 命中率。
    pub fn btb_hit_rate(&self) -> f64 {
        let total = self.btb_hits + self.btb_misses;
        if total == 0 {
            1.0
        } else {
            self.btb_hits as f64 / total as f64
        }
    }

    /// RAS hit rate in `[0.0, 1.0]`.
    /// 计算 RAS 返回地址栈命中率。
    pub fn ras_hit_rate(&self) -> f64 {
        let total = self.ras_hits + self.ras_misses;
        if total == 0 {
            1.0
        } else {
            self.ras_hits as f64 / total as f64
        }
    }
}

/// Configuration parameters for [`BranchPredictor`].
/// 硬件分支预测器微结构参数配置。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BranchPredictorConfig {
    /// Direction prediction algorithm.
    /// 分支方向预测算法。
    pub kind: PredictorKind,
    /// Total number of BTB entries (rounded up to a power-of-two set count, up to 4-way associative).
    /// BTB 总项数（默认 256 项，4 路组相联 LRU）。
    pub btb_entries: usize,
    /// Index bit width `k` (`2^k` entries) for PHT / LHT / Choice tables (`4..=16`).
    /// 模式历史表索引位宽 `k`（默认 10 位，即 1024 项）。
    pub pht_index_bits: u8,
    /// Hardware Return Address Stack capacity (standard 16 entries).
    /// 硬件返回地址栈容量（默认 16 项）。
    pub ras_capacity: usize,
}

impl Default for BranchPredictorConfig {
    fn default() -> Self {
        Self {
            kind: PredictorKind::GShare,
            btb_entries: 256,
            pht_index_bits: 10,
            ras_capacity: 16,
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct BtbEntry {
    valid: bool,
    tag: u64,
    target: u64,
    lru_tick: u64,
}

/// Set-associative LRU Branch Target Buffer.
/// 组相联 LRU 分支目标缓冲器（BTB）。
#[derive(Debug, Clone)]
struct BranchTargetBuffer {
    ways: usize,
    num_sets: usize,
    set_mask: usize,
    set_shift: u32,
    entries: Vec<BtbEntry>,
    clock: u64,
}

impl BranchTargetBuffer {
    fn new(total_entries: usize) -> Self {
        let clamped = total_entries.max(1);
        let ways = if clamped >= 4 { 4 } else { 1 };
        let raw_sets = (clamped / ways).max(1);
        let num_sets = raw_sets.next_power_of_two();
        let set_mask = num_sets - 1;
        let set_shift = num_sets.trailing_zeros();
        Self {
            ways,
            num_sets,
            set_mask,
            set_shift,
            entries: vec![BtbEntry::default(); num_sets * ways],
            clock: 0,
        }
    }

    #[inline]
    fn decompose(&self, pc: u64) -> (usize, u64) {
        // Align by 2 bytes to support RV64C compressed 16-bit instructions cleanly.
        let aligned = pc >> 1;
        let set_idx = (aligned as usize) & self.set_mask;
        let tag = aligned >> self.set_shift;
        (set_idx, tag)
    }

    fn lookup(&mut self, pc: u64) -> Option<u64> {
        let (set_idx, tag) = self.decompose(pc);
        let base = set_idx * self.ways;
        self.clock = self.clock.wrapping_add(1);
        for way in 0..self.ways {
            let entry = &mut self.entries[base + way];
            if entry.valid && entry.tag == tag {
                entry.lru_tick = self.clock;
                return Some(entry.target);
            }
        }
        None
    }

    fn update(&mut self, pc: u64, target: u64) {
        let (set_idx, tag) = self.decompose(pc);
        let base = set_idx * self.ways;
        self.clock = self.clock.wrapping_add(1);

        // Update existing entry if hit.
        for way in 0..self.ways {
            let entry = &mut self.entries[base + way];
            if entry.valid && entry.tag == tag {
                entry.target = target;
                entry.lru_tick = self.clock;
                return;
            }
        }

        // Otherwise choose an invalid way or the least-recently-used way.
        let mut victim_way = 0;
        let mut oldest_tick = u64::MAX;
        for way in 0..self.ways {
            let entry = &self.entries[base + way];
            if !entry.valid {
                victim_way = way;
                break;
            }
            if entry.lru_tick < oldest_tick {
                oldest_tick = entry.lru_tick;
                victim_way = way;
            }
        }

        self.entries[base + victim_way] = BtbEntry {
            valid: true,
            tag,
            target,
            lru_tick: self.clock,
        };
    }

    fn clear(&mut self) {
        for e in &mut self.entries {
            *e = BtbEntry::default();
        }
        self.clock = 0;
    }

    fn capacity(&self) -> usize {
        self.num_sets * self.ways
    }
}

/// Hardware circular Return Address Stack (default 16 entries).
/// 硬件循环返回地址栈（默认 16 项，超深递归自动环形覆盖最旧项）。
#[derive(Debug, Clone)]
struct ReturnAddressStack {
    buf: Vec<u64>,
    capacity: usize,
    /// Index of the next free slot to write (`0..capacity`).
    head: usize,
    /// Current valid occupancy (`0..=capacity`).
    len: usize,
}

impl ReturnAddressStack {
    fn new(capacity: usize) -> Self {
        let cap = capacity.max(1);
        Self {
            buf: vec![0; cap],
            capacity: cap,
            head: 0,
            len: 0,
        }
    }

    fn push(&mut self, return_addr: u64) {
        self.buf[self.head] = return_addr;
        self.head = (self.head + 1) % self.capacity;
        if self.len < self.capacity {
            self.len += 1;
        }
    }

    fn pop(&mut self) -> Option<u64> {
        if self.len == 0 {
            return None;
        }
        self.head = if self.head == 0 {
            self.capacity - 1
        } else {
            self.head - 1
        };
        self.len -= 1;
        Some(self.buf[self.head])
    }

    fn fix_top(&mut self, corrected_addr: u64) {
        if self.len > 0 {
            let top_idx = if self.head == 0 {
                self.capacity - 1
            } else {
                self.head - 1
            };
            self.buf[top_idx] = corrected_addr;
        }
    }

    fn clear(&mut self) {
        self.buf.fill(0);
        self.head = 0;
        self.len = 0;
    }
}

#[derive(Debug, Clone, Copy)]
struct PendingPrediction {
    pc: u64,
    pred_taken: bool,
    pred_target: u64,
    ghr_snapshot: u64,
    local_hist_snapshot: u16,
    local_pred: bool,
    global_pred: bool,
    ras_popped: Option<u64>,
    ras_pushed: bool,
    ras_pushed_addr: u64,
}

/// Cycle-accurate hardware branch predictor unit with BTB, 16-entry RAS, and 5 direction predictors.
/// 集成可配置 BTB、16 项 RAS 与五种方向预测算法的硬件分支预测器单元。
#[derive(Debug, Clone)]
pub struct BranchPredictor {
    config: BranchPredictorConfig,
    table_mask: usize,
    ghr: u64,
    /// Bimodal / Global GShare 2-bit saturating counters (`0..=3`, initialized to `1` Weakly Not-Taken).
    global_pht: Vec<u8>,
    /// Per-PC Local History Table (for `Tournament`).
    local_lht: Vec<u16>,
    /// Local Pattern History Table of 2-bit saturating counters (for `Tournament`).
    local_pht: Vec<u8>,
    /// Meta/Choice table of 2-bit saturating counters (`0,1 => Local`, `2,3 => Global`).
    choice_pht: Vec<u8>,
    btb: BranchTargetBuffer,
    ras: ReturnAddressStack,
    pending: VecDeque<PendingPrediction>,
    stats: BranchStats,
}

impl BranchPredictor {
    /// Creates a new [`BranchPredictor`] of `kind` with standard competition-grade hardware sizes:
    /// 256-entry 4-way BTB, 1024-entry PHT (`10` history bits), and 16-entry circular RAS.
    /// 使用默认微结构参数（256 项 4 路 BTB、1024 项 PHT、16 项 RAS）创建分支预测器。
    pub fn new(kind: PredictorKind) -> Self {
        Self::with_config(BranchPredictorConfig {
            kind,
            ..BranchPredictorConfig::default()
        })
    }

    /// Creates a [`BranchPredictor`] with custom BTB size and PHT index bit width (16-entry RAS).
    /// 使用自定义 BTB 容量与 PHT 位宽创建分支预测器（配备标准 16 项 RAS）。
    pub fn with_sizes(kind: PredictorKind, btb_entries: usize, pht_index_bits: u8) -> Self {
        Self::with_config(BranchPredictorConfig {
            kind,
            btb_entries,
            pht_index_bits,
            ras_capacity: 16,
        })
    }

    /// Creates a [`BranchPredictor`] from a full [`BranchPredictorConfig`].
    /// 根据完整配置结构构建硬件分支预测器。
    pub fn with_config(mut config: BranchPredictorConfig) -> Self {
        config.pht_index_bits = config.pht_index_bits.clamp(4, 16);
        config.btb_entries = config.btb_entries.max(1);
        config.ras_capacity = config.ras_capacity.max(1);

        let table_len = 1usize << config.pht_index_bits;
        let table_mask = table_len - 1;
        let btb = BranchTargetBuffer::new(config.btb_entries);
        config.btb_entries = btb.capacity();

        Self {
            config,
            table_mask,
            ghr: 0,
            // Initialize 2-bit counters to 01 (Weakly Not-Taken).
            global_pht: vec![1u8; table_len],
            local_lht: vec![0u16; table_len],
            local_pht: vec![1u8; table_len],
            // Initialize choice counters to 2 (Weakly Global) so cold correlation works immediately,
            // while per-PC periodic branches rapidly adapt toward Local (0/1).
            choice_pht: vec![2u8; table_len],
            btb,
            ras: ReturnAddressStack::new(config.ras_capacity),
            pending: VecDeque::with_capacity(16),
            stats: BranchStats::default(),
        }
    }

    /// Returns the active predictor algorithm kind.
    /// 返回当前使用的分支方向预测算法类型。
    pub fn kind(&self) -> PredictorKind {
        self.config.kind
    }

    /// Returns the resolved hardware configuration.
    /// 返回分支预测器配置。
    pub fn config(&self) -> BranchPredictorConfig {
        self.config
    }

    /// Returns cumulative prediction, BTB, and RAS statistics.
    /// 获取分支预测统计信息。
    pub fn stats(&self) -> &BranchStats {
        &self.stats
    }

    /// Returns current occupancy of the Return Address Stack (`0..=ras_capacity`).
    /// 返回当前 RAS 栈深度。
    pub fn ras_depth(&self) -> usize {
        self.ras.len
    }

    /// Returns the current Global History Register (`GHR`) bit pattern.
    /// 返回当前全局分支历史寄存器（GHR）状态。
    pub fn ghr(&self) -> u64 {
        self.ghr
    }

    /// Resets all predictor state tables, BTB, RAS, and statistics back to power-on state.
    /// 重置所有预测表、BTB、RAS 与统计计数器至上电初始状态。
    pub fn reset(&mut self) {
        self.ghr = 0;
        self.global_pht.fill(1);
        self.local_lht.fill(0);
        self.local_pht.fill(1);
        self.choice_pht.fill(2);
        self.btb.clear();
        self.ras.clear();
        self.pending.clear();
        self.stats = BranchStats::default();
    }

    #[inline]
    fn pc_index(&self, pc: u64) -> usize {
        ((pc >> 1) as usize) & self.table_mask
    }

    #[inline]
    fn gshare_index(&self, pc: u64, ghr: u64) -> usize {
        (((pc >> 1) as usize) ^ (ghr as usize)) & self.table_mask
    }

    #[inline]
    fn local_hist_mask(&self) -> u16 {
        let bits = self.config.pht_index_bits.min(8);
        (1u16 << bits) - 1
    }

    #[inline]
    fn local_pht_index(&self, pc: u64, local_hist: u16) -> usize {
        (((pc >> 1) as usize) ^ (local_hist as usize)) & self.table_mask
    }

    #[inline]
    fn update_counter_2bit(counter: &mut u8, taken: bool) {
        if taken {
            if *counter < 3 {
                *counter += 1;
            }
        } else if *counter > 0 {
            *counter -= 1;
        }
    }

    /// Predicts `(taken, next_pc)` for a branch or jump instruction at `pc`.
    ///
    /// - `is_cond`: `true` for conditional branches (`beq`, `bne`, `blt`, etc.); `false` for unconditional jumps.
    /// - `is_call`: `true` when instruction links return address (`jal`/`jalr` with `rd = ra`), pushing `fallthrough` to RAS.
    /// - `is_ret`: `true` for function return (`ret` / `jalr zero, 0(ra)`), popping target from the 16-entry RAS.
    /// - `fallthrough`: sequential `pc + instr_len`.
    /// - `static_target`: optional PC-relative target known from early decode (used by `Btfnt` or BTB fallback).
    ///
    /// 对位于 `pc` 的控制流指令执行硬件分支方向与目标地址预测，返回 `(是否跳转, 预测下一条PC)`。
    pub fn predict(
        &mut self,
        pc: u64,
        is_cond: bool,
        is_call: bool,
        is_ret: bool,
        fallthrough: u64,
        static_target: Option<u64>,
    ) -> (bool, u64) {
        self.stats.predictions += 1;
        if is_cond {
            self.stats.cond_branches += 1;
        }

        let ghr_snapshot = self.ghr;
        let pc_idx = self.pc_index(pc);
        let local_hist_snapshot = self.local_lht[pc_idx];
        let local_pred = self.local_pht[self.local_pht_index(pc, local_hist_snapshot)] >= 2;
        let global_pred = self.global_pht[self.gshare_index(pc, ghr_snapshot)] >= 2;

        let mut ras_popped = None;
        let mut ras_pushed = false;

        let (pred_taken, pred_target) = if is_ret {
            // Pop return address before pushing if coroutine swap (both is_ret && is_call).
            let popped = self.ras.pop();
            if is_call {
                self.ras.push(fallthrough);
                ras_pushed = true;
            }
            if let Some(ret_addr) = popped {
                self.stats.ras_hits += 1;
                ras_popped = Some(ret_addr);
                (true, ret_addr)
            } else {
                self.stats.ras_misses += 1;
                (false, fallthrough)
            }
        } else {
            if is_call {
                self.ras.push(fallthrough);
                ras_pushed = true;
            }

            let btb_target = self.btb.lookup(pc);
            if btb_target.is_some() {
                self.stats.btb_hits += 1;
            } else {
                self.stats.btb_misses += 1;
            }
            let known_target = btb_target.or(static_target);

            let dir_taken = if !is_cond {
                true
            } else {
                match self.config.kind {
                    PredictorKind::AlwaysNotTaken => false,
                    PredictorKind::Btfnt => match known_target {
                        Some(target) => target < pc,
                        None => false,
                    },
                    PredictorKind::Bimodal => self.global_pht[pc_idx] >= 2,
                    PredictorKind::GShare => global_pred,
                    PredictorKind::Tournament => {
                        if self.choice_pht[pc_idx] >= 2 {
                            global_pred
                        } else {
                            local_pred
                        }
                    }
                }
            };

            if dir_taken {
                if let Some(target) = known_target {
                    (true, target)
                } else {
                    // Direction predicted taken, but neither BTB nor static decode knows target yet.
                    (false, fallthrough)
                }
            } else {
                (false, fallthrough)
            }
        };

        if self.pending.len() >= 32 {
            self.pending.pop_front();
        }
        self.pending.push_back(PendingPrediction {
            pc,
            pred_taken,
            pred_target,
            ghr_snapshot,
            local_hist_snapshot,
            local_pred,
            global_pred,
            ras_popped,
            ras_pushed,
            ras_pushed_addr: fallthrough,
        });

        (pred_taken, pred_target)
    }

    /// Resolves a branch or jump in the execute/commit stage, updating BTB, RAS, GHR, PHTs,
    /// and misprediction counters.
    ///
    /// 在执行/提交阶段根据真实分支结果更新预测表、BTB、RAS、全局历史寄存器与失误统计。
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        pc: u64,
        is_cond: bool,
        actual_taken: bool,
        actual_target: u64,
        is_call: bool,
        is_ret: bool,
        link_addr: u64,
    ) {
        let pending_pos = self.pending.iter().position(|p| p.pc == pc);
        let record = if let Some(idx) = pending_pos {
            self.pending.remove(idx).unwrap()
        } else {
            // Standalone update without prior `predict`: synthesize baseline prediction first.
            let fallthrough = if link_addr != 0 {
                link_addr
            } else {
                pc.wrapping_add(4)
            };
            let static_target = if is_cond { Some(actual_target) } else { None };
            let _ = self.predict(pc, is_cond, is_call, is_ret, fallthrough, static_target);
            self.pending.pop_back().unwrap()
        };

        // Check prediction accuracy (both direction and target must match when taken).
        let is_correct = (record.pred_taken == actual_taken)
            && (!actual_taken || record.pred_target == actual_target);
        if !is_correct {
            self.stats.mispredictions += 1;
        }

        // Reconcile RAS hits/misses if a popped RAS entry turned out stale (e.g. >16 deep recursion).
        if is_ret {
            if let Some(popped_addr) = record.ras_popped {
                if !actual_taken || popped_addr != actual_target {
                    self.stats.ras_hits = self.stats.ras_hits.saturating_sub(1);
                    self.stats.ras_misses += 1;
                }
            }
        }

        // Ensure RAS top matches explicit `link_addr` when provided on calls.
        if is_call && link_addr != 0 {
            if !record.ras_pushed {
                self.ras.push(link_addr);
            } else if record.ras_pushed_addr != link_addr {
                self.ras.fix_top(link_addr);
            }
        }

        // Update BTB for taken non-return branches and jumps.
        if actual_taken && !is_ret {
            self.btb.update(pc, actual_target);
        }

        // Train conditional direction tables and shift history registers.
        if is_cond {
            let pc_idx = self.pc_index(pc);
            match self.config.kind {
                PredictorKind::AlwaysNotTaken | PredictorKind::Btfnt => {}
                PredictorKind::Bimodal => {
                    Self::update_counter_2bit(&mut self.global_pht[pc_idx], actual_taken);
                }
                PredictorKind::GShare => {
                    let g_idx = self.gshare_index(pc, record.ghr_snapshot);
                    Self::update_counter_2bit(&mut self.global_pht[g_idx], actual_taken);
                    self.ghr =
                        ((self.ghr << 1) | (actual_taken as u64)) & (self.table_mask as u64);
                }
                PredictorKind::Tournament => {
                    // Train Meta/Choice predictor only when Local and Global disagreed.
                    if record.local_pred != record.global_pred {
                        let global_was_right = record.global_pred == actual_taken;
                        Self::update_counter_2bit(&mut self.choice_pht[pc_idx], global_was_right);
                    }

                    // Train Local 2-level predictor.
                    let l_pht_idx = self.local_pht_index(pc, record.local_hist_snapshot);
                    Self::update_counter_2bit(&mut self.local_pht[l_pht_idx], actual_taken);
                    let next_local_hist = ((record.local_hist_snapshot << 1)
                        | (actual_taken as u16))
                        & self.local_hist_mask();
                    self.local_lht[pc_idx] = next_local_hist;

                    // Train Global GShare predictor.
                    let g_idx = self.gshare_index(pc, record.ghr_snapshot);
                    Self::update_counter_2bit(&mut self.global_pht[g_idx], actual_taken);
                    self.ghr =
                        ((self.ghr << 1) | (actual_taken as u64)) & (self.table_mask as u64);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_predictor_kind_parse_and_display() {
        for kind in [
            PredictorKind::AlwaysNotTaken,
            PredictorKind::Btfnt,
            PredictorKind::Bimodal,
            PredictorKind::GShare,
            PredictorKind::Tournament,
        ] {
            let s = kind.to_string();
            assert_eq!(PredictorKind::parse(&s), Some(kind));
        }
        assert_eq!(PredictorKind::parse("unknown"), None);
    }

    #[test]
    fn test_always_not_taken_and_btfnt_static_predictors() {
        let mut ant = BranchPredictor::new(PredictorKind::AlwaysNotTaken);
        let mut btfnt = BranchPredictor::new(PredictorKind::Btfnt);

        // Backward loop branch at PC=0x8000_0020 -> target=0x8000_0008 (taken 9 times, not-taken 1 time)
        let loop_pc = 0x8000_0020;
        let loop_target = 0x8000_0008;
        let fallthrough = 0x8000_0024;

        for iter in 0..10 {
            let taken = iter < 9;
            let (p_ant, t_ant) =
                ant.predict(loop_pc, true, false, false, fallthrough, Some(loop_target));
            assert!(!p_ant);
            assert_eq!(t_ant, fallthrough);
            ant.update(loop_pc, true, taken, loop_target, false, false, 0);

            let (p_btfnt, t_btfnt) =
                btfnt.predict(loop_pc, true, false, false, fallthrough, Some(loop_target));
            assert!(p_btfnt);
            assert_eq!(t_btfnt, loop_target);
            btfnt.update(loop_pc, true, taken, loop_target, false, false, 0);
        }

        // Forward if-else branch at PC=0x8000_0100 -> target=0x8000_0140 (not-taken)
        let (fwd_taken, fwd_target) = btfnt.predict(
            0x8000_0100,
            true,
            false,
            false,
            0x8000_0104,
            Some(0x8000_0140),
        );
        assert!(!fwd_taken);
        assert_eq!(fwd_target, 0x8000_0104);
        btfnt.update(0x8000_0100, true, false, 0x8000_0140, false, false, 0);

        assert_eq!(ant.stats().mispredictions, 9);
        assert_eq!(btfnt.stats().mispredictions, 1);
        assert!(btfnt.stats().accuracy() > ant.stats().accuracy());
    }

    #[test]
    fn test_gshare_beats_bimodal_on_short_periodic_loop() {
        // 4-iteration inner loop: T, T, T, NT repeated 60 times (240 branches).
        // Bimodal saturates at Strongly Taken and mispredicts EVERY loop exit (25% miss rate).
        // GShare learns the 3-bit history `111 -> NT` and achieves ~98%+ accuracy!
        let mut bimodal = BranchPredictor::new(PredictorKind::Bimodal);
        let mut gshare = BranchPredictor::new(PredictorKind::GShare);
        let mut tournament = BranchPredictor::new(PredictorKind::Tournament);

        let pc = 0x8000_0200;
        let target = 0x8000_01e0;
        let fall = 0x8000_0204;

        for _outer in 0..60 {
            for step in 0..4 {
                let actual_taken = step < 3;
                for bp in [&mut bimodal, &mut gshare, &mut tournament] {
                    let _ = bp.predict(pc, true, false, false, fall, Some(target));
                    bp.update(pc, true, actual_taken, target, false, false, 0);
                }
            }
        }

        let bim_acc = bimodal.stats().accuracy();
        let gsh_acc = gshare.stats().accuracy();
        let trn_acc = tournament.stats().accuracy();

        assert!(
            bim_acc < 0.80,
            "Bimodal cannot predict periodic loop exit: got {bim_acc}"
        );
        assert!(
            gsh_acc > 0.94,
            "GShare should learn T,T,T,NT pattern: got {gsh_acc}"
        );
        assert!(
            trn_acc > 0.94,
            "Tournament should also learn T,T,T,NT pattern: got {trn_acc}"
        );
        assert!(gsh_acc > bim_acc);
        assert!(trn_acc > bim_acc);
    }

    #[test]
    fn test_tournament_beats_both_bimodal_and_gshare_under_global_noise() {
        // Information-theoretic hybrid benchmark proving Tournament beats BOTH Bimodal and GShare:
        // 1) 5 random branches `R_k` paired immediately with 5 correlated branches `C_k == R_k`
        //    (10 branches total per round -> completely flushes the 10-bit Global History Register!):
        //    - GShare & Tournament predict `C_k` at ~100% via GHR; Bimodal gets ~50%.
        // 2) 6 per-PC alternating branches `A_m` (`T, NT, T, NT` per PC):
        //    - Bimodal oscillates `1 <-> 2` (0% accuracy on `A_m`!).
        //    - GShare's 10-bit GHR has ZERO bits from the previous round's `A_m` (~50% accuracy on `A_m`!).
        //    - Tournament's Local History (`0xAA -> T`, `0x55 -> NT`) predicts `A_m` at ~98%+, while its
        //      Choice table picks Global for `C_k` and Local for `A_m`!
        let mut lfsr: u32 = 0xACE1;
        let next_rand = |state: &mut u32| -> bool {
            let bit = (*state ^ (*state >> 2) ^ (*state >> 3) ^ (*state >> 5)) & 1;
            *state = (*state >> 1) | (bit << 15);
            (*state & 1) != 0
        };

        // Use 8-bit history (256-entry tables) so 4 `(R_k, C_k)` pairs (8 branches) completely flush GHR before each `A_m`:
        let mut bimodal = BranchPredictor::with_sizes(PredictorKind::Bimodal, 256, 8);
        let mut gshare = BranchPredictor::with_sizes(PredictorKind::GShare, 256, 8);
        let mut tournament = BranchPredictor::with_sizes(PredictorKind::Tournament, 256, 8);

        for round in 0..300usize {
            for m in 0..4usize {
                let r_bits = [
                    next_rand(&mut lfsr),
                    next_rand(&mut lfsr),
                    next_rand(&mut lfsr),
                    next_rand(&mut lfsr),
                ];
                let a_pc = 0x5000 + (m as u64) * 0x80;
                let a_taken = (round % 2) == 0;

                for bp in [&mut bimodal, &mut gshare, &mut tournament] {
                    for (k, r_bit) in r_bits.into_iter().enumerate() {
                        let r_pc = 0x2000 + (m * 4 + k) as u64 * 0x20;
                        let c_pc = 0x3000 + (m * 4 + k) as u64 * 0x20;
                        let _ = bp.predict(r_pc, true, false, false, r_pc + 4, Some(r_pc + 0x10));
                        bp.update(r_pc, true, r_bit, r_pc + 0x10, false, false, 0);
                        let _ = bp.predict(c_pc, true, false, false, c_pc + 4, Some(c_pc + 0x10));
                        bp.update(c_pc, true, r_bit, c_pc + 0x10, false, false, 0);
                    }
                    // Exactly 8 branches (`r0..c3`) executed since ANY `a_pc`, completely flushing 8-bit GHR!
                    let _ = bp.predict(a_pc, true, false, false, a_pc + 4, Some(a_pc - 0x20));
                    bp.update(a_pc, true, a_taken, a_pc - 0x20, false, false, 0);
                }
            }
        }

        let bim_acc = bimodal.stats().accuracy();
        let gsh_acc = gshare.stats().accuracy();
        let trn_acc = tournament.stats().accuracy();

        assert!(
            trn_acc > bim_acc + 0.10,
            "Tournament ({trn_acc:.3}) should crush Bimodal ({bim_acc:.3})"
        );
        assert!(
            trn_acc > gsh_acc + 0.02,
            "Tournament ({trn_acc:.3}) should beat GHR-evicted GShare ({gsh_acc:.3})"
        );
    }

    #[test]
    fn test_ras_nested_calls_and_returns_exact_16_entries() {
        let mut bp = BranchPredictor::new(PredictorKind::GShare);
        assert_eq!(bp.ras_depth(), 0);

        // Push 12 nested function calls
        let mut expected_returns = Vec::new();
        for depth in 0..12u64 {
            let call_pc = 0x8000_1000 + depth * 0x40;
            let link = call_pc + 4;
            let callee = 0x8000_4000 + depth * 0x100;
            expected_returns.push(link);

            // First call misses BTB unless static_target given; pass None to verify BTB cold miss too!
            let (_taken, _target) = bp.predict(call_pc, false, true, false, link, None);
            bp.update(call_pc, false, true, callee, true, false, link);
        }
        assert_eq!(bp.ras_depth(), 12);
        assert_eq!(bp.stats().btb_misses, 12);

        // Unwind all 12 nested returns in LIFO order
        for depth in (0..12u64).rev() {
            let ret_pc = 0x8000_4020 + depth * 0x100;
            let expected_link = expected_returns.pop().unwrap();
            let (pred_taken, pred_target) = bp.predict(ret_pc, false, false, true, ret_pc + 4, None);
            assert!(pred_taken);
            assert_eq!(pred_target, expected_link);
            bp.update(ret_pc, false, true, expected_link, false, true, 0);
        }

        assert_eq!(bp.ras_depth(), 0);
        assert_eq!(bp.stats().ras_hits, 12);
        assert_eq!(bp.stats().ras_misses, 0);
    }

    #[test]
    fn test_ras_overflow_beyond_16_deep_recursion() {
        let mut bp = BranchPredictor::new(PredictorKind::GShare);

        // 20 recursive calls at PC=0x8000_0500 (overflows 16-entry circular RAS by 4 frames)
        let mut return_stack = Vec::new();
        for depth in 0..20u64 {
            let call_pc = 0x8000_0500 + depth * 8;
            let link = call_pc + 4;
            return_stack.push(link);
            let _ = bp.predict(call_pc, false, true, false, link, Some(0x8000_2000));
            bp.update(call_pc, false, true, 0x8000_2000, true, false, link);
        }
        assert_eq!(bp.ras_depth(), 16);

        // Innermost 16 returns hit RAS; outermost 4 returns find RAS empty and miss!
        for _ in 0..20 {
            let actual_ret = return_stack.pop().unwrap();
            let _ = bp.predict(0x8000_2030, false, false, true, 0x8000_2034, None);
            bp.update(0x8000_2030, false, true, actual_ret, false, true, 0);
        }

        assert_eq!(bp.stats().ras_hits, 16);
        assert_eq!(bp.stats().ras_misses, 4);
        assert_eq!(bp.stats().mispredictions, 4);
    }

    #[test]
    fn test_btb_hits_on_indirect_jump_after_warmup() {
        let mut bp = BranchPredictor::with_sizes(PredictorKind::Bimodal, 64, 8);
        let jump_pc = 0x8000_0800;
        let jump_target = 0x8000_9000;

        // Cold indirect jump (`static_target = None`): BTB miss -> misprediction
        let (taken1, target1) = bp.predict(jump_pc, false, false, false, jump_pc + 4, None);
        assert!(!taken1);
        assert_eq!(target1, jump_pc + 4);
        bp.update(jump_pc, false, true, jump_target, false, false, 0);
        assert_eq!(bp.stats().btb_misses, 1);
        assert_eq!(bp.stats().mispredictions, 1);

        // Warm indirect jump (`static_target = None`): BTB hit -> exact target predicted!
        let (taken2, target2) = bp.predict(jump_pc, false, false, false, jump_pc + 4, None);
        assert!(taken2);
        assert_eq!(target2, jump_target);
        bp.update(jump_pc, false, true, jump_target, false, false, 0);
        assert_eq!(bp.stats().btb_hits, 1);
        assert_eq!(bp.stats().mispredictions, 1);
    }

    #[test]
    fn test_standalone_update_btfnt_and_coroutine_ras_swap() {
        let mut btfnt = BranchPredictor::new(PredictorKind::Btfnt);
        // Standalone update for backward taken branch -> matches BTFNT prediction (0 mispredictions)
        btfnt.update(0x8000_0040, true, true, 0x8000_0010, false, false, 0);
        // Standalone update for forward not-taken branch -> matches BTFNT prediction (0 mispredictions)
        btfnt.update(0x8000_0060, true, false, 0x8000_0090, false, false, 0);
        assert_eq!(btfnt.stats().predictions, 2);
        assert_eq!(btfnt.stats().mispredictions, 0);

        let mut ras_bp = BranchPredictor::new(PredictorKind::GShare);
        let _ = ras_bp.predict(0x8000_1000, false, true, false, 0x8000_1004, Some(0x8000_3000));
        ras_bp.update(0x8000_1000, false, true, 0x8000_3000, true, false, 0x8000_1004);
        assert_eq!(ras_bp.ras_depth(), 1);

        // Coroutine swap (`jalr ra, 0(t0)` with rs1 != ra or rd=ra & rs1=ra): both pops old & pushes new!
        let (taken_swap, target_swap) =
            ras_bp.predict(0x8000_2000, false, true, true, 0x8000_2004, None);
        assert!(taken_swap);
        assert_eq!(target_swap, 0x8000_1004);
        ras_bp.update(0x8000_2000, false, true, 0x8000_1004, true, true, 0x8000_2004);
        assert_eq!(ras_bp.ras_depth(), 1);

        let (taken_ret, target_ret) =
            ras_bp.predict(0x8000_1004, false, false, true, 0x8000_1008, None);
        assert!(taken_ret);
        assert_eq!(target_ret, 0x8000_2004);
        ras_bp.update(0x8000_1004, false, true, 0x8000_2004, false, true, 0);
        assert_eq!(ras_bp.stats().ras_hits, 2);
        assert_eq!(ras_bp.stats().ras_misses, 0);
        assert_eq!(ras_bp.ras_depth(), 0);
    }
}
