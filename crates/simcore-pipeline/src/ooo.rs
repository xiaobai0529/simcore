//! 4-Wide Out-of-Order (`OoO`) Superscalar Core Simulator (`ooo.rs`).
//! 四发射乱序执行（Out-of-Order）超标量微架构时序模拟器（对标 SonicBOOM / 香山 XiangShan 核心设计）：
//! 完整建模寄存器别名映射表（RAT）与物理寄存器堆（PRF）重命名（消除 WAR/WAW 假数据相关）、
//! 重排序缓冲（ROB）按序提交、动态唤醒乱序发射队列（IQ）、支持 1 周期 Store-to-Load Forwarding（STLF）的
//! 访存队列（LSQ），以及与五级顺序核 / 双发射超标量核的同源指令流横向对比引擎（`compare_microarchitectures`）。

use std::collections::{BTreeMap, VecDeque};
use std::fmt::Write as _;

use crate::branch::{BranchPredictor, BranchStats, PredictorKind};
use crate::pipeline::{
    OpClass, PipelineConfig, PipelineSim, PipelineStats, TraceInstr, PIPELINE_HISTORY_CAPACITY,
};

/// Hardware configuration for [`OooCoreSim`] (4-wide Out-of-Order superscalar core).
/// 四发射乱序超标量处理器核心（`OooCoreSim`）微架构参数配置。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OooConfig {
    /// Front-end fetch/decode/rename/dispatch width and back-end ROB commit width (default `4`).
    /// 前端取指/译码/重命名/派发宽度与后端 ROB 按序提交宽度（默认 4 路）。
    pub width: u8,
    /// Reorder Buffer (`ROB`) entry capacity (default `64`).
    /// 重排序缓冲区（ROB）容量（默认 64 项）。
    pub rob_size: usize,
    /// Physical Register File (`PRF`) total register count (default `96`, minimum clamped to `36`).
    /// 物理寄存器堆（PRF）寄存器总数（默认 96 个）。
    pub phys_regs: usize,
    /// Unified Out-of-Order Issue Queue (`IQ`) capacity (default `32`).
    /// 统一乱序发射队列（IQ / 保留站）容量（默认 32 项）。
    pub iq_size: usize,
    /// Load-Store Queue (`LSQ`) capacity (default `16`).
    /// 访存队列（Load-Store Queue）容量（默认 16 项）。
    pub lsq_size: usize,
    /// Number of parallel single-cycle integer ALU execution units (default `3`).
    /// 并行单周期整数 ALU 执行单元数量（默认 3 个）。
    pub alu_units: u8,
    /// Number of parallel Load/Store AGEN + L1D memory ports per cycle (default `2`).
    /// 每周期并行访存执行端口数（默认 2 个）。
    pub mem_ports: u8,
    /// Number of integer Multiply/Divide (`MDU`) execution units (default `1`).
    /// 乘除法执行单元（MDU）数量（默认 1 个）。
    pub mdu_units: u8,
    /// Hardware branch predictor algorithm (default [`PredictorKind::Tournament`]).
    /// 硬件分支预测算法（默认锦标赛混合预测器 `Tournament`）。
    pub predictor: PredictorKind,
    /// Execution latency in cycles for `OpClass::Mul` (default `3`).
    /// 整数乘法执行延迟周期数（默认 3 周期）。
    pub mul_latency: u8,
    /// Execution latency in cycles for `OpClass::Div` (default `12`).
    /// 整数除法执行延迟周期数（默认 12 周期）。
    pub div_latency: u8,
    /// Front-end flush & recovery penalty cycles on a branch misprediction or `FenceFlush` (default `2`).
    /// 分支预测失误或栅栏指令触发的恢复惩罚周期数（默认 2 周期）。
    pub branch_mispred_penalty: u8,
}

impl Default for OooConfig {
    fn default() -> Self {
        Self {
            width: 4,
            rob_size: 64,
            phys_regs: 96,
            iq_size: 32,
            lsq_size: 16,
            alu_units: 3,
            mem_ports: 2,
            mdu_units: 1,
            predictor: PredictorKind::Tournament,
            mul_latency: 3,
            div_latency: 12,
            branch_mispred_penalty: 2,
        }
    }
}

/// Cumulative timing, renaming, LSQ forwarding, and resource-pressure counters for [`OooCoreSim`].
/// 四发射乱序执行核心的累计性能、寄存器重命名、LSQ 转发与硬件队列阻塞统计指标。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct OooStats {
    /// Total elapsed processor clock cycles up to the ROB commit of the latest instruction.
    /// 累计消耗的总时钟周期数。
    pub total_cycles: u64,
    /// Total instructions retired in-order from the Reorder Buffer (`ROB`).
    /// 从 ROB 按序退休的总指令数。
    pub retired_instrs: u64,
    /// Instructions dynamically issued to `EX` earlier than at least one older unissued instruction.
    /// 实现跨旧指令提前乱序发射执行的指令条数。
    pub ooo_issued_instrs: u64,
    /// False `WAR` (anti-dependence) and `WAW` (output-dependence) hazards eliminated via RAT/PRF renaming.
    /// 通过 RAT + 物理寄存器重命名消除的 WAR（读后写）与 WAW（写后写）伪冒险次数。
    pub war_waw_eliminated: u64,
    /// 1-cycle Store-to-Load Forwarding (`STLF`) hits resolved inside the LSQ.
    /// 访存队列（LSQ）内部命中 1 周期 Store-to-Load Forwarding 转发的次数。
    pub stlf_hits: u64,
    /// Dispatch stall cycles caused by a full Reorder Buffer (`ROB`).
    /// 因 ROB 满导致的派发停顿周期数。
    pub rob_full_stalls: u64,
    /// Dispatch stall cycles caused by Physical Register File (`PRF`) free-list exhaustion.
    /// 因物理寄存器空闲列表耗尽导致的重命名停顿周期数。
    pub prf_free_stalls: u64,
    /// Dispatch stall cycles caused by a full dynamic Issue Queue (`IQ`).
    /// 因乱序发射队列（IQ）满导致的派发停顿周期数。
    pub iq_full_stalls: u64,
    /// Dispatch stall cycles caused by a full Load-Store Queue (`LSQ`).
    /// 因访存队列（LSQ）满导致的派发停顿周期数。
    pub lsq_full_stalls: u64,
    /// Issue delay cycles caused by `ALU` / `MEM` / `MDU` functional unit port contention.
    /// 因执行单元端口争用导致的操作数就绪后等待周期数。
    pub fu_port_stalls: u64,
    /// Extra memory hierarchy stall cycles (`extra_mem_stall`) not bypassed by STLF.
    /// 未被 STLF 旁路消除的额外访存层次等待周期数。
    pub mem_stall_cycles: u64,
    /// Front-end flush penalty cycles caused by branch/jump mispredictions and `FenceFlush`.
    /// 分支预测失误与栅栏冲刷造成的控制冒险周期数。
    pub control_flush_cycles: u64,
}

impl OooStats {
    /// Instructions Per Cycle (`retired_instrs / total_cycles`, `0.0` when `total_cycles == 0`).
    /// 计算每周期退休指令数 IPC。
    pub fn ipc(&self) -> f64 {
        if self.total_cycles == 0 {
            0.0
        } else {
            self.retired_instrs as f64 / self.total_cycles as f64
        }
    }

    /// Cycles Per Instruction (`total_cycles / retired_instrs`, `0.0` when `retired_instrs == 0`).
    /// 计算每条指令平均周期数 CPI。
    pub fn cpi(&self) -> f64 {
        if self.retired_instrs == 0 {
            0.0
        } else {
            self.total_cycles as f64 / self.retired_instrs as f64
        }
    }
}

/// Lifecycle stage cycle record for a single instruction retired from [`OooCoreSim`].
/// 单条指令在乱序超标量流水线各阶段（取指/重命名派发/乱序发射/写回唤醒/ROB按序提交）的周期记录。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OooStageRecord {
    /// Instruction PC.
    /// 指令地址 PC。
    pub pc: u64,
    /// Microarchitectural operation class.
    /// 指令操作分类。
    pub class: OpClass,
    /// Allocated destination physical register (`None` if instruction did not write a non-zero GPR).
    /// 重命名分配的目标物理寄存器编号。
    pub phys_rd: Option<u16>,
    /// Cycle instruction was fetched (`IF`).
    /// 取指周期（IF）。
    pub fetch_cycle: u64,
    /// Cycle instruction was renamed and dispatched into `ROB` + `IQ` (+ `LSQ`).
    /// 重命名并派发进入 ROB/IQ 的周期（RN/DP）。
    pub dispatch_cycle: u64,
    /// Cycle instruction dynamically woke up and issued to an execution unit (`IS/EX`).
    /// 动态唤醒并乱序发射执行的周期（IS/EX）。
    pub issue_cycle: u64,
    /// Cycle result broadcast completed (`WB`).
    /// 执行完成并广播唤醒物理寄存器的周期（WB）。
    pub writeback_cycle: u64,
    /// Cycle instruction retired in-order from the Reorder Buffer (`CM`).
    /// 从 ROB 按序提交退休的周期（CM）。
    pub commit_cycle: u64,
    /// `true` if satisfied via 1-cycle LSQ Store-to-Load Forwarding.
    /// 是否命中 LSQ 内部 1 周期 Store-to-Load Forwarding。
    pub stlf_hit: bool,
}

#[derive(Debug, Clone, Copy, Default)]
struct PhysRegEntry {
    ready_cycle: u64,
    free_after_cycle: u64,
}

#[derive(Debug, Clone, Copy)]
struct LsqEntry {
    is_store: bool,
    is_atomic: bool,
    mem_addr: Option<u64>,
    data_ready_cycle: u64,
    commit_cycle: u64,
}

#[derive(Debug, Clone, Copy, Default)]
struct CyclePortUsage {
    alu_used: u8,
    mem_used: u8,
    mdu_used: u8,
}

/// Cycle-accurate 4-Wide Out-of-Order (`OoO`) Superscalar Core Simulator.
/// 周期级四发射乱序执行（OoO）超标量处理器核心模拟器。
#[derive(Debug, Clone)]
pub struct OooCoreSim {
    config: OooConfig,
    predictor: BranchPredictor,
    stats: OooStats,

    /// Register Alias Table mapping architectural `x0..x31` -> physical register index.
    rat: [usize; 32],
    /// Physical Register File state table (`0..phys_regs`).
    prf: Vec<PhysRegEntry>,
    /// FIFO queue of unmapped physical registers sorted monotonically by `free_after_cycle`.
    free_list: VecDeque<usize>,

    /// Architectural hazard tracking for quantifying WAR/WAW eliminations via register renaming.
    arch_last_write_wb: [u64; 32],
    arch_last_read_issue: [u64; 32],

    /// Sliding window of active ROB commit cycles (`<= rob_size`).
    rob_commits: VecDeque<u64>,
    /// Active Issue Queue entries represented by their `issue_cycle` release timestamps.
    iq_releases: Vec<u64>,
    /// Sliding window of in-flight Load-Store Queue (`LSQ`) entries (`<= lsq_size`).
    lsq_entries: VecDeque<LsqEntry>,
    /// Sparse per-cycle functional unit port occupancy table.
    port_usage: BTreeMap<u64, CyclePortUsage>,

    // Front-end / commit cursors
    fe_fetch_cycle: u64,
    fe_fetch_in_cycle: u8,
    fe_disp_cycle: u64,
    fe_disp_in_cycle: u8,
    next_fetch_floor: u64,
    max_older_issue_cycle: u64,
    max_older_commit_cycle: u64,
    last_commit_cycle: u64,
    last_commit_in_cycle: u8,

    /// Bounded 64-entry retirement history for timeline inspection.
    history: VecDeque<OooStageRecord>,
}

impl OooCoreSim {
    /// Creates a new [`OooCoreSim`] from the given [`OooConfig`].
    /// 根据微架构参数配置构建四发射乱序超标量核心模拟器。
    pub fn new(mut config: OooConfig) -> Self {
        config.width = config.width.clamp(1, 8);
        config.rob_size = config.rob_size.max(4);
        // At least 32 architectural mappings + 4 rename registers so renaming never deadlocks.
        config.phys_regs = config.phys_regs.max(36);
        config.iq_size = config.iq_size.max(2);
        config.lsq_size = config.lsq_size.max(2);
        config.alu_units = config.alu_units.max(1);
        config.mem_ports = config.mem_ports.max(1);
        config.mdu_units = config.mdu_units.max(1);
        config.mul_latency = config.mul_latency.max(1);
        config.div_latency = config.div_latency.max(1);

        let mut rat = [0usize; 32];
        for (i, slot) in rat.iter_mut().enumerate() {
            *slot = i;
        }
        let prf = vec![PhysRegEntry::default(); config.phys_regs];
        let mut free_list = VecDeque::with_capacity(config.phys_regs - 32);
        for p in 32..config.phys_regs {
            free_list.push_back(p);
        }

        let rob_cap = config.rob_size;
        let iq_cap = config.iq_size;
        let lsq_cap = config.lsq_size;
        let predictor = BranchPredictor::new(config.predictor);

        Self {
            config,
            predictor,
            stats: OooStats::default(),
            rat,
            prf,
            free_list,
            arch_last_write_wb: [0; 32],
            arch_last_read_issue: [0; 32],
            rob_commits: VecDeque::with_capacity(rob_cap),
            iq_releases: Vec::with_capacity(iq_cap),
            lsq_entries: VecDeque::with_capacity(lsq_cap),
            port_usage: BTreeMap::new(),
            fe_fetch_cycle: 1,
            fe_fetch_in_cycle: 0,
            fe_disp_cycle: 2,
            fe_disp_in_cycle: 0,
            next_fetch_floor: 0,
            max_older_issue_cycle: 0,
            max_older_commit_cycle: 0,
            last_commit_cycle: 0,
            last_commit_in_cycle: 0,
            history: VecDeque::with_capacity(PIPELINE_HISTORY_CAPACITY),
        }
    }

    /// Creates a standard 4-wide [`OooCoreSim`] using [`OooConfig::default`].
    /// 使用默认四发射配置（ROB=64, PRF=96, IQ=32, LSQ=16）构建乱序核心模拟器。
    pub fn default_4wide() -> Self {
        Self::new(OooConfig::default())
    }

    /// Returns the active [`OooConfig`].
    /// 返回当前乱序核心配置。
    pub fn config(&self) -> OooConfig {
        self.config
    }

    /// Returns cumulative Out-of-Order performance and stall statistics.
    /// 获取累计乱序执行统计指标。
    pub fn stats(&self) -> &OooStats {
        &self.stats
    }

    /// Returns cumulative hardware branch predictor statistics.
    /// 获取内部硬件分支预测器统计指标。
    pub fn branch_stats(&self) -> &BranchStats {
        self.predictor.stats()
    }

    /// Returns the current physical register index mapped to architectural GPR `reg` (`0..32`).
    /// 查询架构寄存器 `x[reg]` 当前在 RAT 中映射的物理寄存器编号。
    pub fn rat_mapping(&self, reg: u8) -> usize {
        self.rat[(reg as usize) & 31]
    }

    /// Returns the bounded history (`<= 64` entries) of retired OoO instruction stage records.
    /// 获取最近退休指令（最多 64 条）的乱序流水线阶段周期记录。
    pub fn history(&self) -> &VecDeque<OooStageRecord> {
        &self.history
    }

    /// Resets all OoO hardware structures (`RAT`, `PRF`, `FreeList`, `ROB`, `IQ`, `LSQ`, predictor, stats).
    /// 重置所有乱序微架构部件（RAT、PRF、ROB、IQ、LSQ、分支预测器与统计计数器）。
    pub fn reset(&mut self) {
        *self = Self::new(self.config);
    }

    #[inline]
    fn norm_reg(reg: Option<u8>) -> Option<usize> {
        match reg {
            Some(r) if r > 0 && r < 32 => Some(r as usize),
            _ => None,
        }
    }

    /// Retires one dynamic [`TraceInstr`] without explicit effective memory address metadata.
    /// 推进单条动态指令追踪（未提供访存物理地址时调用）。
    pub fn retire_trace(&mut self, instr: TraceInstr) {
        self.retire_trace_mem(instr, None);
    }

    /// Retires one dynamic [`TraceInstr`] with an optional effective physical/virtual `mem_addr`
    /// enabling LSQ memory disambiguation and **1-cycle Store-to-Load Forwarding (`stlf_hits`)**!
    ///
    /// 推进单条携带可选访存地址 `mem_addr` 的指令通过四发射乱序流水线（支持 LSQ 内存消歧与 1 周期 STLF 转发）。
    pub fn retire_trace_mem(&mut self, instr: TraceInstr, mem_addr: Option<u64>) {
        let width = self.config.width;

        // ==================== 1. Front-End Fetch (`IF`) ====================
        if self.next_fetch_floor > self.fe_fetch_cycle {
            self.fe_fetch_cycle = self.next_fetch_floor;
            self.fe_fetch_in_cycle = 0;
        }
        self.next_fetch_floor = 0;

        if self.fe_fetch_in_cycle >= width {
            self.fe_fetch_cycle += 1;
            self.fe_fetch_in_cycle = 0;
        }
        let fetch_cycle = self.fe_fetch_cycle;
        self.fe_fetch_in_cycle += 1;

        // ==================== 2. Rename & Dispatch (`RN/DP`) ====================
        if self.fe_disp_cycle < fetch_cycle + 1 {
            self.fe_disp_cycle = fetch_cycle + 1;
            self.fe_disp_in_cycle = 0;
        }
        if self.fe_disp_in_cycle >= width {
            self.fe_disp_cycle += 1;
            self.fe_disp_in_cycle = 0;
        }
        let mut disp_cycle = self.fe_disp_cycle;

        // 2a. ROB capacity backpressure (`rob_size`)
        if self.rob_commits.len() >= self.config.rob_size {
            if let Some(oldest_commit) = self.rob_commits.pop_front() {
                let rob_free_at = oldest_commit + 1;
                if rob_free_at > disp_cycle {
                    self.stats.rob_full_stalls += rob_free_at - disp_cycle;
                    disp_cycle = rob_free_at;
                }
            }
        }

        // 2b. Physical Register File (`PRF`) free-list check (peek before allocating)
        let dst_arch = Self::norm_reg(instr.rd);
        let allocated_prf = if dst_arch.is_some() {
            let p_new = self
                .free_list
                .pop_front()
                .expect("PRF free_list invariant: >= 4 rename registers always exist");
            let prf_free_at = self.prf[p_new].free_after_cycle;
            if prf_free_at > disp_cycle {
                self.stats.prf_free_stalls += prf_free_at - disp_cycle;
                disp_cycle = prf_free_at;
            }
            Some(p_new)
        } else {
            None
        };

        // 2c. Issue Queue (`IQ`) capacity backpressure (`iq_size`)
        self.iq_releases.retain(|&rel| rel > disp_cycle);
        if self.iq_releases.len() >= self.config.iq_size {
            self.iq_releases.sort_unstable();
            let earliest_iq_free = self.iq_releases[0];
            if earliest_iq_free > disp_cycle {
                self.stats.iq_full_stalls += earliest_iq_free - disp_cycle;
                disp_cycle = earliest_iq_free;
            }
            self.iq_releases.retain(|&rel| rel > disp_cycle);
        }

        // 2d. Load-Store Queue (`LSQ`) capacity backpressure (`lsq_size`)
        // Retire committed LSQ entries older than current dispatch cycle first.
        while let Some(front) = self.lsq_entries.front() {
            if front.commit_cycle < disp_cycle {
                self.lsq_entries.pop_front();
            } else {
                break;
            }
        }
        let uses_lsq = matches!(instr.class, OpClass::Load | OpClass::Store | OpClass::Atomic);
        if uses_lsq && self.lsq_entries.len() >= self.config.lsq_size {
            if let Some(oldest_lsq) = self.lsq_entries.pop_front() {
                let lsq_free_at = oldest_lsq.commit_cycle + 1;
                if lsq_free_at > disp_cycle {
                    self.stats.lsq_full_stalls += lsq_free_at - disp_cycle;
                    disp_cycle = lsq_free_at;
                }
            }
            while let Some(front) = self.lsq_entries.front() {
                if front.commit_cycle < disp_cycle {
                    self.lsq_entries.pop_front();
                } else {
                    break;
                }
            }
        }

        // Synchronize front-end dispatch latch if backpressure pushed `disp_cycle` forward
        if disp_cycle > self.fe_disp_cycle {
            self.fe_disp_cycle = disp_cycle;
            self.fe_disp_in_cycle = 1;
        } else {
            self.fe_disp_in_cycle += 1;
        }

        // Read source operand physical tags from RAT BEFORE updating destination RAT entry!
        let src1_arch = Self::norm_reg(instr.rs1);
        let src2_arch = Self::norm_reg(instr.rs2);
        let ps1_ready = src1_arch
            .map(|r| self.prf[self.rat[r]].ready_cycle)
            .unwrap_or(0);
        let ps2_ready = src2_arch
            .map(|r| self.prf[self.rat[r]].ready_cycle)
            .unwrap_or(0);

        // Update RAT mapping for `rd` (keeping `p_old` to return to FreeList at ROB commit!)
        let prev_phys_to_free = if let (Some(rd_a), Some(p_new)) = (dst_arch, allocated_prf) {
            let p_old = self.rat[rd_a];
            self.rat[rd_a] = p_new;
            Some((rd_a, p_old, p_new))
        } else {
            None
        };

        // ==================== 3. Dynamic Issue (`IQ -> EX`) & LSQ STLF ====================
        let mut earliest_issue = (disp_cycle + 1).max(ps1_ready).max(ps2_ready);
        if instr.class.is_serializing() {
            // CSR & FenceFlush wait until all older ROB instructions commit.
            earliest_issue = earliest_issue.max(self.max_older_commit_cycle);
        }

        // Check Load-Store Queue (`LSQ`) for younger Load matching older in-flight Store!
        let mut stlf_hit = false;
        let mut stlf_store_ready = 0u64;
        if instr.class == OpClass::Load {
            if let Some(load_addr) = mem_addr {
                // Search newest-to-oldest in-flight LSQ entry (youngest older writer wins;
                // stop without STLF if an intervening Atomic or unresolved Store may clobber `load_addr`!).
                for entry in self.lsq_entries.iter().rev() {
                    if entry.is_atomic {
                        if entry.mem_addr == Some(load_addr) || entry.mem_addr.is_none() {
                            earliest_issue = earliest_issue.max(entry.data_ready_cycle);
                            break;
                        }
                    } else if entry.is_store {
                        match entry.mem_addr {
                            Some(st_addr) if st_addr == load_addr => {
                                stlf_hit = true;
                                stlf_store_ready = entry.data_ready_cycle;
                                self.stats.stlf_hits += 1;
                                break;
                            }
                            None => {
                                earliest_issue = earliest_issue.max(entry.data_ready_cycle);
                                break;
                            }
                            Some(_) => {}
                        }
                    }
                }
            }
        }
        if stlf_hit {
            earliest_issue = earliest_issue.max(stlf_store_ready);
        }

        // Prune ancient port usage entries to keep BTreeMap strictly O(1) bounded
        let prune_before = disp_cycle.saturating_sub(32);
        self.port_usage = self.port_usage.split_off(&prune_before);

        // Find first cycle >= `earliest_issue` with available functional unit port(s)
        let mut issue_cycle = earliest_issue;
        loop {
            let usage = self.port_usage.get(&issue_cycle).copied().unwrap_or_default();
            let port_ok = if uses_lsq {
                usage.mem_used < self.config.mem_ports
            } else if matches!(instr.class, OpClass::Mul) {
                usage.mdu_used < self.config.mdu_units
            } else if matches!(instr.class, OpClass::Div) {
                // Non-pipelined divider occupies 1 MDU unit across all `div_latency` cycles
                let div_len = self.config.div_latency as u64;
                (0..div_len).all(|offset| {
                    self.port_usage
                        .get(&(issue_cycle + offset))
                        .map(|u| u.mdu_used < self.config.mdu_units)
                        .unwrap_or(true)
                })
            } else {
                usage.alu_used < self.config.alu_units
            };

            if port_ok {
                break;
            }
            issue_cycle += 1;
        }

        if issue_cycle > earliest_issue {
            self.stats.fu_port_stalls += issue_cycle - earliest_issue;
        }
        if issue_cycle < self.max_older_issue_cycle {
            self.stats.ooo_issued_instrs += 1;
        }
        self.max_older_issue_cycle = self.max_older_issue_cycle.max(issue_cycle);
        self.iq_releases.push(issue_cycle);

        // Reserve functional unit port(s)
        if uses_lsq {
            self.port_usage.entry(issue_cycle).or_default().mem_used += 1;
        } else if matches!(instr.class, OpClass::Mul) {
            self.port_usage.entry(issue_cycle).or_default().mdu_used += 1;
        } else if matches!(instr.class, OpClass::Div) {
            for offset in 0..(self.config.div_latency as u64) {
                self.port_usage
                    .entry(issue_cycle + offset)
                    .or_default()
                    .mdu_used += 1;
            }
        } else {
            self.port_usage.entry(issue_cycle).or_default().alu_used += 1;
        }

        // ==================== 4. Execute & Writeback Wakeup (`WB`) ====================
        let extra_mem = instr.extra_mem_stall as u64;
        let writeback_cycle = match instr.class {
            OpClass::Mul => issue_cycle + (self.config.mul_latency as u64),
            OpClass::Div => issue_cycle + (self.config.div_latency as u64),
            OpClass::Load => {
                if stlf_hit {
                    // 1-cycle Store-to-Load Forwarding bypasses L1D/miss latency!
                    issue_cycle + 1
                } else {
                    self.stats.mem_stall_cycles += extra_mem;
                    issue_cycle + 2 + extra_mem
                }
            }
            OpClass::Atomic => {
                self.stats.mem_stall_cycles += extra_mem;
                issue_cycle + 2 + extra_mem
            }
            OpClass::Store => {
                self.stats.mem_stall_cycles += extra_mem;
                issue_cycle + 1 + extra_mem
            }
            _ => issue_cycle + 1,
        };

        // Record WAR / WAW hazard elimination & update PRF wakeup readiness
        if let Some((rd_a, _p_old, p_new)) = prev_phys_to_free {
            let waw_eliminated = self.arch_last_write_wb[rd_a] > disp_cycle;
            let war_eliminated = self.arch_last_read_issue[rd_a] >= issue_cycle;
            if waw_eliminated || war_eliminated {
                self.stats.war_waw_eliminated += 1;
            }
            self.arch_last_write_wb[rd_a] = self.arch_last_write_wb[rd_a].max(writeback_cycle);
            self.prf[p_new].ready_cycle = writeback_cycle;
        }
        for src_a in [src1_arch, src2_arch].into_iter().flatten() {
            self.arch_last_read_issue[src_a] = self.arch_last_read_issue[src_a].max(issue_cycle);
        }

        // ==================== 5. Branch Resolution & Flush Recovery ====================
        let step_bytes = if instr.len == 0 { 4 } else { instr.len as u64 };
        let fallthrough = instr.pc.wrapping_add(step_bytes);

        match instr.class {
            OpClass::CondBranch { taken, target } => {
                let (pred_taken, pred_target) = self.predictor.predict(
                    instr.pc,
                    true,
                    false,
                    false,
                    fallthrough,
                    Some(target),
                );
                self.predictor
                    .update(instr.pc, true, taken, target, false, false, 0);
                let mispredicted = (pred_taken != taken) || (taken && pred_target != target);
                if mispredicted && self.config.branch_mispred_penalty > 0 {
                    let penalty = self.config.branch_mispred_penalty as u64;
                    self.stats.control_flush_cycles += penalty;
                    self.next_fetch_floor = writeback_cycle + penalty - 1;
                }
            }
            OpClass::Jump {
                is_call,
                is_ret,
                target,
            } => {
                let static_target = if is_ret { None } else { Some(target) };
                let link_addr = if is_call { fallthrough } else { 0 };
                let (pred_taken, pred_target) = self.predictor.predict(
                    instr.pc,
                    false,
                    is_call,
                    is_ret,
                    fallthrough,
                    static_target,
                );
                self.predictor.update(
                    instr.pc,
                    false,
                    true,
                    target,
                    is_call,
                    is_ret,
                    link_addr,
                );
                let mispredicted = !pred_taken || pred_target != target;
                if mispredicted && self.config.branch_mispred_penalty > 0 {
                    let penalty = self.config.branch_mispred_penalty as u64;
                    self.stats.control_flush_cycles += penalty;
                    self.next_fetch_floor = writeback_cycle + penalty - 1;
                }
            }
            OpClass::FenceFlush if self.config.branch_mispred_penalty > 0 => {
                let penalty = self.config.branch_mispred_penalty as u64;
                self.stats.control_flush_cycles += penalty;
                self.next_fetch_floor = writeback_cycle + penalty - 1;
            }
            _ => {}
        }

        // ==================== 6. In-Order ROB Commit (`CM`) ====================
        let earliest_commit = if matches!(instr.class, OpClass::Load | OpClass::Atomic) && !stlf_hit
        {
            writeback_cycle
        } else {
            writeback_cycle + 1
        };
        let mut commit_cycle = earliest_commit.max(self.last_commit_cycle);
        if self.last_commit_cycle == commit_cycle && self.last_commit_in_cycle >= width {
            commit_cycle += 1;
        }
        if self.last_commit_cycle == commit_cycle {
            self.last_commit_in_cycle += 1;
        } else {
            self.last_commit_cycle = commit_cycle;
            self.last_commit_in_cycle = 1;
        }
        self.max_older_commit_cycle = self.max_older_commit_cycle.max(commit_cycle);
        self.rob_commits.push_back(commit_cycle);

        // Return overwritten physical register `p_old` to FreeList upon ROB commit
        if let Some((_rd_a, p_old, _p_new)) = prev_phys_to_free {
            self.prf[p_old].free_after_cycle = commit_cycle;
            self.free_list.push_back(p_old);
        }

        // Insert into LSQ window if memory operation
        if uses_lsq {
            self.lsq_entries.push_back(LsqEntry {
                is_store: matches!(instr.class, OpClass::Store),
                is_atomic: matches!(instr.class, OpClass::Atomic),
                mem_addr,
                data_ready_cycle: if matches!(instr.class, OpClass::Atomic) {
                    writeback_cycle
                } else {
                    issue_cycle + 1
                },
                commit_cycle,
            });
        }

        self.stats.retired_instrs += 1;
        self.stats.total_cycles = self.stats.total_cycles.max(commit_cycle);

        if self.history.len() >= PIPELINE_HISTORY_CAPACITY {
            self.history.pop_front();
        }
        self.history.push_back(OooStageRecord {
            pc: instr.pc,
            class: instr.class,
            phys_rd: allocated_prf.map(|p| p as u16),
            fetch_cycle,
            dispatch_cycle: disp_cycle,
            issue_cycle,
            writeback_cycle,
            commit_cycle,
            stlf_hit,
        });
    }

    /// Retires a slice of [`TraceInstr`] instructions sequentially.
    /// 批量推进一组动态指令追踪。
    pub fn retire_batch(&mut self, trace: &[TraceInstr]) {
        for &instr in trace {
            self.retire_trace(instr);
        }
    }

    /// Retires a slice of `(TraceInstr, Option<u64>)` pairs with explicit memory addresses for STLF.
    /// 批量推进一组携带访存地址的动态指令追踪（启用 LSQ STLF 转发分析）。
    pub fn retire_batch_mem(&mut self, trace: &[(TraceInstr, Option<u64>)]) {
        for &(instr, addr) in trace {
            self.retire_trace_mem(instr, addr);
        }
    }

    /// Renders an ASCII Out-of-Order lifecycle timeline (`IF`, `DP`, `EX`, `WB`, `CM`) for up to `max_rows`.
    /// 渲染最近 `max_rows` 条退休指令的乱序执行阶段时序图（标注物理寄存器号与 STLF 命中）。
    pub fn render_ascii_ooo_timeline(&self, max_rows: usize) -> String {
        let mut out = String::new();
        let _ = writeln!(
            out,
            "SimCore 4-Wide OoO Timeline (width={}, ROB={}, PRF={}, cycles={}, IPC={:.2}, OoO={}, WAR/WAW={}, STLF={})",
            self.config.width,
            self.config.rob_size,
            self.config.phys_regs,
            self.stats.total_cycles,
            self.stats.ipc(),
            self.stats.ooo_issued_instrs,
            self.stats.war_waw_eliminated,
            self.stats.stlf_hits,
        );
        if max_rows == 0 || self.history.is_empty() {
            let _ = writeln!(out, "(no retired instructions in OoO history)");
            return out;
        }

        let take_n = max_rows.min(self.history.len());
        let start = self.history.len() - take_n;
        let _ = writeln!(
            out,
            "{:<12} {:<6} {:<6} {:>6} {:>6} {:>6} {:>6} {:>6}  Notes",
            "PC", "Class", "PhysRd", "IF", "DP", "IS/EX", "WB", "CM"
        );
        let _ = writeln!(out, "{:-<74}", "");
        for rec in self.history.iter().skip(start) {
            let prd = rec
                .phys_rd
                .map(|p| format!("p{p}"))
                .unwrap_or_else(|| "-".to_string());
            let note = if rec.stlf_hit { "STLF-1c" } else { "" };
            let _ = writeln!(
                out,
                "0x{:08x}   {:<6} {:<6} {:>6} {:>6} {:>6} {:>6} {:>6}  {}",
                rec.pc,
                rec.class.short_name(),
                prd,
                rec.fetch_cycle,
                rec.dispatch_cycle,
                rec.issue_cycle,
                rec.writeback_cycle,
                rec.commit_cycle,
                note
            );
        }
        out
    }
}

/// Summary metrics for one microarchitecture tier in [`MicroarchShootout`].
/// 微架构横向对比报告中单个处理器核心的性能摘要。
#[derive(Debug, Clone, PartialEq)]
pub struct MicroarchEntry {
    /// Microarchitecture label (`"5-Stage In-Order"`, `"2-Wide Superscalar"`, `"4-Wide OoO"`).
    /// 微架构名称标签。
    pub name: &'static str,
    /// Issue / commit width (`1`, `2`, or `4`).
    /// 发射/提交宽度。
    pub issue_width: u8,
    /// Total elapsed cycles to retire the trace.
    /// 退休全部指令消耗的总周期数。
    pub total_cycles: u64,
    /// Total retired instructions.
    /// 退休指令总数。
    pub retired_instrs: u64,
    /// Achieved Instructions Per Cycle (`IPC`).
    /// 实测每周期指令吞吐率（IPC）。
    pub ipc: f64,
    /// Achieved Cycles Per Instruction (`CPI`).
    /// 实测每指令周期数（CPI）。
    pub cpi: f64,
    /// Cycle speedup factor relative to `5-Stage In-Order` (`scalar_cycles / total_cycles`, `1.0` if empty).
    /// 相对于五级单发射顺序核的加速比（`5stage_cycles / total_cycles`）。
    pub speedup_vs_5stage: f64,
}

/// Side-by-side comparison across `5-Stage In-Order`, `2-Wide Superscalar`, and `4-Wide OoO`.
/// 五级单发射顺序核、双发射超标量顺序核与四发射乱序超标量核（OoO）同源追踪横向评测报告。
#[derive(Debug, Clone, PartialEq)]
pub struct MicroarchShootout {
    /// Classic 5-stage scalar in-order result (`issue_width = 1`).
    /// 五级单发射顺序核评测结果。
    pub in_order_5stage: MicroarchEntry,
    /// 2-wide in-order superscalar result (`issue_width = 2`).
    /// 双发射超标量顺序核评测结果。
    pub superscalar_2wide: MicroarchEntry,
    /// 4-wide Out-of-Order superscalar result (`width = 4`).
    /// 四发射乱序超标量核评测结果。
    pub ooo_4wide: MicroarchEntry,
    /// Full `PipelineStats` of the 5-stage in-order run.
    /// 五级顺序核详细统计。
    pub stats_5stage: PipelineStats,
    /// Full `PipelineStats` of the 2-wide superscalar run.
    /// 双发射顺序核详细统计。
    pub stats_2wide: PipelineStats,
    /// Full `OooStats` of the 4-wide OoO run.
    /// 四发射乱序核详细统计。
    pub stats_ooo: OooStats,
}

impl MicroarchShootout {
    /// Returns all three microarchitecture tiers in ascending complexity order.
    /// 按微架构复杂度升序返回三款核心的评测条目数组。
    pub fn entries(&self) -> [&MicroarchEntry; 3] {
        [
            &self.in_order_5stage,
            &self.superscalar_2wide,
            &self.ooo_4wide,
        ]
    }

    /// Renders a GFM Markdown comparison table summarizing IPC, total cycles, and speedup vs 5-stage.
    /// 将三代微架构对比结果渲染为 GitHub Flavored Markdown 表格。
    pub fn render_markdown_table(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(
            out,
            "| Microarchitecture | Width | Total Cycles | IPC | CPI | Speedup vs 5-Stage |"
        );
        let _ = writeln!(
            out,
            "| :--- | :---: | ---: | ---: | ---: | ---: |"
        );
        for e in self.entries() {
            let _ = writeln!(
                out,
                "| {} | {}-wide | {} | {:.3} | {:.3} | {:.2}x |",
                e.name, e.issue_width, e.total_cycles, e.ipc, e.cpi, e.speedup_vs_5stage
            );
        }
        out
    }
}

/// Runs the exact same dynamic instruction `trace` through `5-Stage In-Order`, `2-Wide Superscalar`,
/// and `4-Wide OoO` (`OooCoreSim`) and returns a [`MicroarchShootout`] report.
///
/// 在同一条动态指令流上并行驱动五级单发射顺序核、双发射超标量顺序核与四发射乱序核，生成横向对比报告。
pub fn compare_microarchitectures(trace: &[TraceInstr]) -> MicroarchShootout {
    let mut scalar = PipelineSim::new(PipelineConfig::classic_5stage());
    let mut dual = PipelineSim::new(PipelineConfig::dual_issue());
    let mut ooo = OooCoreSim::default_4wide();

    scalar.retire_batch(trace);
    dual.retire_batch(trace);
    ooo.retire_batch(trace);

    build_shootout(*scalar.stats(), *dual.stats(), *ooo.stats())
}

/// Runs `(TraceInstr, Option<mem_addr>)` pairs across all three microarchitectures, allowing
/// `4-Wide OoO` to additionally exploit LSQ Store-to-Load Forwarding (`stlf_hits`).
///
/// 在携带访存地址的动态指令流上对比三款微架构（使四发射乱序核可进一步发挥 LSQ Store-to-Load Forwarding 优势）。
pub fn compare_microarchitectures_mem(trace: &[(TraceInstr, Option<u64>)]) -> MicroarchShootout {
    let mut scalar = PipelineSim::new(PipelineConfig::classic_5stage());
    let mut dual = PipelineSim::new(PipelineConfig::dual_issue());
    let mut ooo = OooCoreSim::default_4wide();

    for &(instr, addr) in trace {
        scalar.retire_trace(instr);
        dual.retire_trace(instr);
        ooo.retire_trace_mem(instr, addr);
    }

    build_shootout(*scalar.stats(), *dual.stats(), *ooo.stats())
}

fn build_shootout(
    s5: PipelineStats,
    s2: PipelineStats,
    so: OooStats,
) -> MicroarchShootout {
    let base_cycles = s5.total_cycles as f64;
    let speedup = |cycles: u64| -> f64 {
        if base_cycles == 0.0 || cycles == 0 {
            1.0
        } else {
            base_cycles / (cycles as f64)
        }
    };

    MicroarchShootout {
        in_order_5stage: MicroarchEntry {
            name: "5-Stage In-Order",
            issue_width: 1,
            total_cycles: s5.total_cycles,
            retired_instrs: s5.retired_instrs,
            ipc: s5.ipc(),
            cpi: s5.cpi(),
            speedup_vs_5stage: 1.0,
        },
        superscalar_2wide: MicroarchEntry {
            name: "2-Wide Superscalar",
            issue_width: 2,
            total_cycles: s2.total_cycles,
            retired_instrs: s2.retired_instrs,
            ipc: s2.ipc(),
            cpi: s2.cpi(),
            speedup_vs_5stage: speedup(s2.total_cycles),
        },
        ooo_4wide: MicroarchEntry {
            name: "4-Wide OoO",
            issue_width: 4,
            total_cycles: so.total_cycles,
            retired_instrs: so.retired_instrs,
            ipc: so.ipc(),
            cpi: so.cpi(),
            speedup_vs_5stage: speedup(so.total_cycles),
        },
        stats_5stage: s5,
        stats_2wide: s2,
        stats_ooo: so,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ooo_default_config_matches_spec() {
        let cfg = OooConfig::default();
        assert_eq!(cfg.width, 4);
        assert_eq!(cfg.rob_size, 64);
        assert_eq!(cfg.phys_regs, 96);
        assert_eq!(cfg.iq_size, 32);
        assert_eq!(cfg.lsq_size, 16);
        assert_eq!(cfg.alu_units, 3);
        assert_eq!(cfg.mem_ports, 2);
        assert_eq!(cfg.mdu_units, 1);
    }

    #[test]
    fn test_ooo_achieves_ipc_above_2_on_independent_stream() {
        let mut trace = Vec::new();
        for i in 0..160u64 {
            let pc = 0x8000_0000 + i * 4;
            let rd = ((i % 24) + 1) as u8;
            if i % 4 == 3 {
                // Mix 1 independent Load with 3 independent ALUs per 4-instruction group
                // to utilize all 4 ROB lanes (3 ALU pipes + 2 MEM ports)!
                trace.push(TraceInstr::load(pc, Some(rd), Some(28), 0));
            } else {
                trace.push(TraceInstr::alu(pc, Some(rd), None, None));
            }
        }

        let shootout = compare_microarchitectures(&trace);
        assert!(
            shootout.ooo_4wide.ipc > 3.0,
            "4-Wide OoO on 3-ALU + 1-Load mix should exceed 3.0 IPC, got {}",
            shootout.ooo_4wide.ipc
        );
        assert!(shootout.ooo_4wide.ipc > shootout.superscalar_2wide.ipc);
        assert!(shootout.superscalar_2wide.ipc > shootout.in_order_5stage.ipc);
        assert!(shootout.ooo_4wide.speedup_vs_5stage > 3.0);

        // Even on a 100% pure ALU stream (`alu_units = 3`), IPC must strictly exceed 2.0!
        let pure_alu: Vec<TraceInstr> = (0..120u64)
            .map(|i| TraceInstr::alu(0x8000_1000 + i * 4, Some(((i % 20) + 1) as u8), None, None))
            .collect();
        let mut ooo_alu = OooCoreSim::default_4wide();
        ooo_alu.retire_batch(&pure_alu);
        assert!(
            ooo_alu.stats().ipc() > 2.4,
            "Pure ALU stream with 3 ALU pipes should exceed 2.4 IPC, got {}",
            ooo_alu.stats().ipc()
        );
    }

    #[test]
    fn test_ooo_rat_physical_register_renaming_eliminates_war_and_waw() {
        let mut ooo = OooCoreSim::default_4wide();

        // I0: slow `div x1, x2, x3` (12 cycles)
        // I1: `add x4, x1, x5` (waits in IQ for x1 until div completes!)
        // I2: `add x5, x6, x7` (WAR anti-dependence on x5 with waiting I1!)
        // I3: `add x4, x8, x9` (WAW output-dependence on x4 with waiting I1!)
        ooo.retire_trace(TraceInstr::div(0x1000, Some(1), Some(2), Some(3)));
        let p_x4_before = ooo.rat_mapping(4);
        ooo.retire_trace(TraceInstr::alu(0x1004, Some(4), Some(1), Some(5)));
        let p_x4_i1 = ooo.rat_mapping(4);
        ooo.retire_trace(TraceInstr::alu(0x1008, Some(5), Some(6), Some(7)));
        ooo.retire_trace(TraceInstr::alu(0x100c, Some(4), Some(8), Some(9)));
        let p_x4_i3 = ooo.rat_mapping(4);

        // Distinct physical registers allocated for `x4` across I1 and I3!
        assert_ne!(p_x4_before, p_x4_i1);
        assert_ne!(p_x4_i1, p_x4_i3);

        // Both WAR (I2) and WAW (I3) were eliminated AND issued out-of-order ahead of I1!
        assert_eq!(ooo.stats().war_waw_eliminated, 2);
        assert_eq!(ooo.stats().ooo_issued_instrs, 2);

        let hist: Vec<OooStageRecord> = ooo.history().iter().copied().collect();
        assert!(
            hist[2].issue_cycle < hist[1].issue_cycle,
            "I2 (WAR) must issue out-of-order before I1!"
        );
        assert!(
            hist[3].issue_cycle < hist[1].issue_cycle,
            "I3 (WAW) must issue out-of-order before I1!"
        );
        // Yet ROB commit MUST remain strictly in program order!
        for pair in hist.windows(2) {
            assert!(pair[0].commit_cycle <= pair[1].commit_cycle);
        }
    }

    #[test]
    fn test_ooo_dynamic_execution_hides_long_div_and_cache_miss_stalls() {
        // Repeated pattern: 1 long-latency `div` (12c) followed by 10 independent `alu` ops.
        // In-order pipelines stall behind or bottleneck on narrow width, whereas 4-wide OoO
        // executes all 10 independent ALU ops out-of-order IN PARALLEL beneath the `div`!
        let mut trace = Vec::new();
        let mut pc = 0x8000_2000;
        for blk in 0..8u64 {
            let div_rd = ((blk % 4) + 1) as u8;
            trace.push(TraceInstr::div(pc, Some(div_rd), Some(20), Some(21)));
            pc += 4;
            // Dependent op right after div blocks an in-order pipeline!
            trace.push(TraceInstr::alu(pc, Some(22), Some(div_rd), Some(23)));
            pc += 4;
            // 10 completely independent ops that OoO runs while `div` + dependent op wait!
            for k in 0..10u8 {
                trace.push(TraceInstr::alu(pc, Some(5 + k), Some(24), Some(25)));
                pc += 4;
            }
        }

        let shootout = compare_microarchitectures(&trace);
        assert!(shootout.stats_ooo.ooo_issued_instrs >= 70);
        assert!(
            shootout.ooo_4wide.total_cycles < shootout.superscalar_2wide.total_cycles,
            "OoO ({}) must beat blocked 2-wide in-order ({})",
            shootout.ooo_4wide.total_cycles,
            shootout.superscalar_2wide.total_cycles
        );
        assert!(shootout.ooo_4wide.speedup_vs_5stage > 1.8);
    }

    #[test]
    fn test_lsq_one_cycle_store_to_load_forwarding_stlf() {
        let mut no_stlf = OooCoreSim::default_4wide();
        let mut with_stlf = OooCoreSim::default_4wide();

        let slot_addr = 0x8004_0000;
        for i in 0..20u64 {
            let base_pc = 0x8000_0000 + i * 16;
            let st = TraceInstr::store(base_pc, Some(10), Some(5), 0);
            // Pointer/frame reload depending on `x10`: without STLF (`None`), pays L1+stall latency;
            // with STLF (`Some(slot_addr)`), resolves in 1 cycle directly from the LSQ store buffer!
            let ld = TraceInstr::load(base_pc + 4, Some(11), Some(10), 6);
            let use_alu = TraceInstr::alu(base_pc + 8, Some(10), Some(11), Some(12));

            no_stlf.retire_trace_mem(st, None);
            no_stlf.retire_trace_mem(ld, None);
            no_stlf.retire_trace_mem(use_alu, None);

            with_stlf.retire_trace_mem(st, Some(slot_addr));
            with_stlf.retire_trace_mem(ld, Some(slot_addr));
            with_stlf.retire_trace_mem(use_alu, None);
        }

        assert_eq!(no_stlf.stats().stlf_hits, 0);
        assert_eq!(with_stlf.stats().stlf_hits, 20);
        assert_eq!(with_stlf.stats().mem_stall_cycles, 0);
        assert!(with_stlf.stats().total_cycles * 2 < no_stlf.stats().total_cycles);
    }

    #[test]
    fn test_lsq_youngest_older_store_wins_and_committed_stores_age_out() {
        let mut ooo = OooCoreSim::default_4wide();
        let addr = 0x8005_0000;

        // Store 1 & Store 2 to same address followed immediately by Load -> 1 STLF hit
        ooo.retire_trace_mem(TraceInstr::store(0x1000, Some(2), Some(5), 0), Some(addr));
        ooo.retire_trace_mem(TraceInstr::store(0x1004, Some(2), Some(6), 0), Some(addr));
        ooo.retire_trace_mem(TraceInstr::load(0x1008, Some(7), Some(2), 0), Some(addr));
        assert_eq!(ooo.stats().stlf_hits, 1);
        assert!(ooo.history().back().unwrap().stlf_hit);

        // Flush pipeline time forward with 40 ALU instructions so older stores commit & leave LSQ
        for i in 0..40u64 {
            ooo.retire_trace(TraceInstr::alu(0x1100 + i * 4, Some(8), None, None));
        }

        // Load long after stores retired hits L1D normally (not in-flight LSQ STLF)
        ooo.retire_trace_mem(TraceInstr::load(0x1300, Some(9), Some(2), 0), Some(addr));
        assert_eq!(ooo.stats().stlf_hits, 1);
    }

    #[test]
    fn test_lsq_stlf_blocked_by_intervening_atomic_or_unknown_store() {
        let addr_a = 0x8006_0000;
        let addr_b = 0x8006_0040;
        let addr_c = 0x8006_0080;

        // 1. Store(Some(A)) -> Atomic(Some(A)) -> Load(Some(A)): intervening AMO clobbers A, MUST NOT forward stale Store!
        let mut ooo1 = OooCoreSim::default_4wide();
        ooo1.retire_trace_mem(TraceInstr::store(0x1000, Some(2), Some(5), 0), Some(addr_a));
        ooo1.retire_trace_mem(
            TraceInstr {
                pc: 0x1004,
                len: 4,
                rd: Some(6),
                rs1: Some(2),
                rs2: Some(7),
                class: OpClass::Atomic,
                extra_mem_stall: 0,
            },
            Some(addr_a),
        );
        ooo1.retire_trace_mem(TraceInstr::load(0x1008, Some(8), Some(2), 0), Some(addr_a));
        assert_eq!(ooo1.stats().stlf_hits, 0);
        assert!(!ooo1.history().back().unwrap().stlf_hit);

        // 2. Store(Some(A)) -> Atomic(None) -> Load(Some(A)): unresolved AMO address may alias A, MUST NOT forward!
        let mut ooo2 = OooCoreSim::default_4wide();
        ooo2.retire_trace_mem(TraceInstr::store(0x2000, Some(2), Some(5), 0), Some(addr_a));
        ooo2.retire_trace_mem(
            TraceInstr {
                pc: 0x2004,
                len: 4,
                rd: Some(6),
                rs1: Some(2),
                rs2: Some(7),
                class: OpClass::Atomic,
                extra_mem_stall: 0,
            },
            None,
        );
        ooo2.retire_trace_mem(TraceInstr::load(0x2008, Some(8), Some(2), 0), Some(addr_a));
        assert_eq!(ooo2.stats().stlf_hits, 0);
        assert!(!ooo2.history().back().unwrap().stlf_hit);

        // 3. Store(Some(A)) -> Store(None) -> Load(Some(A)): unresolved Store address may alias A, MUST NOT forward!
        let mut ooo3 = OooCoreSim::default_4wide();
        ooo3.retire_trace_mem(TraceInstr::store(0x3000, Some(2), Some(5), 0), Some(addr_a));
        ooo3.retire_trace_mem(TraceInstr::store(0x3004, Some(3), Some(6), 0), None);
        ooo3.retire_trace_mem(TraceInstr::load(0x3008, Some(8), Some(2), 0), Some(addr_a));
        assert_eq!(ooo3.stats().stlf_hits, 0);
        assert!(!ooo3.history().back().unwrap().stlf_hit);

        // 4. Store(Some(A)) -> Atomic(Some(B)) -> Store(Some(C)) -> Load(Some(A)): non-aliasing addresses disambiguate cleanly -> STLF HIT!
        let mut ooo4 = OooCoreSim::default_4wide();
        ooo4.retire_trace_mem(TraceInstr::store(0x4000, Some(2), Some(5), 0), Some(addr_a));
        ooo4.retire_trace_mem(
            TraceInstr {
                pc: 0x4004,
                len: 4,
                rd: Some(6),
                rs1: Some(2),
                rs2: Some(7),
                class: OpClass::Atomic,
                extra_mem_stall: 0,
            },
            Some(addr_b),
        );
        ooo4.retire_trace_mem(TraceInstr::store(0x4008, Some(2), Some(9), 0), Some(addr_c));
        ooo4.retire_trace_mem(TraceInstr::load(0x400c, Some(8), Some(2), 0), Some(addr_a));
        assert_eq!(ooo4.stats().stlf_hits, 1);
        assert!(ooo4.history().back().unwrap().stlf_hit);
    }

    #[test]
    fn test_rob_full_stall_when_head_blocked_by_dram_miss() {
        // Small ROB (`rob_size = 8`) where ROB head is a 50-cycle DRAM cache miss Load!
        let mut ooo = OooCoreSim::new(OooConfig {
            rob_size: 8,
            ..OooConfig::default()
        });

        ooo.retire_trace(TraceInstr::load(0x2000, Some(1), Some(2), 50));
        for i in 0..16u64 {
            ooo.retire_trace(TraceInstr::alu(0x2004 + i * 4, Some(3), None, None));
        }

        assert!(
            ooo.stats().rob_full_stalls > 30,
            "ROB of 8 entries must stall dispatch when head blocks 50 cycles, got {}",
            ooo.stats().rob_full_stalls
        );
    }

    #[test]
    fn test_prf_free_list_pressure_and_exact_bijection_over_2000_renames() {
        // Tight PRF (`phys_regs = 36` => 32 arch + 4 free rename regs) with large ROB (`64`)
        let mut ooo = OooCoreSim::new(OooConfig {
            phys_regs: 36,
            rob_size: 64,
            ..OooConfig::default()
        });

        // Slow load followed by 20 register-writing ALUs exhausts the 4 rename registers!
        ooo.retire_trace(TraceInstr::load(0x3000, Some(1), Some(2), 25));
        for i in 0..2000u64 {
            let rd = ((i % 31) + 1) as u8;
            ooo.retire_trace(TraceInstr::alu(0x3004 + i * 4, Some(rd), None, None));
        }

        assert!(ooo.stats().prf_free_stalls > 0);
        // Verify bijection invariant: `rat[0..32]` + `free_list` contains every physical reg `0..36` once!
        let mut seen = vec![false; 36];
        for &p in &ooo.rat {
            assert!(!seen[p], "Duplicate physical reg {p} in RAT!");
            seen[p] = true;
        }
        for &p in &ooo.free_list {
            assert!(!seen[p], "Duplicate physical reg {p} in FreeList!");
            seen[p] = true;
        }
        assert!(seen.into_iter().all(|b| b));
    }

    #[test]
    fn test_iq_and_lsq_capacity_backpressure() {
        let mut ooo = OooCoreSim::new(OooConfig {
            iq_size: 4,
            lsq_size: 4,
            ..OooConfig::default()
        });

        // Producer DRAM miss holds dependent consumers inside the 4-entry Issue Queue!
        ooo.retire_trace(TraceInstr::load(0x4000, Some(1), Some(2), 30));
        for i in 0..10u64 {
            ooo.retire_trace(TraceInstr::alu(0x4004 + i * 4, Some(3), Some(1), None));
        }
        assert!(ooo.stats().iq_full_stalls > 0);

        // Long store burst saturates the 4-entry Load-Store Queue!
        ooo.retire_trace(TraceInstr::load(0x4100, Some(5), Some(2), 30));
        for i in 0..10u64 {
            ooo.retire_trace(TraceInstr::store(0x4104 + i * 4, Some(2), Some(6), 0));
        }
        assert!(ooo.stats().lsq_full_stalls > 0);
    }

    #[test]
    fn test_compare_microarchitectures_mem_and_markdown_rendering() {
        let mut trace = Vec::new();
        let addr = 0x8008_0000;
        for i in 0..30u64 {
            let pc = 0x8000_0000 + i * 16;
            trace.push((TraceInstr::store(pc, Some(2), Some(5), 0), Some(addr)));
            trace.push((TraceInstr::load(pc + 4, Some(6), Some(2), 4), Some(addr)));
            trace.push((TraceInstr::alu(pc + 8, Some(7), Some(6), None), None));
            trace.push((TraceInstr::alu(pc + 12, Some(8), None, None), None));
        }

        let shootout = compare_microarchitectures_mem(&trace);
        assert_eq!(shootout.stats_ooo.stlf_hits, 30);
        assert!(shootout.ooo_4wide.total_cycles < shootout.superscalar_2wide.total_cycles);
        assert!(shootout.superscalar_2wide.total_cycles < shootout.in_order_5stage.total_cycles);
        assert!(shootout.ooo_4wide.speedup_vs_5stage > shootout.superscalar_2wide.speedup_vs_5stage);

        let md = shootout.render_markdown_table();
        assert!(md.contains("5-Stage In-Order"));
        assert!(md.contains("2-Wide Superscalar"));
        assert!(md.contains("4-Wide OoO"));
    }

    #[test]
    fn test_ooo_timeline_rendering_and_reset() {
        let mut ooo = OooCoreSim::default_4wide();
        let empty_tl = ooo.render_ascii_ooo_timeline(8);
        assert!(empty_tl.contains("no retired instructions"));

        ooo.retire_trace_mem(TraceInstr::store(0x1000, Some(2), Some(3), 0), Some(0x9000));
        ooo.retire_trace_mem(TraceInstr::load(0x1004, Some(4), Some(2), 0), Some(0x9000));
        let tl = ooo.render_ascii_ooo_timeline(8);
        assert!(tl.contains("SimCore 4-Wide OoO Timeline"));
        assert!(tl.contains("STLF-1c"));

        ooo.reset();
        assert_eq!(ooo.stats(), &OooStats::default());
        assert!(ooo.history().is_empty());
    }

    #[test]
    fn test_lsq_atomic_alias_blocks_load_until_atomic_writeback() {
        let mut ooo = OooCoreSim::default_4wide();
        let addr_a = 0x8009_0000;
        let addr_b = 0x8009_0040;

        ooo.retire_trace_mem(
            TraceInstr {
                pc: 0x1000,
                len: 4,
                rd: Some(5),
                rs1: Some(2),
                rs2: Some(6),
                class: OpClass::Atomic,
                extra_mem_stall: 10,
            },
            Some(addr_a),
        );
        ooo.retire_trace_mem(TraceInstr::load(0x1004, Some(7), Some(3), 0), Some(addr_a));
        ooo.retire_trace_mem(TraceInstr::load(0x1008, Some(8), Some(4), 0), Some(addr_b));

        assert_eq!(ooo.stats().stlf_hits, 0);
        let hist: Vec<OooStageRecord> = ooo.history().iter().copied().collect();
        assert_eq!(hist.len(), 3);
        assert!(
            hist[1].issue_cycle >= hist[0].writeback_cycle,
            "Aliasing load (issue={}) must wait for Atomic writeback ({})",
            hist[1].issue_cycle,
            hist[0].writeback_cycle
        );
        assert!(
            hist[2].issue_cycle < hist[1].issue_cycle,
            "Non-aliasing load (issue={}) should issue OoO ahead of stalled aliasing load ({})",
            hist[2].issue_cycle,
            hist[1].issue_cycle
        );
    }
}
