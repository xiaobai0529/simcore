//! Stage 4: RV64IMAC 汇编代码生成器 / RV64 Assembly Code Generator (`codegen.rs`)
//!
//! 将优化后的 `TacProgram` 翻译为符合 RISC-V LP64 / RV64 标准调用约定的可读汇编代码：
//! - 调用约定：`a0`..`a7` 传递前 8 个参数，`a0` 返回值，`ra` 保存返回地址，`s0` (`fp`) 作为帧指针，`sp` 严格保持 16 字节对齐
//! - 可选裸机启动头（`emit_boot_header = true`）：生成 `.section .text` 与 `_start:` 入口，初始化 `sp = stack_top`（默认 `0x8008_0000`），调用 `main`，返回后执行 `ebreak` 停机，使编译产物可直接加载至 `0x8000_0000` 裸机运行
//! - 标准伪指令与节指令：仅输出高可移植性的 `.section .text`, `.text`, `.data`, `.globl`, `.align`, `.asciz`, `.quad`, `.word`, `.byte` 及标准 RV64IM + Zicsr 指令集

use std::collections::{BTreeSet, HashMap};

use crate::ast::SysType;
use crate::ir::{
    CastKind, LabelId, MemWidth, Operand, SlotId, TacBinOp, TacFunc, TacGlobal, TacGlobalInit,
    TacInstr, TacProgram, TacStringLit, TacUnaryOp, VReg,
};
use crate::opt::peephole_optimize_asm;
use crate::{CompileError, CompileOptions, ErrorStage};

const fn align_up(val: usize, align: usize) -> usize {
    if align <= 1 {
        val
    } else {
        (val + align - 1) & !(align - 1)
    }
}

fn csr_symbolic_comment(csr: u16) -> &'static str {
    match csr {
        0x100 => " # sstatus",
        0x104 => " # sie",
        0x105 => " # stvec",
        0x140 => " # sscratch",
        0x141 => " # sepc",
        0x142 => " # scause",
        0x143 => " # stval",
        0x144 => " # sip",
        0x180 => " # satp",
        0x300 => " # mstatus",
        0x301 => " # misa",
        0x302 => " # medeleg",
        0x303 => " # mideleg",
        0x304 => " # mie",
        0x305 => " # mtvec",
        0x340 => " # mscratch",
        0x341 => " # mepc",
        0x342 => " # mcause",
        0x343 => " # mtval",
        0x344 => " # mip",
        0xB00 => " # mcycle",
        0xB02 => " # minstret",
        0xC00 => " # cycle",
        0xC01 => " # time",
        0xC02 => " # instret",
        0xF14 => " # mhartid",
        _ => "",
    }
}

fn format_imm(val: i64) -> String {
    if val >= 0x1000 {
        format!("0x{:x}", val as u64)
    } else if val < -0x1000 && val != i64::MIN {
        // 对于高位全 1 或无符号大地址（如 `0x8000000000000000`），输出无符号十六进制位模式
        format!("0x{:x}", val as u64)
    } else {
        format!("{val}")
    }
}

/// 单个函数的栈帧偏移布局表 / Per-function 16-byte aligned stack frame layout.
struct FrameLayout {
    frame_size: usize,
    slot_offsets: HashMap<SlotId, i64>,
    vreg_offsets: HashMap<VReg, i64>,
}

impl FrameLayout {
    fn compute(func: &TacFunc) -> Self {
        // `[s0 - 8 .. s0)` 保存 `ra`，`[s0 - 16 .. s0 - 8)` 保存旧 `s0`
        let mut cursor = 16usize;
        let mut slot_offsets = HashMap::new();

        for slot in &func.slots {
            let align = slot.align.max(8);
            let end = align_up(cursor + slot.size, align);
            slot_offsets.insert(slot.id, -(end as i64));
            cursor = end;
        }

        // 仅在指令流中实际出现的虚拟寄存器分配 8B 溢出槽（按编号排序保证确定性）
        let mut live_vregs = BTreeSet::new();
        for ins in &func.instrs {
            if let Some(d) = ins.def_vreg() {
                live_vregs.insert(d);
            }
            collect_operand_vregs(ins, &mut live_vregs);
        }

        let mut vreg_offsets = HashMap::new();
        for v in live_vregs {
            cursor = align_up(cursor, 8) + 8;
            vreg_offsets.insert(v, -(cursor as i64));
        }

        let frame_size = align_up(cursor, 16).max(16);
        Self {
            frame_size,
            slot_offsets,
            vreg_offsets,
        }
    }
}

fn collect_operand_vregs(ins: &TacInstr, set: &mut BTreeSet<VReg>) {
    let mut add = |op: &Operand| {
        if let Operand::VReg(v) = op {
            set.insert(*v);
        }
    };
    match ins {
        TacInstr::Copy { src, .. }
        | TacInstr::UnaryOp { src, .. }
        | TacInstr::Cast { src, .. }
        | TacInstr::CsrWrite { src, .. }
        | TacInstr::CsrSet { src, .. }
        | TacInstr::CsrClear { src, .. } => add(src),
        TacInstr::BinOp { lhs, rhs, .. } => {
            add(lhs);
            add(rhs);
        }
        TacInstr::ShNAdd { index, base, .. } => {
            add(index);
            add(base);
        }
        TacInstr::Select {
            cond,
            then_val,
            else_val,
            ..
        } => {
            add(cond);
            add(then_val);
            add(else_val);
        }
        TacInstr::Load { addr, .. } | TacInstr::VolatileLoad { addr, .. } => add(addr),
        TacInstr::Store { addr, src, .. } | TacInstr::VolatileStore { addr, src, .. } => {
            add(addr);
            add(src);
        }
        TacInstr::BrZ { cond, .. } | TacInstr::BrNZ { cond, .. } => add(cond),
        TacInstr::Call { args, .. } => {
            for a in args {
                add(a);
            }
        }
        TacInstr::Ecall { sysno, args, .. } => {
            add(sysno);
            for a in args {
                add(a);
            }
        }
        TacInstr::Return(Some(op)) => add(op),
        _ => {}
    }
}

struct FuncEmitter<'a> {
    func: &'a TacFunc,
    frame: FrameLayout,
    opt_level: u8,
    out: String,
    epilogue_label: String,
}

impl<'a> FuncEmitter<'a> {
    fn new(func: &'a TacFunc, opt_level: u8) -> Self {
        let frame = FrameLayout::compute(func);
        let epilogue_label = format!(".L_{}_epilogue", func.name);
        Self {
            func,
            frame,
            opt_level,
            out: String::new(),
            epilogue_label,
        }
    }

    fn emit_line(&mut self, s: impl AsRef<str>) {
        self.out.push_str("    ");
        self.out.push_str(s.as_ref());
        self.out.push('\n');
    }

    fn emit_raw(&mut self, s: impl AsRef<str>) {
        self.out.push_str(s.as_ref());
        self.out.push('\n');
    }

    fn fmt_label(&self, lbl: LabelId) -> String {
        format!(".L_{}_{}", self.func.name, lbl.0)
    }

    fn emit_frame_load_64(&mut self, rd: &str, offset: i64) {
        if (-2048..=2047).contains(&offset) {
            self.emit_line(format!("ld {rd}, {offset}(s0)"));
        } else {
            self.emit_line(format!("li t6, {offset}"));
            self.emit_line("add t6, s0, t6");
            self.emit_line(format!("ld {rd}, 0(t6)"));
        }
    }

    fn emit_frame_store_64(&mut self, rs: &str, offset: i64) {
        if (-2048..=2047).contains(&offset) {
            self.emit_line(format!("sd {rs}, {offset}(s0)"));
        } else {
            self.emit_line(format!("li t6, {offset}"));
            self.emit_line("add t6, s0, t6");
            self.emit_line(format!("sd {rs}, 0(t6)"));
        }
    }

    fn load_vreg(&mut self, v: VReg, rd: &str) {
        if let Some(&off) = self.frame.vreg_offsets.get(&v) {
            self.emit_frame_load_64(rd, off);
        } else {
            self.emit_line(format!("li {rd}, 0"));
        }
    }

    fn store_vreg(&mut self, rs: &str, v: VReg) {
        if let Some(&off) = self.frame.vreg_offsets.get(&v) {
            self.emit_frame_store_64(rs, off);
        }
    }

    fn load_operand(&mut self, op: Operand, rd: &str) {
        match op {
            Operand::VReg(v) => self.load_vreg(v, rd),
            Operand::Const(c) => self.emit_line(format!("li {rd}, {}", format_imm(c))),
        }
    }

    fn emit_function(mut self) -> Result<String, CompileError> {
        let fsize = self.frame.frame_size as i64;
        self.emit_raw(format!(".globl {}", self.func.name));
        self.emit_raw(format!("{}:", self.func.name));

        // 函数序言（Prologue）：分配 16 字节对齐栈帧并保存 `ra` 与 `s0`
        if fsize <= 2032 {
            self.emit_line(format!("addi sp, sp, -{fsize}"));
            self.emit_line(format!("sd ra, {}(sp)", fsize - 8));
            self.emit_line(format!("sd s0, {}(sp)", fsize - 16));
            self.emit_line(format!("addi s0, sp, {fsize}"));
        } else {
            self.emit_line("mv t5, s0");
            self.emit_line(format!("li t6, {fsize}"));
            self.emit_line("sub sp, sp, t6");
            self.emit_line("add s0, sp, t6");
            self.emit_line("sd ra, -8(s0)");
            self.emit_line("sd t5, -16(s0)");
        }

        for ins in &self.func.instrs {
            self.emit_instr(ins)?;
        }

        // 统一函数尾声（Epilogue）：恢复 `ra`, `s0`, `sp` 并执行 `ret`
        self.emit_raw(format!("{}:", self.epilogue_label));
        self.emit_line("ld ra, -8(s0)");
        if fsize <= 2032 {
            self.emit_line("ld s0, -16(s0)");
            self.emit_line(format!("addi sp, sp, {fsize}"));
        } else {
            self.emit_line("mv t6, s0");
            self.emit_line("ld s0, -16(s0)");
            self.emit_line("mv sp, t6");
        }
        self.emit_line("ret");

        Ok(self.out)
    }

    fn emit_instr(&mut self, ins: &TacInstr) -> Result<(), CompileError> {
        match ins {
            TacInstr::LoadParam { dst, index } => {
                if *index < 8 {
                    let arg_reg = format!("a{index}");
                    self.store_vreg(&arg_reg, *dst);
                } else {
                    let caller_off = ((*index - 8) * 8) as i64;
                    self.emit_frame_load_64("t0", caller_off);
                    self.store_vreg("t0", *dst);
                }
            }
            TacInstr::Copy { dst, src } => {
                self.load_operand(*src, "t0");
                self.store_vreg("t0", *dst);
            }
            TacInstr::AddrOfSlot { dst, slot, offset } => {
                let base_off = self.frame.slot_offsets.get(slot).copied().ok_or_else(|| {
                    CompileError {
                        stage: ErrorStage::Codegen,
                        line: 1,
                        col: 1,
                        message: format!("missing frame offset for {slot}"),
                    }
                })?;
                let total_off = base_off.wrapping_add(*offset);
                if (-2048..=2047).contains(&total_off) {
                    self.emit_line(format!("addi t0, s0, {total_off}"));
                } else {
                    self.emit_line(format!("li t0, {total_off}"));
                    self.emit_line("add t0, s0, t0");
                }
                self.store_vreg("t0", *dst);
            }
            TacInstr::AddrOfGlobal { dst, name, offset } => {
                self.emit_line(format!("la t0, {name}"));
                if *offset != 0 {
                    if (-2048..=2047).contains(offset) {
                        self.emit_line(format!("addi t0, t0, {offset}"));
                    } else {
                        self.emit_line(format!("li t1, {}", format_imm(*offset)));
                        self.emit_line("add t0, t0, t1");
                    }
                }
                self.store_vreg("t0", *dst);
            }
            TacInstr::UnaryOp { dst, op, src } => {
                self.load_operand(*src, "t0");
                match op {
                    TacUnaryOp::Neg => self.emit_line("sub t0, zero, t0"),
                    TacUnaryOp::BitNot => self.emit_line("xori t0, t0, -1"),
                    TacUnaryOp::LogNot => self.emit_line("sltiu t0, t0, 1"),
                    TacUnaryOp::Clz => self.emit_line("clz t0, t0"),
                    TacUnaryOp::Ctz => self.emit_line("ctz t0, t0"),
                    TacUnaryOp::Cpop => self.emit_line("cpop t0, t0"),
                    TacUnaryOp::Rev8 => self.emit_line("rev8 t0, t0"),
                    TacUnaryOp::OrcB => self.emit_line("orc.b t0, t0"),
                }
                self.store_vreg("t0", *dst);
            }
            TacInstr::ShNAdd {
                dst,
                shift,
                index,
                base,
            } => {
                self.load_operand(*index, "t0");
                self.load_operand(*base, "t1");
                self.emit_line(format!("sh{shift}add t0, t0, t1"));
                self.store_vreg("t0", *dst);
            }
            TacInstr::Select {
                dst,
                cond,
                then_val,
                else_val,
            } => {
                self.load_operand(*then_val, "t0");
                self.load_operand(*else_val, "t1");
                self.load_operand(*cond, "t2");
                self.emit_line("czero.eqz t0, t0, t2");
                self.emit_line("czero.nez t1, t1, t2");
                self.emit_line("or t0, t0, t1");
                self.store_vreg("t0", *dst);
            }
            TacInstr::Cast { dst, kind, src } => {
                self.load_operand(*src, "t0");
                match kind {
                    CastKind::TruncU8 => self.emit_line("andi t0, t0, 255"),
                    CastKind::SextI8 => {
                        self.emit_line("slli t0, t0, 56");
                        self.emit_line("srai t0, t0, 56");
                    }
                    CastKind::TruncU16 => {
                        self.emit_line("slli t0, t0, 48");
                        self.emit_line("srli t0, t0, 48");
                    }
                    CastKind::SextI16 => {
                        self.emit_line("slli t0, t0, 48");
                        self.emit_line("srai t0, t0, 48");
                    }
                    CastKind::TruncU32 => {
                        self.emit_line("slli t0, t0, 32");
                        self.emit_line("srli t0, t0, 32");
                    }
                    CastKind::SextI32 => {
                        self.emit_line("addiw t0, t0, 0");
                    }
                    CastKind::Noop64 => {}
                }
                self.store_vreg("t0", *dst);
            }
            TacInstr::BinOp {
                dst,
                op: op @ (TacBinOp::BSet | TacBinOp::BClr | TacBinOp::BInv | TacBinOp::BExt),
                lhs,
                rhs,
            } => {
                self.load_operand(*lhs, "t0");
                if self.opt_level >= 3 {
                    if let Operand::Const(c) = *rhs {
                        let sh = c & 63;
                        let mnem = match op {
                            TacBinOp::BSet => "bseti",
                            TacBinOp::BClr => "bclri",
                            TacBinOp::BInv => "binvi",
                            TacBinOp::BExt => "bexti",
                            _ => unreachable!(),
                        };
                        self.emit_line(format!("{mnem} t0, t0, {sh}"));
                    } else {
                        self.load_operand(*rhs, "t1");
                        let mnem = match op {
                            TacBinOp::BSet => "bset",
                            TacBinOp::BClr => "bclr",
                            TacBinOp::BInv => "binv",
                            TacBinOp::BExt => "bext",
                            _ => unreachable!(),
                        };
                        self.emit_line(format!("{mnem} t0, t0, t1"));
                    }
                } else if let Operand::Const(c) = *rhs {
                    let sh = (c & 63) as u32;
                    let mask = (1u64 << sh) as i64;
                    match op {
                        TacBinOp::BSet => {
                            self.emit_line(format!("li t1, {}", format_imm(mask)));
                            self.emit_line("or t0, t0, t1");
                        }
                        TacBinOp::BClr => {
                            self.emit_line(format!("li t1, {}", format_imm(!mask)));
                            self.emit_line("and t0, t0, t1");
                        }
                        TacBinOp::BInv => {
                            self.emit_line(format!("li t1, {}", format_imm(mask)));
                            self.emit_line("xor t0, t0, t1");
                        }
                        TacBinOp::BExt => {
                            if sh > 0 {
                                self.emit_line(format!("srli t0, t0, {sh}"));
                            }
                            self.emit_line("andi t0, t0, 1");
                        }
                        _ => unreachable!(),
                    }
                } else {
                    self.load_operand(*rhs, "t1");
                    match op {
                        TacBinOp::BSet => {
                            self.emit_line("li t2, 1");
                            self.emit_line("sll t1, t2, t1");
                            self.emit_line("or t0, t0, t1");
                        }
                        TacBinOp::BClr => {
                            self.emit_line("li t2, 1");
                            self.emit_line("sll t1, t2, t1");
                            self.emit_line("xori t1, t1, -1");
                            self.emit_line("and t0, t0, t1");
                        }
                        TacBinOp::BInv => {
                            self.emit_line("li t2, 1");
                            self.emit_line("sll t1, t2, t1");
                            self.emit_line("xor t0, t0, t1");
                        }
                        TacBinOp::BExt => {
                            self.emit_line("srl t0, t0, t1");
                            self.emit_line("andi t0, t0, 1");
                        }
                        _ => unreachable!(),
                    }
                }
                self.store_vreg("t0", *dst);
            }
            TacInstr::BinOp { dst, op, lhs, rhs } => {
                self.load_operand(*lhs, "t0");
                self.load_operand(*rhs, "t1");
                match op {
                    TacBinOp::Add => self.emit_line("add t0, t0, t1"),
                    TacBinOp::Sub => self.emit_line("sub t0, t0, t1"),
                    TacBinOp::Mul => self.emit_line("mul t0, t0, t1"),
                    TacBinOp::SDiv => self.emit_line("div t0, t0, t1"),
                    TacBinOp::UDiv => self.emit_line("divu t0, t0, t1"),
                    TacBinOp::SRem => self.emit_line("rem t0, t0, t1"),
                    TacBinOp::URem => self.emit_line("remu t0, t0, t1"),
                    TacBinOp::And => self.emit_line("and t0, t0, t1"),
                    TacBinOp::Or => self.emit_line("or t0, t0, t1"),
                    TacBinOp::Xor => self.emit_line("xor t0, t0, t1"),
                    TacBinOp::Shl => self.emit_line("sll t0, t0, t1"),
                    TacBinOp::Shr => self.emit_line("sra t0, t0, t1"),
                    TacBinOp::LShr => self.emit_line("srl t0, t0, t1"),
                    TacBinOp::Eq => {
                        self.emit_line("sub t0, t0, t1");
                        self.emit_line("sltiu t0, t0, 1");
                    }
                    TacBinOp::Ne => {
                        self.emit_line("sub t0, t0, t1");
                        self.emit_line("sltu t0, zero, t0");
                    }
                    TacBinOp::Slt => self.emit_line("slt t0, t0, t1"),
                    TacBinOp::Sltu => self.emit_line("sltu t0, t0, t1"),
                    TacBinOp::Sgt => self.emit_line("slt t0, t1, t0"),
                    TacBinOp::Ugt => self.emit_line("sltu t0, t1, t0"),
                    TacBinOp::Sle => {
                        self.emit_line("slt t0, t1, t0");
                        self.emit_line("xori t0, t0, 1");
                    }
                    TacBinOp::Ule => {
                        self.emit_line("sltu t0, t1, t0");
                        self.emit_line("xori t0, t0, 1");
                    }
                    TacBinOp::Sge => {
                        self.emit_line("slt t0, t0, t1");
                        self.emit_line("xori t0, t0, 1");
                    }
                    TacBinOp::Uge => {
                        self.emit_line("sltu t0, t0, t1");
                        self.emit_line("xori t0, t0, 1");
                    }
                    TacBinOp::SMin => self.emit_line("min t0, t0, t1"),
                    TacBinOp::UMin => self.emit_line("minu t0, t0, t1"),
                    TacBinOp::SMax => self.emit_line("max t0, t0, t1"),
                    TacBinOp::UMax => self.emit_line("maxu t0, t0, t1"),
                    TacBinOp::BSet | TacBinOp::BClr | TacBinOp::BInv | TacBinOp::BExt => {
                        unreachable!("handled by dedicated Zbs arm")
                    }
                }
                self.store_vreg("t0", *dst);
            }
            TacInstr::Load {
                dst,
                addr,
                width,
                signed,
            }
            | TacInstr::VolatileLoad {
                dst,
                addr,
                width,
                signed,
            } => {
                self.load_operand(*addr, "t1");
                let mnem = match (width, signed) {
                    (MemWidth::B1, false) => "lbu",
                    (MemWidth::B1, true) => "lb",
                    (MemWidth::B2, false) => "lhu",
                    (MemWidth::B2, true) => "lh",
                    (MemWidth::B4, false) => "lwu",
                    (MemWidth::B4, true) => "lw",
                    (MemWidth::B8, _) => "ld",
                };
                self.emit_line(format!("{mnem} t0, 0(t1)"));
                self.store_vreg("t0", *dst);
            }
            TacInstr::Store { addr, src, width }
            | TacInstr::VolatileStore { addr, src, width } => {
                self.load_operand(*addr, "t1");
                let val_reg = if *src == Operand::Const(0) {
                    "zero"
                } else {
                    self.load_operand(*src, "t0");
                    "t0"
                };
                let mnem = match width {
                    MemWidth::B1 => "sb",
                    MemWidth::B2 => "sh",
                    MemWidth::B4 => "sw",
                    MemWidth::B8 => "sd",
                };
                self.emit_line(format!("{mnem} {val_reg}, 0(t1)"));
            }
            TacInstr::Label(lbl) => {
                let s = self.fmt_label(*lbl);
                self.emit_raw(format!("{s}:"));
            }
            TacInstr::Jump(lbl) => {
                let s = self.fmt_label(*lbl);
                self.emit_line(format!("j {s}"));
            }
            TacInstr::BrZ { cond, target } => {
                self.load_operand(*cond, "t0");
                let s = self.fmt_label(*target);
                self.emit_line(format!("beq t0, zero, {s}"));
            }
            TacInstr::BrNZ { cond, target } => {
                self.load_operand(*cond, "t0");
                let s = self.fmt_label(*target);
                self.emit_line(format!("bne t0, zero, {s}"));
            }
            TacInstr::Call { dst, func, args } => {
                let extra = args.len().saturating_sub(8);
                let stack_arg_bytes = align_up(extra * 8, 16);
                if stack_arg_bytes > 0 {
                    self.emit_line(format!("addi sp, sp, -{stack_arg_bytes}"));
                    for (k, arg) in args[8..].iter().enumerate() {
                        self.load_operand(*arg, "t0");
                        self.emit_line(format!("sd t0, {}(sp)", k * 8));
                    }
                }
                for (i, arg) in args.iter().take(8).enumerate() {
                    let reg = format!("a{i}");
                    self.load_operand(*arg, &reg);
                }
                self.emit_line(format!("jal ra, {func}"));
                if stack_arg_bytes > 0 {
                    self.emit_line(format!("addi sp, sp, {stack_arg_bytes}"));
                }
                if let Some(d) = dst {
                    self.store_vreg("a0", *d);
                }
            }
            TacInstr::CsrRead { dst, csr } => {
                let note = csr_symbolic_comment(*csr);
                self.emit_line(format!("csrrs t0, 0x{csr:03x}, zero{note}"));
                self.store_vreg("t0", *dst);
            }
            TacInstr::CsrWrite { dst, csr, src } => {
                let note = csr_symbolic_comment(*csr);
                self.load_operand(*src, "t0");
                if let Some(d) = dst {
                    self.emit_line(format!("csrrw t0, 0x{csr:03x}, t0{note}"));
                    self.store_vreg("t0", *d);
                } else {
                    self.emit_line(format!("csrrw zero, 0x{csr:03x}, t0{note}"));
                }
            }
            TacInstr::CsrSet { dst, csr, src } => {
                let note = csr_symbolic_comment(*csr);
                self.load_operand(*src, "t0");
                if let Some(d) = dst {
                    self.emit_line(format!("csrrs t0, 0x{csr:03x}, t0{note}"));
                    self.store_vreg("t0", *d);
                } else {
                    self.emit_line(format!("csrrs zero, 0x{csr:03x}, t0{note}"));
                }
            }
            TacInstr::CsrClear { dst, csr, src } => {
                let note = csr_symbolic_comment(*csr);
                self.load_operand(*src, "t0");
                if let Some(d) = dst {
                    self.emit_line(format!("csrrc t0, 0x{csr:03x}, t0{note}"));
                    self.store_vreg("t0", *d);
                } else {
                    self.emit_line(format!("csrrc zero, 0x{csr:03x}, t0{note}"));
                }
            }
            TacInstr::Ecall { dst, sysno, args } => {
                for (i, arg) in args.iter().enumerate() {
                    let reg = format!("a{i}");
                    self.load_operand(*arg, &reg);
                }
                self.load_operand(*sysno, "a7");
                self.emit_line("ecall");
                if let Some(d) = dst {
                    self.store_vreg("a0", *d);
                }
            }
            TacInstr::InlineAsm(template) => {
                for raw_line in template.split(['\n', ';']) {
                    let trimmed = raw_line.trim();
                    if !trimmed.is_empty() {
                        self.emit_line(trimmed);
                    }
                }
            }
            TacInstr::Return(opt_val) => {
                if let Some(val) = opt_val {
                    self.load_operand(*val, "t0");
                    self.emit_line("mv a0, t0");
                }
                let ep = self.epilogue_label.clone();
                self.emit_line(format!("j {ep}"));
            }
        }
        Ok(())
    }
}

fn emit_data_section(globals: &[TacGlobal], strings: &[TacStringLit], out: &mut String) {
    if globals.is_empty() && strings.is_empty() {
        return;
    }

    out.push_str("\n.data\n");

    for g in globals {
        let p2_align = match g.align {
            8.. => 3,
            4..=7 => 2,
            2..=3 => 1,
            _ => 0,
        };
        if p2_align > 0 {
            out.push_str(&format!(".align {p2_align}\n"));
        }
        out.push_str(&format!(".globl {}\n{}:\n", g.name, g.name));

        match &g.init {
            TacGlobalInit::Scalar(v) => match g.size {
                1 => out.push_str(&format!("    .byte {}\n", (*v as u8) as i32)),
                2 => {
                    let bytes = (*v as u16).to_le_bytes();
                    out.push_str(&format!("    .byte {}\n    .byte {}\n", bytes[0], bytes[1]));
                }
                4 => out.push_str(&format!("    .word {}\n", *v as i32)),
                _ => out.push_str(&format!("    .quad {}\n", *v)),
            },
            TacGlobalInit::StringLabel(lbl) => {
                out.push_str(&format!("    .quad {lbl}\n"));
            }
            TacGlobalInit::Array(vals) => {
                let SysType::Array(elem_ty, _) = &g.ty else {
                    unreachable!()
                };
                for &v in vals {
                    match elem_ty.as_ref() {
                        SysType::I8 | SysType::U8 => {
                            out.push_str(&format!("    .byte {}\n", (v as u8) as i32));
                        }
                        SysType::I16 | SysType::U16 => {
                            let bytes = (v as u16).to_le_bytes();
                            out.push_str(&format!(
                                "    .byte {}\n    .byte {}\n",
                                bytes[0], bytes[1]
                            ));
                        }
                        SysType::I32 | SysType::U32 => {
                            out.push_str(&format!("    .word {}\n", v as i32));
                        }
                        _ => {
                            out.push_str(&format!("    .quad {v}\n"));
                        }
                    }
                }
            }
            TacGlobalInit::Zeroed => {
                let mut rem = g.size;
                while rem >= 8 {
                    out.push_str("    .quad 0\n");
                    rem -= 8;
                }
                while rem >= 4 {
                    out.push_str("    .word 0\n");
                    rem -= 4;
                }
                while rem > 0 {
                    out.push_str("    .byte 0\n");
                    rem -= 1;
                }
            }
        }
    }

    for s in strings {
        out.push_str(&format!("{}:\n    .asciz \"{}\"\n", s.label, escape_asciz(&s.value)));
    }
}

fn escape_asciz(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\0' => out.push_str("\\0"),
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            c if c.is_ascii_graphic() || c == ' ' => out.push(c),
            // 保留词法阶段通过 `\x80`..`\xff` 注入的单字节转义
            c if (c as u32) <= 0xFF => out.push_str(&format!("\\x{:02x}", c as u32)),
            // 对 `> U+00FF` 的多字节 Unicode 字符（如中文）逐 UTF-8 字节输出 `\xHH`
            c => {
                let mut utf8_buf = [0u8; 4];
                for &b in c.encode_utf8(&mut utf8_buf).as_bytes() {
                    out.push_str(&format!("\\x{b:02x}"));
                }
            }
        }
    }
    out
}

/// 将 `TacProgram` 生成完整 RV64GCB / RVA23 汇编程序，并在 `opts.opt_level >= 1` 时执行汇编级窥孔优化。
/// Emit complete RV64 assembly from `program` according to `opts`.
pub fn emit_rv64_asm(program: &TacProgram, opts: &CompileOptions) -> Result<String, CompileError> {
    let mut asm = String::new();
    let target_tag = if opts.opt_level >= 3 {
        "RV64GCB / RVA23"
    } else {
        "RV64IMAC"
    };
    asm.push_str(&format!(
        "# Generated by SimCore SysC Optimizing Cross-Compiler ({target_tag})\n"
    ));

    if opts.emit_boot_header {
        let sp_top = if opts.stack_top == 0 {
            0x8008_0000
        } else {
            opts.stack_top
        };
        asm.push_str(".section .text\n");
        asm.push_str(".globl _start\n");
        asm.push_str("_start:\n");
        asm.push_str(&format!("    li sp, 0x{sp_top:x}\n"));
        asm.push_str("    mv s0, sp\n");
        asm.push_str("    jal ra, main\n");
        asm.push_str("    ebreak\n\n");
    } else {
        asm.push_str(".text\n");
    }

    for (idx, func) in program.functions.iter().enumerate() {
        if idx > 0 {
            asm.push('\n');
        }
        let fn_asm = FuncEmitter::new(func, opts.opt_level).emit_function()?;
        asm.push_str(&fn_asm);
    }

    emit_data_section(&program.globals, &program.strings, &mut asm);

    Ok(peephole_optimize_asm(&asm, opts.opt_level))
}
