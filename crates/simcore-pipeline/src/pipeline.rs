//! 5-Stage In-Order & Dual-Issue Superscalar Pipeline Timing Engine (`pipeline.rs`).
//! 五级顺序流水线（IF-ID-EX-MEM-WB）与双发射超标量（SiFive U74 风格）周期级微结构时序仿真引擎：
//! 支持数据旁路转发开关、Load-Use 冒险检测、多周期乘除法功能部件、访存阻塞注入、硬件分支预测联动与 ASCII 流水线瀑布图可视化。

use std::collections::VecDeque;
use std::fmt::Write as _;

use crate::branch::{BranchPredictor, BranchStats, PredictorKind};

/// Maximum number of retired instruction timing records retained for waterfall visualization.
/// 流水线历史窗口最大容量（最近 64 条退休指令的各阶段进入周期）。
pub const PIPELINE_HISTORY_CAPACITY: usize = 64;

/// Microarchitectural instruction operation class fed into the decoupled timing engine.
/// 输入解耦微结构时序引擎的指令操作分类。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpClass {
    /// Single-cycle integer ALU / shift / compare / immediate operation.
    /// 单周期整数算术逻辑运算指令。
    Alu,
    /// Memory load (`lb`/`lh`/`lw`/`ld`/`lbu`/`lhu`/`lwu`).
    /// 访存加载指令。
    Load,
    /// Memory store (`sb`/`sh`/`sw`/`sd`).
    /// 访存存储指令。
    Store,
    /// Conditional branch with ground-truth outcome and target PC.
    /// 条件分支指令（含真实跳转方向与目标地址）。
    CondBranch {
        /// Whether the branch actually resolved as taken.
        /// 该条件分支实际是否发生跳转。
        taken: bool,
        /// Branch target PC if taken.
        /// 分支跳转目标地址 PC。
        target: u64,
    },
    /// Unconditional direct/indirect jump (`jal` / `jalr` / `call` / `ret`).
    /// 无条件跳转指令（含函数调用 `is_call` 与函数返回 `is_ret` 标记）。
    Jump {
        /// `true` if instruction writes link address (`ra`), pushing to RAS.
        /// 是否为压入返回地址栈（RAS）的函数调用。
        is_call: bool,
        /// `true` if instruction pops return target from RAS (`ret`).
        /// 是否为弹出返回地址栈（RAS）的函数返回。
        is_ret: bool,
        /// Resolved target PC of the jump.
        /// 无条件跳转真实目标地址 PC。
        target: u64,
    },
    /// Multi-cycle integer multiplication (`mul`/`mulh`/`mulw`).
    /// 多周期整数乘法指令。
    Mul,
    /// Multi-cycle non-pipelined integer division/remainder (`div`/`rem`).
    /// 多周期非流水化整数除法/求余指令。
    Div,
    /// Atomic memory read-modify-write or LR/SC (`amo*`/`lr`/`sc`).
    /// 原子访存指令（RV64A）。
    Atomic,
    /// Control & Status Register access (`csrrw`/`csrrs`/`csrrc`), serializing pipeline issue.
    /// CSR 控制状态寄存器读写指令（串行化发射）。
    Csr,
    /// Instruction-stream / MMU serializing flush (`fence.i`, `sfence.vma`, `mret`, `sret`).
    /// 流水线冲刷/栅栏同步指令。
    FenceFlush,
}

impl OpClass {
    /// Short 3–5 character mnemonic tag for ASCII waterfall diagrams.
    /// 返回用于 ASCII 流水线瀑布图的简短分类标签。
    pub fn short_name(&self) -> &'static str {
        match self {
            OpClass::Alu => "ALU",
            OpClass::Load => "LOAD",
            OpClass::Store => "STORE",
            OpClass::CondBranch { .. } => "BR",
            OpClass::Jump {
                is_call: true,
                is_ret: false,
                ..
            } => "CALL",
            OpClass::Jump { is_ret: true, .. } => "RET",
            OpClass::Jump { .. } => "JMP",
            OpClass::Mul => "MUL",
            OpClass::Div => "DIV",
            OpClass::Atomic => "AMO",
            OpClass::Csr => "CSR",
            OpClass::FenceFlush => "FLUSH",
        }
    }

    #[inline]
    fn uses_lsu(&self) -> bool {
        matches!(self, OpClass::Load | OpClass::Store | OpClass::Atomic)
    }

    #[inline]
    fn uses_mdu(&self) -> bool {
        matches!(self, OpClass::Mul | OpClass::Div)
    }

    #[inline]
    fn uses_bru(&self) -> bool {
        matches!(self, OpClass::CondBranch { .. } | OpClass::Jump { .. })
    }

    #[inline]
    pub(crate) fn is_serializing(&self) -> bool {
        matches!(self, OpClass::Csr | OpClass::FenceFlush)
    }

    #[inline]
    fn is_load_like(&self) -> bool {
        matches!(self, OpClass::Load | OpClass::Atomic)
    }
}

/// Decoupled dynamic instruction trace packet consumed by [`PipelineSim::retire_trace`].
/// 传递给流水线时序模拟器的解耦动态指令追踪包。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TraceInstr {
    /// Instruction virtual/physical PC.
    /// 指令地址 PC。
    pub pc: u64,
    /// Encoded byte length (`2` for RVC compressed, `4` for standard 32-bit RV64).
    /// 指令字节长度（压缩指令为 2，标准指令为 4）。
    pub len: u8,
    /// Destination architectural GPR (`None` or `Some(0)` if instruction does not write a non-zero GPR).
    /// 目的通用寄存器编号（`x0` 自动忽略写依赖）。
    pub rd: Option<u8>,
    /// First source architectural GPR.
    /// 第一源通用寄存器编号。
    pub rs1: Option<u8>,
    /// Second source architectural GPR.
    /// 第二源通用寄存器编号。
    pub rs2: Option<u8>,
    /// Microarchitectural operation class.
    /// 指令微结构操作类别。
    pub class: OpClass,
    /// Extra memory stall cycles injected from D-Cache/TLB/Bus miss (`0` on L1 hit).
    /// 由缓存/TLB 缺失或故障注入引入的额外访存阻塞周期数（命中时为 0）。
    pub extra_mem_stall: u16,
}

impl TraceInstr {
    /// Helper constructor for a standard 4-byte ALU instruction.
    /// 构造标准 4 字节整数 ALU 指令追踪项。
    pub fn alu(pc: u64, rd: Option<u8>, rs1: Option<u8>, rs2: Option<u8>) -> Self {
        Self {
            pc,
            len: 4,
            rd,
            rs1,
            rs2,
            class: OpClass::Alu,
            extra_mem_stall: 0,
        }
    }

    /// Helper constructor for a memory load instruction.
    /// 构造访存 Load 指令追踪项。
    pub fn load(pc: u64, rd: Option<u8>, rs1: Option<u8>, extra_mem_stall: u16) -> Self {
        Self {
            pc,
            len: 4,
            rd,
            rs1,
            rs2: None,
            class: OpClass::Load,
            extra_mem_stall,
        }
    }

    /// Helper constructor for a memory store instruction.
    /// 构造访存 Store 指令追踪项。
    pub fn store(pc: u64, rs1: Option<u8>, rs2: Option<u8>, extra_mem_stall: u16) -> Self {
        Self {
            pc,
            len: 4,
            rd: None,
            rs1,
            rs2,
            class: OpClass::Store,
            extra_mem_stall,
        }
    }

    /// Helper constructor for a conditional branch instruction.
    /// 构造条件分支指令追踪项。
    pub fn cond_branch(
        pc: u64,
        rs1: Option<u8>,
        rs2: Option<u8>,
        taken: bool,
        target: u64,
    ) -> Self {
        Self {
            pc,
            len: 4,
            rd: None,
            rs1,
            rs2,
            class: OpClass::CondBranch { taken, target },
            extra_mem_stall: 0,
        }
    }

    /// Helper constructor for an unconditional jump / call / ret instruction.
    /// 构造无条件跳转 / 调用 / 返回指令追踪项。
    pub fn jump(
        pc: u64,
        rd: Option<u8>,
        rs1: Option<u8>,
        is_call: bool,
        is_ret: bool,
        target: u64,
    ) -> Self {
        Self {
            pc,
            len: 4,
            rd,
            rs1,
            rs2: None,
            class: OpClass::Jump {
                is_call,
                is_ret,
                target,
            },
            extra_mem_stall: 0,
        }
    }

    /// Helper constructor for a multi-cycle multiplication instruction.
    /// 构造多周期乘法指令追踪项。
    pub fn mul(pc: u64, rd: Option<u8>, rs1: Option<u8>, rs2: Option<u8>) -> Self {
        Self {
            pc,
            len: 4,
            rd,
            rs1,
            rs2,
            class: OpClass::Mul,
            extra_mem_stall: 0,
        }
    }

    /// Helper constructor for a multi-cycle division instruction.
    /// 构造多周期除法指令追踪项。
    pub fn div(pc: u64, rd: Option<u8>, rs1: Option<u8>, rs2: Option<u8>) -> Self {
        Self {
            pc,
            len: 4,
            rd,
            rs1,
            rs2,
            class: OpClass::Div,
            extra_mem_stall: 0,
        }
    }

    /// Pairs this [`TraceInstr`] with an effective memory address (`Some(addr)`) for
    /// [`crate::ooo::OooCoreSim::retire_trace_mem`] / [`crate::ooo::compare_microarchitectures_mem`],
    /// preserving 100% struct-literal compatibility for `TraceInstr`.
    ///
    /// 为指令附加访存物理/虚拟地址元数据，用于四发射乱序核 LSQ Store-to-Load Forwarding 分析。
    pub fn with_mem_addr(self, addr: u64) -> (Self, Option<u64>) {
        (self, Some(addr))
    }
}

/// Hardware configuration for [`PipelineSim`].
/// 处理器微架构流水线配置参数。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PipelineConfig {
    /// Pipeline fetch/decode/issue/commit width (`1` = classic 5-stage scalar, `2` = dual-issue superscalar).
    /// 发射宽度（`1` = 经典五级单发射顺序流水线，`2` = 双发射超标量顺序流水线）。
    pub issue_width: u8,
    /// Enables `EX/MEM -> EX` and `MEM/WB -> EX` operand bypass/forwarding paths.
    /// 是否启用硬件数据旁路转发（关闭时发生完整 EX/MEM 写后读阻塞）。
    pub enable_forwarding: bool,
    /// Branch direction predictor algorithm.
    /// 硬件分支预测算法。
    pub predictor: PredictorKind,
    /// Execution latency in cycles for `OpClass::Mul` (default `3`).
    /// 整数乘法执行周期延迟（默认 3 周期）。
    pub mul_latency: u8,
    /// Execution latency in cycles for `OpClass::Div` (default `12`).
    /// 整数除法执行周期延迟（默认 12 周期）。
    pub div_latency: u8,
    /// Pipeline flush penalty in cycles on a branch/jump misprediction or `FenceFlush` (default `2`).
    /// 分支预测失误或流水线栅栏冲刷的惩罚周期数（默认 2 周期）。
    pub branch_mispred_penalty: u8,
}

impl Default for PipelineConfig {
    fn default() -> Self {
        Self {
            issue_width: 1,
            enable_forwarding: true,
            predictor: PredictorKind::GShare,
            mul_latency: 3,
            div_latency: 12,
            branch_mispred_penalty: 2,
        }
    }
}

impl PipelineConfig {
    /// Classic 5-stage scalar RISC-V pipeline (`IF-ID-EX-MEM-WB`) with full forwarding and GShare.
    /// 经典五级单发射流水线预设（开启转发 + GShare 预测）。
    pub fn classic_5stage() -> Self {
        Self::default()
    }

    /// Textbook 5-stage scalar pipeline WITHOUT forwarding (demonstrating full EX/MEM RAW stalls).
    /// 关闭数据旁路转发的教学对比预设。
    pub fn no_forwarding() -> Self {
        Self {
            enable_forwarding: false,
            ..Self::default()
        }
    }

    /// SiFive U74-inspired 2-wide in-order dual-issue superscalar pipeline with Tournament predictor.
    /// 双发射超标量顺序流水线预设（配备锦标赛混合分支预测器）。
    pub fn dual_issue() -> Self {
        Self {
            issue_width: 2,
            enable_forwarding: true,
            predictor: PredictorKind::Tournament,
            mul_latency: 3,
            div_latency: 12,
            branch_mispred_penalty: 2,
        }
    }
}

/// Cumulative cycle and hazard stall counters produced by [`PipelineSim`].
/// 流水线周期、吞吐率与各类结构/数据/控制冒险阻塞统计。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PipelineStats {
    /// Total elapsed processor clock cycles up to the retirement of the latest instruction.
    /// 累计消耗的总时钟周期数。
    pub total_cycles: u64,
    /// Total instructions retired (`WB` completed).
    /// 累计退休指令条数。
    pub retired_instrs: u64,
    /// Total stall cycles caused by Read-After-Write (RAW) register dependencies (including Load-Use).
    /// 由写后读（RAW）数据冒险引发的总停顿周期数（包含 Load-Use 停顿）。
    pub data_hazard_stalls: u64,
    /// Subset of RAW stall cycles specifically caused by `Load`/`Atomic` result latency.
    /// 由 Load-Use 访存加载后紧邻使用引发的停顿周期数。
    pub load_use_stalls: u64,
    /// Stall cycles caused by functional unit busy state or dual-issue port/pairing contention.
    /// 由功能部件忙（如多周期乘除法器、单端口 LSU）或双发射配对冲突引发的结构冒险周期数。
    pub structural_stalls: u64,
    /// Extra stall cycles spent waiting on cache/TLB/memory hierarchy (`extra_mem_stall`).
    /// 访存层次（Cache/TLB/总线）额外等待周期数。
    pub mem_stall_cycles: u64,
    /// Pipeline bubble cycles lost to branch/jump mispredictions and serializing `FenceFlush`es.
    /// 由分支预测失误冲刷与同步栅栏冲刷造成的控制冒险空泡周期数。
    pub control_flush_cycles: u64,
}

impl PipelineStats {
    /// Instructions Per Cycle (`retired_instrs / total_cycles`, `0.0` if `total_cycles == 0`).
    /// 计算每周期退休指令数 IPC（Instructions Per Cycle）。
    pub fn ipc(&self) -> f64 {
        if self.total_cycles == 0 {
            0.0
        } else {
            self.retired_instrs as f64 / self.total_cycles as f64
        }
    }

    /// Cycles Per Instruction (`total_cycles / retired_instrs`, `0.0` if `retired_instrs == 0`).
    /// 计算每条指令平均周期数 CPI（Cycles Per Instruction）。
    pub fn cpi(&self) -> f64 {
        if self.retired_instrs == 0 {
            0.0
        } else {
            self.total_cycles as f64 / self.retired_instrs as f64
        }
    }
}

/// Per-instruction stage entry cycle record retained in [`PipelineSim`]'s bounded history window.
/// 单条退休指令在五级流水线各阶段（IF/ID/EX/MEM/WB）的进入周期记录。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PipelineStageRecord {
    /// Instruction PC.
    /// 指令地址。
    pub pc: u64,
    /// Instruction operation class.
    /// 指令微结构类别。
    pub class: OpClass,
    /// Cycle the instruction entered Instruction Fetch (`IF`).
    /// 进入取指级（IF）的周期号。
    pub fetch_cycle: u64,
    /// Cycle the instruction entered Instruction Decode (`ID`).
    /// 进入译码级（ID）的周期号。
    pub decode_cycle: u64,
    /// Cycle the instruction entered Execute (`EX`).
    /// 进入执行级（EX）的周期号。
    pub exec_cycle: u64,
    /// Cycle the instruction entered Memory Access (`MEM`).
    /// 进入访存级（MEM）的周期号。
    pub mem_cycle: u64,
    /// Cycle the instruction entered Writeback (`WB`) and retired.
    /// 进入写回退休级（WB）的周期号。
    pub wb_cycle: u64,
}

#[derive(Debug, Clone, Copy, Default)]
struct RegScoreboardEntry {
    fwd_ready_ex: u64,
    nofwd_ready_ex: u64,
    is_load_producer: bool,
}

#[derive(Debug, Clone, Copy)]
struct Slot0PacketState {
    class: OpClass,
    fetch_cycle: u64,
    decode_cycle: u64,
    exec_cycle: u64,
    exec_end: u64,
}

/// Cycle-accurate 5-stage scalar & 2-way superscalar pipeline timing simulator.
/// 周期级五级单发射 / 双发射超标量流水线微架构时序模拟器。
#[derive(Debug, Clone)]
pub struct PipelineSim {
    config: PipelineConfig,
    predictor: BranchPredictor,
    stats: PipelineStats,
    scoreboard: [RegScoreboardEntry; 32],
    /// History of up to 64 most recently retired instructions.
    history: VecDeque<PipelineStageRecord>,

    // Scalar / packet front-end timing latches
    prev_decode_cycle: u64,
    prev_exec_release_cycle: u64,
    next_fetch_floor: u64,
    open_slot0: Option<Slot0PacketState>,

    // Back-end resource & in-order graduation latches
    one_wide_ex_free_cycle: u64,
    mdu_free_cycle: u64,
    lsu_free_cycle: u64,
    prev_mem_floor: u64,
    mem_slot_cycle: u64,
    mem_slot_count: u8,
    last_wb_cycle: u64,
    last_wb_count: u8,
}

impl PipelineSim {
    /// Constructs a new [`PipelineSim`] from the given [`PipelineConfig`].
    /// 根据给定微结构配置创建流水线模拟器实例。
    pub fn new(mut config: PipelineConfig) -> Self {
        config.issue_width = config.issue_width.clamp(1, 2);
        config.mul_latency = config.mul_latency.max(1);
        config.div_latency = config.div_latency.max(1);
        let predictor = BranchPredictor::new(config.predictor);
        Self {
            config,
            predictor,
            stats: PipelineStats::default(),
            scoreboard: [RegScoreboardEntry::default(); 32],
            history: VecDeque::with_capacity(PIPELINE_HISTORY_CAPACITY),
            prev_decode_cycle: 0,
            prev_exec_release_cycle: 0,
            next_fetch_floor: 0,
            open_slot0: None,
            one_wide_ex_free_cycle: 0,
            mdu_free_cycle: 0,
            lsu_free_cycle: 0,
            prev_mem_floor: 0,
            mem_slot_cycle: 0,
            mem_slot_count: 0,
            last_wb_cycle: 0,
            last_wb_count: 0,
        }
    }

    /// Returns the active [`PipelineConfig`].
    /// 获取当前流水线配置。
    pub fn config(&self) -> PipelineConfig {
        self.config
    }

    /// Returns cumulative pipeline timing and stall statistics.
    /// 获取流水线统计指标。
    pub fn stats(&self) -> &PipelineStats {
        &self.stats
    }

    /// Returns branch predictor statistics accumulated during simulation.
    /// 获取内部硬件分支预测器的统计指标。
    pub fn branch_stats(&self) -> &BranchStats {
        self.predictor.stats()
    }

    /// Returns an immutable reference to the embedded [`BranchPredictor`].
    /// 获取内部硬件分支预测器引用。
    pub fn predictor(&self) -> &BranchPredictor {
        &self.predictor
    }

    /// Returns the bounded history (`<= 64` entries) of retired instruction stage timings.
    /// 获取最近退休指令（最多 64 条）的五级流水线阶段周期记录队列。
    pub fn history(&self) -> &VecDeque<PipelineStageRecord> {
        &self.history
    }

    /// Resets all pipeline latches, register scoreboard, branch predictor, stats, and history.
    /// 重置流水线锁存器、寄存器记分牌、分支预测器与历史记录。
    pub fn reset(&mut self) {
        self.predictor.reset();
        self.stats = PipelineStats::default();
        self.scoreboard = [RegScoreboardEntry::default(); 32];
        self.history.clear();
        self.prev_decode_cycle = 0;
        self.prev_exec_release_cycle = 0;
        self.next_fetch_floor = 0;
        self.open_slot0 = None;
        self.one_wide_ex_free_cycle = 0;
        self.mdu_free_cycle = 0;
        self.lsu_free_cycle = 0;
        self.prev_mem_floor = 0;
        self.mem_slot_cycle = 0;
        self.mem_slot_count = 0;
        self.last_wb_cycle = 0;
        self.last_wb_count = 0;
    }

    #[inline]
    fn norm_reg(reg: Option<u8>) -> Option<usize> {
        match reg {
            Some(r) if r > 0 && r < 32 => Some(r as usize),
            _ => None,
        }
    }

    #[inline]
    fn compute_raw_ready(&self, rs1: Option<u8>, rs2: Option<u8>) -> (u64, u64) {
        let mut raw_ready = 0u64;
        let mut load_ready = 0u64;
        for src in [Self::norm_reg(rs1), Self::norm_reg(rs2)].into_iter().flatten() {
            let entry = self.scoreboard[src];
            let ready = if self.config.enable_forwarding {
                entry.fwd_ready_ex
            } else {
                entry.nofwd_ready_ex
            };
            raw_ready = raw_ready.max(ready);
            if entry.is_load_producer {
                load_ready = load_ready.max(ready);
            }
        }
        (raw_ready, load_ready)
    }

    /// Advances the microarchitectural pipeline state by retiring one dynamic [`TraceInstr`].
    ///
    /// Models:
    /// - 1-wide scalar (`IF-ID-EX-MEM-WB`) and 2-wide superscalar fetch/decode/issue pairing;
    /// - Register scoreboard RAW hazards (`enable_forwarding` bypass vs full `EX/MEM` stalls, plus Load-Use stalls);
    /// - Multi-cycle `Mul` and non-pipelined `Div` execution units;
    /// - Cache/TLB `extra_mem_stall` backpressure;
    /// - Hardware branch prediction (`BranchPredictor`) and misprediction / `FenceFlush` penalties.
    ///
    /// 推进单条动态追踪指令通过五级/双发射流水线，更新周期记分牌、冒险计数器、分支预测器与瀑布图历史。
    pub fn retire_trace(&mut self, instr: TraceInstr) {
        let width = self.config.issue_width.clamp(1, 2);
        let (raw_ready_ex, load_ready_ex) = self.compute_raw_ready(instr.rs1, instr.rs2);

        let (fetch_cycle, decode_cycle, exec_cycle, issued_in_slot1) = if width == 1 {
            let (if_c, id_c) = if self.stats.retired_instrs == 0 {
                (1u64, 2u64)
            } else {
                let f = self.prev_decode_cycle.max(self.next_fetch_floor);
                let d = (f + 1).max(self.prev_exec_release_cycle);
                (f, d)
            };
            self.next_fetch_floor = 0;

            let ideal_ex = id_c + 1;
            let after_raw_ex = ideal_ex.max(raw_ready_ex);
            let raw_stall = after_raw_ex - ideal_ex;
            self.stats.data_hazard_stalls += raw_stall;
            if load_ready_ex > ideal_ex {
                self.stats.load_use_stalls += load_ready_ex.min(after_raw_ex) - ideal_ex;
            }

            let structural_floor = self
                .one_wide_ex_free_cycle
                .max(if instr.class.uses_mdu() {
                    self.mdu_free_cycle
                } else {
                    0
                })
                .max(if instr.class.uses_lsu() {
                    self.lsu_free_cycle
                } else {
                    0
                })
                .max(if instr.class.is_serializing() {
                    self.mdu_free_cycle.max(self.lsu_free_cycle)
                } else {
                    0
                });
            let ex_c = after_raw_ex.max(structural_floor);
            self.stats.structural_stalls += ex_c - after_raw_ex;

            (if_c, id_c, ex_c, false)
        } else {
            // Dual-issue (`issue_width == 2`)
            let can_enter_slot1 = match self.open_slot0 {
                Some(s0) => self.next_fetch_floor == 0 && !s0.class.is_serializing(),
                None => false,
            };

            if can_enter_slot1 {
                let s0 = self.open_slot0.take().unwrap();
                let if_c = s0.fetch_cycle;
                let id_c = s0.decode_cycle;

                // In-order issue: Slot 1 cannot enter EX earlier than Slot 0.
                let ideal_ex = (id_c + 1).max(s0.exec_cycle);
                let after_raw_ex = ideal_ex.max(raw_ready_ex);
                let raw_stall = after_raw_ex - ideal_ex;
                self.stats.data_hazard_stalls += raw_stall;
                if load_ready_ex > ideal_ex {
                    self.stats.load_use_stalls += load_ready_ex.min(after_raw_ex) - ideal_ex;
                }

                // Dual-issue structural pairing constraints (2 ALUs, 1 LSU, 1 MDU, 1 BRU, solo CSR/Flush).
                let mut structural_floor = 0u64;
                if instr.class.is_serializing() {
                    structural_floor = structural_floor
                        .max(s0.exec_end + 1)
                        .max(self.mdu_free_cycle)
                        .max(self.lsu_free_cycle);
                }
                if instr.class.uses_lsu() {
                    structural_floor = structural_floor.max(self.lsu_free_cycle);
                    if s0.class.uses_lsu() {
                        structural_floor = structural_floor.max(s0.exec_cycle + 1);
                    }
                }
                if instr.class.uses_mdu() {
                    structural_floor = structural_floor.max(self.mdu_free_cycle);
                    if s0.class.uses_mdu() {
                        structural_floor = structural_floor.max(s0.exec_cycle + 1);
                    }
                }
                if s0.class.uses_bru() && instr.class.uses_bru() {
                    structural_floor = structural_floor.max(s0.exec_cycle + 1);
                }

                let ex_c = after_raw_ex.max(structural_floor);
                self.stats.structural_stalls += ex_c - after_raw_ex;

                self.prev_decode_cycle = id_c;
                self.prev_exec_release_cycle = ex_c;
                (if_c, id_c, ex_c, true)
            } else {
                // Close any half-filled Slot 0 packet before starting a new 2-wide packet.
                if let Some(s0) = self.open_slot0.take() {
                    self.prev_decode_cycle = s0.decode_cycle;
                    self.prev_exec_release_cycle = s0.exec_cycle;
                }

                let (if_c, id_c) = if self.stats.retired_instrs == 0 {
                    (1u64, 2u64)
                } else {
                    let f = self.prev_decode_cycle.max(self.next_fetch_floor);
                    let d = (f + 1).max(self.prev_exec_release_cycle);
                    (f, d)
                };
                self.next_fetch_floor = 0;

                let ideal_ex = id_c + 1;
                let after_raw_ex = ideal_ex.max(raw_ready_ex);
                let raw_stall = after_raw_ex - ideal_ex;
                self.stats.data_hazard_stalls += raw_stall;
                if load_ready_ex > ideal_ex {
                    self.stats.load_use_stalls += load_ready_ex.min(after_raw_ex) - ideal_ex;
                }

                let mut structural_floor = 0u64;
                if instr.class.uses_mdu() {
                    structural_floor = structural_floor.max(self.mdu_free_cycle);
                }
                if instr.class.uses_lsu() {
                    structural_floor = structural_floor.max(self.lsu_free_cycle);
                }
                if instr.class.is_serializing() {
                    structural_floor = structural_floor
                        .max(self.mdu_free_cycle)
                        .max(self.lsu_free_cycle);
                }

                let ex_c = after_raw_ex.max(structural_floor);
                self.stats.structural_stalls += ex_c - after_raw_ex;
                (if_c, id_c, ex_c, false)
            }
        };

        // Execute latency calculation
        let exec_latency: u64 = match instr.class {
            OpClass::Mul => self.config.mul_latency as u64,
            OpClass::Div => self.config.div_latency as u64,
            _ => 1,
        };
        let exec_end = exec_cycle + exec_latency - 1;

        // Update functional unit busy timers
        self.one_wide_ex_free_cycle = exec_end + 1;
        match instr.class {
            OpClass::Mul => {
                // Pipelined multiplier (1 issue per cycle) unless divider is occupying MDU.
                self.mdu_free_cycle = self.mdu_free_cycle.max(exec_cycle + 1);
            }
            OpClass::Div => {
                // Non-pipelined iterative divider blocks MDU for full `div_latency`.
                self.mdu_free_cycle = self.mdu_free_cycle.max(exec_end + 1);
            }
            _ => {}
        }
        if instr.class.uses_lsu() {
            self.lsu_free_cycle = self
                .lsu_free_cycle
                .max(exec_cycle + 1 + instr.extra_mem_stall as u64);
        }

        // Memory Access (`MEM`) stage timing (in-order graduation with up to `width` ports)
        let mut mem_cycle = (exec_end + 1).max(self.prev_mem_floor);
        if self.mem_slot_cycle == mem_cycle && self.mem_slot_count >= width {
            mem_cycle += 1;
        }
        if self.mem_slot_cycle == mem_cycle {
            self.mem_slot_count += 1;
        } else {
            self.mem_slot_cycle = mem_cycle;
            self.mem_slot_count = 1;
        }

        let extra_mem = instr.extra_mem_stall as u64;
        if extra_mem > 0 {
            self.stats.mem_stall_cycles += extra_mem;
        }
        let mem_end = mem_cycle + extra_mem;
        self.prev_mem_floor = if width == 1 || extra_mem > 0 {
            mem_end + 1
        } else {
            mem_cycle
        };

        // Writeback (`WB`) stage timing (in-order commit capped at `width` instructions per cycle)
        let mut wb_cycle = (mem_end + 1).max(self.last_wb_cycle);
        if self.last_wb_cycle == wb_cycle && self.last_wb_count >= width {
            wb_cycle += 1;
        }
        if self.last_wb_cycle == wb_cycle {
            self.last_wb_count += 1;
        } else {
            self.last_wb_cycle = wb_cycle;
            self.last_wb_count = 1;
        }

        // Update register readiness scoreboard for destination `rd`
        if let Some(rd_idx) = Self::norm_reg(instr.rd) {
            let fwd_ready_ex = if instr.class.is_load_like() {
                mem_end + 1
            } else {
                exec_end + 1
            };
            let nofwd_ready_ex = wb_cycle + 1;
            self.scoreboard[rd_idx] = RegScoreboardEntry {
                fwd_ready_ex,
                nofwd_ready_ex,
                is_load_producer: instr.class.is_load_like(),
            };
        }

        // Branch prediction & control-flow flush handling
        let step_bytes = if instr.len == 0 { 4 } else { instr.len as u64 };
        let fallthrough = instr.pc.wrapping_add(step_bytes);
        let mut redirected_fetch = false;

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

                let mispredicted =
                    (pred_taken != taken) || (taken && pred_target != target);
                redirected_fetch = pred_taken || mispredicted;
                if mispredicted && self.config.branch_mispred_penalty > 0 {
                    let penalty = self.config.branch_mispred_penalty as u64;
                    self.stats.control_flush_cycles += penalty;
                    self.next_fetch_floor = exec_end + penalty - 1;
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
                redirected_fetch = true;
                if mispredicted && self.config.branch_mispred_penalty > 0 {
                    let penalty = self.config.branch_mispred_penalty as u64;
                    self.stats.control_flush_cycles += penalty;
                    self.next_fetch_floor = exec_end + penalty - 1;
                }
            }
            OpClass::FenceFlush => {
                redirected_fetch = true;
                if self.config.branch_mispred_penalty > 0 {
                    let penalty = self.config.branch_mispred_penalty as u64;
                    self.stats.control_flush_cycles += penalty;
                    self.next_fetch_floor = exec_end + penalty - 1;
                }
            }
            OpClass::Csr => {
                redirected_fetch = true;
            }
            _ => {}
        }

        // Update front-end packet state
        if width == 1 {
            self.prev_decode_cycle = decode_cycle;
            self.prev_exec_release_cycle = exec_cycle;
        } else if !issued_in_slot1 {
            if redirected_fetch {
                self.prev_decode_cycle = decode_cycle;
                self.prev_exec_release_cycle = exec_cycle;
                self.open_slot0 = None;
            } else {
                self.open_slot0 = Some(Slot0PacketState {
                    class: instr.class,
                    fetch_cycle,
                    decode_cycle,
                    exec_cycle,
                    exec_end,
                });
            }
        }

        // Commit statistics and bounded 64-entry stage waterfall history
        self.stats.retired_instrs += 1;
        self.stats.total_cycles = self.stats.total_cycles.max(wb_cycle);

        if self.history.len() >= PIPELINE_HISTORY_CAPACITY {
            self.history.pop_front();
        }
        self.history.push_back(PipelineStageRecord {
            pc: instr.pc,
            class: instr.class,
            fetch_cycle,
            decode_cycle,
            exec_cycle,
            mem_cycle,
            wb_cycle,
        });
    }

    /// Retires a slice of dynamic trace instructions sequentially.
    /// 批量推进一组动态指令追踪序列。
    pub fn retire_batch(&mut self, instrs: &[TraceInstr]) {
        for &instr in instrs {
            self.retire_trace(instr);
        }
    }

    /// Renders an ASCII waterfall pipeline timing diagram for up to the last `max_rows`
    /// retired instructions, ready for CLI output and Web Studio inspection.
    ///
    /// 将最近退休的最多 `max_rows` 条指令渲染为可视化五级流水线 ASCII 瀑布时序图。
    pub fn render_ascii_waterfall(&self, max_rows: usize) -> String {
        let mut out = String::new();
        let _ = writeln!(
            out,
            "SimCore Pipeline Waterfall (width={}, fwd={}, pred={}, cycles={}, instrs={}, IPC={:.2})",
            self.config.issue_width,
            if self.config.enable_forwarding { "on" } else { "off" },
            self.config.predictor,
            self.stats.total_cycles,
            self.stats.retired_instrs,
            self.stats.ipc(),
        );

        if max_rows == 0 || self.history.is_empty() {
            let _ = writeln!(out, "(no retired instructions in history)");
            return out;
        }

        let take_n = max_rows.min(self.history.len());
        let start_idx = self.history.len() - take_n;
        let rows: Vec<PipelineStageRecord> =
            self.history.iter().skip(start_idx).copied().collect();

        let min_cycle = rows.iter().map(|r| r.fetch_cycle).min().unwrap_or(1);
        let raw_max_cycle = rows.iter().map(|r| r.wb_cycle).max().unwrap_or(min_cycle);
        // Cap horizontal span at 96 cycles so very long division/memory stall traces stay tidy.
        let max_cols: u64 = 96;
        let max_cycle = raw_max_cycle.min(min_cycle + max_cols - 1);

        // Header cycle numbers
        let _ = write!(out, "{:<12} {:<6} |", "PC", "Class");
        for c in min_cycle..=max_cycle {
            let _ = write!(out, " C{:02}", c % 100);
        }
        if raw_max_cycle > max_cycle {
            let _ = write!(out, " ...(+{}c)", raw_max_cycle - max_cycle);
        }
        let _ = writeln!(out);

        // Divider line
        let _ = write!(out, "{:-<12}-{:-<6}-+", "", "");
        for _ in min_cycle..=max_cycle {
            let _ = write!(out, "----");
        }
        let _ = writeln!(out);

        // Instruction rows
        for rec in &rows {
            let _ = write!(out, "0x{:08x}   {:<6} |", rec.pc, rec.class.short_name());
            for c in min_cycle..=max_cycle {
                let cell = if c < rec.fetch_cycle || c > rec.wb_cycle {
                    "    "
                } else if c == rec.fetch_cycle {
                    " IF "
                } else if c < rec.decode_cycle {
                    " .. "
                } else if c == rec.decode_cycle {
                    " ID "
                } else if c < rec.exec_cycle {
                    " .. "
                } else if c >= rec.exec_cycle && c < rec.mem_cycle {
                    " EX "
                } else if c >= rec.mem_cycle && c < rec.wb_cycle {
                    "MEM "
                } else {
                    " WB "
                };
                let _ = write!(out, "{cell}");
            }
            if rec.wb_cycle > max_cycle {
                let _ = write!(out, " ->WB@{}", rec.wb_cycle);
            }
            let _ = writeln!(out);
        }

        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_classic_5stage_ideal_alu_throughput() {
        let mut sim = PipelineSim::new(PipelineConfig::classic_5stage());
        for i in 0..10u64 {
            let rd = ((i % 10) + 1) as u8;
            sim.retire_trace(TraceInstr::alu(0x8000_0000 + i * 4, Some(rd), None, None));
        }

        // 10 independent instructions in a 5-stage pipeline complete in 5 + (10 - 1) = 14 cycles!
        assert_eq!(sim.stats().retired_instrs, 10);
        assert_eq!(sim.stats().total_cycles, 14);
        assert_eq!(sim.stats().data_hazard_stalls, 0);
        assert_eq!(sim.stats().load_use_stalls, 0);
        assert_eq!(sim.stats().structural_stalls, 0);
        assert!((sim.stats().ipc() - (10.0 / 14.0)).abs() < 1e-9);
        assert!((sim.stats().cpi() - (14.0 / 10.0)).abs() < 1e-9);
    }

    #[test]
    fn test_forwarding_vs_non_forwarding_raw_stalls() {
        // Dependent ALU chain:
        // I0: add x1, x2, x3
        // I1: add x4, x1, x5   (RAW on x1)
        // I2: add x6, x4, x7   (RAW on x4)
        // I3: add x8, x6, x9   (RAW on x6)
        let trace = [
            TraceInstr::alu(0x1000, Some(1), Some(2), Some(3)),
            TraceInstr::alu(0x1004, Some(4), Some(1), Some(5)),
            TraceInstr::alu(0x1008, Some(6), Some(4), Some(7)),
            TraceInstr::alu(0x100c, Some(8), Some(6), Some(9)),
        ];

        let mut fwd = PipelineSim::new(PipelineConfig::classic_5stage());
        let mut nofwd = PipelineSim::new(PipelineConfig::no_forwarding());

        fwd.retire_batch(&trace);
        nofwd.retire_batch(&trace);

        // With forwarding: 0 stalls on back-to-back ALU! Total = 5 + 3 = 8 cycles.
        assert_eq!(fwd.stats().data_hazard_stalls, 0);
        assert_eq!(fwd.stats().total_cycles, 8);

        // Without forwarding: each back-to-back RAW incurs 2 EX/MEM stall cycles => 3 * 2 = 6 stalls!
        assert_eq!(nofwd.stats().data_hazard_stalls, 6);
        assert_eq!(nofwd.stats().total_cycles, 14);
        assert!(fwd.stats().ipc() > nofwd.stats().ipc());
    }

    #[test]
    fn test_x0_register_never_triggers_raw_hazard() {
        // Writing to x0 (`rd = Some(0)`) followed by reading x0 (`rs1 = Some(0)`) must NEVER stall,
        // even when forwarding is disabled!
        let trace = [
            TraceInstr::load(0x1000, Some(0), Some(2), 0),
            TraceInstr::alu(0x1004, Some(3), Some(0), Some(0)),
        ];

        let mut sim = PipelineSim::new(PipelineConfig::no_forwarding());
        sim.retire_batch(&trace);
        assert_eq!(sim.stats().data_hazard_stalls, 0);
        assert_eq!(sim.stats().load_use_stalls, 0);
        assert_eq!(sim.stats().total_cycles, 6);
    }

    #[test]
    fn test_load_use_one_cycle_stall_with_forwarding() {
        // ld x1, 0(x2)
        // add x3, x1, x4  <- classic 1-cycle Load-Use hazard!
        // add x5, x6, x7  <- independent
        let trace = [
            TraceInstr::load(0x2000, Some(1), Some(2), 0),
            TraceInstr::alu(0x2004, Some(3), Some(1), Some(4)),
            TraceInstr::alu(0x2008, Some(5), Some(6), Some(7)),
        ];

        let mut sim = PipelineSim::new(PipelineConfig::classic_5stage());
        sim.retire_batch(&trace);

        assert_eq!(sim.stats().load_use_stalls, 1);
        assert_eq!(sim.stats().data_hazard_stalls, 1);
        // Ideal 3 instrs = 7 cycles + 1 load-use stall = 8 cycles!
        assert_eq!(sim.stats().total_cycles, 8);
    }

    #[test]
    fn test_multi_cycle_mul_and_div_hazards() {
        let mut sim = PipelineSim::new(PipelineConfig::classic_5stage());
        // mul x1, x2, x3 (latency = 3: EX at C3..C5, ready at C6)
        // add x4, x1, x5 (wants EX at C4, waits 2 cycles for x1 -> EX at C6)
        // div x6, x7, x8 (latency = 12)
        // add x9, x6, x10 (waits 11 cycles for x6)
        sim.retire_trace(TraceInstr::mul(0x3000, Some(1), Some(2), Some(3)));
        sim.retire_trace(TraceInstr::alu(0x3004, Some(4), Some(1), Some(5)));
        assert_eq!(sim.stats().data_hazard_stalls, 2);

        sim.retire_trace(TraceInstr::div(0x3008, Some(6), Some(7), Some(8)));
        sim.retire_trace(TraceInstr::alu(0x300c, Some(9), Some(6), Some(10)));
        assert_eq!(sim.stats().data_hazard_stalls, 2 + 11);
    }

    #[test]
    fn test_extra_memory_stall_injection() {
        let mut sim = PipelineSim::new(PipelineConfig::classic_5stage());
        // Load with 15 extra cycles of D-Cache miss latency
        sim.retire_trace(TraceInstr::load(0x4000, Some(1), Some(2), 15));
        sim.retire_trace(TraceInstr::alu(0x4004, Some(3), Some(4), Some(5)));

        assert_eq!(sim.stats().mem_stall_cycles, 15);
        // Without mem stall: 6 cycles. With 15 extra MEM cycles: 21 cycles!
        assert_eq!(sim.stats().total_cycles, 21);
    }

    #[test]
    fn test_dual_issue_superscalar_ipc_exceeds_single_issue() {
        let mut trace = Vec::new();
        for i in 0..80u64 {
            // Independent register pairs so dual ALU pipes can saturate at 2 IPC!
            let rd = ((i % 16) + 1) as u8;
            trace.push(TraceInstr::alu(0x8000_0000 + i * 4, Some(rd), None, None));
        }

        let mut single = PipelineSim::new(PipelineConfig::classic_5stage());
        let mut dual = PipelineSim::new(PipelineConfig::dual_issue());

        single.retire_batch(&trace);
        dual.retire_batch(&trace);

        assert!(
            single.stats().ipc() < 1.0,
            "Single-issue IPC cannot exceed 1.0"
        );
        assert!(
            dual.stats().ipc() > 1.75,
            "Dual-issue IPC on independent ALU stream should approach 2.0, got {}",
            dual.stats().ipc()
        );
        assert!(dual.stats().total_cycles < single.stats().total_cycles);
    }

    #[test]
    fn test_dual_issue_lsu_port_contention_and_intra_packet_raw() {
        let mut dual = PipelineSim::new(PipelineConfig::dual_issue());

        // Pair 1: two back-to-back independent Loads compete for the single LSU port -> 1 structural stall!
        dual.retire_trace(TraceInstr::load(0x5000, Some(1), Some(10), 0));
        dual.retire_trace(TraceInstr::load(0x5004, Some(2), Some(11), 0));
        assert_eq!(dual.stats().structural_stalls, 1);

        // Pair 2: ALU + Store have disjoint units (ALU0 + LSU) -> pair in the same cycle with 0 extra structural stalls!
        dual.retire_trace(TraceInstr::alu(0x5008, Some(3), Some(12), Some(13)));
        dual.retire_trace(TraceInstr::store(0x500c, Some(14), Some(15), 0));
        assert_eq!(dual.stats().structural_stalls, 1);

        // Pair 3: Intra-packet RAW (`I0` writes x5, `I1` reads x5) -> cannot co-issue in EX, incurs 1 RAW stall!
        let prev_raw = dual.stats().data_hazard_stalls;
        dual.retire_trace(TraceInstr::alu(0x5010, Some(5), Some(12), Some(13)));
        dual.retire_trace(TraceInstr::alu(0x5014, Some(6), Some(5), Some(13)));
        assert_eq!(dual.stats().data_hazard_stalls, prev_raw + 1);
    }

    #[test]
    fn test_branch_misprediction_flush_penalty_and_bounded_history_waterfall() {
        let mut sim = PipelineSim::new(PipelineConfig {
            issue_width: 1,
            enable_forwarding: true,
            predictor: PredictorKind::AlwaysNotTaken,
            mul_latency: 3,
            div_latency: 12,
            branch_mispred_penalty: 3,
        });

        // Retire 70 instructions (including taken branches that AlwaysNotTaken mispredicts)
        // to verify both flush penalty accounting and the 64-entry bounded history!
        for i in 0..70u64 {
            let pc = 0x8000_1000 + i * 4;
            if i % 10 == 9 {
                sim.retire_trace(TraceInstr::cond_branch(
                    pc,
                    Some(1),
                    Some(2),
                    true,
                    0x8000_1000,
                ));
            } else {
                sim.retire_trace(TraceInstr::alu(pc, Some(1), Some(2), Some(3)));
            }
        }

        // 7 taken branches * 3 flush penalty cycles = 21 control flush cycles
        assert_eq!(sim.stats().control_flush_cycles, 21);
        assert_eq!(sim.branch_stats().mispredictions, 7);
        assert_eq!(sim.history().len(), PIPELINE_HISTORY_CAPACITY);

        let diagram = sim.render_ascii_waterfall(8);
        assert!(diagram.contains("SimCore Pipeline Waterfall"));
        assert!(diagram.contains("IF"));
        assert!(diagram.contains("ID"));
        assert!(diagram.contains("EX"));
        assert!(diagram.contains("MEM"));
        assert!(diagram.contains("WB"));
    }

    #[test]
    fn test_serializing_csr_and_fence_wait_for_inflight_div_and_mem_miss() {
        for cfg in [PipelineConfig::classic_5stage(), PipelineConfig::dual_issue()] {
            let mut sim = PipelineSim::new(cfg);

            // In-flight Div followed by independent Csr (serializing)
            sim.retire_trace(TraceInstr::div(0x7000, Some(1), Some(2), Some(3)));
            sim.retire_trace(TraceInstr {
                pc: 0x7004,
                len: 4,
                rd: Some(4),
                rs1: Some(0),
                rs2: None,
                class: OpClass::Csr,
                extra_mem_stall: 0,
            });
            let hist_div: Vec<PipelineStageRecord> = sim.history().iter().copied().collect();
            assert!(
                hist_div[1].exec_cycle >= hist_div[0].exec_cycle + cfg.div_latency as u64,
                "CSR (exec={}) must wait for in-flight Div completion ({})",
                hist_div[1].exec_cycle,
                hist_div[0].exec_cycle + cfg.div_latency as u64
            );

            // In-flight cache-miss Load followed by FenceFlush (serializing)
            sim.reset();
            sim.retire_trace(TraceInstr::load(0x7100, Some(5), Some(6), 15));
            sim.retire_trace(TraceInstr {
                pc: 0x7104,
                len: 4,
                rd: None,
                rs1: None,
                rs2: None,
                class: OpClass::FenceFlush,
                extra_mem_stall: 0,
            });
            let hist_mem: Vec<PipelineStageRecord> = sim.history().iter().copied().collect();
            assert!(
                hist_mem[1].exec_cycle >= hist_mem[0].exec_cycle + 1 + 15,
                "FenceFlush (exec={}) must wait for in-flight Load miss completion ({})",
                hist_mem[1].exec_cycle,
                hist_mem[0].exec_cycle + 1 + 15
            );
        }
    }
}
