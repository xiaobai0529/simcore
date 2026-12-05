//! # 时间旅行确定性检查点与反向调试引擎 (Time-Travel Deterministic Checkpoint & Reverse Debugging Engine)
//!
//! 本模块为 SimCore 全系统模拟器提供增量式 4KB 脏页快照（Copy-on-Diff Dirty-Page Checkpointing）
//! 与基于 `O(1)` 检查点恢复 + 确定性重放（Deterministic Replay）的反向调试能力：
//! - `HartSnapshot` / `MachineSnapshot`：保存多核 Hart 寄存器、CSR 状态、外设序列化状态及相对基线镜像的 4KB 脏页。
//! - `RewindPlan`：精确计算回退到任意历史 `target_instret` 所需的最近检查点索引与前向重放步数。
//! - `TimeTravelLog`：支持 `plan_rewind`、`step_back(n)`、`reverse_to_pc(pc)` 与 `reverse_to_last_trap()`。

use std::collections::{BTreeMap, VecDeque};
use std::mem::size_of;

/// 标准 RISC-V Sv39 物理页大小：4096 字节 (4 KiB)。
/// Standard 4 KiB DRAM page granularity used for incremental snapshot diffing.
pub const DRAM_PAGE_SIZE: usize = 4096;

/// 默认指令轨迹环形缓冲区容量（用于加速 `reverse_to_pc` 精确查询）。
/// Default capacity for lightweight instruction PC trace history.
pub const DEFAULT_STEP_HISTORY_LIMIT: usize = 65_536;

/// 单个 RISC-V 硬件线程 (Hart) 的架构级状态快照。
/// Architectural state checkpoint for a single RISC-V hardware thread (Hart).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HartSnapshot {
    /// 硬件线程编号 / Hart identifier (`mhartid`).
    pub hart_id: usize,
    /// 程序计数器 / Program Counter.
    pub pc: u64,
    /// 当前特权级编码 (`0 = U`, `1 = S`, `3 = M`) / Current privilege mode.
    pub priv_mode: u8,
    /// 32 个通用寄存器 (`x0..x31`) / General-purpose registers.
    pub gpr: [u64; 32],
    /// 稀疏保存的控制状态寄存器列表 `(csr_addr, value)` / Sparse CSR state pairs.
    pub csr_blob: Vec<(u16, u64)>,
}

impl HartSnapshot {
    /// 创建指定 `hart_id`、`pc` 与 `priv_mode` 的清零通用寄存器快照。
    /// Creates a new `HartSnapshot` with zeroed GPRs and empty CSR list.
    pub fn new(hart_id: usize, pc: u64, priv_mode: u8) -> Self {
        Self {
            hart_id,
            pc,
            priv_mode,
            gpr: [0; 32],
            csr_blob: Vec::new(),
        }
    }

    /// 估算该 Hart 快照在内存中的字节占用。
    /// Estimates heap + stack byte footprint of this hart snapshot.
    pub fn memory_usage_bytes(&self) -> usize {
        size_of::<Self>() + self.csr_blob.capacity() * size_of::<(u16, u64)>()
    }
}

impl Default for HartSnapshot {
    fn default() -> Self {
        Self::new(0, 0x8000_0000, 3)
    }
}

/// 全系统增量快照，仅存储与基线 DRAM 镜像存在差异的 4KB 脏页。
/// Full-machine incremental checkpoint storing only 4 KiB DRAM pages modified relative to baseline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MachineSnapshot {
    /// 单调递增的快照唯一编号 / Monotonically increasing checkpoint ID.
    pub id: u64,
    /// 快照采样时的全局时钟周期 / Machine cycle count at capture time.
    pub cycle: u64,
    /// 快照采样时的累计退休指令数 / Total retired instructions at capture time.
    pub instret: u64,
    /// 多核 Hart 状态集合 / Per-hart architectural states.
    pub harts: Vec<HartSnapshot>,
    /// 外设状态二进制快照（CLINT/PLIC/UART/VirtIO 等） / Serialized peripheral state blob.
    pub device_blob: Vec<u8>,
    /// 相对基线 DRAM 发生变化的 4KB 物理页列表 `(page_index, page_bytes)` / Modified 4KB DRAM pages.
    pub dirty_pages: Vec<(u32, Vec<u8>)>,
}

impl MachineSnapshot {
    /// 返回脏页数量 / Returns the number of modified 4KB DRAM pages stored in this snapshot.
    pub fn dirty_page_count(&self) -> usize {
        self.dirty_pages.len()
    }

    /// 计算此快照占用的总内存字节数（含结构体开销、CSR、外设数据与全部脏页缓冲）。
    /// Computes the total memory footprint in bytes of this machine snapshot.
    pub fn memory_usage_bytes(&self) -> usize {
        let harts_bytes: usize = self.harts.iter().map(HartSnapshot::memory_usage_bytes).sum();
        let dirty_bytes: usize = self
            .dirty_pages
            .iter()
            .map(|(_, data)| size_of::<(u32, Vec<u8>)>() + data.len())
            .sum();
        size_of::<Self>() + harts_bytes + self.device_blob.len() + dirty_bytes
    }
}

/// 反向调试重放计划：通过恢复最近检查点并确定性前向重放 `forward_steps` 步精确抵达目标时刻。
/// Deterministic rewind execution plan combining O(1) snapshot restore and bounded forward replay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RewindPlan {
    /// 需要恢复的检查点在 `TimeTravelLog` 中的索引 / Index of the checkpoint in `TimeTravelLog`.
    pub snapshot_index: usize,
    /// 该检查点对应的退休指令数 / Retired instruction count of the chosen checkpoint.
    pub snapshot_instret: u64,
    /// 恢复检查点后需确定性前向执行的步数 / Number of deterministic steps to replay forward.
    pub forward_steps: u64,
}

/// 轻量级单步 PC 历史记录项，用于支持精确的 `reverse_to_pc(pc)`。
/// Lightweight executed-PC trace record supporting `reverse_to_pc(pc)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StepTraceEntry {
    /// 指令执行时的全局退休指令计数 / Retired instruction timestamp.
    pub instret: u64,
    /// 执行该指令的 Hart 编号 / Executing hart ID.
    pub hart_id: usize,
    /// 指令虚拟或物理 PC 地址 / Executed program counter.
    pub pc: u64,
}

/// 异常/中断事件历史记录项，用于支持 `reverse_to_last_trap()`。
/// Trap/interrupt event record supporting `reverse_to_last_trap()`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrapTraceEntry {
    /// 陷入发生时的全局退休指令计数 / Retired instruction count at trap entry.
    pub instret: u64,
    /// 发生陷入的 Hart 编号 / Hart ID taking the trap.
    pub hart_id: usize,
    /// 陷入前的异常程序计数器 (`mepc`/`sepc`) / Exception PC before trap entry.
    pub epc: u64,
    /// 异常/中断原因码（不含最高位中断标志） / Trap cause code.
    pub cause: u64,
    /// 是否为异步外部/时钟/软件中断 / Whether the trap was an asynchronous interrupt.
    pub is_interrupt: bool,
}

/// 计算字节序列的确定性 64 位 FNV-1a 哈希值。
/// Computes a deterministic 64-bit FNV-1a digest over `bytes`.
pub fn compute_dram_hash(bytes: &[u8]) -> u64 {
    const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut hash = FNV_OFFSET_BASIS;
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

#[inline]
fn page_is_zero(page: &[u8]) -> bool {
    let mut chunks = page.chunks_exact(8);
    for chunk in &mut chunks {
        let word = u64::from_le_bytes([
            chunk[0], chunk[1], chunk[2], chunk[3], chunk[4], chunk[5], chunk[6], chunk[7],
        ]);
        if word != 0 {
            return false;
        }
    }
    chunks.remainder().iter().all(|&b| b == 0)
}

/// 时间旅行快照与反向调试核心日志管理器。
/// Time-Travel checkpoint store and reverse-debugging planner.
#[derive(Debug, Clone)]
pub struct TimeTravelLog {
    /// 最大保留快照数量（超出时按 FIFO 淘汰最旧快照） / Maximum retained checkpoints.
    pub max_snapshots: usize,
    /// 自动快照采样间隔（按退休指令数 `instret` 计） / Automatic checkpoint interval in retired instructions.
    pub snapshot_interval: u64,
    baseline_hash: u64,
    baseline_size: usize,
    /// 仅存储基线 DRAM 中非全零的 4KB 页，实现稀疏零开销基线表示。
    baseline_pages: BTreeMap<u32, Vec<u8>>,
    snapshots: Vec<MachineSnapshot>,
    next_snapshot_id: u64,
    current_instret: u64,
    max_step_history: usize,
    step_history: VecDeque<StepTraceEntry>,
    trap_history: Vec<TrapTraceEntry>,
}

impl TimeTravelLog {
    /// 创建指定最大快照数与采样间隔的空时间旅行日志（初始基线视作全零 DRAM）。
    /// Creates a new `TimeTravelLog` with configurable `max_snapshots` and `snapshot_interval`.
    pub fn new(max_snapshots: usize, snapshot_interval: u64) -> Self {
        Self {
            max_snapshots,
            snapshot_interval,
            baseline_hash: compute_dram_hash(&[]),
            baseline_size: 0,
            baseline_pages: BTreeMap::new(),
            snapshots: Vec::new(),
            next_snapshot_id: 0,
            current_instret: 0,
            max_step_history: DEFAULT_STEP_HISTORY_LIMIT,
            step_history: VecDeque::new(),
            trap_history: Vec::new(),
        }
    }

    /// 使用初始基线 DRAM 镜像创建时间旅行日志（仅保存非零 4KB 基线页）。
    /// Creates a `TimeTravelLog` initialized with a baseline DRAM image.
    pub fn with_baseline(
        max_snapshots: usize,
        snapshot_interval: u64,
        baseline_dram: &[u8],
    ) -> Self {
        let mut log = Self::new(max_snapshots, snapshot_interval);
        log.set_baseline(baseline_dram);
        log
    }

    /// 设置或更新基线 DRAM 镜像，并重新计算基线哈希与稀疏非零 4KB 页索引。
    /// Sets the baseline DRAM image used for 4KB page-level differential snapshots.
    pub fn set_baseline(&mut self, baseline_dram: &[u8]) {
        self.baseline_hash = compute_dram_hash(baseline_dram);
        self.baseline_size = baseline_dram.len();
        self.baseline_pages.clear();
        for (idx, chunk) in baseline_dram.chunks(DRAM_PAGE_SIZE).enumerate() {
            if !page_is_zero(chunk) {
                self.baseline_pages.insert(idx as u32, chunk.to_vec());
            }
        }
    }

    /// 设置单步 PC 历史缓冲上限 / Sets the maximum number of recent PC step records retained.
    pub fn set_max_step_history(&mut self, limit: usize) {
        self.max_step_history = limit;
        while self.step_history.len() > self.max_step_history {
            self.step_history.pop_front();
        }
    }

    /// 获取基线 DRAM 的 64 位 FNV-1a 哈希值 / Returns the 64-bit FNV-1a hash of the baseline DRAM image.
    pub fn baseline_hash(&self) -> u64 {
        self.baseline_hash
    }

    /// 获取基线 DRAM 字节大小 / Returns the byte length of the configured baseline DRAM image.
    pub fn baseline_size(&self) -> usize {
        self.baseline_size
    }

    /// 获取基线中非零 4KB 页的数量 / Returns the count of non-zero 4KB pages stored in baseline.
    pub fn baseline_nonzero_pages(&self) -> usize {
        self.baseline_pages.len()
    }

    /// 获取当前日志追踪到的最新 `instret` / Returns the current retired instruction cursor.
    pub fn current_instret(&self) -> u64 {
        self.current_instret
    }

    /// 显式更新当前 `instret` 游标（例如在执行重放或前向运行之后）。
    /// Explicitly updates the current retired instruction cursor.
    pub fn set_current_instret(&mut self, instret: u64) {
        self.current_instret = instret;
    }

    /// 判断在给定 `current_instret` 时是否已到达自动快照周期。
    /// Returns `true` if a periodic checkpoint should be taken at `current_instret`.
    pub fn should_snapshot(&self, current_instret: u64) -> bool {
        if self.max_snapshots == 0 || self.snapshot_interval == 0 {
            return false;
        }
        match self.snapshots.last() {
            None => true,
            Some(last) => current_instret.saturating_sub(last.instret) >= self.snapshot_interval,
        }
    }

    /// 对比当前 DRAM 与基线镜像，提取所有存在差异的 4KB 脏页 `(page_idx, bytes)`。
    /// Diffs `current_dram` against the baseline image at 4KB granularity.
    pub fn diff_dram(&self, current_dram: &[u8]) -> Vec<(u32, Vec<u8>)> {
        let mut dirty = Vec::new();
        for (idx, chunk) in current_dram.chunks(DRAM_PAGE_SIZE).enumerate() {
            let page_idx = idx as u32;
            match self.baseline_pages.get(&page_idx) {
                Some(base_page) => {
                    if chunk != base_page.as_slice() {
                        dirty.push((page_idx, chunk.to_vec()));
                    }
                }
                None => {
                    if !page_is_zero(chunk) {
                        dirty.push((page_idx, chunk.to_vec()));
                    }
                }
            }
        }
        dirty
    }

    /// 记录一次全系统增量快照（自动针对基线 DRAM 计算 4KB 脏页并维护容量上限）。
    /// Records an incremental machine checkpoint by diffing `current_dram` against baseline.
    pub fn record_snapshot(
        &mut self,
        cycle: u64,
        instret: u64,
        harts: Vec<HartSnapshot>,
        device_blob: Vec<u8>,
        current_dram: &[u8],
    ) -> u64 {
        let dirty_pages = self.diff_dram(current_dram);
        let id = self.next_snapshot_id;
        self.next_snapshot_id += 1;

        let snapshot = MachineSnapshot {
            id,
            cycle,
            instret,
            harts,
            device_blob,
            dirty_pages,
        };
        self.push_snapshot_internal(snapshot);
        id
    }

    /// 直接压入一个已构建的 `MachineSnapshot`（保留单调性与容量淘汰策略）。
    /// Pushes a pre-built `MachineSnapshot` into the log.
    pub fn push_snapshot(&mut self, mut snapshot: MachineSnapshot) -> u64 {
        snapshot.id = self.next_snapshot_id;
        self.next_snapshot_id += 1;
        let id = snapshot.id;
        self.push_snapshot_internal(snapshot);
        id
    }

    fn has_entries_after(&self, instret: u64) -> bool {
        self.snapshots.last().is_some_and(|s| s.instret > instret)
            || self.step_history.back().is_some_and(|e| e.instret > instret)
            || self.trap_history.last().is_some_and(|t| t.instret > instret)
    }

    fn push_snapshot_internal(&mut self, snapshot: MachineSnapshot) {
        if snapshot.instret < self.current_instret || self.has_entries_after(snapshot.instret) {
            self.truncate_after(snapshot.instret);
        }
        self.current_instret = snapshot.instret;
        if self.max_snapshots == 0 {
            return;
        }
        if self.snapshots.len() >= self.max_snapshots {
            self.snapshots.remove(0);
        }
        self.snapshots.push(snapshot);
    }

    /// 记录单步指令执行轨迹，供 `reverse_to_pc(pc)` 查询历史命中位置。
    /// Records an executed instruction PC into the bounded trace history.
    pub fn record_step(&mut self, instret: u64, hart_id: usize, pc: u64) {
        if instret < self.current_instret || self.has_entries_after(instret) {
            self.truncate_after(instret);
        }
        self.current_instret = instret;
        if self.max_step_history == 0 {
            return;
        }
        if self.step_history.len() >= self.max_step_history {
            self.step_history.pop_front();
        }
        self.step_history.push_back(StepTraceEntry {
            instret,
            hart_id,
            pc,
        });
    }

    /// 记录一次异常/中断陷入事件，供 `reverse_to_last_trap()` 反向定位最近陷入点。
    /// Records a trap or interrupt entry event for `reverse_to_last_trap()`.
    pub fn record_trap(
        &mut self,
        instret: u64,
        hart_id: usize,
        epc: u64,
        cause: u64,
        is_interrupt: bool,
    ) {
        if instret < self.current_instret || self.has_entries_after(instret) {
            self.truncate_after(instret);
        }
        self.current_instret = instret;
        self.trap_history.push(TrapTraceEntry {
            instret,
            hart_id,
            epc,
            cause,
            is_interrupt,
        });
    }

    /// 裁剪指定 `instret` 之后的所有未来快照、指令轨迹与异常事件（用于回退后分叉或确定性重跑）。
    /// Prunes checkpoints, step traces, and trap events strictly newer than `instret`.
    pub fn truncate_after(&mut self, instret: u64) {
        self.snapshots.retain(|s| s.instret <= instret);
        self.step_history.retain(|entry| entry.instret <= instret);
        self.trap_history.retain(|t| t.instret <= instret);
        self.current_instret = instret;
    }

    /// 将指定索引处的快照完整还原至 `target_dram`（先恢复基线页，再覆盖该快照的 4KB 脏页）。
    /// Reconstructs the exact DRAM state of `snapshot_index` into `target_dram`.
    pub fn restore_dram(&self, snapshot_index: usize, target_dram: &mut [u8]) -> bool {
        let Some(snapshot) = self.snapshots.get(snapshot_index) else {
            return false;
        };
        self.restore_dram_from_snapshot(snapshot, target_dram);
        true
    }

    /// 将给定 `MachineSnapshot` 的 DRAM 状态完整还原至 `target_dram`。
    /// Reconstructs exact DRAM bytes from `snapshot` + baseline pages into `target_dram`.
    pub fn restore_dram_from_snapshot(&self, snapshot: &MachineSnapshot, target_dram: &mut [u8]) {
        target_dram.fill(0);
        for (&page_idx, base_page) in &self.baseline_pages {
            let offset = (page_idx as usize).saturating_mul(DRAM_PAGE_SIZE);
            if offset < target_dram.len() {
                let copy_len = base_page.len().min(target_dram.len() - offset);
                target_dram[offset..offset + copy_len].copy_from_slice(&base_page[..copy_len]);
            }
        }
        for &(page_idx, ref dirty_page) in &snapshot.dirty_pages {
            let offset = (page_idx as usize).saturating_mul(DRAM_PAGE_SIZE);
            if offset < target_dram.len() {
                let copy_len = dirty_page.len().min(target_dram.len() - offset);
                target_dram[offset..offset + copy_len].copy_from_slice(&dirty_page[..copy_len]);
            }
        }
    }

    /// 规划回退到 `target_instret` 的最优 `O(1)` 快照恢复 + 确定性重放方案。
    /// Computes the optimal `RewindPlan` (`snapshot_index`, `snapshot_instret`, `forward_steps`)
    /// to reach `target_instret` via二分查找 (binary search).
    pub fn plan_rewind(&self, target_instret: u64) -> Option<RewindPlan> {
        if self.snapshots.is_empty() {
            return None;
        }
        let pos = self
            .snapshots
            .partition_point(|snap| snap.instret <= target_instret);
        if pos == 0 {
            return None;
        }
        let idx = pos - 1;
        let snap = &self.snapshots[idx];
        Some(RewindPlan {
            snapshot_index: idx,
            snapshot_instret: snap.instret,
            forward_steps: target_instret - snap.instret,
        })
    }

    /// 从当前游标 `current_instret` 向后单步回退 `n` 条指令（等价于 GDB `reverse-stepi n`）。
    /// Plans a reverse step of `n` retired instructions backward from `self.current_instret`.
    pub fn step_back(&self, n: u64) -> Option<RewindPlan> {
        self.step_back_from(self.current_instret, n)
    }

    /// 从显式指定的 `from_instret` 向后回退 `n` 条指令。
    /// Plans a reverse step of `n` instructions backward from `from_instret`.
    pub fn step_back_from(&self, from_instret: u64, n: u64) -> Option<RewindPlan> {
        let target = from_instret.checked_sub(n)?;
        self.plan_rewind(target)
    }

    /// 反向运行至当前时刻之前最近一次执行到目标 `pc` 的时刻（等价于反向硬件断点 `reverse-continue`）。
    /// Finds the latest execution of `pc` strictly prior to `self.current_instret` and returns its `RewindPlan`.
    pub fn reverse_to_pc(&self, pc: u64) -> Option<RewindPlan> {
        self.reverse_to_pc_before(pc, self.current_instret)
    }

    /// 反向搜索严格早于 `before_instret` 的最近一次 `pc` 命中并生成重放计划。
    /// Searches both fine-grained step trace and checkpoints strictly prior to `before_instret`.
    pub fn reverse_to_pc_before(&self, pc: u64, before_instret: u64) -> Option<RewindPlan> {
        let trace_hit = self
            .step_history
            .iter()
            .rev()
            .find(|entry| entry.instret < before_instret && entry.pc == pc)
            .map(|entry| entry.instret);

        let snap_hit = self
            .snapshots
            .iter()
            .rev()
            .find(|snap| {
                snap.instret < before_instret && snap.harts.iter().any(|hart| hart.pc == pc)
            })
            .map(|snap| snap.instret);

        let target_instret = match (trace_hit, snap_hit) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        }?;

        self.plan_rewind(target_instret)
    }

    /// 反向回退至最近一次 Trap / 中断发生时刻，便于内核开发者直接定位 PageFault / Panic 根因。
    /// Plans a rewind to the most recent trap/interrupt at or before `self.current_instret`.
    pub fn reverse_to_last_trap(&self) -> Option<RewindPlan> {
        self.reverse_to_trap_before(self.current_instret)
    }

    /// 反向搜索严格早于 `before_instret`（若当前不在陷入点则含最近陷入）的 Trap 记录并生成重放计划。
    /// Finds the latest recorded trap strictly before `before_instret` (or at `before_instret` if none strictly earlier).
    pub fn reverse_to_trap_before(&self, before_instret: u64) -> Option<RewindPlan> {
        let trap_instret = self
            .trap_history
            .iter()
            .rev()
            .find(|t| t.instret < before_instret)
            .or_else(|| {
                self.trap_history
                    .iter()
                    .rev()
                    .find(|t| t.instret == before_instret)
            })
            .map(|t| t.instret)?;
        self.plan_rewind(trap_instret)
    }

    /// 获取已保存快照列表 / Returns all currently retained machine snapshots.
    pub fn snapshots(&self) -> &[MachineSnapshot] {
        &self.snapshots
    }

    /// 按索引获取快照引用 / Returns a reference to the snapshot at `index`.
    pub fn get_snapshot(&self, index: usize) -> Option<&MachineSnapshot> {
        self.snapshots.get(index)
    }

    /// 获取所有单步 PC 历史记录 / Returns recorded step trace entries.
    pub fn step_history(&self) -> &VecDeque<StepTraceEntry> {
        &self.step_history
    }

    /// 获取所有异常历史记录 / Returns recorded trap trace entries.
    pub fn trap_history(&self) -> &[TrapTraceEntry] {
        &self.trap_history
    }

    /// 当前保存的快照总数 / Returns the number of retained snapshots.
    pub fn len(&self) -> usize {
        self.snapshots.len()
    }

    /// 当前是否尚未保存任何快照 / Returns `true` if no snapshots are stored.
    pub fn is_empty(&self) -> bool {
        self.snapshots.is_empty()
    }

    /// 统计整个 `TimeTravelLog` 占用的总内存字节数（含基线稀疏页、全部快照、PC 与 Trap 轨迹）。
    /// Computes the total memory usage in bytes of the entire `TimeTravelLog`.
    pub fn memory_usage_bytes(&self) -> usize {
        let baseline_bytes: usize = self
            .baseline_pages
            .values()
            .map(|p| size_of::<(u32, Vec<u8>)>() + p.len())
            .sum();
        let snapshots_bytes: usize = self
            .snapshots
            .iter()
            .map(MachineSnapshot::memory_usage_bytes)
            .sum();
        let step_bytes = self.step_history.capacity() * size_of::<StepTraceEntry>();
        let trap_bytes = self.trap_history.capacity() * size_of::<TrapTraceEntry>();
        size_of::<Self>() + baseline_bytes + snapshots_bytes + step_bytes + trap_bytes
    }

    /// 计算相对于全量 DRAM 拷贝方案的内存压缩倍率：
    /// `uncompressed_total_bytes / actual_memory_usage_bytes`（例如 `250.0` 代表压缩了 250 倍）。
    /// 若尚无快照或 `full_dram_size == 0`，返回 `1.0`。
    ///
    /// Computes the compression factor `(snapshots.len() * full_dram_size) / memory_usage_bytes()`.
    pub fn compression_ratio(&self, full_dram_size: usize) -> f64 {
        if self.snapshots.is_empty() || full_dram_size == 0 {
            return 1.0;
        }
        let uncompressed = (self.snapshots.len() as f64) * (full_dram_size as f64);
        let used = self.memory_usage_bytes().max(1) as f64;
        uncompressed / used
    }

    /// 计算相对全量快照节省的空间比例 `1.0 - (used / uncompressed)`，范围 `[0.0, 1.0]`。
    /// Returns space savings ratio in `[0.0, 1.0]` compared against full-DRAM checkpoints.
    pub fn space_saving_ratio(&self, full_dram_size: usize) -> f64 {
        if self.snapshots.is_empty() || full_dram_size == 0 {
            return 0.0;
        }
        let uncompressed = (self.snapshots.len() as f64) * (full_dram_size as f64);
        let used = self.memory_usage_bytes() as f64;
        (1.0 - used / uncompressed).clamp(0.0, 1.0)
    }
}

impl Default for TimeTravelLog {
    fn default() -> Self {
        Self::new(64, 10_000)
    }
}
