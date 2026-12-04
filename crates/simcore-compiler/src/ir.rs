//! Phase 3a: 三地址中间表示（TAC IR）定义与 AST 降级器 / Three-Address Code IR & Lowering (`ir.rs`)
//!
//! 将通过静态类型检查的 `Program` AST 降级为结构清晰、适合多遍数据流分析与教学可视化的三地址码（TAC）：
//! - `TacProgram` 包含函数列表 `TacFunc`、已解析全局数据段 `TacGlobal` 与去重字符串字面量池
//! - 区分有符号与无符号整数除法/取模/右移/比较（如 `SDiv` vs `UDiv`、`Shr` vs `LShr`、`Slt` vs `Sltu`）
//! - 显式编码指针步长缩放、栈帧局部聚合体槽位（`AddrOfSlot`）、易失性 MMIO 访存（`VolatileLoad`/`VolatileStore`）与特权级指令（`Csr*`/`Ecall`/`InlineAsm`）

use std::collections::{HashMap, HashSet};
use std::fmt;

use crate::ast::{
    BinOp, Expr, ExprKind, FuncDecl, IntrinsicKind, Program, Stmt, SysType, UnaryOp, VarInit,
};
use crate::sema::{ResolvedGlobal, ResolvedGlobalInit, SemanticInfo};
use crate::{CompileError, ErrorStage};

/// 虚拟寄存器编号 / Virtual register identifier (`%0`, `%1`, ...).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct VReg(pub u32);

impl fmt::Display for VReg {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "%v{}", self.0)
    }
}

/// 栈帧局部内存槽编号（用于一维数组、结构体及被取地址 `&x` 的局部变量）/ Stack frame alloca slot ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SlotId(pub u32);

impl fmt::Display for SlotId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "$slot{}", self.0)
    }
}

/// 函数内基本块标号编号 / Basic block label identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LabelId(pub u32);

impl fmt::Display for LabelId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, ".L{}", self.0)
    }
}

/// 内存访存字节宽度 / Memory access byte width.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemWidth {
    /// 1 字节 (`lb` / `lbu` / `sb`)
    B1,
    /// 2 字节 (`lh` / `lhu` / `sh`)
    B2,
    /// 4 字节 (`lw` / `lwu` / `sw`)
    B4,
    /// 8 字节 (`ld` / `sd`)
    B8,
}

impl MemWidth {
    /// 返回字节数 / Size in bytes.
    pub const fn bytes(self) -> usize {
        match self {
            MemWidth::B1 => 1,
            MemWidth::B2 => 2,
            MemWidth::B4 => 4,
            MemWidth::B8 => 8,
        }
    }

    pub const fn suffix(self) -> &'static str {
        match self {
            MemWidth::B1 => "b1",
            MemWidth::B2 => "b2",
            MemWidth::B4 => "b4",
            MemWidth::B8 => "b8",
        }
    }
}

/// 标量位宽截断与符号扩展转换种类 / Explicit scalar cast operation kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CastKind {
    TruncU8,
    SextI8,
    TruncU16,
    SextI16,
    TruncU32,
    SextI32,
    Noop64,
}

impl CastKind {
    pub fn from_target_type(ty: &SysType) -> Self {
        match ty {
            SysType::U8 => CastKind::TruncU8,
            SysType::I8 => CastKind::SextI8,
            SysType::U16 => CastKind::TruncU16,
            SysType::I16 => CastKind::SextI16,
            SysType::U32 => CastKind::TruncU32,
            SysType::I32 => CastKind::SextI32,
            _ => CastKind::Noop64,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            CastKind::TruncU8 => "zext.u8",
            CastKind::SextI8 => "sext.i8",
            CastKind::TruncU16 => "zext.u16",
            CastKind::SextI16 => "sext.i16",
            CastKind::TruncU32 => "zext.u32",
            CastKind::SextI32 => "sext.i32",
            CastKind::Noop64 => "cast.64",
        }
    }
}

/// 三地址码操作数（虚拟寄存器或 64 位立即数常量）/ Three-address code operand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Operand {
    VReg(VReg),
    Const(i64),
}

impl fmt::Display for Operand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Operand::VReg(v) => write!(f, "{v}"),
            Operand::Const(c) => write!(f, "{c}"),
        }
    }
}

/// 三地址二元算术/逻辑/比较算子（显式区分有符号与无符号操作）/ TAC binary operators.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TacBinOp {
    Add,
    Sub,
    Mul,
    SDiv,
    UDiv,
    SRem,
    URem,
    And,
    Or,
    Xor,
    Shl,
    /// 算术右移 `sra`（有符号）
    Shr,
    /// 逻辑右移 `srl`（无符号）
    LShr,
    Eq,
    Ne,
    Slt,
    Sltu,
    Sle,
    Ule,
    Sgt,
    Ugt,
    Sge,
    Uge,
    /// RVA23 `Zbb` 有符号最小值 `min`
    SMin,
    /// RVA23 `Zbb` 无符号最小值 `minu`
    UMin,
    /// RVA23 `Zbb` 有符号最大值 `max`
    SMax,
    /// RVA23 `Zbb` 无符号最大值 `maxu`
    UMax,
    /// RVA23 `Zbs` 单比特置位 `bset` / `bseti`
    BSet,
    /// RVA23 `Zbs` 单比特清零 `bclr` / `bclri`
    BClr,
    /// RVA23 `Zbs` 单比特翻转 `binv` / `binvi`
    BInv,
    /// RVA23 `Zbs` 单比特提取 `bext` / `bexti`
    BExt,
}

impl TacBinOp {
    pub const fn mnemonic(self) -> &'static str {
        match self {
            TacBinOp::Add => "add",
            TacBinOp::Sub => "sub",
            TacBinOp::Mul => "mul",
            TacBinOp::SDiv => "sdiv",
            TacBinOp::UDiv => "udiv",
            TacBinOp::SRem => "srem",
            TacBinOp::URem => "urem",
            TacBinOp::And => "and",
            TacBinOp::Or => "or",
            TacBinOp::Xor => "xor",
            TacBinOp::Shl => "shl",
            TacBinOp::Shr => "ashr",
            TacBinOp::LShr => "lshr",
            TacBinOp::Eq => "eq",
            TacBinOp::Ne => "ne",
            TacBinOp::Slt => "slt",
            TacBinOp::Sltu => "sltu",
            TacBinOp::Sle => "sle",
            TacBinOp::Ule => "ule",
            TacBinOp::Sgt => "sgt",
            TacBinOp::Ugt => "ugt",
            TacBinOp::Sge => "sge",
            TacBinOp::Uge => "uge",
            TacBinOp::SMin => "smin",
            TacBinOp::UMin => "umin",
            TacBinOp::SMax => "smax",
            TacBinOp::UMax => "umax",
            TacBinOp::BSet => "bset",
            TacBinOp::BClr => "bclr",
            TacBinOp::BInv => "binv",
            TacBinOp::BExt => "bext",
        }
    }

    /// 是否满足交换律（用于 `-O3` 局部公共子表达式消除 CSE 规范化排序）
    pub const fn is_commutative(self) -> bool {
        matches!(
            self,
            TacBinOp::Add
                | TacBinOp::Mul
                | TacBinOp::And
                | TacBinOp::Or
                | TacBinOp::Xor
                | TacBinOp::Eq
                | TacBinOp::Ne
                | TacBinOp::SMin
                | TacBinOp::UMin
                | TacBinOp::SMax
                | TacBinOp::UMax
        )
    }
}

/// 三地址一元算子 / TAC unary operators.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TacUnaryOp {
    Neg,
    BitNot,
    LogNot,
    /// RVA23 `Zbb` `clz`
    Clz,
    /// RVA23 `Zbb` `ctz`
    Ctz,
    /// RVA23 `Zbb` `cpop`
    Cpop,
    /// RVA23 `Zbb` `rev8`
    Rev8,
    /// RVA23 `Zbb` `orc.b`
    OrcB,
}

impl TacUnaryOp {
    pub const fn mnemonic(self) -> &'static str {
        match self {
            TacUnaryOp::Neg => "neg",
            TacUnaryOp::BitNot => "not",
            TacUnaryOp::LogNot => "lnot",
            TacUnaryOp::Clz => "clz",
            TacUnaryOp::Ctz => "ctz",
            TacUnaryOp::Cpop => "cpop",
            TacUnaryOp::Rev8 => "rev8",
            TacUnaryOp::OrcB => "orc.b",
        }
    }
}

/// 三地址码指令枚举 / Three-Address Code instruction set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TacInstr {
    /// 赋值拷贝 `dst = src`
    Copy { dst: VReg, src: Operand },
    /// 二元运算 `dst = lhs op rhs`
    BinOp {
        dst: VReg,
        op: TacBinOp,
        lhs: Operand,
        rhs: Operand,
    },
    /// 一元运算 `dst = op src`
    UnaryOp {
        dst: VReg,
        op: TacUnaryOp,
        src: Operand,
    },
    /// 显式位宽截断/扩展 `dst = cast(src)`
    Cast {
        dst: VReg,
        kind: CastKind,
        src: Operand,
    },
    /// RVA23 `Zba` 移位累加寻址 `dst = base + (index << shift)` (`shift` in `1..=3` -> `sh1add`/`sh2add`/`sh3add`)
    ShNAdd {
        dst: VReg,
        shift: u8,
        index: Operand,
        base: Operand,
    },
    /// RVA23 `Zicond` 无分支条件选择 `dst = (cond != 0) ? then_val : else_val` (`czero.eqz` + `czero.nez` + `or`)
    Select {
        dst: VReg,
        cond: Operand,
        then_val: Operand,
        else_val: Operand,
    },
    /// 计算栈帧局部槽地址 `dst = &slot + offset`
    AddrOfSlot {
        dst: VReg,
        slot: SlotId,
        offset: i64,
    },
    /// 计算全局符号或字符串常量地址 `dst = &global + offset`
    AddrOfGlobal {
        dst: VReg,
        name: String,
        offset: i64,
    },
    /// 普通内存加载 `dst = *addr`
    Load {
        dst: VReg,
        addr: Operand,
        width: MemWidth,
        signed: bool,
    },
    /// 普通内存存储 `*addr = src`
    Store {
        addr: Operand,
        src: Operand,
        width: MemWidth,
    },
    /// 易失性 MMIO 读取（禁止死代码消除与重排）
    VolatileLoad {
        dst: VReg,
        addr: Operand,
        width: MemWidth,
        signed: bool,
    },
    /// 易失性 MMIO 写入（禁止死代码消除与重排）
    VolatileStore {
        addr: Operand,
        src: Operand,
        width: MemWidth,
    },
    /// 读取第 `index` 个函数入口形参到虚拟寄存器
    LoadParam { dst: VReg, index: usize },
    /// 基本块标号
    Label(LabelId),
    /// 无条件跳转 `goto target`
    Jump(LabelId),
    /// 条件为零跳转 `if cond == 0 goto target`
    BrZ { cond: Operand, target: LabelId },
    /// 条件非零跳转 `if cond != 0 goto target`
    BrNZ { cond: Operand, target: LabelId },
    /// 函数调用 `dst = call func(args...)`
    Call {
        dst: Option<VReg>,
        func: String,
        args: Vec<Operand>,
    },
    /// CSR 读取 `csrrs dst, csr, zero`
    CsrRead { dst: VReg, csr: u16 },
    /// CSR 写入 `csrrw dst/zero, csr, src`
    CsrWrite {
        dst: Option<VReg>,
        csr: u16,
        src: Operand,
    },
    /// CSR 置位 `csrrs dst/zero, csr, src`
    CsrSet {
        dst: Option<VReg>,
        csr: u16,
        src: Operand,
    },
    /// CSR 清位 `csrrc dst/zero, csr, src`
    CsrClear {
        dst: Option<VReg>,
        csr: u16,
        src: Operand,
    },
    /// 系统调用自陷 `ecall`（`a7 = sysno, a0.. = args -> a0`）
    Ecall {
        dst: Option<VReg>,
        sysno: Operand,
        args: Vec<Operand>,
    },
    /// 内联汇编透传 `asm("...")`
    InlineAsm(String),
    /// 函数返回 `return val`
    Return(Option<Operand>),
}

impl TacInstr {
    /// 返回该指令定义的虚拟寄存器（若有）/ Destination `VReg` defined by this instruction, if any.
    pub fn def_vreg(&self) -> Option<VReg> {
        match self {
            TacInstr::Copy { dst, .. }
            | TacInstr::BinOp { dst, .. }
            | TacInstr::UnaryOp { dst, .. }
            | TacInstr::Cast { dst, .. }
            | TacInstr::ShNAdd { dst, .. }
            | TacInstr::Select { dst, .. }
            | TacInstr::AddrOfSlot { dst, .. }
            | TacInstr::AddrOfGlobal { dst, .. }
            | TacInstr::Load { dst, .. }
            | TacInstr::VolatileLoad { dst, .. }
            | TacInstr::LoadParam { dst, .. }
            | TacInstr::CsrRead { dst, .. } => Some(*dst),
            TacInstr::Call { dst, .. }
            | TacInstr::CsrWrite { dst, .. }
            | TacInstr::CsrSet { dst, .. }
            | TacInstr::CsrClear { dst, .. }
            | TacInstr::Ecall { dst, .. } => *dst,
            _ => None,
        }
    }

    /// 该指令是否具有不可删除的外部副作用（禁止死代码消除）/ True if instruction has observable side effects.
    pub fn has_side_effects(&self) -> bool {
        matches!(
            self,
            TacInstr::Store { .. }
                | TacInstr::VolatileLoad { .. }
                | TacInstr::VolatileStore { .. }
                | TacInstr::Label(_)
                | TacInstr::Jump(_)
                | TacInstr::BrZ { .. }
                | TacInstr::BrNZ { .. }
                | TacInstr::Call { .. }
                | TacInstr::CsrRead { .. }
                | TacInstr::CsrWrite { .. }
                | TacInstr::CsrSet { .. }
                | TacInstr::CsrClear { .. }
                | TacInstr::Ecall { .. }
                | TacInstr::InlineAsm(_)
                | TacInstr::Return(_)
        )
    }
}

impl fmt::Display for TacInstr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TacInstr::Copy { dst, src } => write!(f, "    {dst} = copy {src}"),
            TacInstr::BinOp { dst, op, lhs, rhs } => {
                write!(f, "    {dst} = {} {lhs}, {rhs}", op.mnemonic())
            }
            TacInstr::UnaryOp { dst, op, src } => {
                write!(f, "    {dst} = {} {src}", op.mnemonic())
            }
            TacInstr::Cast { dst, kind, src } => {
                write!(f, "    {dst} = {} {src}", kind.name())
            }
            TacInstr::ShNAdd {
                dst,
                shift,
                index,
                base,
            } => {
                write!(f, "    {dst} = sh{shift}add {index}, {base}")
            }
            TacInstr::Select {
                dst,
                cond,
                then_val,
                else_val,
            } => {
                write!(f, "    {dst} = select {cond}, {then_val}, {else_val}")
            }
            TacInstr::AddrOfSlot { dst, slot, offset } => {
                if *offset == 0 {
                    write!(f, "    {dst} = addr_slot {slot}")
                } else {
                    write!(f, "    {dst} = addr_slot {slot} + {offset}")
                }
            }
            TacInstr::AddrOfGlobal { dst, name, offset } => {
                if *offset == 0 {
                    write!(f, "    {dst} = addr_global @{name}")
                } else {
                    write!(f, "    {dst} = addr_global @{name} + {offset}")
                }
            }
            TacInstr::Load {
                dst,
                addr,
                width,
                signed,
            } => {
                let sign_ch = if *signed { "s" } else { "u" };
                write!(f, "    {dst} = load.{}{sign_ch} [{addr}]", width.suffix())
            }
            TacInstr::Store { addr, src, width } => {
                write!(f, "    store.{} [{addr}], {src}", width.suffix())
            }
            TacInstr::VolatileLoad {
                dst,
                addr,
                width,
                signed,
            } => {
                let sign_ch = if *signed { "s" } else { "u" };
                write!(
                    f,
                    "    {dst} = mmio_load.{}{sign_ch} [{addr}]",
                    width.suffix()
                )
            }
            TacInstr::VolatileStore { addr, src, width } => {
                write!(f, "    mmio_store.{} [{addr}], {src}", width.suffix())
            }
            TacInstr::LoadParam { dst, index } => write!(f, "    {dst} = param #{index}"),
            TacInstr::Label(lbl) => write!(f, "  {lbl}:"),
            TacInstr::Jump(lbl) => write!(f, "    jump {lbl}"),
            TacInstr::BrZ { cond, target } => write!(f, "    brz {cond}, {target}"),
            TacInstr::BrNZ { cond, target } => write!(f, "    brnz {cond}, {target}"),
            TacInstr::Call { dst, func, args } => {
                let arg_str = args
                    .iter()
                    .map(|a| a.to_string())
                    .collect::<Vec<_>>()
                    .join(", ");
                if let Some(d) = dst {
                    write!(f, "    {d} = call @{func}({arg_str})")
                } else {
                    write!(f, "    call @{func}({arg_str})")
                }
            }
            TacInstr::CsrRead { dst, csr } => write!(f, "    {dst} = csr_read 0x{csr:03x}"),
            TacInstr::CsrWrite { dst, csr, src } => {
                if let Some(d) = dst {
                    write!(f, "    {d} = csr_write 0x{csr:03x}, {src}")
                } else {
                    write!(f, "    csr_write 0x{csr:03x}, {src}")
                }
            }
            TacInstr::CsrSet { dst, csr, src } => {
                if let Some(d) = dst {
                    write!(f, "    {d} = csr_set 0x{csr:03x}, {src}")
                } else {
                    write!(f, "    csr_set 0x{csr:03x}, {src}")
                }
            }
            TacInstr::CsrClear { dst, csr, src } => {
                if let Some(d) = dst {
                    write!(f, "    {d} = csr_clear 0x{csr:03x}, {src}")
                } else {
                    write!(f, "    csr_clear 0x{csr:03x}, {src}")
                }
            }
            TacInstr::Ecall { dst, sysno, args } => {
                let arg_str = args
                    .iter()
                    .map(|a| a.to_string())
                    .collect::<Vec<_>>()
                    .join(", ");
                if let Some(d) = dst {
                    write!(f, "    {d} = ecall({sysno}; {arg_str})")
                } else {
                    write!(f, "    ecall({sysno}; {arg_str})")
                }
            }
            TacInstr::InlineAsm(s) => write!(f, "    asm \"{s}\""),
            TacInstr::Return(Some(op)) => write!(f, "    ret {op}"),
            TacInstr::Return(None) => write!(f, "    ret"),
        }
    }
}

/// 栈帧局部槽元数据 / Stack-allocated local object slot description.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TacSlot {
    pub id: SlotId,
    pub name: String,
    pub size: usize,
    pub align: usize,
}

/// 单个函数的三地址码中间表示 / Three-Address Code IR for a single function.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TacFunc {
    pub name: String,
    pub params: Vec<(String, SysType)>,
    pub ret_ty: SysType,
    pub slots: Vec<TacSlot>,
    pub num_vregs: u32,
    pub instrs: Vec<TacInstr>,
}

/// 全局变量数据段项 / Global `.data` item in TAC program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TacGlobal {
    pub name: String,
    pub ty: SysType,
    pub size: usize,
    pub align: usize,
    pub init: TacGlobalInit,
}

/// 全局数据初始化内容 / Global `.data` initializer representation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TacGlobalInit {
    Zeroed,
    Scalar(i64),
    StringLabel(String),
    Array(Vec<i64>),
}

/// 只读字符串字面量池条目 / Pooled `.asciz` string literal entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TacStringLit {
    pub label: String,
    pub value: String,
}

/// 整个编译单元的三地址码程序 / Complete TAC IR module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TacProgram {
    pub functions: Vec<TacFunc>,
    pub globals: Vec<TacGlobal>,
    pub strings: Vec<TacStringLit>,
}

impl TacProgram {
    /// 统计所有函数中可执行三地址指令总数（不含 `Label` 伪标号）/ Count executable TAC instructions.
    pub fn instr_count(&self) -> usize {
        self.functions
            .iter()
            .map(|f| {
                f.instrs
                    .iter()
                    .filter(|i| !matches!(i, TacInstr::Label(_)))
                    .count()
            })
            .sum()
    }
}

impl fmt::Display for TacProgram {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for g in &self.globals {
            writeln!(f, "global @{}: {} ({}B)", g.name, g.ty, g.size)?;
        }
        for s in &self.strings {
            writeln!(f, "string @{}: {:?}", s.label, s.value)?;
        }
        if !self.globals.is_empty() || !self.strings.is_empty() {
            writeln!(f)?;
        }
        for func in &self.functions {
            let p_str = func
                .params
                .iter()
                .map(|(n, t)| format!("{n}: {t}"))
                .collect::<Vec<_>>()
                .join(", ");
            writeln!(f, "fn @{}({}) -> {} {{", func.name, p_str, func.ret_ty)?;
            for slot in &func.slots {
                writeln!(
                    f,
                    "  alloca {} ({}, size={}B, align={}B)",
                    slot.id, slot.name, slot.size, slot.align
                )?;
            }
            for ins in &func.instrs {
                writeln!(f, "{ins}")?;
            }
            writeln!(f, "}}\n")?;
        }
        Ok(())
    }
}

// ============================================================================
// AST -> TAC 降级实现 / AST-to-TAC Lowering Engine
// ============================================================================

#[derive(Clone)]
enum LocalBinding {
    VReg { vreg: VReg, ty: SysType },
    Slot { slot: SlotId, ty: SysType },
    Const(i64),
}

enum LVal {
    Var { vreg: VReg, ty: SysType },
    Mem { addr: Operand, ty: SysType },
}

struct IrBuilder<'a> {
    sema: &'a SemanticInfo,
    strings: Vec<TacStringLit>,
    string_map: HashMap<String, String>,
}

impl<'a> IrBuilder<'a> {
    fn new(sema: &'a SemanticInfo) -> Self {
        Self {
            sema,
            strings: Vec::new(),
            string_map: HashMap::new(),
        }
    }

    fn intern_string(&mut self, s: &str) -> String {
        if let Some(lbl) = self.string_map.get(s) {
            return lbl.clone();
        }
        let lbl = format!(".LC{}", self.strings.len());
        self.strings.push(TacStringLit {
            label: lbl.clone(),
            value: s.to_string(),
        });
        self.string_map.insert(s.to_string(), lbl.clone());
        lbl
    }

    fn lower_globals(&mut self, ordered: &[ResolvedGlobal]) -> Vec<TacGlobal> {
        let mut out = Vec::with_capacity(ordered.len());
        for g in ordered {
            let init = match &g.init {
                ResolvedGlobalInit::Zeroed => TacGlobalInit::Zeroed,
                ResolvedGlobalInit::Scalar(v) => TacGlobalInit::Scalar(*v),
                ResolvedGlobalInit::StringPtr(s) => {
                    let lbl = self.intern_string(s);
                    TacGlobalInit::StringLabel(lbl)
                }
                ResolvedGlobalInit::Array(vals) => TacGlobalInit::Array(vals.clone()),
            };
            out.push(TacGlobal {
                name: g.name.clone(),
                ty: g.ty.clone(),
                size: g.size,
                align: g.align,
                init,
            });
        }
        out
    }

    fn lower_func(&mut self, func: &FuncDecl) -> Result<TacFunc, CompileError> {
        let mut addr_taken = HashSet::new();
        for stmt in &func.body {
            collect_addr_taken_in_stmt(stmt, &mut addr_taken);
        }

        let mut fctx = FuncLowerCtx {
            builder: self,
            func_ret_ty: func.ret_ty.clone(),
            addr_taken,
            scopes: vec![HashMap::new()],
            slots: Vec::new(),
            instrs: Vec::new(),
            next_vreg: 0,
            next_label: 0,
            loop_stack: Vec::new(),
        };

        let mut params_meta = Vec::with_capacity(func.params.len());
        for (idx, p) in func.params.iter().enumerate() {
            let p_ty = p.ty.decay();
            params_meta.push((p.name.clone(), p_ty.clone()));
            let param_vreg = fctx.alloc_vreg();
            fctx.emit(TacInstr::LoadParam {
                dst: param_vreg,
                index: idx,
            });

            if fctx.addr_taken.contains(&p.name) {
                let sz = fctx.type_size(&p_ty)?;
                let al = fctx.type_align(&p_ty)?;
                let slot = fctx.alloc_slot(&p.name, sz, al);
                let addr_v = fctx.alloc_vreg();
                fctx.emit(TacInstr::AddrOfSlot {
                    dst: addr_v,
                    slot,
                    offset: 0,
                });
                let (w, _) = mem_access_spec(&p_ty);
                fctx.emit(TacInstr::Store {
                    addr: Operand::VReg(addr_v),
                    src: Operand::VReg(param_vreg),
                    width: w,
                });
                fctx.bind_local(p.name.clone(), LocalBinding::Slot { slot, ty: p_ty });
            } else {
                fctx.bind_local(
                    p.name.clone(),
                    LocalBinding::VReg {
                        vreg: param_vreg,
                        ty: p_ty,
                    },
                );
            }
        }

        for stmt in &func.body {
            fctx.lower_stmt(stmt)?;
        }

        // 若末尾缺少显式 `return`，补齐安全默认返回指令
        let ends_with_ret = matches!(fctx.instrs.last(), Some(TacInstr::Return(_)));
        if !ends_with_ret {
            if func.ret_ty == SysType::Void {
                fctx.emit(TacInstr::Return(None));
            } else {
                fctx.emit(TacInstr::Return(Some(Operand::Const(0))));
            }
        }

        Ok(TacFunc {
            name: func.name.clone(),
            params: params_meta,
            ret_ty: func.ret_ty.clone(),
            slots: fctx.slots,
            num_vregs: fctx.next_vreg,
            instrs: fctx.instrs,
        })
    }
}

fn common_arith_type(l_ty: &SysType, r_ty: &SysType) -> SysType {
    if l_ty.is_pointer() || r_ty.is_pointer() {
        return SysType::U64;
    }
    let rank = l_ty.int_rank().max(4).max(r_ty.int_rank().max(4));
    if rank >= 8 {
        if *l_ty == SysType::U64 || *r_ty == SysType::U64 {
            SysType::U64
        } else {
            SysType::I64
        }
    } else if *l_ty == SysType::U32 || *r_ty == SysType::U32 {
        SysType::U32
    } else {
        SysType::I32
    }
}

fn mem_access_spec(ty: &SysType) -> (MemWidth, bool) {
    match ty {
        SysType::I8 => (MemWidth::B1, true),
        SysType::U8 => (MemWidth::B1, false),
        SysType::I16 => (MemWidth::B2, true),
        SysType::U16 => (MemWidth::B2, false),
        SysType::I32 => (MemWidth::B4, true),
        SysType::U32 => (MemWidth::B4, false),
        _ => (MemWidth::B8, ty.is_signed()),
    }
}

/// 扫描函数体中所有被显式取地址 `&var` 的变量名
fn collect_addr_taken_in_stmt(stmt: &Stmt, set: &mut HashSet<String>) {
    match stmt {
        Stmt::Block(stmts, _) => {
            for s in stmts {
                collect_addr_taken_in_stmt(s, set);
            }
        }
        Stmt::VarDecl(decls, _) => {
            for d in decls {
                if let Some(init) = &d.init {
                    match init {
                        VarInit::Scalar(e) => collect_addr_taken_in_expr(e, set),
                        VarInit::ArrayList(es) => {
                            for e in es {
                                collect_addr_taken_in_expr(e, set);
                            }
                        }
                    }
                }
            }
        }
        Stmt::ConstDecl(_) | Stmt::Break(_) | Stmt::Continue(_) | Stmt::Empty(_) => {}
        Stmt::If {
            cond,
            then_branch,
            else_branch,
            ..
        } => {
            collect_addr_taken_in_expr(cond, set);
            collect_addr_taken_in_stmt(then_branch, set);
            if let Some(eb) = else_branch {
                collect_addr_taken_in_stmt(eb, set);
            }
        }
        Stmt::While { cond, body, .. } => {
            collect_addr_taken_in_expr(cond, set);
            collect_addr_taken_in_stmt(body, set);
        }
        Stmt::For {
            init,
            cond,
            step,
            body,
            ..
        } => {
            if let Some(i) = init {
                collect_addr_taken_in_stmt(i, set);
            }
            if let Some(c) = cond {
                collect_addr_taken_in_expr(c, set);
            }
            if let Some(s) = step {
                collect_addr_taken_in_expr(s, set);
            }
            collect_addr_taken_in_stmt(body, set);
        }
        Stmt::Return(Some(e), _) | Stmt::Expr(e) => collect_addr_taken_in_expr(e, set),
        Stmt::Return(None, _) => {}
    }
}

fn collect_addr_taken_in_expr(expr: &Expr, set: &mut HashSet<String>) {
    match &expr.kind {
        ExprKind::Unary {
            op: UnaryOp::AddrOf,
            expr: inner,
        } => {
            if let ExprKind::Ident(name) = &inner.kind {
                set.insert(name.clone());
            }
            collect_addr_taken_in_expr(inner, set);
        }
        ExprKind::Unary { expr: inner, .. }
        | ExprKind::PostIncDec { expr: inner, .. }
        | ExprKind::Cast { expr: inner, .. }
        | ExprKind::SizeofExpr(inner)
        | ExprKind::Field { base: inner, .. }
        | ExprKind::PtrField { base: inner, .. } => collect_addr_taken_in_expr(inner, set),
        ExprKind::Binary { lhs, rhs, .. }
        | ExprKind::Assign {
            target: lhs,
            value: rhs,
            ..
        }
        | ExprKind::Index {
            base: lhs,
            index: rhs,
        } => {
            collect_addr_taken_in_expr(lhs, set);
            collect_addr_taken_in_expr(rhs, set);
        }
        ExprKind::Ternary {
            cond,
            then_expr,
            else_expr,
        } => {
            collect_addr_taken_in_expr(cond, set);
            collect_addr_taken_in_expr(then_expr, set);
            collect_addr_taken_in_expr(else_expr, set);
        }
        ExprKind::Call { args, .. } | ExprKind::Intrinsic { args, .. } => {
            for a in args {
                collect_addr_taken_in_expr(a, set);
            }
        }
        ExprKind::IntLit(_)
        | ExprKind::CharLit(_)
        | ExprKind::StrLit(_)
        | ExprKind::Ident(_)
        | ExprKind::SizeofType(_) => {}
    }
}

struct FuncLowerCtx<'b, 'a> {
    builder: &'b mut IrBuilder<'a>,
    func_ret_ty: SysType,
    addr_taken: HashSet<String>,
    scopes: Vec<HashMap<String, LocalBinding>>,
    slots: Vec<TacSlot>,
    instrs: Vec<TacInstr>,
    next_vreg: u32,
    next_label: u32,
    /// `(continue_label, break_label)`
    loop_stack: Vec<(LabelId, LabelId)>,
}

impl<'b, 'a> FuncLowerCtx<'b, 'a> {
    fn alloc_vreg(&mut self) -> VReg {
        let id = self.next_vreg;
        self.next_vreg += 1;
        VReg(id)
    }

    fn alloc_label(&mut self) -> LabelId {
        let id = self.next_label;
        self.next_label += 1;
        LabelId(id)
    }

    fn alloc_slot(&mut self, name: &str, size: usize, align: usize) -> SlotId {
        let id = SlotId(self.slots.len() as u32);
        self.slots.push(TacSlot {
            id,
            name: name.to_string(),
            size: size.max(1),
            align: align.max(1),
        });
        id
    }

    fn emit(&mut self, instr: TacInstr) {
        self.instrs.push(instr);
    }

    fn bind_local(&mut self, name: String, binding: LocalBinding) {
        self.scopes
            .last_mut()
            .expect("active scope")
            .insert(name, binding);
    }

    fn lookup_local(&self, name: &str) -> Option<LocalBinding> {
        for scope in self.scopes.iter().rev() {
            if let Some(b) = scope.get(name) {
                return Some(b.clone());
            }
        }
        None
    }

    fn type_size(&self, ty: &SysType) -> Result<usize, CompileError> {
        self.builder.sema.size_of(ty).map_err(|m| CompileError {
            stage: ErrorStage::Ir,
            line: 1,
            col: 1,
            message: m,
        })
    }

    fn type_align(&self, ty: &SysType) -> Result<usize, CompileError> {
        self.builder.sema.align_of(ty).map_err(|m| CompileError {
            stage: ErrorStage::Ir,
            line: 1,
            col: 1,
            message: m,
        })
    }

    fn elem_stride(&self, ty: &SysType) -> Result<i64, CompileError> {
        self.builder
            .sema
            .elem_stride(ty)
            .map(|s| s as i64)
            .map_err(|m| CompileError {
                stage: ErrorStage::Ir,
                line: 1,
                col: 1,
                message: m,
            })
    }

    fn lower_stmt(&mut self, stmt: &Stmt) -> Result<(), CompileError> {
        match stmt {
            Stmt::Block(stmts, _) => {
                self.scopes.push(HashMap::new());
                for s in stmts {
                    self.lower_stmt(s)?;
                }
                self.scopes.pop();
                Ok(())
            }
            Stmt::Empty(_) => Ok(()),
            Stmt::ConstDecl(c) => {
                self.bind_local(c.name.clone(), LocalBinding::Const(c.value));
                Ok(())
            }
            Stmt::VarDecl(decls, _) => {
                for d in decls {
                    let needs_slot = matches!(d.ty, SysType::Array(_, _) | SysType::Struct(_))
                        || self.addr_taken.contains(&d.name);

                    if needs_slot {
                        let sz = self.type_size(&d.ty)?;
                        let al = self.type_align(&d.ty)?;
                        let slot = self.alloc_slot(&d.name, sz, al);
                        self.bind_local(
                            d.name.clone(),
                            LocalBinding::Slot {
                                slot,
                                ty: d.ty.clone(),
                            },
                        );

                        match &d.init {
                            None => {}
                            Some(VarInit::Scalar(expr)) => {
                                if let SysType::Struct(_) = &d.ty {
                                    let src_lval = self.lower_lvalue(expr)?;
                                    let LVal::Mem { addr: src_addr, .. } = src_lval else {
                                        unreachable!()
                                    };
                                    let dst_addr = self.alloc_vreg();
                                    self.emit(TacInstr::AddrOfSlot {
                                        dst: dst_addr,
                                        slot,
                                        offset: 0,
                                    });
                                    self.emit_memcpy(Operand::VReg(dst_addr), src_addr, sz, al);
                                } else {
                                    let val = self.lower_rvalue(expr)?;
                                    let val = self.coerce_scalar(val, &d.ty);
                                    let addr_v = self.alloc_vreg();
                                    self.emit(TacInstr::AddrOfSlot {
                                        dst: addr_v,
                                        slot,
                                        offset: 0,
                                    });
                                    let (w, _) = mem_access_spec(&d.ty);
                                    self.emit(TacInstr::Store {
                                        addr: Operand::VReg(addr_v),
                                        src: val,
                                        width: w,
                                    });
                                }
                            }
                            Some(VarInit::ArrayList(items)) => {
                                let SysType::Array(elem_ty, total_len) = &d.ty else {
                                    unreachable!()
                                };
                                let elem_sz = self.type_size(elem_ty)? as i64;
                                let (w, _) = mem_access_spec(elem_ty);
                                for i in 0..*total_len {
                                    let val = if i < items.len() {
                                        let v = self.lower_rvalue(&items[i])?;
                                        self.coerce_scalar(v, elem_ty)
                                    } else {
                                        Operand::Const(0)
                                    };
                                    let addr_v = self.alloc_vreg();
                                    self.emit(TacInstr::AddrOfSlot {
                                        dst: addr_v,
                                        slot,
                                        offset: (i as i64) * elem_sz,
                                    });
                                    self.emit(TacInstr::Store {
                                        addr: Operand::VReg(addr_v),
                                        src: val,
                                        width: w,
                                    });
                                }
                            }
                        }
                    } else {
                        let vreg = self.alloc_vreg();
                        let init_op = match &d.init {
                            Some(VarInit::Scalar(expr)) => {
                                let v = self.lower_rvalue(expr)?;
                                self.coerce_scalar(v, &d.ty)
                            }
                            _ => Operand::Const(0),
                        };
                        self.emit(TacInstr::Copy {
                            dst: vreg,
                            src: init_op,
                        });
                        self.bind_local(
                            d.name.clone(),
                            LocalBinding::VReg {
                                vreg,
                                ty: d.ty.clone(),
                            },
                        );
                    }
                }
                Ok(())
            }
            Stmt::If {
                cond,
                then_branch,
                else_branch,
                ..
            } => {
                let cond_op = self.lower_rvalue(cond)?;
                if let Some(else_stmt) = else_branch {
                    let lbl_else = self.alloc_label();
                    let lbl_end = self.alloc_label();
                    self.emit(TacInstr::BrZ {
                        cond: cond_op,
                        target: lbl_else,
                    });
                    self.lower_stmt(then_branch)?;
                    self.emit(TacInstr::Jump(lbl_end));
                    self.emit(TacInstr::Label(lbl_else));
                    self.lower_stmt(else_stmt)?;
                    self.emit(TacInstr::Label(lbl_end));
                } else {
                    let lbl_end = self.alloc_label();
                    self.emit(TacInstr::BrZ {
                        cond: cond_op,
                        target: lbl_end,
                    });
                    self.lower_stmt(then_branch)?;
                    self.emit(TacInstr::Label(lbl_end));
                }
                Ok(())
            }
            Stmt::While { cond, body, .. } => {
                let lbl_cond = self.alloc_label();
                let lbl_end = self.alloc_label();
                self.emit(TacInstr::Label(lbl_cond));
                let cond_op = self.lower_rvalue(cond)?;
                self.emit(TacInstr::BrZ {
                    cond: cond_op,
                    target: lbl_end,
                });
                self.loop_stack.push((lbl_cond, lbl_end));
                self.lower_stmt(body)?;
                self.loop_stack.pop();
                self.emit(TacInstr::Jump(lbl_cond));
                self.emit(TacInstr::Label(lbl_end));
                Ok(())
            }
            Stmt::For {
                init,
                cond,
                step,
                body,
                ..
            } => {
                self.scopes.push(HashMap::new());
                if let Some(init_stmt) = init {
                    self.lower_stmt(init_stmt)?;
                }
                let lbl_cond = self.alloc_label();
                let lbl_step = self.alloc_label();
                let lbl_end = self.alloc_label();

                self.emit(TacInstr::Label(lbl_cond));
                if let Some(c) = cond {
                    let c_op = self.lower_rvalue(c)?;
                    self.emit(TacInstr::BrZ {
                        cond: c_op,
                        target: lbl_end,
                    });
                }

                self.loop_stack.push((lbl_step, lbl_end));
                self.lower_stmt(body)?;
                self.loop_stack.pop();

                self.emit(TacInstr::Label(lbl_step));
                if let Some(s) = step {
                    self.lower_expr(s, false)?;
                }
                self.emit(TacInstr::Jump(lbl_cond));
                self.emit(TacInstr::Label(lbl_end));
                self.scopes.pop();
                Ok(())
            }
            Stmt::Break(_) => {
                let (_, brk) = *self.loop_stack.last().expect("sema verified loop");
                self.emit(TacInstr::Jump(brk));
                Ok(())
            }
            Stmt::Continue(_) => {
                let (cont, _) = *self.loop_stack.last().expect("sema verified loop");
                self.emit(TacInstr::Jump(cont));
                Ok(())
            }
            Stmt::Return(opt_expr, _) => {
                if let Some(e) = opt_expr {
                    let val = self.lower_rvalue(e)?;
                    let ret_ty = self.func_ret_ty.clone();
                    let val = self.coerce_scalar(val, &ret_ty);
                    self.emit(TacInstr::Return(Some(val)));
                } else {
                    self.emit(TacInstr::Return(None));
                }
                Ok(())
            }
            Stmt::Expr(e) => {
                self.lower_expr(e, false)?;
                Ok(())
            }
        }
    }

    fn emit_memcpy(&mut self, dst_addr: Operand, src_addr: Operand, bytes: usize, align: usize) {
        let mut offset = 0usize;
        while offset < bytes {
            let rem = bytes - offset;
            let width = if rem >= 8 && align >= 8 && (offset % 8 == 0) {
                MemWidth::B8
            } else if rem >= 4 && align >= 4 && (offset % 4 == 0) {
                MemWidth::B4
            } else if rem >= 2 && align >= 2 && (offset % 2 == 0) {
                MemWidth::B2
            } else {
                MemWidth::B1
            };
            let s_ptr = self.add_byte_offset(src_addr, offset as i64);
            let d_ptr = self.add_byte_offset(dst_addr, offset as i64);
            let tmp = self.alloc_vreg();
            self.emit(TacInstr::Load {
                dst: tmp,
                addr: s_ptr,
                width,
                signed: false,
            });
            self.emit(TacInstr::Store {
                addr: d_ptr,
                src: Operand::VReg(tmp),
                width,
            });
            offset += width.bytes();
        }
    }

    fn add_byte_offset(&mut self, base: Operand, offset: i64) -> Operand {
        if offset == 0 {
            return base;
        }
        let dst = self.alloc_vreg();
        self.emit(TacInstr::BinOp {
            dst,
            op: TacBinOp::Add,
            lhs: base,
            rhs: Operand::Const(offset),
        });
        Operand::VReg(dst)
    }

    fn coerce_scalar(&mut self, src: Operand, target_ty: &SysType) -> Operand {
        let kind = CastKind::from_target_type(target_ty);
        if kind == CastKind::Noop64 {
            return src;
        }
        if let Operand::Const(c) = src {
            let folded = match kind {
                CastKind::TruncU8 => (c as u8) as i64,
                CastKind::SextI8 => (c as i8) as i64,
                CastKind::TruncU16 => (c as u16) as i64,
                CastKind::SextI16 => (c as i16) as i64,
                CastKind::TruncU32 => (c as u32) as i64,
                CastKind::SextI32 => (c as i32) as i64,
                CastKind::Noop64 => c,
            };
            return Operand::Const(folded);
        }
        let dst = self.alloc_vreg();
        self.emit(TacInstr::Cast { dst, kind, src });
        Operand::VReg(dst)
    }

    fn lower_lvalue(&mut self, expr: &Expr) -> Result<LVal, CompileError> {
        match &expr.kind {
            ExprKind::Ident(name) => {
                if let Some(binding) = self.lookup_local(name) {
                    match binding {
                        LocalBinding::VReg { vreg, ty } => Ok(LVal::Var { vreg, ty }),
                        LocalBinding::Slot { slot, ty } => {
                            let dst = self.alloc_vreg();
                            self.emit(TacInstr::AddrOfSlot {
                                dst,
                                slot,
                                offset: 0,
                            });
                            Ok(LVal::Mem {
                                addr: Operand::VReg(dst),
                                ty,
                            })
                        }
                        LocalBinding::Const(_) => Err(CompileError {
                            stage: ErrorStage::Ir,
                            line: expr.span.line,
                            col: expr.span.col,
                            message: format!("constant `{name}` is not an lvalue"),
                        }),
                    }
                } else if let Some(g_ty) = self.builder.sema.globals.get(name).cloned() {
                    let dst = self.alloc_vreg();
                    self.emit(TacInstr::AddrOfGlobal {
                        dst,
                        name: name.clone(),
                        offset: 0,
                    });
                    Ok(LVal::Mem {
                        addr: Operand::VReg(dst),
                        ty: g_ty,
                    })
                } else {
                    Err(CompileError {
                        stage: ErrorStage::Ir,
                        line: expr.span.line,
                        col: expr.span.col,
                        message: format!("unresolved lvalue `{name}`"),
                    })
                }
            }
            ExprKind::Unary {
                op: UnaryOp::Deref,
                expr: inner,
            } => {
                let ptr_op = self.lower_rvalue(inner)?;
                Ok(LVal::Mem {
                    addr: ptr_op,
                    ty: expr.ty.clone(),
                })
            }
            ExprKind::Index { base, index } => {
                let base_addr = if matches!(base.ty, SysType::Array(_, _)) {
                    match self.lower_lvalue(base)? {
                        LVal::Mem { addr, .. } => addr,
                        LVal::Var { .. } => unreachable!("array always backed by memory"),
                    }
                } else {
                    self.lower_rvalue(base)?
                };
                let idx_op = self.lower_rvalue(index)?;
                let stride = self.elem_stride(&expr.ty)?;
                let scaled = if stride == 1 {
                    idx_op
                } else {
                    let mul_v = self.alloc_vreg();
                    self.emit(TacInstr::BinOp {
                        dst: mul_v,
                        op: TacBinOp::Mul,
                        lhs: idx_op,
                        rhs: Operand::Const(stride),
                    });
                    Operand::VReg(mul_v)
                };
                let elem_addr = self.alloc_vreg();
                self.emit(TacInstr::BinOp {
                    dst: elem_addr,
                    op: TacBinOp::Add,
                    lhs: base_addr,
                    rhs: scaled,
                });
                Ok(LVal::Mem {
                    addr: Operand::VReg(elem_addr),
                    ty: expr.ty.clone(),
                })
            }
            ExprKind::Field { base, field } => {
                let LVal::Mem {
                    addr: base_addr,
                    ty: SysType::Struct(sname),
                } = self.lower_lvalue(base)?
                else {
                    unreachable!("sema verified struct lvalue")
                };
                let layout = self
                    .builder
                    .sema
                    .structs
                    .get(&sname)
                    .expect("verified struct");
                let fl = layout.find_field(field).expect("verified field");
                let f_offset = fl.offset as i64;
                let f_ty = fl.ty.clone();
                let addr = self.add_byte_offset(base_addr, f_offset);
                Ok(LVal::Mem { addr, ty: f_ty })
            }
            ExprKind::PtrField { base, field } => {
                let base_addr = self.lower_rvalue(base)?;
                let SysType::Ptr(inner) = base.ty.decay() else {
                    unreachable!("sema verified struct pointer")
                };
                let SysType::Struct(sname) = *inner else {
                    unreachable!("sema verified struct pointer")
                };
                let layout = self
                    .builder
                    .sema
                    .structs
                    .get(&sname)
                    .expect("verified struct");
                let fl = layout.find_field(field).expect("verified field");
                let f_offset = fl.offset as i64;
                let f_ty = fl.ty.clone();
                let addr = self.add_byte_offset(base_addr, f_offset);
                Ok(LVal::Mem { addr, ty: f_ty })
            }
            _ => Err(CompileError {
                stage: ErrorStage::Ir,
                line: expr.span.line,
                col: expr.span.col,
                message: "expression is not an addressable lvalue".to_string(),
            }),
        }
    }

    fn read_lval(&mut self, lval: LVal) -> Operand {
        match lval {
            LVal::Var { vreg, .. } => Operand::VReg(vreg),
            LVal::Mem { addr, ty } => {
                // 数组表达式在右值上下文中退化为其首元素地址 `T*`
                if matches!(ty, SysType::Array(_, _)) {
                    return addr;
                }
                let dst = self.alloc_vreg();
                let (width, signed) = mem_access_spec(&ty);
                self.emit(TacInstr::Load {
                    dst,
                    addr,
                    width,
                    signed,
                });
                Operand::VReg(dst)
            }
        }
    }

    fn write_lval(&mut self, lval: &LVal, val: Operand) -> Operand {
        match lval {
            LVal::Var { vreg, ty } => {
                let coerced = self.coerce_scalar(val, ty);
                self.emit(TacInstr::Copy {
                    dst: *vreg,
                    src: coerced,
                });
                Operand::VReg(*vreg)
            }
            LVal::Mem { addr, ty } => {
                let coerced = self.coerce_scalar(val, ty);
                let (width, _) = mem_access_spec(ty);
                self.emit(TacInstr::Store {
                    addr: *addr,
                    src: coerced,
                    width,
                });
                coerced
            }
        }
    }

    fn lower_rvalue(&mut self, expr: &Expr) -> Result<Operand, CompileError> {
        Ok(self
            .lower_expr(expr, true)?
            .unwrap_or(Operand::Const(0)))
    }

    fn lower_expr(&mut self, expr: &Expr, need_val: bool) -> Result<Option<Operand>, CompileError> {
        match &expr.kind {
            ExprKind::IntLit(v) => Ok(Some(Operand::Const(*v as i64))),
            ExprKind::CharLit(c) => Ok(Some(Operand::Const(*c as i64))),
            ExprKind::StrLit(s) => {
                let lbl = self.builder.intern_string(s);
                let dst = self.alloc_vreg();
                self.emit(TacInstr::AddrOfGlobal {
                    dst,
                    name: lbl,
                    offset: 0,
                });
                Ok(Some(Operand::VReg(dst)))
            }
            ExprKind::SizeofType(ty) => {
                let sz = self.type_size(ty)?;
                Ok(Some(Operand::Const(sz as i64)))
            }
            ExprKind::SizeofExpr(inner) => {
                let sz = self.type_size(&inner.ty)?;
                Ok(Some(Operand::Const(sz as i64)))
            }
            ExprKind::Ident(name) => {
                if let Some(LocalBinding::Const(c)) = self.lookup_local(name) {
                    return Ok(Some(Operand::Const(c)));
                }
                if let Some(&c) = self.builder.sema.consts.get(name) {
                    return Ok(Some(Operand::Const(c)));
                }
                let lval = self.lower_lvalue(expr)?;
                Ok(Some(self.read_lval(lval)))
            }
            ExprKind::Index { .. } | ExprKind::Field { .. } | ExprKind::PtrField { .. } => {
                let lval = self.lower_lvalue(expr)?;
                Ok(Some(self.read_lval(lval)))
            }
            ExprKind::Cast { target_ty, expr: inner } => {
                let v = self.lower_rvalue(inner)?;
                if *target_ty == SysType::Void {
                    return Ok(None);
                }
                Ok(Some(self.coerce_scalar(v, target_ty)))
            }
            ExprKind::Unary { op, expr: inner } => match op {
                UnaryOp::Plus => Ok(Some(self.lower_rvalue(inner)?)),
                UnaryOp::Neg => {
                    let src = self.lower_rvalue(inner)?;
                    let dst = self.alloc_vreg();
                    self.emit(TacInstr::UnaryOp {
                        dst,
                        op: TacUnaryOp::Neg,
                        src,
                    });
                    let res = if expr.ty == SysType::U32 {
                        self.coerce_scalar(Operand::VReg(dst), &SysType::U32)
                    } else {
                        Operand::VReg(dst)
                    };
                    Ok(Some(res))
                }
                UnaryOp::BitNot => {
                    let src = self.lower_rvalue(inner)?;
                    let dst = self.alloc_vreg();
                    self.emit(TacInstr::UnaryOp {
                        dst,
                        op: TacUnaryOp::BitNot,
                        src,
                    });
                    let res = if matches!(expr.ty, SysType::U8 | SysType::U16 | SysType::U32) {
                        self.coerce_scalar(Operand::VReg(dst), &expr.ty)
                    } else {
                        Operand::VReg(dst)
                    };
                    Ok(Some(res))
                }
                UnaryOp::LogNot => {
                    let src = self.lower_rvalue(inner)?;
                    let dst = self.alloc_vreg();
                    self.emit(TacInstr::UnaryOp {
                        dst,
                        op: TacUnaryOp::LogNot,
                        src,
                    });
                    Ok(Some(Operand::VReg(dst)))
                }
                UnaryOp::Deref => {
                    let lval = self.lower_lvalue(expr)?;
                    Ok(Some(self.read_lval(lval)))
                }
                UnaryOp::AddrOf => {
                    let LVal::Mem { addr, .. } = self.lower_lvalue(inner)? else {
                        unreachable!("address-taken variables always occupy a memory slot")
                    };
                    Ok(Some(addr))
                }
                UnaryOp::PreInc | UnaryOp::PreDec => {
                    let lval = self.lower_lvalue(inner)?;
                    let old_val = self.read_lval(lval.clone_ref());
                    let step = if let SysType::Ptr(elem) = &inner.ty {
                        self.elem_stride(elem)?
                    } else {
                        1
                    };
                    let bop = if *op == UnaryOp::PreInc {
                        TacBinOp::Add
                    } else {
                        TacBinOp::Sub
                    };
                    let next_v = self.alloc_vreg();
                    self.emit(TacInstr::BinOp {
                        dst: next_v,
                        op: bop,
                        lhs: old_val,
                        rhs: Operand::Const(step),
                    });
                    let written = self.write_lval(&lval, Operand::VReg(next_v));
                    Ok(Some(written))
                }
            },
            ExprKind::PostIncDec { is_inc, expr: inner } => {
                let lval = self.lower_lvalue(inner)?;
                let old_val = self.read_lval(lval.clone_ref());
                let saved_old = if need_val {
                    let tmp = self.alloc_vreg();
                    self.emit(TacInstr::Copy {
                        dst: tmp,
                        src: old_val,
                    });
                    Some(Operand::VReg(tmp))
                } else {
                    None
                };
                let step = if let SysType::Ptr(elem) = &inner.ty {
                    self.elem_stride(elem)?
                } else {
                    1
                };
                let bop = if *is_inc {
                    TacBinOp::Add
                } else {
                    TacBinOp::Sub
                };
                let next_v = self.alloc_vreg();
                self.emit(TacInstr::BinOp {
                    dst: next_v,
                    op: bop,
                    lhs: old_val,
                    rhs: Operand::Const(step),
                });
                self.write_lval(&lval, Operand::VReg(next_v));
                Ok(saved_old)
            }
            ExprKind::Binary { op, lhs, rhs } => {
                let val = self.lower_binary(*op, lhs, rhs, &expr.ty)?;
                Ok(Some(val))
            }
            ExprKind::Ternary {
                cond,
                then_expr,
                else_expr,
            } => {
                let c_op = self.lower_rvalue(cond)?;
                let lbl_else = self.alloc_label();
                let lbl_end = self.alloc_label();
                let res = self.alloc_vreg();
                self.emit(TacInstr::BrZ {
                    cond: c_op,
                    target: lbl_else,
                });
                let t_val = self.lower_rvalue(then_expr)?;
                self.emit(TacInstr::Copy { dst: res, src: t_val });
                self.emit(TacInstr::Jump(lbl_end));
                self.emit(TacInstr::Label(lbl_else));
                let e_val = self.lower_rvalue(else_expr)?;
                self.emit(TacInstr::Copy { dst: res, src: e_val });
                self.emit(TacInstr::Label(lbl_end));
                Ok(Some(Operand::VReg(res)))
            }
            ExprKind::Assign { op, target, value } => {
                if op.compound_binop().is_none() {
                    if let SysType::Struct(_) = &target.ty {
                        let LVal::Mem { addr: dst_addr, .. } = self.lower_lvalue(target)? else {
                            unreachable!()
                        };
                        let LVal::Mem { addr: src_addr, .. } = self.lower_lvalue(value)? else {
                            unreachable!()
                        };
                        let sz = self.type_size(&target.ty)?;
                        let al = self.type_align(&target.ty)?;
                        self.emit_memcpy(dst_addr, src_addr, sz, al);
                        return Ok(None);
                    }
                    let rhs_op = self.lower_rvalue(value)?;
                    let lval = self.lower_lvalue(target)?;
                    let written = self.write_lval(&lval, rhs_op);
                    return Ok(Some(written));
                }

                let bop = op.compound_binop().unwrap();
                let lval = self.lower_lvalue(target)?;
                let cur_val = self.read_lval(lval.clone_ref());
                let rhs_val = self.lower_rvalue(value)?;

                let computed = if let SysType::Ptr(elem) = &target.ty {
                    let stride = self.elem_stride(elem)?;
                    let scaled = if stride == 1 {
                        rhs_val
                    } else {
                        let m = self.alloc_vreg();
                        self.emit(TacInstr::BinOp {
                            dst: m,
                            op: TacBinOp::Mul,
                            lhs: rhs_val,
                            rhs: Operand::Const(stride),
                        });
                        Operand::VReg(m)
                    };
                    let tac_op = if bop == BinOp::Add {
                        TacBinOp::Add
                    } else {
                        TacBinOp::Sub
                    };
                    let dst = self.alloc_vreg();
                    self.emit(TacInstr::BinOp {
                        dst,
                        op: tac_op,
                        lhs: cur_val,
                        rhs: scaled,
                    });
                    Operand::VReg(dst)
                } else {
                    self.emit_scalar_binop(bop, cur_val, &target.ty, rhs_val, &value.ty.decay())
                };

                let written = self.write_lval(&lval, computed);
                Ok(Some(written))
            }
            ExprKind::Call { name, args } => {
                let sig = self
                    .builder
                    .sema
                    .functions
                    .get(name)
                    .cloned()
                    .expect("sema checked callee");
                let mut lowered_args = Vec::with_capacity(args.len());
                for (arg, param_ty) in args.iter().zip(sig.params.iter()) {
                    let v = self.lower_rvalue(arg)?;
                    lowered_args.push(self.coerce_scalar(v, param_ty));
                }
                let dst = if expr.ty != SysType::Void && need_val {
                    Some(self.alloc_vreg())
                } else if expr.ty != SysType::Void {
                    // 即使调用结果未读取，也可省略目标寄存器
                    None
                } else {
                    None
                };
                self.emit(TacInstr::Call {
                    dst,
                    func: name.clone(),
                    args: lowered_args,
                });
                Ok(dst.map(Operand::VReg))
            }
            ExprKind::Intrinsic {
                kind,
                args,
                csr_imm,
                asm_template,
            } => self.lower_intrinsic(*kind, args, *csr_imm, asm_template.as_deref(), need_val),
        }
    }

    fn lower_binary(
        &mut self,
        op: BinOp,
        lhs: &Expr,
        rhs: &Expr,
        res_ty: &SysType,
    ) -> Result<Operand, CompileError> {
        // 短路求值：`&&` 与 `||`
        if op == BinOp::LogAnd {
            let res = self.alloc_vreg();
            let lbl_false = self.alloc_label();
            let lbl_end = self.alloc_label();
            let l_op = self.lower_rvalue(lhs)?;
            self.emit(TacInstr::BrZ {
                cond: l_op,
                target: lbl_false,
            });
            let r_op = self.lower_rvalue(rhs)?;
            self.emit(TacInstr::BrZ {
                cond: r_op,
                target: lbl_false,
            });
            self.emit(TacInstr::Copy {
                dst: res,
                src: Operand::Const(1),
            });
            self.emit(TacInstr::Jump(lbl_end));
            self.emit(TacInstr::Label(lbl_false));
            self.emit(TacInstr::Copy {
                dst: res,
                src: Operand::Const(0),
            });
            self.emit(TacInstr::Label(lbl_end));
            return Ok(Operand::VReg(res));
        }

        if op == BinOp::LogOr {
            let res = self.alloc_vreg();
            let lbl_true = self.alloc_label();
            let lbl_end = self.alloc_label();
            let l_op = self.lower_rvalue(lhs)?;
            self.emit(TacInstr::BrNZ {
                cond: l_op,
                target: lbl_true,
            });
            let r_op = self.lower_rvalue(rhs)?;
            self.emit(TacInstr::BrNZ {
                cond: r_op,
                target: lbl_true,
            });
            self.emit(TacInstr::Copy {
                dst: res,
                src: Operand::Const(0),
            });
            self.emit(TacInstr::Jump(lbl_end));
            self.emit(TacInstr::Label(lbl_true));
            self.emit(TacInstr::Copy {
                dst: res,
                src: Operand::Const(1),
            });
            self.emit(TacInstr::Label(lbl_end));
            return Ok(Operand::VReg(res));
        }

        let l_ty = lhs.ty.decay();
        let r_ty = rhs.ty.decay();
        let l_op = self.lower_rvalue(lhs)?;
        let r_op = self.lower_rvalue(rhs)?;

        // 指针算术缩放：`ptr + idx` / `idx + ptr` / `ptr - idx` / `ptr1 - ptr2`
        if op == BinOp::Add {
            if let SysType::Ptr(elem) = &l_ty {
                let stride = self.elem_stride(elem)?;
                let scaled = self.scale_index(r_op, stride);
                let dst = self.alloc_vreg();
                self.emit(TacInstr::BinOp {
                    dst,
                    op: TacBinOp::Add,
                    lhs: l_op,
                    rhs: scaled,
                });
                return Ok(Operand::VReg(dst));
            }
            if let SysType::Ptr(elem) = &r_ty {
                let stride = self.elem_stride(elem)?;
                let scaled = self.scale_index(l_op, stride);
                let dst = self.alloc_vreg();
                self.emit(TacInstr::BinOp {
                    dst,
                    op: TacBinOp::Add,
                    lhs: scaled,
                    rhs: r_op,
                });
                return Ok(Operand::VReg(dst));
            }
        }

        if op == BinOp::Sub {
            if let (SysType::Ptr(elem), true) = (&l_ty, r_ty.is_integer()) {
                let stride = self.elem_stride(elem)?;
                let scaled = self.scale_index(r_op, stride);
                let dst = self.alloc_vreg();
                self.emit(TacInstr::BinOp {
                    dst,
                    op: TacBinOp::Sub,
                    lhs: l_op,
                    rhs: scaled,
                });
                return Ok(Operand::VReg(dst));
            }
            if let (SysType::Ptr(elem), SysType::Ptr(_)) = (&l_ty, &r_ty) {
                let stride = self.elem_stride(elem)?;
                let raw_diff = self.alloc_vreg();
                self.emit(TacInstr::BinOp {
                    dst: raw_diff,
                    op: TacBinOp::Sub,
                    lhs: l_op,
                    rhs: r_op,
                });
                if stride <= 1 {
                    return Ok(Operand::VReg(raw_diff));
                }
                let elem_diff = self.alloc_vreg();
                self.emit(TacInstr::BinOp {
                    dst: elem_diff,
                    op: TacBinOp::SDiv,
                    lhs: Operand::VReg(raw_diff),
                    rhs: Operand::Const(stride),
                });
                return Ok(Operand::VReg(elem_diff));
            }
        }

        let _ = res_ty;
        Ok(self.emit_scalar_binop(op, l_op, &l_ty, r_op, &r_ty))
    }

    fn scale_index(&mut self, idx: Operand, stride: i64) -> Operand {
        if stride <= 1 {
            return idx;
        }
        let dst = self.alloc_vreg();
        self.emit(TacInstr::BinOp {
            dst,
            op: TacBinOp::Mul,
            lhs: idx,
            rhs: Operand::Const(stride),
        });
        Operand::VReg(dst)
    }

    fn emit_scalar_binop(
        &mut self,
        op: BinOp,
        mut l_op: Operand,
        l_ty: &SysType,
        mut r_op: Operand,
        r_ty: &SysType,
    ) -> Operand {
        if op == BinOp::Shl {
            let dst = self.alloc_vreg();
            self.emit(TacInstr::BinOp {
                dst,
                op: TacBinOp::Shl,
                lhs: l_op,
                rhs: r_op,
            });
            return if matches!(l_ty, SysType::U8 | SysType::U16 | SysType::U32) {
                self.coerce_scalar(Operand::VReg(dst), &SysType::U32)
            } else {
                Operand::VReg(dst)
            };
        }
        if op == BinOp::Shr {
            let dst = self.alloc_vreg();
            self.emit(TacInstr::BinOp {
                dst,
                op: if l_ty.is_unsigned() {
                    TacBinOp::LShr
                } else {
                    TacBinOp::Shr
                },
                lhs: l_op,
                rhs: r_op,
            });
            return Operand::VReg(dst);
        }

        let common_ty = common_arith_type(l_ty, r_ty);
        let is_unsigned = common_ty.is_unsigned();
        if common_ty == SysType::U32
            && !matches!(op, BinOp::Add | BinOp::Sub | BinOp::Mul)
        {
            if l_ty.is_signed() {
                l_op = self.coerce_scalar(l_op, &SysType::U32);
            }
            if r_ty.is_signed() {
                r_op = self.coerce_scalar(r_op, &SysType::U32);
            }
        }

        let tac_op = match op {
            BinOp::Add => TacBinOp::Add,
            BinOp::Sub => TacBinOp::Sub,
            BinOp::Mul => TacBinOp::Mul,
            BinOp::Div => {
                if is_unsigned {
                    TacBinOp::UDiv
                } else {
                    TacBinOp::SDiv
                }
            }
            BinOp::Rem => {
                if is_unsigned {
                    TacBinOp::URem
                } else {
                    TacBinOp::SRem
                }
            }
            BinOp::BitAnd => TacBinOp::And,
            BinOp::BitOr => TacBinOp::Or,
            BinOp::BitXor => TacBinOp::Xor,
            BinOp::Eq => TacBinOp::Eq,
            BinOp::Ne => TacBinOp::Ne,
            BinOp::Lt => {
                if is_unsigned {
                    TacBinOp::Sltu
                } else {
                    TacBinOp::Slt
                }
            }
            BinOp::Le => {
                if is_unsigned {
                    TacBinOp::Ule
                } else {
                    TacBinOp::Sle
                }
            }
            BinOp::Gt => {
                if is_unsigned {
                    TacBinOp::Ugt
                } else {
                    TacBinOp::Sgt
                }
            }
            BinOp::Ge => {
                if is_unsigned {
                    TacBinOp::Uge
                } else {
                    TacBinOp::Sge
                }
            }
            BinOp::Shl | BinOp::Shr => unreachable!("handled above"),
            BinOp::LogAnd | BinOp::LogOr => unreachable!("handled by short-circuit"),
        };

        let dst = self.alloc_vreg();
        self.emit(TacInstr::BinOp {
            dst,
            op: tac_op,
            lhs: l_op,
            rhs: r_op,
        });
        if common_ty == SysType::U32 && matches!(op, BinOp::Add | BinOp::Sub | BinOp::Mul) {
            self.coerce_scalar(Operand::VReg(dst), &SysType::U32)
        } else {
            Operand::VReg(dst)
        }
    }

    fn lower_intrinsic(
        &mut self,
        kind: IntrinsicKind,
        args: &[Expr],
        csr_imm: Option<u16>,
        asm_template: Option<&str>,
        need_val: bool,
    ) -> Result<Option<Operand>, CompileError> {
        match kind {
            IntrinsicKind::MmioRead8
            | IntrinsicKind::MmioRead16
            | IntrinsicKind::MmioRead32
            | IntrinsicKind::MmioRead64 => {
                let addr = self.lower_rvalue(&args[0])?;
                let width = match kind {
                    IntrinsicKind::MmioRead8 => MemWidth::B1,
                    IntrinsicKind::MmioRead16 => MemWidth::B2,
                    IntrinsicKind::MmioRead32 => MemWidth::B4,
                    IntrinsicKind::MmioRead64 => MemWidth::B8,
                    _ => unreachable!(),
                };
                let dst = self.alloc_vreg();
                self.emit(TacInstr::VolatileLoad {
                    dst,
                    addr,
                    width,
                    signed: false,
                });
                Ok(Some(Operand::VReg(dst)))
            }
            IntrinsicKind::MmioWrite8
            | IntrinsicKind::MmioWrite16
            | IntrinsicKind::MmioWrite32
            | IntrinsicKind::MmioWrite64 => {
                let addr = self.lower_rvalue(&args[0])?;
                let src = self.lower_rvalue(&args[1])?;
                let width = match kind {
                    IntrinsicKind::MmioWrite8 => MemWidth::B1,
                    IntrinsicKind::MmioWrite16 => MemWidth::B2,
                    IntrinsicKind::MmioWrite32 => MemWidth::B4,
                    IntrinsicKind::MmioWrite64 => MemWidth::B8,
                    _ => unreachable!(),
                };
                self.emit(TacInstr::VolatileStore { addr, src, width });
                Ok(None)
            }
            IntrinsicKind::CsrRead => {
                let csr = csr_imm.expect("sema resolved CSR immediate");
                let dst = self.alloc_vreg();
                self.emit(TacInstr::CsrRead { dst, csr });
                Ok(Some(Operand::VReg(dst)))
            }
            IntrinsicKind::CsrWrite => {
                let csr = csr_imm.expect("sema resolved CSR immediate");
                let src = self.lower_rvalue(&args[1])?;
                let dst = if need_val {
                    Some(self.alloc_vreg())
                } else {
                    None
                };
                self.emit(TacInstr::CsrWrite { dst, csr, src });
                Ok(dst.map(Operand::VReg))
            }
            IntrinsicKind::CsrSet => {
                let csr = csr_imm.expect("sema resolved CSR immediate");
                let src = self.lower_rvalue(&args[1])?;
                let dst = if need_val {
                    Some(self.alloc_vreg())
                } else {
                    None
                };
                self.emit(TacInstr::CsrSet { dst, csr, src });
                Ok(dst.map(Operand::VReg))
            }
            IntrinsicKind::CsrClear => {
                let csr = csr_imm.expect("sema resolved CSR immediate");
                let src = self.lower_rvalue(&args[1])?;
                let dst = if need_val {
                    Some(self.alloc_vreg())
                } else {
                    None
                };
                self.emit(TacInstr::CsrClear { dst, csr, src });
                Ok(dst.map(Operand::VReg))
            }
            IntrinsicKind::Ecall => {
                let sysno = self.lower_rvalue(&args[0])?;
                let mut call_args = Vec::with_capacity(args.len() - 1);
                for a in &args[1..] {
                    call_args.push(self.lower_rvalue(a)?);
                }
                let dst = if need_val {
                    Some(self.alloc_vreg())
                } else {
                    None
                };
                self.emit(TacInstr::Ecall {
                    dst,
                    sysno,
                    args: call_args,
                });
                Ok(dst.map(Operand::VReg))
            }
            IntrinsicKind::InlineAsm => {
                let tmpl = asm_template.unwrap_or("").to_string();
                self.emit(TacInstr::InlineAsm(tmpl));
                Ok(None)
            }
            IntrinsicKind::Clz
            | IntrinsicKind::Ctz
            | IntrinsicKind::Cpop
            | IntrinsicKind::Rev8
            | IntrinsicKind::OrcB => {
                let src = self.lower_rvalue(&args[0])?;
                let op = match kind {
                    IntrinsicKind::Clz => TacUnaryOp::Clz,
                    IntrinsicKind::Ctz => TacUnaryOp::Ctz,
                    IntrinsicKind::Cpop => TacUnaryOp::Cpop,
                    IntrinsicKind::Rev8 => TacUnaryOp::Rev8,
                    IntrinsicKind::OrcB => TacUnaryOp::OrcB,
                    _ => unreachable!(),
                };
                let dst = self.alloc_vreg();
                self.emit(TacInstr::UnaryOp { dst, op, src });
                Ok(Some(Operand::VReg(dst)))
            }
            IntrinsicKind::Min | IntrinsicKind::Max => {
                let l_ty = args[0].ty.decay();
                let r_ty = args[1].ty.decay();
                let mut l_op = self.lower_rvalue(&args[0])?;
                let mut r_op = self.lower_rvalue(&args[1])?;
                let common_ty = common_arith_type(&l_ty, &r_ty);
                let is_unsigned = common_ty.is_unsigned();
                if common_ty == SysType::U32 {
                    if l_ty.is_signed() {
                        l_op = self.coerce_scalar(l_op, &SysType::U32);
                    }
                    if r_ty.is_signed() {
                        r_op = self.coerce_scalar(r_op, &SysType::U32);
                    }
                }
                let op = match (kind, is_unsigned) {
                    (IntrinsicKind::Min, false) => TacBinOp::SMin,
                    (IntrinsicKind::Min, true) => TacBinOp::UMin,
                    (IntrinsicKind::Max, false) => TacBinOp::SMax,
                    (IntrinsicKind::Max, true) => TacBinOp::UMax,
                    _ => unreachable!(),
                };
                let dst = self.alloc_vreg();
                self.emit(TacInstr::BinOp {
                    dst,
                    op,
                    lhs: l_op,
                    rhs: r_op,
                });
                Ok(Some(Operand::VReg(dst)))
            }
            IntrinsicKind::Bset
            | IntrinsicKind::Bclr
            | IntrinsicKind::Binv
            | IntrinsicKind::Bext => {
                let x_op = self.lower_rvalue(&args[0])?;
                let bit_op = self.lower_rvalue(&args[1])?;
                let op = match kind {
                    IntrinsicKind::Bset => TacBinOp::BSet,
                    IntrinsicKind::Bclr => TacBinOp::BClr,
                    IntrinsicKind::Binv => TacBinOp::BInv,
                    IntrinsicKind::Bext => TacBinOp::BExt,
                    _ => unreachable!(),
                };
                let dst = self.alloc_vreg();
                self.emit(TacInstr::BinOp {
                    dst,
                    op,
                    lhs: x_op,
                    rhs: bit_op,
                });
                Ok(Some(Operand::VReg(dst)))
            }
        }
    }
}

impl LVal {
    fn clone_ref(&self) -> Self {
        match self {
            LVal::Var { vreg, ty } => LVal::Var {
                vreg: *vreg,
                ty: ty.clone(),
            },
            LVal::Mem { addr, ty } => LVal::Mem {
                addr: *addr,
                ty: ty.clone(),
            },
        }
    }
}

/// 将已完成类型检查的 `Program` 降级为 `TacProgram` 三地址中间表示。
/// Lower a semantically checked `Program` AST into a `TacProgram` IR module.
pub fn lower_program(program: &Program, sema: &SemanticInfo) -> Result<TacProgram, CompileError> {
    let mut builder = IrBuilder::new(sema);
    let globals = builder.lower_globals(&sema.ordered_globals);

    let mut functions = Vec::new();
    for func in &program.functions {
        if func.is_prototype {
            continue;
        }
        functions.push(builder.lower_func(func)?);
    }

    Ok(TacProgram {
        functions,
        globals,
        strings: builder.strings,
    })
}
