//! 特权级与异常/中断（Trap）定义模块 / Privilege Modes & Trap Architecture Definitions
//!
//! 本模块遵循 RISC-V Privileged Architecture Specification (v1.12)，定义了 RV64 全系统模拟所需的：
//! - 三级特权模式 [`PrivMode`]（User / Supervisor / Machine）
//! - 同步异常 [`Exception`]（含指令页故障、读/写页故障、环境调用等 14 类标准同步异常）
//! - 异步中断 [`Interrupt`]（M/S 软件中断、时钟中断、外部中断）
//! - 统一陷入表示 [`Trap`]（自动遵循 RV64 `mcause`/`scause` 最高位 `1 << 63` 中断标志编码）

use core::fmt;

/// RISC-V 处理器特权级模式（Privilege Mode）。
///
/// 对应硬件特权级编码：`U = 0b00`, `S = 0b01`, `M = 0b11`（`0b10` 为架构保留值）。
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PrivMode {
    /// 用户态（User / Application Mode, 编码 `0`）
    User = 0,
    /// 监管态 / 操作系统内核态（Supervisor Mode, 编码 `1`）
    Supervisor = 1,
    /// 机器态 / 固件态（Machine Mode, 编码 `3`）
    Machine = 3,
}

impl PrivMode {
    /// 从 2-bit 硬件特权级编码转换为 [`PrivMode`]。
    ///
    /// Converts a raw privilege encoding (`0`, `1`, `3`) into [`PrivMode`],
    /// returning `None` for reserved values (such as `2`).
    #[inline]
    pub const fn from_u8(val: u8) -> Option<Self> {
        match val {
            0 => Some(Self::User),
            1 => Some(Self::Supervisor),
            3 => Some(Self::Machine),
            _ => None,
        }
    }

    /// 返回特权级的 2-bit 原始数值（`0`, `1`, `3`）。
    #[inline]
    pub const fn as_u8(&self) -> u8 {
        *self as u8
    }

    /// 返回特权级的标准简写名称（`"U"`, `"S"`, `"M"`），用于调试器与前端状态展示。
    #[inline]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::User => "U",
            Self::Supervisor => "S",
            Self::Machine => "M",
        }
    }

    /// 返回特权级的完整英文名称（`"User"`, `"Supervisor"`, `"Machine"`）。
    #[inline]
    pub const fn full_name(&self) -> &'static str {
        match self {
            Self::User => "User",
            Self::Supervisor => "Supervisor",
            Self::Machine => "Machine",
        }
    }
}

impl fmt::Display for PrivMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// RISC-V 同步异常（Synchronous Exception）。
///
/// 异常编码严格对应 RISC-V 特权架构规范 `mcause`/`scause` 寄存器（Interrupt = 0 时的 Exception Code）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Exception {
    /// Code 0: 指令地址未对齐（Instruction address misaligned）
    InstructionAddrMisaligned,
    /// Code 1: 指令访问故障（Instruction access fault）
    InstructionAccessFault,
    /// Code 2: 非法指令（Illegal instruction，携带触发异常的原始机器码位模式）
    IllegalInstruction(u32),
    /// Code 3: 断点异常（Breakpoint / `ebreak`）
    Breakpoint,
    /// Code 4: 读内存地址未对齐（Load address misaligned）
    LoadAddrMisaligned,
    /// Code 5: 读内存访问故障（Load access fault）
    LoadAccessFault,
    /// Code 6: 写内存或原子操作地址未对齐（Store/AMO address misaligned）
    StoreAddrMisaligned,
    /// Code 7: 写内存或原子操作访问故障（Store/AMO access fault）
    StoreAccessFault,
    /// Code 8: 来自 U-mode 的环境调用（Environment call from U-mode）
    EnvCallFromU,
    /// Code 9: 来自 S-mode 的环境调用（Environment call from S-mode）
    EnvCallFromS,
    /// Code 11: 来自 M-mode 的环境调用（Environment call from M-mode）
    EnvCallFromM,
    /// Code 12: 指令页故障（Instruction page fault, Sv39）
    InstructionPageFault,
    /// Code 13: 读内存页故障（Load page fault, Sv39）
    LoadPageFault,
    /// Code 15: 写内存或原子操作页故障（Store/AMO page fault, Sv39）
    StorePageFault,
}

impl Exception {
    /// 返回同步异常对应的架构标准 Exception Code（`0..=15`，最高位为 `0`）。
    #[inline]
    pub const fn cause_code(&self) -> u64 {
        match self {
            Self::InstructionAddrMisaligned => 0,
            Self::InstructionAccessFault => 1,
            Self::IllegalInstruction(_) => 2,
            Self::Breakpoint => 3,
            Self::LoadAddrMisaligned => 4,
            Self::LoadAccessFault => 5,
            Self::StoreAddrMisaligned => 6,
            Self::StoreAccessFault => 7,
            Self::EnvCallFromU => 8,
            Self::EnvCallFromS => 9,
            Self::EnvCallFromM => 11,
            Self::InstructionPageFault => 12,
            Self::LoadPageFault => 13,
            Self::StorePageFault => 15,
        }
    }

    /// 返回同步异常的标识符名称。
    #[inline]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::InstructionAddrMisaligned => "InstructionAddrMisaligned",
            Self::InstructionAccessFault => "InstructionAccessFault",
            Self::IllegalInstruction(_) => "IllegalInstruction",
            Self::Breakpoint => "Breakpoint",
            Self::LoadAddrMisaligned => "LoadAddrMisaligned",
            Self::LoadAccessFault => "LoadAccessFault",
            Self::StoreAddrMisaligned => "StoreAddrMisaligned",
            Self::StoreAccessFault => "StoreAccessFault",
            Self::EnvCallFromU => "EnvCallFromU",
            Self::EnvCallFromS => "EnvCallFromS",
            Self::EnvCallFromM => "EnvCallFromM",
            Self::InstructionPageFault => "InstructionPageFault",
            Self::LoadPageFault => "LoadPageFault",
            Self::StorePageFault => "StorePageFault",
        }
    }
}

impl fmt::Display for Exception {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::IllegalInstruction(raw) => write!(f, "IllegalInstruction(0x{raw:08x})"),
            other => f.write_str(other.name()),
        }
    }
}

/// RISC-V 异步中断（Asynchronous Interrupt）。
///
/// 对应 CLINT（软件中断、时钟中断）与 PLIC（外部中断）注入处理器的六类核心中断源。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Interrupt {
    /// Code 1: 监管态软件中断（Supervisor software interrupt, SSIP）
    SupervisorSoftware,
    /// Code 3: 机器态软件中断（Machine software interrupt, MSIP）
    MachineSoftware,
    /// Code 5: 监管态时钟中断（Supervisor timer interrupt, STIP）
    SupervisorTimer,
    /// Code 7: 机器态时钟中断（Machine timer interrupt, MTIP）
    MachineTimer,
    /// Code 9: 监管态外部中断（Supervisor external interrupt, SEIP）
    SupervisorExternal,
    /// Code 11: 机器态外部中断（Machine external interrupt, MEIP）
    MachineExternal,
}

impl Interrupt {
    /// 返回不含最高位中断标志的原始中断编号（`1, 3, 5, 7, 9, 11`），可用于 `mip`/`mie`/`mideleg` 位移计算。
    #[inline]
    pub const fn code(&self) -> u64 {
        match self {
            Self::SupervisorSoftware => 1,
            Self::MachineSoftware => 3,
            Self::SupervisorTimer => 5,
            Self::MachineTimer => 7,
            Self::SupervisorExternal => 9,
            Self::MachineExternal => 11,
        }
    }

    /// 返回包含 RV64 最高位中断位（`1 << 63`）的完整 `mcause`/`scause` 编码。
    #[inline]
    pub const fn cause_code(&self) -> u64 {
        (1u64 << 63) | self.code()
    }

    /// 返回异步中断的标识符名称。
    #[inline]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::SupervisorSoftware => "SupervisorSoftware",
            Self::MachineSoftware => "MachineSoftware",
            Self::SupervisorTimer => "SupervisorTimer",
            Self::MachineTimer => "MachineTimer",
            Self::SupervisorExternal => "SupervisorExternal",
            Self::MachineExternal => "MachineExternal",
        }
    }
}

impl fmt::Display for Interrupt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// RV64 最高位中断指示掩码（Bit 63 of `mcause` / `scause` in RV64）。
pub const TRAP_INTERRUPT_BIT: u64 = 1u64 << 63;

/// RISC-V 统一陷入（Trap）表示，涵盖同步 [`Exception`] 与异步 [`Interrupt`]。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Trap {
    /// 同步异常
    Exception(Exception),
    /// 异步中断
    Interrupt(Interrupt),
}

impl Trap {
    /// 计算写入 RV64 `mcause` / `scause` 寄存器的标准 64 位原因码。
    ///
    /// 若为异步中断，最高位（Bit 63）置 `1`（`1 << 63 | code`）；若为同步异常，最高位为 `0`。
    #[inline]
    pub const fn cause_code(&self) -> u64 {
        match self {
            Self::Exception(exc) => exc.cause_code(),
            Self::Interrupt(intr) => intr.cause_code(),
        }
    }

    /// 判断当前陷入是否为异步中断。
    #[inline]
    pub const fn is_interrupt(&self) -> bool {
        matches!(self, Self::Interrupt(_))
    }

    /// 返回陷入原因的可读标识名（例如 `"EnvCallFromS"`, `"MachineTimer"`）。
    #[inline]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::Exception(exc) => exc.name(),
            Self::Interrupt(intr) => intr.name(),
        }
    }
}

impl From<Exception> for Trap {
    #[inline]
    fn from(exc: Exception) -> Self {
        Self::Exception(exc)
    }
}

impl From<Interrupt> for Trap {
    #[inline]
    fn from(intr: Interrupt) -> Self {
        Self::Interrupt(intr)
    }
}

impl fmt::Display for Trap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Exception(exc) => write!(f, "Exception({exc})"),
            Self::Interrupt(intr) => write!(f, "Interrupt({intr})"),
        }
    }
}
