//! 教学友好型反汇编器模块 / Idiomatic RISC-V Disassembler
//!
//! 将 [`DecodedInstr`] 格式化为清晰易读的 RISC-V 汇编文本：
//! - 使用标准 ABI 寄存器名（`zero`, `ra`, `sp`, `a0`..`a7`, `s0`..`s11`, `t0`..`t6`）
//! - 计算并展示绝对十六进制分支/跳转目标地址（`pc.wrapping_add(offset as u64)`）
//! - 自动识别 CSR 标准符号名（如 `mstatus`, `stvec`, `satp`）
//! - 还原高频伪指令习惯用法（`nop`, `ret`, `jr`, `j`, `mv`, `li`, `csrr`, `csrw`, `csrwi`）

use crate::csr::csr_name;
use crate::opcodes::{DecodedInstr, Instr};
use crate::regs::reg_abi_name;

#[inline]
fn r(idx: u8) -> &'static str {
    reg_abi_name(idx)
}

#[inline]
fn fmt_csr(addr: u16) -> String {
    match csr_name(addr) {
        Some(name) => name.to_string(),
        None => format!("0x{addr:03x}"),
    }
}

#[inline]
const fn amo_suffix(aq: bool, rl: bool) -> &'static str {
    match (aq, rl) {
        (true, true) => ".aqrl",
        (true, false) => ".aq",
        (false, true) => ".rl",
        (false, false) => "",
    }
}

#[inline]
fn fmt_amo(mnemonic: &str, rd: u8, rs1: u8, rs2: u8, aq: bool, rl: bool) -> String {
    format!("{}{} {}, {}, ({})", mnemonic, amo_suffix(aq, rl), r(rd), r(rs2), r(rs1))
}

/// 将指定 `pc` 处的已解码指令 [`DecodedInstr`] 反汇编为可读的 RISC-V 汇编字符串。
pub fn disassemble(pc: u64, decoded: &DecodedInstr) -> String {
    let target = |offset: i64| -> u64 { pc.wrapping_add(offset as u64) };

    match decoded.op {
        // Upper immediate (format 20-bit upper hex `0x...`)
        Instr::Lui { rd, imm } => {
            let upper20 = ((imm >> 12) as u32) & 0xfffff;
            format!("lui {}, 0x{:x}", r(rd), upper20)
        }
        Instr::Auipc { rd, imm } => {
            let upper20 = ((imm >> 12) as u32) & 0xfffff;
            format!("auipc {}, 0x{:x}", r(rd), upper20)
        }

        // Jumps & Idioms (`j`, `ret`, `jr`)
        Instr::Jal { rd: 0, offset } => format!("j 0x{:x}", target(offset)),
        Instr::Jal { rd, offset } => format!("jal {}, 0x{:x}", r(rd), target(offset)),
        Instr::Jalr {
            rd: 0,
            rs1: 1,
            offset: 0,
        } => "ret".to_string(),
        Instr::Jalr {
            rd: 0,
            rs1,
            offset: 0,
        } => format!("jr {}", r(rs1)),
        Instr::Jalr { rd, rs1, offset } => format!("jalr {}, {}({})", r(rd), offset, r(rs1)),

        // Branches
        Instr::Beq { rs1, rs2, offset } => {
            format!("beq {}, {}, 0x{:x}", r(rs1), r(rs2), target(offset))
        }
        Instr::Bne { rs1, rs2, offset } => {
            format!("bne {}, {}, 0x{:x}", r(rs1), r(rs2), target(offset))
        }
        Instr::Blt { rs1, rs2, offset } => {
            format!("blt {}, {}, 0x{:x}", r(rs1), r(rs2), target(offset))
        }
        Instr::Bge { rs1, rs2, offset } => {
            format!("bge {}, {}, 0x{:x}", r(rs1), r(rs2), target(offset))
        }
        Instr::Bltu { rs1, rs2, offset } => {
            format!("bltu {}, {}, 0x{:x}", r(rs1), r(rs2), target(offset))
        }
        Instr::Bgeu { rs1, rs2, offset } => {
            format!("bgeu {}, {}, 0x{:x}", r(rs1), r(rs2), target(offset))
        }

        // Loads
        Instr::Lb { rd, rs1, offset } => format!("lb {}, {}({})", r(rd), offset, r(rs1)),
        Instr::Lh { rd, rs1, offset } => format!("lh {}, {}({})", r(rd), offset, r(rs1)),
        Instr::Lw { rd, rs1, offset } => format!("lw {}, {}({})", r(rd), offset, r(rs1)),
        Instr::Ld { rd, rs1, offset } => format!("ld {}, {}({})", r(rd), offset, r(rs1)),
        Instr::Lbu { rd, rs1, offset } => format!("lbu {}, {}({})", r(rd), offset, r(rs1)),
        Instr::Lhu { rd, rs1, offset } => format!("lhu {}, {}({})", r(rd), offset, r(rs1)),
        Instr::Lwu { rd, rs1, offset } => format!("lwu {}, {}({})", r(rd), offset, r(rs1)),

        // Stores
        Instr::Sb { rs1, rs2, offset } => format!("sb {}, {}({})", r(rs2), offset, r(rs1)),
        Instr::Sh { rs1, rs2, offset } => format!("sh {}, {}({})", r(rs2), offset, r(rs1)),
        Instr::Sw { rs1, rs2, offset } => format!("sw {}, {}({})", r(rs2), offset, r(rs1)),
        Instr::Sd { rs1, rs2, offset } => format!("sd {}, {}({})", r(rs2), offset, r(rs1)),

        // Immediate ALU & Idioms (`nop`, `li`, `mv`)
        Instr::Addi {
            rd: 0,
            rs1: 0,
            imm: 0,
        } => "nop".to_string(),
        Instr::Addi { rd, rs1: 0, imm } if rd != 0 => format!("li {}, {}", r(rd), imm),
        Instr::Addi { rd, rs1, imm: 0 } if rd != 0 => format!("mv {}, {}", r(rd), r(rs1)),
        Instr::Addi { rd, rs1, imm } => format!("addi {}, {}, {}", r(rd), r(rs1), imm),
        Instr::Slti { rd, rs1, imm } => format!("slti {}, {}, {}", r(rd), r(rs1), imm),
        Instr::Sltiu { rd, rs1, imm } => format!("sltiu {}, {}, {}", r(rd), r(rs1), imm),
        Instr::Xori { rd, rs1, imm } => format!("xori {}, {}, {}", r(rd), r(rs1), imm),
        Instr::Ori { rd, rs1, imm } => format!("ori {}, {}, {}", r(rd), r(rs1), imm),
        Instr::Andi { rd, rs1, imm } => format!("andi {}, {}, {}", r(rd), r(rs1), imm),
        Instr::Slli { rd, rs1, shamt } => format!("slli {}, {}, {}", r(rd), r(rs1), shamt),
        Instr::Srli { rd, rs1, shamt } => format!("srli {}, {}, {}", r(rd), r(rs1), shamt),
        Instr::Srai { rd, rs1, shamt } => format!("srai {}, {}, {}", r(rd), r(rs1), shamt),

        // Word Immediate ALU
        Instr::Addiw { rd, rs1, imm } => format!("addiw {}, {}, {}", r(rd), r(rs1), imm),
        Instr::Slliw { rd, rs1, shamt } => format!("slliw {}, {}, {}", r(rd), r(rs1), shamt),
        Instr::Srliw { rd, rs1, shamt } => format!("srliw {}, {}, {}", r(rd), r(rs1), shamt),
        Instr::Sraiw { rd, rs1, shamt } => format!("sraiw {}, {}, {}", r(rd), r(rs1), shamt),

        // Register-Register ALU (including RVC `c.mv` -> `Add { rd, rs1: 0, rs2 }`)
        Instr::Add { rd, rs1: 0, rs2 } if rd != 0 => format!("mv {}, {}", r(rd), r(rs2)),
        Instr::Add { rd, rs1, rs2 } => format!("add {}, {}, {}", r(rd), r(rs1), r(rs2)),
        Instr::Sub { rd, rs1, rs2 } => format!("sub {}, {}, {}", r(rd), r(rs1), r(rs2)),
        Instr::Sll { rd, rs1, rs2 } => format!("sll {}, {}, {}", r(rd), r(rs1), r(rs2)),
        Instr::Slt { rd, rs1, rs2 } => format!("slt {}, {}, {}", r(rd), r(rs1), r(rs2)),
        Instr::Sltu { rd, rs1, rs2 } => format!("sltu {}, {}, {}", r(rd), r(rs1), r(rs2)),
        Instr::Xor { rd, rs1, rs2 } => format!("xor {}, {}, {}", r(rd), r(rs1), r(rs2)),
        Instr::Srl { rd, rs1, rs2 } => format!("srl {}, {}, {}", r(rd), r(rs1), r(rs2)),
        Instr::Sra { rd, rs1, rs2 } => format!("sra {}, {}, {}", r(rd), r(rs1), r(rs2)),
        Instr::Or { rd, rs1, rs2 } => format!("or {}, {}, {}", r(rd), r(rs1), r(rs2)),
        Instr::And { rd, rs1, rs2 } => format!("and {}, {}, {}", r(rd), r(rs1), r(rs2)),
        Instr::Addw { rd, rs1, rs2 } => format!("addw {}, {}, {}", r(rd), r(rs1), r(rs2)),
        Instr::Subw { rd, rs1, rs2 } => format!("subw {}, {}, {}", r(rd), r(rs1), r(rs2)),
        Instr::Sllw { rd, rs1, rs2 } => format!("sllw {}, {}, {}", r(rd), r(rs1), r(rs2)),
        Instr::Srlw { rd, rs1, rs2 } => format!("srlw {}, {}, {}", r(rd), r(rs1), r(rs2)),
        Instr::Sraw { rd, rs1, rs2 } => format!("sraw {}, {}, {}", r(rd), r(rs1), r(rs2)),

        // Misc-Mem & System Environment
        Instr::Fence => "fence".to_string(),
        Instr::FenceI => "fence.i".to_string(),
        Instr::Ecall => "ecall".to_string(),
        Instr::Ebreak => "ebreak".to_string(),

        // RV64M
        Instr::Mul { rd, rs1, rs2 } => format!("mul {}, {}, {}", r(rd), r(rs1), r(rs2)),
        Instr::Mulh { rd, rs1, rs2 } => format!("mulh {}, {}, {}", r(rd), r(rs1), r(rs2)),
        Instr::Mulhsu { rd, rs1, rs2 } => format!("mulhsu {}, {}, {}", r(rd), r(rs1), r(rs2)),
        Instr::Mulhu { rd, rs1, rs2 } => format!("mulhu {}, {}, {}", r(rd), r(rs1), r(rs2)),
        Instr::Div { rd, rs1, rs2 } => format!("div {}, {}, {}", r(rd), r(rs1), r(rs2)),
        Instr::Divu { rd, rs1, rs2 } => format!("divu {}, {}, {}", r(rd), r(rs1), r(rs2)),
        Instr::Rem { rd, rs1, rs2 } => format!("rem {}, {}, {}", r(rd), r(rs1), r(rs2)),
        Instr::Remu { rd, rs1, rs2 } => format!("remu {}, {}, {}", r(rd), r(rs1), r(rs2)),
        Instr::Mulw { rd, rs1, rs2 } => format!("mulw {}, {}, {}", r(rd), r(rs1), r(rs2)),
        Instr::Divw { rd, rs1, rs2 } => format!("divw {}, {}, {}", r(rd), r(rs1), r(rs2)),
        Instr::Divuw { rd, rs1, rs2 } => format!("divuw {}, {}, {}", r(rd), r(rs1), r(rs2)),
        Instr::Remw { rd, rs1, rs2 } => format!("remw {}, {}, {}", r(rd), r(rs1), r(rs2)),
        Instr::Remuw { rd, rs1, rs2 } => format!("remuw {}, {}, {}", r(rd), r(rs1), r(rs2)),

        // RV64A Word
        Instr::LrW { rd, rs1, aq, rl } => {
            format!("lr.w{} {}, ({})", amo_suffix(aq, rl), r(rd), r(rs1))
        }
        Instr::ScW {
            rd,
            rs1,
            rs2,
            aq,
            rl,
        } => fmt_amo("sc.w", rd, rs1, rs2, aq, rl),
        Instr::AmoswapW {
            rd,
            rs1,
            rs2,
            aq,
            rl,
        } => fmt_amo("amoswap.w", rd, rs1, rs2, aq, rl),
        Instr::AmoaddW {
            rd,
            rs1,
            rs2,
            aq,
            rl,
        } => fmt_amo("amoadd.w", rd, rs1, rs2, aq, rl),
        Instr::AmoxorW {
            rd,
            rs1,
            rs2,
            aq,
            rl,
        } => fmt_amo("amoxor.w", rd, rs1, rs2, aq, rl),
        Instr::AmoandW {
            rd,
            rs1,
            rs2,
            aq,
            rl,
        } => fmt_amo("amoand.w", rd, rs1, rs2, aq, rl),
        Instr::AmoorW {
            rd,
            rs1,
            rs2,
            aq,
            rl,
        } => fmt_amo("amoor.w", rd, rs1, rs2, aq, rl),
        Instr::AmominW {
            rd,
            rs1,
            rs2,
            aq,
            rl,
        } => fmt_amo("amomin.w", rd, rs1, rs2, aq, rl),
        Instr::AmomaxW {
            rd,
            rs1,
            rs2,
            aq,
            rl,
        } => fmt_amo("amomax.w", rd, rs1, rs2, aq, rl),
        Instr::AmominuW {
            rd,
            rs1,
            rs2,
            aq,
            rl,
        } => fmt_amo("amominu.w", rd, rs1, rs2, aq, rl),
        Instr::AmomaxuW {
            rd,
            rs1,
            rs2,
            aq,
            rl,
        } => fmt_amo("amomaxu.w", rd, rs1, rs2, aq, rl),

        // RV64A Doubleword
        Instr::LrD { rd, rs1, aq, rl } => {
            format!("lr.d{} {}, ({})", amo_suffix(aq, rl), r(rd), r(rs1))
        }
        Instr::ScD {
            rd,
            rs1,
            rs2,
            aq,
            rl,
        } => fmt_amo("sc.d", rd, rs1, rs2, aq, rl),
        Instr::AmoswapD {
            rd,
            rs1,
            rs2,
            aq,
            rl,
        } => fmt_amo("amoswap.d", rd, rs1, rs2, aq, rl),
        Instr::AmoaddD {
            rd,
            rs1,
            rs2,
            aq,
            rl,
        } => fmt_amo("amoadd.d", rd, rs1, rs2, aq, rl),
        Instr::AmoxorD {
            rd,
            rs1,
            rs2,
            aq,
            rl,
        } => fmt_amo("amoxor.d", rd, rs1, rs2, aq, rl),
        Instr::AmoandD {
            rd,
            rs1,
            rs2,
            aq,
            rl,
        } => fmt_amo("amoand.d", rd, rs1, rs2, aq, rl),
        Instr::AmoorD {
            rd,
            rs1,
            rs2,
            aq,
            rl,
        } => fmt_amo("amoor.d", rd, rs1, rs2, aq, rl),
        Instr::AmominD {
            rd,
            rs1,
            rs2,
            aq,
            rl,
        } => fmt_amo("amomin.d", rd, rs1, rs2, aq, rl),
        Instr::AmomaxD {
            rd,
            rs1,
            rs2,
            aq,
            rl,
        } => fmt_amo("amomax.d", rd, rs1, rs2, aq, rl),
        Instr::AmominuD {
            rd,
            rs1,
            rs2,
            aq,
            rl,
        } => fmt_amo("amominu.d", rd, rs1, rs2, aq, rl),
        Instr::AmomaxuD {
            rd,
            rs1,
            rs2,
            aq,
            rl,
        } => fmt_amo("amomaxu.d", rd, rs1, rs2, aq, rl),

        // Zicsr & Idioms (`csrr`, `csrw`, `csrwi`)
        Instr::Csrrw { rd: 0, rs1, csr } => format!("csrw {}, {}", fmt_csr(csr), r(rs1)),
        Instr::Csrrw { rd, rs1, csr } => format!("csrrw {}, {}, {}", r(rd), fmt_csr(csr), r(rs1)),
        Instr::Csrrs { rd, rs1: 0, csr } if rd != 0 => format!("csrr {}, {}", r(rd), fmt_csr(csr)),
        Instr::Csrrs { rd, rs1, csr } => format!("csrrs {}, {}, {}", r(rd), fmt_csr(csr), r(rs1)),
        Instr::Csrrc { rd, rs1, csr } => format!("csrrc {}, {}, {}", r(rd), fmt_csr(csr), r(rs1)),
        Instr::Csrrwi { rd: 0, zimm, csr } => format!("csrwi {}, {}", fmt_csr(csr), zimm),
        Instr::Csrrwi { rd, zimm, csr } => format!("csrrwi {}, {}, {}", r(rd), fmt_csr(csr), zimm),
        Instr::Csrrsi { rd, zimm, csr } => format!("csrrsi {}, {}, {}", r(rd), fmt_csr(csr), zimm),
        Instr::Csrrci { rd, zimm, csr } => format!("csrrci {}, {}, {}", r(rd), fmt_csr(csr), zimm),

        // Privileged System
        Instr::Mret => "mret".to_string(),
        Instr::Sret => "sret".to_string(),
        Instr::Wfi => "wfi".to_string(),
        Instr::SfenceVma { rs1: 0, rs2: 0 } => "sfence.vma".to_string(),
        Instr::SfenceVma { rs1, rs2 } => format!("sfence.vma {}, {}", r(rs1), r(rs2)),

        // RVA22/RVA23 Zba
        Instr::AddUw { rd, rs1, rs2 } => format!("add.uw {}, {}, {}", r(rd), r(rs1), r(rs2)),
        Instr::Sh1add { rd, rs1, rs2 } => format!("sh1add {}, {}, {}", r(rd), r(rs1), r(rs2)),
        Instr::Sh1addUw { rd, rs1, rs2 } => {
            format!("sh1add.uw {}, {}, {}", r(rd), r(rs1), r(rs2))
        }
        Instr::Sh2add { rd, rs1, rs2 } => format!("sh2add {}, {}, {}", r(rd), r(rs1), r(rs2)),
        Instr::Sh2addUw { rd, rs1, rs2 } => {
            format!("sh2add.uw {}, {}, {}", r(rd), r(rs1), r(rs2))
        }
        Instr::Sh3add { rd, rs1, rs2 } => format!("sh3add {}, {}, {}", r(rd), r(rs1), r(rs2)),
        Instr::Sh3addUw { rd, rs1, rs2 } => {
            format!("sh3add.uw {}, {}, {}", r(rd), r(rs1), r(rs2))
        }
        Instr::SlliUw { rd, rs1, shamt } => format!("slli.uw {}, {}, {}", r(rd), r(rs1), shamt),

        // RVA22/RVA23 Zbb
        Instr::Andn { rd, rs1, rs2 } => format!("andn {}, {}, {}", r(rd), r(rs1), r(rs2)),
        Instr::Orn { rd, rs1, rs2 } => format!("orn {}, {}, {}", r(rd), r(rs1), r(rs2)),
        Instr::Xnor { rd, rs1, rs2 } => format!("xnor {}, {}, {}", r(rd), r(rs1), r(rs2)),
        Instr::Max { rd, rs1, rs2 } => format!("max {}, {}, {}", r(rd), r(rs1), r(rs2)),
        Instr::Maxu { rd, rs1, rs2 } => format!("maxu {}, {}, {}", r(rd), r(rs1), r(rs2)),
        Instr::Min { rd, rs1, rs2 } => format!("min {}, {}, {}", r(rd), r(rs1), r(rs2)),
        Instr::Minu { rd, rs1, rs2 } => format!("minu {}, {}, {}", r(rd), r(rs1), r(rs2)),
        Instr::Rol { rd, rs1, rs2 } => format!("rol {}, {}, {}", r(rd), r(rs1), r(rs2)),
        Instr::Rolw { rd, rs1, rs2 } => format!("rolw {}, {}, {}", r(rd), r(rs1), r(rs2)),
        Instr::Ror { rd, rs1, rs2 } => format!("ror {}, {}, {}", r(rd), r(rs1), r(rs2)),
        Instr::Rorw { rd, rs1, rs2 } => format!("rorw {}, {}, {}", r(rd), r(rs1), r(rs2)),
        Instr::Rori { rd, rs1, shamt } => format!("rori {}, {}, {}", r(rd), r(rs1), shamt),
        Instr::Roriw { rd, rs1, shamt } => format!("roriw {}, {}, {}", r(rd), r(rs1), shamt),
        Instr::Clz { rd, rs1 } => format!("clz {}, {}", r(rd), r(rs1)),
        Instr::Clzw { rd, rs1 } => format!("clzw {}, {}", r(rd), r(rs1)),
        Instr::Ctz { rd, rs1 } => format!("ctz {}, {}", r(rd), r(rs1)),
        Instr::Ctzw { rd, rs1 } => format!("ctzw {}, {}", r(rd), r(rs1)),
        Instr::Cpop { rd, rs1 } => format!("cpop {}, {}", r(rd), r(rs1)),
        Instr::Cpopw { rd, rs1 } => format!("cpopw {}, {}", r(rd), r(rs1)),
        Instr::SextB { rd, rs1 } => format!("sext.b {}, {}", r(rd), r(rs1)),
        Instr::SextH { rd, rs1 } => format!("sext.h {}, {}", r(rd), r(rs1)),
        Instr::ZextH { rd, rs1 } => format!("zext.h {}, {}", r(rd), r(rs1)),
        Instr::OrcB { rd, rs1 } => format!("orc.b {}, {}", r(rd), r(rs1)),
        Instr::Rev8 { rd, rs1 } => format!("rev8 {}, {}", r(rd), r(rs1)),

        // RVA23 Zicond v1.0
        Instr::CzeroEqz { rd, rs1, rs2 } => {
            format!("czero.eqz {}, {}, {}", r(rd), r(rs1), r(rs2))
        }
        Instr::CzeroNez { rd, rs1, rs2 } => {
            format!("czero.nez {}, {}, {}", r(rd), r(rs1), r(rs2))
        }

        // RVA22/RVA23 Zbs
        Instr::Bclr { rd, rs1, rs2 } => format!("bclr {}, {}, {}", r(rd), r(rs1), r(rs2)),
        Instr::Bext { rd, rs1, rs2 } => format!("bext {}, {}, {}", r(rd), r(rs1), r(rs2)),
        Instr::Binv { rd, rs1, rs2 } => format!("binv {}, {}, {}", r(rd), r(rs1), r(rs2)),
        Instr::Bset { rd, rs1, rs2 } => format!("bset {}, {}, {}", r(rd), r(rs1), r(rs2)),
        Instr::Bclri { rd, rs1, shamt } => format!("bclri {}, {}, {}", r(rd), r(rs1), shamt),
        Instr::Bexti { rd, rs1, shamt } => format!("bexti {}, {}, {}", r(rd), r(rs1), shamt),
        Instr::Binvi { rd, rs1, shamt } => format!("binvi {}, {}, {}", r(rd), r(rs1), shamt),
        Instr::Bseti { rd, rs1, shamt } => format!("bseti {}, {}, {}", r(rd), r(rs1), shamt),
    }
}
