//! 32 位 RISC-V 机器码编码器模块 / 32-bit Instruction Encoder
//!
//! 将任意规范化 [`Instr`] 编码为标准 32 位小端机器码字（`u32`），
//! 同时对寄存器编号、位移宽度、CSR 地址、立即数取值范围与地址对齐（2 字节对齐 / 4KB 页对齐）执行严格校验，
//! 为 `simcore-asm` 双遍汇编器与往返一致性测试（Encode-Decode Roundtrip）提供底层支撑。

use crate::opcodes::Instr;

#[inline]
fn check_reg(r: u8, field: &str) -> Result<u32, String> {
    if r < 32 {
        Ok(r as u32)
    } else {
        Err(format!("register index out of range (0..31) for {field}: {r}"))
    }
}

#[inline]
fn check_imm12(imm: i64, ctx: &str) -> Result<u32, String> {
    if (-2048..=2047).contains(&imm) {
        Ok((imm as i32 as u32) & 0xfff)
    } else {
        Err(format!(
            "12-bit signed immediate out of range [-2048, 2047] for {ctx}: {imm}"
        ))
    }
}

#[inline]
fn encode_r(opcode: u32, funct3: u32, funct7: u32, rd: u8, rs1: u8, rs2: u8) -> Result<u32, String> {
    let rd = check_reg(rd, "rd")?;
    let rs1 = check_reg(rs1, "rs1")?;
    let rs2 = check_reg(rs2, "rs2")?;
    Ok((funct7 << 25) | (rs2 << 20) | (rs1 << 15) | (funct3 << 12) | (rd << 7) | opcode)
}

#[inline]
fn encode_i(opcode: u32, funct3: u32, rd: u8, rs1: u8, imm: i64, ctx: &str) -> Result<u32, String> {
    let rd = check_reg(rd, "rd")?;
    let rs1 = check_reg(rs1, "rs1")?;
    let imm12 = check_imm12(imm, ctx)?;
    Ok((imm12 << 20) | (rs1 << 15) | (funct3 << 12) | (rd << 7) | opcode)
}

#[inline]
fn encode_s(opcode: u32, funct3: u32, rs1: u8, rs2: u8, offset: i64, ctx: &str) -> Result<u32, String> {
    let rs1 = check_reg(rs1, "rs1")?;
    let rs2 = check_reg(rs2, "rs2")?;
    let imm12 = check_imm12(offset, ctx)?;
    let hi = (imm12 >> 5) & 0x7f;
    let lo = imm12 & 0x1f;
    Ok((hi << 25) | (rs2 << 20) | (rs1 << 15) | (funct3 << 12) | (lo << 7) | opcode)
}

#[inline]
fn encode_b(opcode: u32, funct3: u32, rs1: u8, rs2: u8, offset: i64, ctx: &str) -> Result<u32, String> {
    let rs1 = check_reg(rs1, "rs1")?;
    let rs2 = check_reg(rs2, "rs2")?;
    if (offset & 1) != 0 {
        return Err(format!("branch offset must be 2-byte aligned for {ctx}: {offset}"));
    }
    if !(-4096..=4094).contains(&offset) {
        return Err(format!(
            "branch offset out of range [-4096, 4094] for {ctx}: {offset}"
        ));
    }
    let u = offset as i32 as u32;
    let bit12 = (u >> 12) & 1;
    let bit11 = (u >> 11) & 1;
    let bits10_5 = (u >> 5) & 0x3f;
    let bits4_1 = (u >> 1) & 0xf;
    Ok((bit12 << 31)
        | (bits10_5 << 25)
        | (rs2 << 20)
        | (rs1 << 15)
        | (funct3 << 12)
        | (bits4_1 << 8)
        | (bit11 << 7)
        | opcode)
}

#[inline]
fn encode_u(opcode: u32, rd: u8, imm: i64, ctx: &str) -> Result<u32, String> {
    let rd = check_reg(rd, "rd")?;
    if (imm & 0xfff) != 0 {
        return Err(format!(
            "upper immediate must have low 12 bits cleared (multiple of 0x1000) for {ctx}: {imm:#x}"
        ));
    }
    if !(i32::MIN as i64..=i32::MAX as i64).contains(&imm) {
        return Err(format!(
            "upper immediate out of signed 32-bit range for {ctx}: {imm:#x}"
        ));
    }
    let upper = (imm as i32 as u32) & 0xffff_f000;
    Ok(upper | (rd << 7) | opcode)
}

#[inline]
fn encode_amo(
    funct5: u32,
    funct3: u32,
    rd: u8,
    rs1: u8,
    rs2: u8,
    aq: bool,
    rl: bool,
) -> Result<u32, String> {
    let funct7 = (funct5 << 2) | ((aq as u32) << 1) | (rl as u32);
    encode_r(0b0101111, funct3, funct7, rd, rs1, rs2)
}

#[inline]
fn encode_csr_reg(funct3: u32, rd: u8, rs1: u8, csr: u16) -> Result<u32, String> {
    let rd = check_reg(rd, "rd")?;
    let rs1 = check_reg(rs1, "rs1")?;
    if csr > 0x0fff {
        return Err(format!("CSR address out of 12-bit range: {csr:#x}"));
    }
    Ok(((csr as u32) << 20) | (rs1 << 15) | (funct3 << 12) | (rd << 7) | 0b1110011)
}

#[inline]
fn encode_csr_imm(funct3: u32, rd: u8, zimm: u8, csr: u16) -> Result<u32, String> {
    let rd = check_reg(rd, "rd")?;
    if zimm >= 32 {
        return Err(format!("CSR 5-bit zimm out of range (0..31): {zimm}"));
    }
    if csr > 0x0fff {
        return Err(format!("CSR address out of 12-bit range: {csr:#x}"));
    }
    Ok(((csr as u32) << 20) | ((zimm as u32) << 15) | (funct3 << 12) | (rd << 7) | 0b1110011)
}

/// 将规范化 [`Instr`] 编码为 32 位 RISC-V 机器码字。
///
/// 若寄存器编号、位移量、CSR 地址、立即数范围或对齐约束非法，返回描述性错误字符串 `Err(String)`。
pub fn encode_u32(op: &Instr) -> Result<u32, String> {
    match *op {
        // Upper Immediate
        Instr::Lui { rd, imm } => encode_u(0b0110111, rd, imm, "lui"),
        Instr::Auipc { rd, imm } => encode_u(0b0010111, rd, imm, "auipc"),

        // Jumps
        Instr::Jal { rd, offset } => {
            let rd = check_reg(rd, "rd")?;
            if (offset & 1) != 0 {
                return Err(format!("jal offset must be 2-byte aligned: {offset}"));
            }
            if !(-1_048_576..=1_048_574).contains(&offset) {
                return Err(format!(
                    "jal offset out of 21-bit signed range [-1048576, 1048574]: {offset}"
                ));
            }
            let u = offset as i32 as u32;
            let bit20 = (u >> 20) & 1;
            let bits10_1 = (u >> 1) & 0x3ff;
            let bit11 = (u >> 11) & 1;
            let bits19_12 = (u >> 12) & 0xff;
            Ok((bit20 << 31)
                | (bits10_1 << 21)
                | (bit11 << 20)
                | (bits19_12 << 12)
                | (rd << 7)
                | 0b1101111)
        }
        Instr::Jalr { rd, rs1, offset } => encode_i(0b1100111, 0b000, rd, rs1, offset, "jalr"),

        // Branches
        Instr::Beq { rs1, rs2, offset } => encode_b(0b1100011, 0b000, rs1, rs2, offset, "beq"),
        Instr::Bne { rs1, rs2, offset } => encode_b(0b1100011, 0b001, rs1, rs2, offset, "bne"),
        Instr::Blt { rs1, rs2, offset } => encode_b(0b1100011, 0b100, rs1, rs2, offset, "blt"),
        Instr::Bge { rs1, rs2, offset } => encode_b(0b1100011, 0b101, rs1, rs2, offset, "bge"),
        Instr::Bltu { rs1, rs2, offset } => encode_b(0b1100011, 0b110, rs1, rs2, offset, "bltu"),
        Instr::Bgeu { rs1, rs2, offset } => encode_b(0b1100011, 0b111, rs1, rs2, offset, "bgeu"),

        // Loads
        Instr::Lb { rd, rs1, offset } => encode_i(0b0000011, 0b000, rd, rs1, offset, "lb"),
        Instr::Lh { rd, rs1, offset } => encode_i(0b0000011, 0b001, rd, rs1, offset, "lh"),
        Instr::Lw { rd, rs1, offset } => encode_i(0b0000011, 0b010, rd, rs1, offset, "lw"),
        Instr::Ld { rd, rs1, offset } => encode_i(0b0000011, 0b011, rd, rs1, offset, "ld"),
        Instr::Lbu { rd, rs1, offset } => encode_i(0b0000011, 0b100, rd, rs1, offset, "lbu"),
        Instr::Lhu { rd, rs1, offset } => encode_i(0b0000011, 0b101, rd, rs1, offset, "lhu"),
        Instr::Lwu { rd, rs1, offset } => encode_i(0b0000011, 0b110, rd, rs1, offset, "lwu"),

        // Stores
        Instr::Sb { rs1, rs2, offset } => encode_s(0b0100011, 0b000, rs1, rs2, offset, "sb"),
        Instr::Sh { rs1, rs2, offset } => encode_s(0b0100011, 0b001, rs1, rs2, offset, "sh"),
        Instr::Sw { rs1, rs2, offset } => encode_s(0b0100011, 0b010, rs1, rs2, offset, "sw"),
        Instr::Sd { rs1, rs2, offset } => encode_s(0b0100011, 0b011, rs1, rs2, offset, "sd"),

        // 64-bit Immediate ALU
        Instr::Addi { rd, rs1, imm } => encode_i(0b0010011, 0b000, rd, rs1, imm, "addi"),
        Instr::Slti { rd, rs1, imm } => encode_i(0b0010011, 0b010, rd, rs1, imm, "slti"),
        Instr::Sltiu { rd, rs1, imm } => encode_i(0b0010011, 0b011, rd, rs1, imm, "sltiu"),
        Instr::Xori { rd, rs1, imm } => encode_i(0b0010011, 0b100, rd, rs1, imm, "xori"),
        Instr::Ori { rd, rs1, imm } => encode_i(0b0010011, 0b110, rd, rs1, imm, "ori"),
        Instr::Andi { rd, rs1, imm } => encode_i(0b0010011, 0b111, rd, rs1, imm, "andi"),
        Instr::Slli { rd, rs1, shamt } => {
            let rd = check_reg(rd, "rd")?;
            let rs1 = check_reg(rs1, "rs1")?;
            if shamt >= 64 {
                return Err(format!("slli shamt out of range (0..63): {shamt}"));
            }
            Ok(((shamt as u32) << 20) | (rs1 << 15) | (0b001 << 12) | (rd << 7) | 0b0010011)
        }
        Instr::Srli { rd, rs1, shamt } => {
            let rd = check_reg(rd, "rd")?;
            let rs1 = check_reg(rs1, "rs1")?;
            if shamt >= 64 {
                return Err(format!("srli shamt out of range (0..63): {shamt}"));
            }
            Ok(((shamt as u32) << 20) | (rs1 << 15) | (0b101 << 12) | (rd << 7) | 0b0010011)
        }
        Instr::Srai { rd, rs1, shamt } => {
            let rd = check_reg(rd, "rd")?;
            let rs1 = check_reg(rs1, "rs1")?;
            if shamt >= 64 {
                return Err(format!("srai shamt out of range (0..63): {shamt}"));
            }
            Ok((0b010000 << 26)
                | ((shamt as u32) << 20)
                | (rs1 << 15)
                | (0b101 << 12)
                | (rd << 7)
                | 0b0010011)
        }

        // 32-bit Word Immediate ALU
        Instr::Addiw { rd, rs1, imm } => encode_i(0b0011011, 0b000, rd, rs1, imm, "addiw"),
        Instr::Slliw { rd, rs1, shamt } => {
            if shamt >= 32 {
                return Err(format!("slliw shamt out of range (0..31): {shamt}"));
            }
            encode_r(0b0011011, 0b001, 0b0000000, rd, rs1, shamt)
        }
        Instr::Srliw { rd, rs1, shamt } => {
            if shamt >= 32 {
                return Err(format!("srliw shamt out of range (0..31): {shamt}"));
            }
            encode_r(0b0011011, 0b101, 0b0000000, rd, rs1, shamt)
        }
        Instr::Sraiw { rd, rs1, shamt } => {
            if shamt >= 32 {
                return Err(format!("sraiw shamt out of range (0..31): {shamt}"));
            }
            encode_r(0b0011011, 0b101, 0b0100000, rd, rs1, shamt)
        }

        // 64-bit & 32-bit Register-Register ALU
        Instr::Add { rd, rs1, rs2 } => encode_r(0b0110011, 0b000, 0b0000000, rd, rs1, rs2),
        Instr::Sub { rd, rs1, rs2 } => encode_r(0b0110011, 0b000, 0b0100000, rd, rs1, rs2),
        Instr::Sll { rd, rs1, rs2 } => encode_r(0b0110011, 0b001, 0b0000000, rd, rs1, rs2),
        Instr::Slt { rd, rs1, rs2 } => encode_r(0b0110011, 0b010, 0b0000000, rd, rs1, rs2),
        Instr::Sltu { rd, rs1, rs2 } => encode_r(0b0110011, 0b011, 0b0000000, rd, rs1, rs2),
        Instr::Xor { rd, rs1, rs2 } => encode_r(0b0110011, 0b100, 0b0000000, rd, rs1, rs2),
        Instr::Srl { rd, rs1, rs2 } => encode_r(0b0110011, 0b101, 0b0000000, rd, rs1, rs2),
        Instr::Sra { rd, rs1, rs2 } => encode_r(0b0110011, 0b101, 0b0100000, rd, rs1, rs2),
        Instr::Or { rd, rs1, rs2 } => encode_r(0b0110011, 0b110, 0b0000000, rd, rs1, rs2),
        Instr::And { rd, rs1, rs2 } => encode_r(0b0110011, 0b111, 0b0000000, rd, rs1, rs2),

        Instr::Addw { rd, rs1, rs2 } => encode_r(0b0111011, 0b000, 0b0000000, rd, rs1, rs2),
        Instr::Subw { rd, rs1, rs2 } => encode_r(0b0111011, 0b000, 0b0100000, rd, rs1, rs2),
        Instr::Sllw { rd, rs1, rs2 } => encode_r(0b0111011, 0b001, 0b0000000, rd, rs1, rs2),
        Instr::Srlw { rd, rs1, rs2 } => encode_r(0b0111011, 0b101, 0b0000000, rd, rs1, rs2),
        Instr::Sraw { rd, rs1, rs2 } => encode_r(0b0111011, 0b101, 0b0100000, rd, rs1, rs2),

        // Misc-Mem & System Environment
        Instr::Fence => Ok(0x0ff0_000f), // canonical `fence iorw, iorw`
        Instr::FenceI => Ok(0x0000_100f),
        Instr::Ecall => Ok(0x0000_0073),
        Instr::Ebreak => Ok(0x0010_0073),

        // RV64M
        Instr::Mul { rd, rs1, rs2 } => encode_r(0b0110011, 0b000, 0b0000001, rd, rs1, rs2),
        Instr::Mulh { rd, rs1, rs2 } => encode_r(0b0110011, 0b001, 0b0000001, rd, rs1, rs2),
        Instr::Mulhsu { rd, rs1, rs2 } => encode_r(0b0110011, 0b010, 0b0000001, rd, rs1, rs2),
        Instr::Mulhu { rd, rs1, rs2 } => encode_r(0b0110011, 0b011, 0b0000001, rd, rs1, rs2),
        Instr::Div { rd, rs1, rs2 } => encode_r(0b0110011, 0b100, 0b0000001, rd, rs1, rs2),
        Instr::Divu { rd, rs1, rs2 } => encode_r(0b0110011, 0b101, 0b0000001, rd, rs1, rs2),
        Instr::Rem { rd, rs1, rs2 } => encode_r(0b0110011, 0b110, 0b0000001, rd, rs1, rs2),
        Instr::Remu { rd, rs1, rs2 } => encode_r(0b0110011, 0b111, 0b0000001, rd, rs1, rs2),
        Instr::Mulw { rd, rs1, rs2 } => encode_r(0b0111011, 0b000, 0b0000001, rd, rs1, rs2),
        Instr::Divw { rd, rs1, rs2 } => encode_r(0b0111011, 0b100, 0b0000001, rd, rs1, rs2),
        Instr::Divuw { rd, rs1, rs2 } => encode_r(0b0111011, 0b101, 0b0000001, rd, rs1, rs2),
        Instr::Remw { rd, rs1, rs2 } => encode_r(0b0111011, 0b110, 0b0000001, rd, rs1, rs2),
        Instr::Remuw { rd, rs1, rs2 } => encode_r(0b0111011, 0b111, 0b0000001, rd, rs1, rs2),

        // RV64A Word
        Instr::LrW { rd, rs1, aq, rl } => encode_amo(0b00010, 0b010, rd, rs1, 0, aq, rl),
        Instr::ScW {
            rd,
            rs1,
            rs2,
            aq,
            rl,
        } => encode_amo(0b00011, 0b010, rd, rs1, rs2, aq, rl),
        Instr::AmoswapW {
            rd,
            rs1,
            rs2,
            aq,
            rl,
        } => encode_amo(0b00001, 0b010, rd, rs1, rs2, aq, rl),
        Instr::AmoaddW {
            rd,
            rs1,
            rs2,
            aq,
            rl,
        } => encode_amo(0b00000, 0b010, rd, rs1, rs2, aq, rl),
        Instr::AmoxorW {
            rd,
            rs1,
            rs2,
            aq,
            rl,
        } => encode_amo(0b00100, 0b010, rd, rs1, rs2, aq, rl),
        Instr::AmoandW {
            rd,
            rs1,
            rs2,
            aq,
            rl,
        } => encode_amo(0b01100, 0b010, rd, rs1, rs2, aq, rl),
        Instr::AmoorW {
            rd,
            rs1,
            rs2,
            aq,
            rl,
        } => encode_amo(0b01000, 0b010, rd, rs1, rs2, aq, rl),
        Instr::AmominW {
            rd,
            rs1,
            rs2,
            aq,
            rl,
        } => encode_amo(0b10000, 0b010, rd, rs1, rs2, aq, rl),
        Instr::AmomaxW {
            rd,
            rs1,
            rs2,
            aq,
            rl,
        } => encode_amo(0b10100, 0b010, rd, rs1, rs2, aq, rl),
        Instr::AmominuW {
            rd,
            rs1,
            rs2,
            aq,
            rl,
        } => encode_amo(0b11000, 0b010, rd, rs1, rs2, aq, rl),
        Instr::AmomaxuW {
            rd,
            rs1,
            rs2,
            aq,
            rl,
        } => encode_amo(0b11100, 0b010, rd, rs1, rs2, aq, rl),

        // RV64A Doubleword
        Instr::LrD { rd, rs1, aq, rl } => encode_amo(0b00010, 0b011, rd, rs1, 0, aq, rl),
        Instr::ScD {
            rd,
            rs1,
            rs2,
            aq,
            rl,
        } => encode_amo(0b00011, 0b011, rd, rs1, rs2, aq, rl),
        Instr::AmoswapD {
            rd,
            rs1,
            rs2,
            aq,
            rl,
        } => encode_amo(0b00001, 0b011, rd, rs1, rs2, aq, rl),
        Instr::AmoaddD {
            rd,
            rs1,
            rs2,
            aq,
            rl,
        } => encode_amo(0b00000, 0b011, rd, rs1, rs2, aq, rl),
        Instr::AmoxorD {
            rd,
            rs1,
            rs2,
            aq,
            rl,
        } => encode_amo(0b00100, 0b011, rd, rs1, rs2, aq, rl),
        Instr::AmoandD {
            rd,
            rs1,
            rs2,
            aq,
            rl,
        } => encode_amo(0b01100, 0b011, rd, rs1, rs2, aq, rl),
        Instr::AmoorD {
            rd,
            rs1,
            rs2,
            aq,
            rl,
        } => encode_amo(0b01000, 0b011, rd, rs1, rs2, aq, rl),
        Instr::AmominD {
            rd,
            rs1,
            rs2,
            aq,
            rl,
        } => encode_amo(0b10000, 0b011, rd, rs1, rs2, aq, rl),
        Instr::AmomaxD {
            rd,
            rs1,
            rs2,
            aq,
            rl,
        } => encode_amo(0b10100, 0b011, rd, rs1, rs2, aq, rl),
        Instr::AmominuD {
            rd,
            rs1,
            rs2,
            aq,
            rl,
        } => encode_amo(0b11000, 0b011, rd, rs1, rs2, aq, rl),
        Instr::AmomaxuD {
            rd,
            rs1,
            rs2,
            aq,
            rl,
        } => encode_amo(0b11100, 0b011, rd, rs1, rs2, aq, rl),

        // Zicsr & Privileged System
        Instr::Csrrw { rd, rs1, csr } => encode_csr_reg(0b001, rd, rs1, csr),
        Instr::Csrrs { rd, rs1, csr } => encode_csr_reg(0b010, rd, rs1, csr),
        Instr::Csrrc { rd, rs1, csr } => encode_csr_reg(0b011, rd, rs1, csr),
        Instr::Csrrwi { rd, zimm, csr } => encode_csr_imm(0b101, rd, zimm, csr),
        Instr::Csrrsi { rd, zimm, csr } => encode_csr_imm(0b110, rd, zimm, csr),
        Instr::Csrrci { rd, zimm, csr } => encode_csr_imm(0b111, rd, zimm, csr),
        Instr::Mret => Ok(0x3020_0073),
        Instr::Sret => Ok(0x1020_0073),
        Instr::Wfi => Ok(0x1050_0073),
        Instr::SfenceVma { rs1, rs2 } => encode_r(0b1110011, 0b000, 0b0001001, 0, rs1, rs2),

        // RVA22/RVA23 Zba (8 instructions)
        Instr::AddUw { rd, rs1, rs2 } => encode_r(0b0111011, 0b000, 0b0000100, rd, rs1, rs2),
        Instr::Sh1add { rd, rs1, rs2 } => encode_r(0b0110011, 0b010, 0b0010000, rd, rs1, rs2),
        Instr::Sh1addUw { rd, rs1, rs2 } => encode_r(0b0111011, 0b010, 0b0010000, rd, rs1, rs2),
        Instr::Sh2add { rd, rs1, rs2 } => encode_r(0b0110011, 0b100, 0b0010000, rd, rs1, rs2),
        Instr::Sh2addUw { rd, rs1, rs2 } => encode_r(0b0111011, 0b100, 0b0010000, rd, rs1, rs2),
        Instr::Sh3add { rd, rs1, rs2 } => encode_r(0b0110011, 0b110, 0b0010000, rd, rs1, rs2),
        Instr::Sh3addUw { rd, rs1, rs2 } => encode_r(0b0111011, 0b110, 0b0010000, rd, rs1, rs2),
        Instr::SlliUw { rd, rs1, shamt } => {
            let rd = check_reg(rd, "rd")?;
            let rs1 = check_reg(rs1, "rs1")?;
            if shamt >= 64 {
                return Err(format!("slli.uw shamt out of range (0..63): {shamt}"));
            }
            Ok((0b000010 << 26)
                | ((shamt as u32) << 20)
                | (rs1 << 15)
                | (0b001 << 12)
                | (rd << 7)
                | 0b0011011)
        }

        // RVA22/RVA23 Zbb (24 instructions)
        Instr::Andn { rd, rs1, rs2 } => encode_r(0b0110011, 0b111, 0b0100000, rd, rs1, rs2),
        Instr::Orn { rd, rs1, rs2 } => encode_r(0b0110011, 0b110, 0b0100000, rd, rs1, rs2),
        Instr::Xnor { rd, rs1, rs2 } => encode_r(0b0110011, 0b100, 0b0100000, rd, rs1, rs2),
        Instr::Max { rd, rs1, rs2 } => encode_r(0b0110011, 0b110, 0b0000101, rd, rs1, rs2),
        Instr::Maxu { rd, rs1, rs2 } => encode_r(0b0110011, 0b111, 0b0000101, rd, rs1, rs2),
        Instr::Min { rd, rs1, rs2 } => encode_r(0b0110011, 0b100, 0b0000101, rd, rs1, rs2),
        Instr::Minu { rd, rs1, rs2 } => encode_r(0b0110011, 0b101, 0b0000101, rd, rs1, rs2),
        Instr::Rol { rd, rs1, rs2 } => encode_r(0b0110011, 0b001, 0b0110000, rd, rs1, rs2),
        Instr::Rolw { rd, rs1, rs2 } => encode_r(0b0111011, 0b001, 0b0110000, rd, rs1, rs2),
        Instr::Ror { rd, rs1, rs2 } => encode_r(0b0110011, 0b101, 0b0110000, rd, rs1, rs2),
        Instr::Rorw { rd, rs1, rs2 } => encode_r(0b0111011, 0b101, 0b0110000, rd, rs1, rs2),
        Instr::Rori { rd, rs1, shamt } => {
            let rd = check_reg(rd, "rd")?;
            let rs1 = check_reg(rs1, "rs1")?;
            if shamt >= 64 {
                return Err(format!("rori shamt out of range (0..63): {shamt}"));
            }
            Ok((0b011000 << 26)
                | ((shamt as u32) << 20)
                | (rs1 << 15)
                | (0b101 << 12)
                | (rd << 7)
                | 0b0010011)
        }
        Instr::Roriw { rd, rs1, shamt } => {
            if shamt >= 32 {
                return Err(format!("roriw shamt out of range (0..31): {shamt}"));
            }
            encode_r(0b0011011, 0b101, 0b0110000, rd, rs1, shamt)
        }
        Instr::Clz { rd, rs1 } => encode_r(0b0010011, 0b001, 0b0110000, rd, rs1, 0b00000),
        Instr::Clzw { rd, rs1 } => encode_r(0b0011011, 0b001, 0b0110000, rd, rs1, 0b00000),
        Instr::Ctz { rd, rs1 } => encode_r(0b0010011, 0b001, 0b0110000, rd, rs1, 0b00001),
        Instr::Ctzw { rd, rs1 } => encode_r(0b0011011, 0b001, 0b0110000, rd, rs1, 0b00001),
        Instr::Cpop { rd, rs1 } => encode_r(0b0010011, 0b001, 0b0110000, rd, rs1, 0b00010),
        Instr::Cpopw { rd, rs1 } => encode_r(0b0011011, 0b001, 0b0110000, rd, rs1, 0b00010),
        Instr::SextB { rd, rs1 } => encode_r(0b0010011, 0b001, 0b0110000, rd, rs1, 0b00100),
        Instr::SextH { rd, rs1 } => encode_r(0b0010011, 0b001, 0b0110000, rd, rs1, 0b00101),
        Instr::ZextH { rd, rs1 } => encode_r(0b0111011, 0b100, 0b0000100, rd, rs1, 0b00000),
        Instr::OrcB { rd, rs1 } => {
            let rd = check_reg(rd, "rd")?;
            let rs1 = check_reg(rs1, "rs1")?;
            Ok((0x287 << 20) | (rs1 << 15) | (0b101 << 12) | (rd << 7) | 0b0010011)
        }
        Instr::Rev8 { rd, rs1 } => {
            let rd = check_reg(rd, "rd")?;
            let rs1 = check_reg(rs1, "rs1")?;
            Ok((0x6b8 << 20) | (rs1 << 15) | (0b101 << 12) | (rd << 7) | 0b0010011)
        }

        // RVA23 Zicond v1.0 (2 instructions)
        Instr::CzeroEqz { rd, rs1, rs2 } => encode_r(0b0110011, 0b101, 0b0000111, rd, rs1, rs2),
        Instr::CzeroNez { rd, rs1, rs2 } => encode_r(0b0110011, 0b111, 0b0000111, rd, rs1, rs2),

        // RVA22/RVA23 Zbs (8 instructions)
        Instr::Bclr { rd, rs1, rs2 } => encode_r(0b0110011, 0b001, 0b0100100, rd, rs1, rs2),
        Instr::Bext { rd, rs1, rs2 } => encode_r(0b0110011, 0b101, 0b0100100, rd, rs1, rs2),
        Instr::Binv { rd, rs1, rs2 } => encode_r(0b0110011, 0b001, 0b0110100, rd, rs1, rs2),
        Instr::Bset { rd, rs1, rs2 } => encode_r(0b0110011, 0b001, 0b0010100, rd, rs1, rs2),
        Instr::Bclri { rd, rs1, shamt } => {
            let rd = check_reg(rd, "rd")?;
            let rs1 = check_reg(rs1, "rs1")?;
            if shamt >= 64 {
                return Err(format!("bclri shamt out of range (0..63): {shamt}"));
            }
            Ok((0b010010 << 26)
                | ((shamt as u32) << 20)
                | (rs1 << 15)
                | (0b001 << 12)
                | (rd << 7)
                | 0b0010011)
        }
        Instr::Bexti { rd, rs1, shamt } => {
            let rd = check_reg(rd, "rd")?;
            let rs1 = check_reg(rs1, "rs1")?;
            if shamt >= 64 {
                return Err(format!("bexti shamt out of range (0..63): {shamt}"));
            }
            Ok((0b010010 << 26)
                | ((shamt as u32) << 20)
                | (rs1 << 15)
                | (0b101 << 12)
                | (rd << 7)
                | 0b0010011)
        }
        Instr::Binvi { rd, rs1, shamt } => {
            let rd = check_reg(rd, "rd")?;
            let rs1 = check_reg(rs1, "rs1")?;
            if shamt >= 64 {
                return Err(format!("binvi shamt out of range (0..63): {shamt}"));
            }
            Ok((0b011010 << 26)
                | ((shamt as u32) << 20)
                | (rs1 << 15)
                | (0b001 << 12)
                | (rd << 7)
                | 0b0010011)
        }
        Instr::Bseti { rd, rs1, shamt } => {
            let rd = check_reg(rd, "rd")?;
            let rs1 = check_reg(rs1, "rs1")?;
            if shamt >= 64 {
                return Err(format!("bseti shamt out of range (0..63): {shamt}"));
            }
            Ok((0b001010 << 26)
                | ((shamt as u32) << 20)
                | (rs1 << 15)
                | (0b001 << 12)
                | (rd << 7)
                | 0b0010011)
        }
    }
}
