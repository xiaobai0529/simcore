//! RV64IMAC + Zicsr + Zifencei + Privileged 指令解码器模块 / Instruction Decoder
//!
//! 同时支持：
//! - 16 位 RVC 压缩指令集（RV64C Quadrant 0 / 1 / 2），自动展开为规范化 [`Instr`] 且标记 `len: 2`
//! - 32 位标准指令集（RV64IMAC + Zicsr + Zifencei + System），标记 `len: 4`
//! - 严格的保留位与非法编码校验：遇到任何未定义操作码或非法寄存器组合时返回 [`Exception::IllegalInstruction`]

use crate::opcodes::{DecodedInstr, Instr};
use crate::trap::Exception;

/// 从原始字节流解码单条 RISC-V 指令（自动识别 16 位 RVC 压缩指令与 32 位标准指令）。
///
/// - 若最低两位 `(bytes[0] & 0b11) != 0b11`，按 16 位小端半字调用 [`decode_rvc`] 解码，返回 `len = 2`。
/// - 若最低两位 `(bytes[0] & 0b11) == 0b11`，按 32 位小端字调用 [`decode_u32`] 解码，返回 `len = 4`。
/// - 字节数不足或编码非法时返回 `Err(Exception::IllegalInstruction(raw))`。
pub fn decode(bytes: &[u8]) -> Result<DecodedInstr, Exception> {
    if bytes.len() < 2 {
        let partial = bytes.first().copied().unwrap_or(0) as u32;
        return Err(Exception::IllegalInstruction(partial));
    }

    if (bytes[0] & 0b11) != 0b11 {
        let raw16 = u16::from_le_bytes([bytes[0], bytes[1]]);
        let op = decode_rvc(raw16)?;
        Ok(DecodedInstr {
            op,
            raw: raw16 as u32,
            len: 2,
        })
    } else {
        if bytes.len() < 4 {
            let partial = u16::from_le_bytes([bytes[0], bytes[1]]) as u32;
            return Err(Exception::IllegalInstruction(partial));
        }
        let raw = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
        let op = decode_u32(raw)?;
        Ok(DecodedInstr { op, raw, len: 4 })
    }
}

/// 解码单条 32 位 RISC-V 机器码字。
pub fn decode_u32(raw: u32) -> Result<Instr, Exception> {
    // 32 位标准指令低 2 位必须为 0b11，且低 5 位不能为 0b11111（>=48-bit 扩展保留）
    if (raw & 0b11) != 0b11 || (raw & 0b11111) == 0b11111 {
        return Err(Exception::IllegalInstruction(raw));
    }

    let opcode = raw & 0x7f;
    let rd = ((raw >> 7) & 0x1f) as u8;
    let funct3 = (raw >> 12) & 0x7;
    let rs1 = ((raw >> 15) & 0x1f) as u8;
    let rs2 = ((raw >> 20) & 0x1f) as u8;
    let funct7 = (raw >> 25) & 0x7f;

    let imm_i = ((raw as i32) >> 20) as i64;
    let imm_u = ((raw & 0xffff_f000) as i32) as i64;

    match opcode {
        // LUI
        0b0110111 => Ok(Instr::Lui { rd, imm: imm_u }),
        // AUIPC
        0b0010111 => Ok(Instr::Auipc { rd, imm: imm_u }),
        // JAL
        0b1101111 => {
            let bit20 = (raw >> 31) & 1;
            let bits10_1 = (raw >> 21) & 0x3ff;
            let bit11 = (raw >> 20) & 1;
            let bits19_12 = (raw >> 12) & 0xff;
            let imm21 = (bit20 << 20) | (bits19_12 << 12) | (bit11 << 11) | (bits10_1 << 1);
            let offset = (((imm21 as i32) << 11) >> 11) as i64;
            Ok(Instr::Jal { rd, offset })
        }
        // JALR
        0b1100111 => match funct3 {
            0b000 => Ok(Instr::Jalr {
                rd,
                rs1,
                offset: imm_i,
            }),
            _ => Err(Exception::IllegalInstruction(raw)),
        },
        // BRANCH
        0b1100011 => {
            let bit12 = (raw >> 31) & 1;
            let bits10_5 = (raw >> 25) & 0x3f;
            let bits4_1 = (raw >> 8) & 0xf;
            let bit11 = (raw >> 7) & 1;
            let imm13 = (bit12 << 12) | (bit11 << 11) | (bits10_5 << 5) | (bits4_1 << 1);
            let offset = (((imm13 as i32) << 19) >> 19) as i64;
            match funct3 {
                0b000 => Ok(Instr::Beq { rs1, rs2, offset }),
                0b001 => Ok(Instr::Bne { rs1, rs2, offset }),
                0b100 => Ok(Instr::Blt { rs1, rs2, offset }),
                0b101 => Ok(Instr::Bge { rs1, rs2, offset }),
                0b110 => Ok(Instr::Bltu { rs1, rs2, offset }),
                0b111 => Ok(Instr::Bgeu { rs1, rs2, offset }),
                _ => Err(Exception::IllegalInstruction(raw)),
            }
        }
        // LOAD
        0b0000011 => match funct3 {
            0b000 => Ok(Instr::Lb {
                rd,
                rs1,
                offset: imm_i,
            }),
            0b001 => Ok(Instr::Lh {
                rd,
                rs1,
                offset: imm_i,
            }),
            0b010 => Ok(Instr::Lw {
                rd,
                rs1,
                offset: imm_i,
            }),
            0b011 => Ok(Instr::Ld {
                rd,
                rs1,
                offset: imm_i,
            }),
            0b100 => Ok(Instr::Lbu {
                rd,
                rs1,
                offset: imm_i,
            }),
            0b101 => Ok(Instr::Lhu {
                rd,
                rs1,
                offset: imm_i,
            }),
            0b110 => Ok(Instr::Lwu {
                rd,
                rs1,
                offset: imm_i,
            }),
            _ => Err(Exception::IllegalInstruction(raw)),
        },
        // STORE
        0b0100011 => {
            let imm12 = (funct7 << 5) | (rd as u32);
            let offset = (((imm12 as i32) << 20) >> 20) as i64;
            match funct3 {
                0b000 => Ok(Instr::Sb { rs1, rs2, offset }),
                0b001 => Ok(Instr::Sh { rs1, rs2, offset }),
                0b010 => Ok(Instr::Sw { rs1, rs2, offset }),
                0b011 => Ok(Instr::Sd { rs1, rs2, offset }),
                _ => Err(Exception::IllegalInstruction(raw)),
            }
        }
        // OP-IMM (64-bit)
        0b0010011 => match funct3 {
            0b000 => Ok(Instr::Addi {
                rd,
                rs1,
                imm: imm_i,
            }),
            0b010 => Ok(Instr::Slti {
                rd,
                rs1,
                imm: imm_i,
            }),
            0b011 => Ok(Instr::Sltiu {
                rd,
                rs1,
                imm: imm_i,
            }),
            0b100 => Ok(Instr::Xori {
                rd,
                rs1,
                imm: imm_i,
            }),
            0b110 => Ok(Instr::Ori {
                rd,
                rs1,
                imm: imm_i,
            }),
            0b111 => Ok(Instr::Andi {
                rd,
                rs1,
                imm: imm_i,
            }),
            0b001 => {
                let imm12 = (raw >> 20) & 0xfff;
                let funct6 = (raw >> 26) & 0x3f;
                let shamt = ((raw >> 20) & 0x3f) as u8;
                match funct6 {
                    0b000000 => Ok(Instr::Slli { rd, rs1, shamt }),
                    0b001010 => Ok(Instr::Bseti { rd, rs1, shamt }),
                    0b010010 => Ok(Instr::Bclri { rd, rs1, shamt }),
                    0b011010 => Ok(Instr::Binvi { rd, rs1, shamt }),
                    _ => match imm12 {
                        0x600 => Ok(Instr::Clz { rd, rs1 }),
                        0x601 => Ok(Instr::Ctz { rd, rs1 }),
                        0x602 => Ok(Instr::Cpop { rd, rs1 }),
                        0x604 => Ok(Instr::SextB { rd, rs1 }),
                        0x605 => Ok(Instr::SextH { rd, rs1 }),
                        _ => Err(Exception::IllegalInstruction(raw)),
                    },
                }
            }
            0b101 => {
                let imm12 = (raw >> 20) & 0xfff;
                let funct6 = (raw >> 26) & 0x3f;
                let shamt = ((raw >> 20) & 0x3f) as u8;
                match funct6 {
                    0b000000 => Ok(Instr::Srli { rd, rs1, shamt }),
                    0b010000 => Ok(Instr::Srai { rd, rs1, shamt }),
                    0b010010 => Ok(Instr::Bexti { rd, rs1, shamt }),
                    0b011000 => Ok(Instr::Rori { rd, rs1, shamt }),
                    _ => match imm12 {
                        0x287 => Ok(Instr::OrcB { rd, rs1 }),
                        0x6b8 => Ok(Instr::Rev8 { rd, rs1 }),
                        _ => Err(Exception::IllegalInstruction(raw)),
                    },
                }
            }
            _ => unreachable!(),
        },
        // OP-IMM-32 (RV64I Word Immediate ALU + Zba/Zbb)
        0b0011011 => match funct3 {
            0b000 => Ok(Instr::Addiw {
                rd,
                rs1,
                imm: imm_i,
            }),
            0b001 => {
                let imm12 = (raw >> 20) & 0xfff;
                let funct6 = (raw >> 26) & 0x3f;
                let shamt6 = ((raw >> 20) & 0x3f) as u8;
                if funct7 == 0b0000000 {
                    Ok(Instr::Slliw {
                        rd,
                        rs1,
                        shamt: rs2,
                    })
                } else if funct6 == 0b000010 {
                    Ok(Instr::SlliUw {
                        rd,
                        rs1,
                        shamt: shamt6,
                    })
                } else {
                    match imm12 {
                        0x600 => Ok(Instr::Clzw { rd, rs1 }),
                        0x601 => Ok(Instr::Ctzw { rd, rs1 }),
                        0x602 => Ok(Instr::Cpopw { rd, rs1 }),
                        _ => Err(Exception::IllegalInstruction(raw)),
                    }
                }
            }
            0b101 => match funct7 {
                0b0000000 => Ok(Instr::Srliw {
                    rd,
                    rs1,
                    shamt: rs2,
                }),
                0b0100000 => Ok(Instr::Sraiw {
                    rd,
                    rs1,
                    shamt: rs2,
                }),
                0b0110000 => Ok(Instr::Roriw {
                    rd,
                    rs1,
                    shamt: rs2,
                }),
                _ => Err(Exception::IllegalInstruction(raw)),
            },
            _ => Err(Exception::IllegalInstruction(raw)),
        },
        // OP (64-bit Register-Register, RV64M, Zba, Zbb, Zicond)
        0b0110011 => match (funct7, funct3) {
            (0b0000000, 0b000) => Ok(Instr::Add { rd, rs1, rs2 }),
            (0b0100000, 0b000) => Ok(Instr::Sub { rd, rs1, rs2 }),
            (0b0000000, 0b001) => Ok(Instr::Sll { rd, rs1, rs2 }),
            (0b0000000, 0b010) => Ok(Instr::Slt { rd, rs1, rs2 }),
            (0b0000000, 0b011) => Ok(Instr::Sltu { rd, rs1, rs2 }),
            (0b0000000, 0b100) => Ok(Instr::Xor { rd, rs1, rs2 }),
            (0b0000000, 0b101) => Ok(Instr::Srl { rd, rs1, rs2 }),
            (0b0100000, 0b101) => Ok(Instr::Sra { rd, rs1, rs2 }),
            (0b0000000, 0b110) => Ok(Instr::Or { rd, rs1, rs2 }),
            (0b0000000, 0b111) => Ok(Instr::And { rd, rs1, rs2 }),
            // RV64M
            (0b0000001, 0b000) => Ok(Instr::Mul { rd, rs1, rs2 }),
            (0b0000001, 0b001) => Ok(Instr::Mulh { rd, rs1, rs2 }),
            (0b0000001, 0b010) => Ok(Instr::Mulhsu { rd, rs1, rs2 }),
            (0b0000001, 0b011) => Ok(Instr::Mulhu { rd, rs1, rs2 }),
            (0b0000001, 0b100) => Ok(Instr::Div { rd, rs1, rs2 }),
            (0b0000001, 0b101) => Ok(Instr::Divu { rd, rs1, rs2 }),
            (0b0000001, 0b110) => Ok(Instr::Rem { rd, rs1, rs2 }),
            (0b0000001, 0b111) => Ok(Instr::Remu { rd, rs1, rs2 }),
            // Zba (64-bit address generation)
            (0b0010000, 0b010) => Ok(Instr::Sh1add { rd, rs1, rs2 }),
            (0b0010000, 0b100) => Ok(Instr::Sh2add { rd, rs1, rs2 }),
            (0b0010000, 0b110) => Ok(Instr::Sh3add { rd, rs1, rs2 }),
            // Zbb (64-bit bitwise, min/max, rotate)
            (0b0100000, 0b100) => Ok(Instr::Xnor { rd, rs1, rs2 }),
            (0b0100000, 0b110) => Ok(Instr::Orn { rd, rs1, rs2 }),
            (0b0100000, 0b111) => Ok(Instr::Andn { rd, rs1, rs2 }),
            (0b0000101, 0b100) => Ok(Instr::Min { rd, rs1, rs2 }),
            (0b0000101, 0b101) => Ok(Instr::Minu { rd, rs1, rs2 }),
            (0b0000101, 0b110) => Ok(Instr::Max { rd, rs1, rs2 }),
            (0b0000101, 0b111) => Ok(Instr::Maxu { rd, rs1, rs2 }),
            (0b0110000, 0b001) => Ok(Instr::Rol { rd, rs1, rs2 }),
            (0b0110000, 0b101) => Ok(Instr::Ror { rd, rs1, rs2 }),
            // Zicond v1.0
            (0b0000111, 0b101) => Ok(Instr::CzeroEqz { rd, rs1, rs2 }),
            (0b0000111, 0b111) => Ok(Instr::CzeroNez { rd, rs1, rs2 }),
            // Zbs (64-bit single-bit register operations)
            (0b0100100, 0b001) => Ok(Instr::Bclr { rd, rs1, rs2 }),
            (0b0100100, 0b101) => Ok(Instr::Bext { rd, rs1, rs2 }),
            (0b0110100, 0b001) => Ok(Instr::Binv { rd, rs1, rs2 }),
            (0b0010100, 0b001) => Ok(Instr::Bset { rd, rs1, rs2 }),
            _ => Err(Exception::IllegalInstruction(raw)),
        },
        // OP-32 (RV64I/M/Zba/Zbb 32-bit Word Register-Register)
        0b0111011 => match (funct7, funct3) {
            (0b0000000, 0b000) => Ok(Instr::Addw { rd, rs1, rs2 }),
            (0b0100000, 0b000) => Ok(Instr::Subw { rd, rs1, rs2 }),
            (0b0000000, 0b001) => Ok(Instr::Sllw { rd, rs1, rs2 }),
            (0b0000000, 0b101) => Ok(Instr::Srlw { rd, rs1, rs2 }),
            (0b0100000, 0b101) => Ok(Instr::Sraw { rd, rs1, rs2 }),
            // RV64M Word
            (0b0000001, 0b000) => Ok(Instr::Mulw { rd, rs1, rs2 }),
            (0b0000001, 0b100) => Ok(Instr::Divw { rd, rs1, rs2 }),
            (0b0000001, 0b101) => Ok(Instr::Divuw { rd, rs1, rs2 }),
            (0b0000001, 0b110) => Ok(Instr::Remw { rd, rs1, rs2 }),
            (0b0000001, 0b111) => Ok(Instr::Remuw { rd, rs1, rs2 }),
            // Zba Word
            (0b0000100, 0b000) => Ok(Instr::AddUw { rd, rs1, rs2 }),
            (0b0010000, 0b010) => Ok(Instr::Sh1addUw { rd, rs1, rs2 }),
            (0b0010000, 0b100) => Ok(Instr::Sh2addUw { rd, rs1, rs2 }),
            (0b0010000, 0b110) => Ok(Instr::Sh3addUw { rd, rs1, rs2 }),
            // Zbb Word & RV64 ZextH
            (0b0000100, 0b100) if rs2 == 0 => Ok(Instr::ZextH { rd, rs1 }),
            (0b0110000, 0b001) => Ok(Instr::Rolw { rd, rs1, rs2 }),
            (0b0110000, 0b101) => Ok(Instr::Rorw { rd, rs1, rs2 }),
            _ => Err(Exception::IllegalInstruction(raw)),
        },
        // MISC-MEM (FENCE / FENCE.I)
        0b0001111 => match funct3 {
            0b000 => Ok(Instr::Fence),
            0b001 => Ok(Instr::FenceI),
            _ => Err(Exception::IllegalInstruction(raw)),
        },
        // AMO (RV64A)
        0b0101111 => {
            let funct5 = (raw >> 27) & 0x1f;
            let aq = ((raw >> 26) & 1) != 0;
            let rl = ((raw >> 25) & 1) != 0;
            match (funct3, funct5) {
                (0b010, 0b00010) if rs2 == 0 => Ok(Instr::LrW { rd, rs1, aq, rl }),
                (0b010, 0b00011) => Ok(Instr::ScW {
                    rd,
                    rs1,
                    rs2,
                    aq,
                    rl,
                }),
                (0b010, 0b00001) => Ok(Instr::AmoswapW {
                    rd,
                    rs1,
                    rs2,
                    aq,
                    rl,
                }),
                (0b010, 0b00000) => Ok(Instr::AmoaddW {
                    rd,
                    rs1,
                    rs2,
                    aq,
                    rl,
                }),
                (0b010, 0b00100) => Ok(Instr::AmoxorW {
                    rd,
                    rs1,
                    rs2,
                    aq,
                    rl,
                }),
                (0b010, 0b01100) => Ok(Instr::AmoandW {
                    rd,
                    rs1,
                    rs2,
                    aq,
                    rl,
                }),
                (0b010, 0b01000) => Ok(Instr::AmoorW {
                    rd,
                    rs1,
                    rs2,
                    aq,
                    rl,
                }),
                (0b010, 0b10000) => Ok(Instr::AmominW {
                    rd,
                    rs1,
                    rs2,
                    aq,
                    rl,
                }),
                (0b010, 0b10100) => Ok(Instr::AmomaxW {
                    rd,
                    rs1,
                    rs2,
                    aq,
                    rl,
                }),
                (0b010, 0b11000) => Ok(Instr::AmominuW {
                    rd,
                    rs1,
                    rs2,
                    aq,
                    rl,
                }),
                (0b010, 0b11100) => Ok(Instr::AmomaxuW {
                    rd,
                    rs1,
                    rs2,
                    aq,
                    rl,
                }),

                (0b011, 0b00010) if rs2 == 0 => Ok(Instr::LrD { rd, rs1, aq, rl }),
                (0b011, 0b00011) => Ok(Instr::ScD {
                    rd,
                    rs1,
                    rs2,
                    aq,
                    rl,
                }),
                (0b011, 0b00001) => Ok(Instr::AmoswapD {
                    rd,
                    rs1,
                    rs2,
                    aq,
                    rl,
                }),
                (0b011, 0b00000) => Ok(Instr::AmoaddD {
                    rd,
                    rs1,
                    rs2,
                    aq,
                    rl,
                }),
                (0b011, 0b00100) => Ok(Instr::AmoxorD {
                    rd,
                    rs1,
                    rs2,
                    aq,
                    rl,
                }),
                (0b011, 0b01100) => Ok(Instr::AmoandD {
                    rd,
                    rs1,
                    rs2,
                    aq,
                    rl,
                }),
                (0b011, 0b01000) => Ok(Instr::AmoorD {
                    rd,
                    rs1,
                    rs2,
                    aq,
                    rl,
                }),
                (0b011, 0b10000) => Ok(Instr::AmominD {
                    rd,
                    rs1,
                    rs2,
                    aq,
                    rl,
                }),
                (0b011, 0b10100) => Ok(Instr::AmomaxD {
                    rd,
                    rs1,
                    rs2,
                    aq,
                    rl,
                }),
                (0b011, 0b11000) => Ok(Instr::AmominuD {
                    rd,
                    rs1,
                    rs2,
                    aq,
                    rl,
                }),
                (0b011, 0b11100) => Ok(Instr::AmomaxuD {
                    rd,
                    rs1,
                    rs2,
                    aq,
                    rl,
                }),
                _ => Err(Exception::IllegalInstruction(raw)),
            }
        }
        // SYSTEM (Zicsr + Privileged)
        0b1110011 => {
            let csr = ((raw >> 20) & 0xfff) as u16;
            match funct3 {
                0b000 => match raw {
                    0x0000_0073 => Ok(Instr::Ecall),
                    0x0010_0073 => Ok(Instr::Ebreak),
                    0x3020_0073 => Ok(Instr::Mret),
                    0x1020_0073 => Ok(Instr::Sret),
                    0x1050_0073 => Ok(Instr::Wfi),
                    _ if funct7 == 0b0001001 && rd == 0 => Ok(Instr::SfenceVma { rs1, rs2 }),
                    _ => Err(Exception::IllegalInstruction(raw)),
                },
                0b001 => Ok(Instr::Csrrw { rd, rs1, csr }),
                0b010 => Ok(Instr::Csrrs { rd, rs1, csr }),
                0b011 => Ok(Instr::Csrrc { rd, rs1, csr }),
                0b101 => Ok(Instr::Csrrwi { rd, zimm: rs1, csr }),
                0b110 => Ok(Instr::Csrrsi { rd, zimm: rs1, csr }),
                0b111 => Ok(Instr::Csrrci { rd, zimm: rs1, csr }),
                _ => Err(Exception::IllegalInstruction(raw)),
            }
        }
        _ => Err(Exception::IllegalInstruction(raw)),
    }
}

/// 解码单条 16 位 RV64C 压缩指令（Quadrant 0 / 1 / 2），并将其展开为规范化 32 位语义 [`Instr`]。
pub fn decode_rvc(raw16: u16) -> Result<Instr, Exception> {
    let raw32 = raw16 as u32;
    if raw16 == 0 {
        return Err(Exception::IllegalInstruction(0));
    }

    let op = raw16 & 0b11;
    let funct3 = (raw16 >> 13) & 0b111;
    let rd_rs1 = ((raw16 >> 7) & 0x1f) as u8;
    let rs2 = ((raw16 >> 2) & 0x1f) as u8;
    let rs1_p = (((raw16 >> 7) & 0b111) + 8) as u8;
    let rd_p = (((raw16 >> 2) & 0b111) + 8) as u8;
    let rs2_p = rd_p;

    match op {
        // ====================================================================
        // Quadrant 0 (op = 00)
        // ====================================================================
        0b00 => match funct3 {
            // C.ADDI4SPN: addi rd', x2, nzuimm[9:2]
            0b000 => {
                let nzuimm = (((raw16 >> 7) & 0xf) << 6)
                    | (((raw16 >> 11) & 0x3) << 4)
                    | (((raw16 >> 5) & 0x1) << 3)
                    | (((raw16 >> 6) & 0x1) << 2);
                if nzuimm == 0 {
                    return Err(Exception::IllegalInstruction(raw32));
                }
                Ok(Instr::Addi {
                    rd: rd_p,
                    rs1: 2,
                    imm: nzuimm as i64,
                })
            }
            // C.LW: lw rd', offset[6:2](rs1')
            0b010 => {
                let offset = ((((raw16 >> 5) & 0x1) << 6)
                    | (((raw16 >> 10) & 0x7) << 3)
                    | (((raw16 >> 6) & 0x1) << 2)) as i64;
                Ok(Instr::Lw {
                    rd: rd_p,
                    rs1: rs1_p,
                    offset,
                })
            }
            // C.LD (RV64C): ld rd', offset[7:3](rs1')
            0b011 => {
                let offset =
                    ((((raw16 >> 5) & 0x3) << 6) | (((raw16 >> 10) & 0x7) << 3)) as i64;
                Ok(Instr::Ld {
                    rd: rd_p,
                    rs1: rs1_p,
                    offset,
                })
            }
            // C.SW: sw rs2', offset[6:2](rs1')
            0b110 => {
                let offset = ((((raw16 >> 5) & 0x1) << 6)
                    | (((raw16 >> 10) & 0x7) << 3)
                    | (((raw16 >> 6) & 0x1) << 2)) as i64;
                Ok(Instr::Sw {
                    rs1: rs1_p,
                    rs2: rs2_p,
                    offset,
                })
            }
            // C.SD (RV64C): sd rs2', offset[7:3](rs1')
            0b111 => {
                let offset =
                    ((((raw16 >> 5) & 0x3) << 6) | (((raw16 >> 10) & 0x7) << 3)) as i64;
                Ok(Instr::Sd {
                    rs1: rs1_p,
                    rs2: rs2_p,
                    offset,
                })
            }
            _ => Err(Exception::IllegalInstruction(raw32)),
        },

        // ====================================================================
        // Quadrant 1 (op = 01)
        // ====================================================================
        0b01 => {
            let imm6_raw = (((raw16 >> 12) & 0x1) << 5) | ((raw16 >> 2) & 0x1f);
            let imm6 = (((imm6_raw as i32) << 26) >> 26) as i64;

            match funct3 {
                // C.NOP / C.ADDI
                0b000 => Ok(Instr::Addi {
                    rd: rd_rs1,
                    rs1: rd_rs1,
                    imm: if rd_rs1 == 0 { 0 } else { imm6 },
                }),
                // C.ADDIW (RV64C; rd == 0 is reserved)
                0b001 => {
                    if rd_rs1 == 0 {
                        return Err(Exception::IllegalInstruction(raw32));
                    }
                    Ok(Instr::Addiw {
                        rd: rd_rs1,
                        rs1: rd_rs1,
                        imm: imm6,
                    })
                }
                // C.LI: addi rd, x0, imm[5:0]
                0b010 => Ok(Instr::Addi {
                    rd: rd_rs1,
                    rs1: 0,
                    imm: imm6,
                }),
                // C.ADDI16SP (rd == 2) / C.LUI (rd != 0, 2)
                0b011 => {
                    if rd_rs1 == 2 {
                        let nzimm10 = (((raw16 >> 12) & 0x1) << 9)
                            | (((raw16 >> 3) & 0x3) << 7)
                            | (((raw16 >> 5) & 0x1) << 6)
                            | (((raw16 >> 2) & 0x1) << 5)
                            | (((raw16 >> 6) & 0x1) << 4);
                        if nzimm10 == 0 {
                            return Err(Exception::IllegalInstruction(raw32));
                        }
                        let imm = (((nzimm10 as i32) << 22) >> 22) as i64;
                        Ok(Instr::Addi {
                            rd: 2,
                            rs1: 2,
                            imm,
                        })
                    } else {
                        if imm6 == 0 {
                            return Err(Exception::IllegalInstruction(raw32));
                        }
                        Ok(Instr::Lui {
                            rd: rd_rs1,
                            imm: imm6 << 12,
                        })
                    }
                }
                // Arithmetic & Shifts (C.SRLI, C.SRAI, C.ANDI, C.SUB, C.XOR, C.OR, C.AND, C.SUBW, C.ADDW)
                0b100 => {
                    let funct2 = (raw16 >> 10) & 0b11;
                    let shamt = imm6_raw as u8;
                    match funct2 {
                        0b00 => Ok(Instr::Srli {
                            rd: rs1_p,
                            rs1: rs1_p,
                            shamt,
                        }),
                        0b01 => Ok(Instr::Srai {
                            rd: rs1_p,
                            rs1: rs1_p,
                            shamt,
                        }),
                        0b10 => Ok(Instr::Andi {
                            rd: rs1_p,
                            rs1: rs1_p,
                            imm: imm6,
                        }),
                        0b11 => {
                            let bit12 = (raw16 >> 12) & 0x1;
                            let sub_op = (raw16 >> 5) & 0b11;
                            match (bit12, sub_op) {
                                (0, 0b00) => Ok(Instr::Sub {
                                    rd: rs1_p,
                                    rs1: rs1_p,
                                    rs2: rs2_p,
                                }),
                                (0, 0b01) => Ok(Instr::Xor {
                                    rd: rs1_p,
                                    rs1: rs1_p,
                                    rs2: rs2_p,
                                }),
                                (0, 0b10) => Ok(Instr::Or {
                                    rd: rs1_p,
                                    rs1: rs1_p,
                                    rs2: rs2_p,
                                }),
                                (0, 0b11) => Ok(Instr::And {
                                    rd: rs1_p,
                                    rs1: rs1_p,
                                    rs2: rs2_p,
                                }),
                                (1, 0b00) => Ok(Instr::Subw {
                                    rd: rs1_p,
                                    rs1: rs1_p,
                                    rs2: rs2_p,
                                }),
                                (1, 0b01) => Ok(Instr::Addw {
                                    rd: rs1_p,
                                    rs1: rs1_p,
                                    rs2: rs2_p,
                                }),
                                _ => Err(Exception::IllegalInstruction(raw32)),
                            }
                        }
                        _ => unreachable!(),
                    }
                }
                // C.J: jal x0, offset[11:1]
                0b101 => {
                    let imm12 = (((raw16 >> 12) & 0x1) << 11)
                        | (((raw16 >> 8) & 0x1) << 10)
                        | (((raw16 >> 9) & 0x3) << 8)
                        | (((raw16 >> 6) & 0x1) << 7)
                        | (((raw16 >> 7) & 0x1) << 6)
                        | (((raw16 >> 2) & 0x1) << 5)
                        | (((raw16 >> 11) & 0x1) << 4)
                        | (((raw16 >> 3) & 0x7) << 1);
                    let offset = (((imm12 as i32) << 20) >> 20) as i64;
                    Ok(Instr::Jal { rd: 0, offset })
                }
                // C.BEQZ / C.BNEZ
                0b110 | 0b111 => {
                    let imm9 = (((raw16 >> 12) & 0x1) << 8)
                        | (((raw16 >> 5) & 0x3) << 6)
                        | (((raw16 >> 2) & 0x1) << 5)
                        | (((raw16 >> 10) & 0x3) << 3)
                        | (((raw16 >> 3) & 0x3) << 1);
                    let offset = (((imm9 as i32) << 23) >> 23) as i64;
                    if funct3 == 0b110 {
                        Ok(Instr::Beq {
                            rs1: rs1_p,
                            rs2: 0,
                            offset,
                        })
                    } else {
                        Ok(Instr::Bne {
                            rs1: rs1_p,
                            rs2: 0,
                            offset,
                        })
                    }
                }
                _ => unreachable!(),
            }
        }

        // ====================================================================
        // Quadrant 2 (op = 10)
        // ====================================================================
        0b10 => match funct3 {
            // C.SLLI: slli rd, rd, shamt[5:0]
            0b000 => {
                let shamt = ((((raw16 >> 12) & 0x1) << 5) | ((raw16 >> 2) & 0x1f)) as u8;
                Ok(Instr::Slli {
                    rd: rd_rs1,
                    rs1: rd_rs1,
                    shamt,
                })
            }
            // C.LWSP: lw rd, offset[7:2](x2) (rd == 0 reserved)
            0b010 => {
                if rd_rs1 == 0 {
                    return Err(Exception::IllegalInstruction(raw32));
                }
                let offset = ((((raw16 >> 2) & 0x3) << 6)
                    | (((raw16 >> 12) & 0x1) << 5)
                    | (((raw16 >> 4) & 0x7) << 2)) as i64;
                Ok(Instr::Lw {
                    rd: rd_rs1,
                    rs1: 2,
                    offset,
                })
            }
            // C.LDSP (RV64C): ld rd, offset[8:3](x2) (rd == 0 reserved)
            0b011 => {
                if rd_rs1 == 0 {
                    return Err(Exception::IllegalInstruction(raw32));
                }
                let offset = ((((raw16 >> 2) & 0x7) << 6)
                    | (((raw16 >> 12) & 0x1) << 5)
                    | (((raw16 >> 5) & 0x3) << 3)) as i64;
                Ok(Instr::Ld {
                    rd: rd_rs1,
                    rs1: 2,
                    offset,
                })
            }
            // C.JR / C.MV / C.EBREAK / C.JALR / C.ADD
            0b100 => {
                let bit12 = (raw16 >> 12) & 0x1;
                if bit12 == 0 {
                    if rs2 == 0 {
                        // C.JR (rs1 == 0 reserved)
                        if rd_rs1 == 0 {
                            return Err(Exception::IllegalInstruction(raw32));
                        }
                        Ok(Instr::Jalr {
                            rd: 0,
                            rs1: rd_rs1,
                            offset: 0,
                        })
                    } else {
                        // C.MV: add rd, x0, rs2
                        Ok(Instr::Add {
                            rd: rd_rs1,
                            rs1: 0,
                            rs2,
                        })
                    }
                } else if rd_rs1 == 0 && rs2 == 0 {
                    // C.EBREAK
                    Ok(Instr::Ebreak)
                } else if rs2 == 0 {
                    // C.JALR: jalr x1, 0(rs1)
                    Ok(Instr::Jalr {
                        rd: 1,
                        rs1: rd_rs1,
                        offset: 0,
                    })
                } else {
                    // C.ADD: add rd, rd, rs2
                    Ok(Instr::Add {
                        rd: rd_rs1,
                        rs1: rd_rs1,
                        rs2,
                    })
                }
            }
            // C.SWSP: sw rs2, offset[7:2](x2)
            0b110 => {
                let offset =
                    ((((raw16 >> 7) & 0x3) << 6) | (((raw16 >> 9) & 0xf) << 2)) as i64;
                Ok(Instr::Sw {
                    rs1: 2,
                    rs2,
                    offset,
                })
            }
            // C.SDSP (RV64C): sd rs2, offset[8:3](x2)
            0b111 => {
                let offset =
                    ((((raw16 >> 7) & 0x7) << 6) | (((raw16 >> 10) & 0x7) << 3)) as i64;
                Ok(Instr::Sd {
                    rs1: 2,
                    rs2,
                    offset,
                })
            }
            _ => Err(Exception::IllegalInstruction(raw32)),
        },

        // Quadrant 3 (0b11) belongs to >=32-bit instructions, not RVC
        _ => Err(Exception::IllegalInstruction(raw32)),
    }
}
