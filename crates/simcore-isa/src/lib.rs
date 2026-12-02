//! # `simcore-isa` — SimCore RISC-V 全系统模拟器指令集架构核心库
//!
//! 本 crate 是 **SimCore** 教学与系统剖析 RISC-V 全系统模拟器的底层指令集架构（ISA）基础库，
//! 采用 **零外部依赖纯 Rust（Zero-Dependency Pure Rust）** 实现，完整覆盖：
//! - **RV64I**：64 位基础整数指令集（含 32 位字操作 `*W` 指令与严格符号扩展语义）
//! - **RV64M**：64 位/32 位整数乘除法扩展（13 条指令）
//! - **RV64A**：原子读-改-写（AMO）与保留加载/条件存储（`LR/SC`）扩展（22 条 `.w`/`.d` 指令）
//! - **RV64C**：16 位压缩指令集（Quadrant 0/1/2 全指令无损展开为规范化 [`Instr`]）
//! - **RVA22/RVA23 `B` (`Zba` + `Zbb` + `Zbs`) + `Zicond`**：完整 RISC-V 标准位操作扩展（地址生成 8 条、基础位操作 24 条、单比特操作 8 条）与无分支条件归零（2 条）
//! - **Zicsr & Zifencei**：控制状态寄存器原子访问、指令流同步栅栏
//! - **Privileged ISA (v1.12)**：M/S/U 三级特权模式、`mret`/`sret`/`wfi`/`sfence.vma`、标准 CSR 地址/掩码以及同步异常/异步中断编码

#![forbid(unsafe_code)]

pub mod csr;
pub mod decode;
pub mod disasm;
pub mod encode;
pub mod opcodes;
pub mod regs;
pub mod trap;

pub use csr::*;
pub use decode::{decode, decode_rvc, decode_u32};
pub use disasm::disassemble;
pub use encode::encode_u32;
pub use opcodes::{DecodedInstr, Instr};
pub use regs::{parse_reg, reg_abi_name, REG_ABI_NAMES};
pub use trap::{Exception, Interrupt, PrivMode, Trap, TRAP_INTERRUPT_BIT};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_priv_mode_conversions_and_ordering() {
        assert_eq!(PrivMode::from_u8(0), Some(PrivMode::User));
        assert_eq!(PrivMode::from_u8(1), Some(PrivMode::Supervisor));
        assert_eq!(PrivMode::from_u8(2), None);
        assert_eq!(PrivMode::from_u8(3), Some(PrivMode::Machine));
        assert_eq!(PrivMode::from_u8(4), None);

        assert_eq!(PrivMode::User.as_str(), "U");
        assert_eq!(PrivMode::Supervisor.as_str(), "S");
        assert_eq!(PrivMode::Machine.as_str(), "M");
        assert_eq!(PrivMode::Supervisor.full_name(), "Supervisor");

        assert!(PrivMode::User < PrivMode::Supervisor);
        assert!(PrivMode::Supervisor < PrivMode::Machine);
    }

    #[test]
    fn test_trap_exception_cause_codes() {
        let cases = [
            (Exception::InstructionAddrMisaligned, 0, "InstructionAddrMisaligned"),
            (Exception::InstructionAccessFault, 1, "InstructionAccessFault"),
            (Exception::IllegalInstruction(0xdead_beef), 2, "IllegalInstruction"),
            (Exception::Breakpoint, 3, "Breakpoint"),
            (Exception::LoadAddrMisaligned, 4, "LoadAddrMisaligned"),
            (Exception::LoadAccessFault, 5, "LoadAccessFault"),
            (Exception::StoreAddrMisaligned, 6, "StoreAddrMisaligned"),
            (Exception::StoreAccessFault, 7, "StoreAccessFault"),
            (Exception::EnvCallFromU, 8, "EnvCallFromU"),
            (Exception::EnvCallFromS, 9, "EnvCallFromS"),
            (Exception::EnvCallFromM, 11, "EnvCallFromM"),
            (Exception::InstructionPageFault, 12, "InstructionPageFault"),
            (Exception::LoadPageFault, 13, "LoadPageFault"),
            (Exception::StorePageFault, 15, "StorePageFault"),
        ];

        for (exc, expected_code, expected_name) in cases {
            let trap = Trap::Exception(exc);
            assert!(!trap.is_interrupt());
            assert_eq!(trap.cause_code(), expected_code);
            assert_eq!(trap.cause_code() & (1u64 << 63), 0);
            assert_eq!(trap.name(), expected_name);
        }
    }

    #[test]
    fn test_trap_interrupt_cause_codes_set_bit_63() {
        let bit63 = 1u64 << 63;
        let cases = [
            (Interrupt::SupervisorSoftware, 1, "SupervisorSoftware"),
            (Interrupt::MachineSoftware, 3, "MachineSoftware"),
            (Interrupt::SupervisorTimer, 5, "SupervisorTimer"),
            (Interrupt::MachineTimer, 7, "MachineTimer"),
            (Interrupt::SupervisorExternal, 9, "SupervisorExternal"),
            (Interrupt::MachineExternal, 11, "MachineExternal"),
        ];

        for (intr, code, expected_name) in cases {
            let trap = Trap::Interrupt(intr);
            assert!(trap.is_interrupt());
            assert_eq!(trap.cause_code(), bit63 | code);
            assert_ne!(trap.cause_code() & bit63, 0);
            assert_eq!(trap.name(), expected_name);
        }
    }

    #[test]
    fn test_register_abi_and_parsing() {
        for idx in 0u8..32 {
            let abi = reg_abi_name(idx);
            assert_ne!(abi, "invalid");
            assert_eq!(parse_reg(abi), Some(idx));
            assert_eq!(parse_reg(&format!("x{idx}")), Some(idx));
            assert_eq!(parse_reg(&abi.to_ascii_uppercase()), Some(idx));
        }
        assert_eq!(parse_reg("fp"), Some(8));
        assert_eq!(parse_reg("FP"), Some(8));
        assert_eq!(parse_reg(" s0 "), Some(8));
        assert_eq!(reg_abi_name(32), "invalid");
        assert_eq!(parse_reg("x32"), None);
        assert_eq!(parse_reg("a8"), None);
        assert_eq!(parse_reg(""), None);
    }

    #[test]
    fn test_csr_metadata_and_masks() {
        let required_csrs = [
            (CSR_SSTATUS, 0x100, "sstatus"),
            (CSR_SIE, 0x104, "sie"),
            (CSR_STVEC, 0x105, "stvec"),
            (CSR_SCOUNTEREN, 0x106, "scounteren"),
            (CSR_SSCRATCH, 0x140, "sscratch"),
            (CSR_SEPC, 0x141, "sepc"),
            (CSR_SCAUSE, 0x142, "scause"),
            (CSR_STVAL, 0x143, "stval"),
            (CSR_SIP, 0x144, "sip"),
            (CSR_SATP, 0x180, "satp"),
            (CSR_MSTATUS, 0x300, "mstatus"),
            (CSR_MISA, 0x301, "misa"),
            (CSR_MEDELEG, 0x302, "medeleg"),
            (CSR_MIDELEG, 0x303, "mideleg"),
            (CSR_MIE, 0x304, "mie"),
            (CSR_MTVEC, 0x305, "mtvec"),
            (CSR_MCOUNTEREN, 0x306, "mcounteren"),
            (CSR_MSCRATCH, 0x340, "mscratch"),
            (CSR_MEPC, 0x341, "mepc"),
            (CSR_MCAUSE, 0x342, "mcause"),
            (CSR_MTVAL, 0x343, "mtval"),
            (CSR_MIP, 0x344, "mip"),
            (CSR_PMPCFG0, 0x3A0, "pmpcfg0"),
            (CSR_PMPADDR0, 0x3B0, "pmpaddr0"),
            (CSR_MCYCLE, 0xB00, "mcycle"),
            (CSR_MINSTRET, 0xB02, "minstret"),
            (CSR_CYCLE, 0xC00, "cycle"),
            (CSR_TIME, 0xC01, "time"),
            (CSR_INSTRET, 0xC02, "instret"),
            (CSR_MVENDORID, 0xF11, "mvendorid"),
            (CSR_MARCHID, 0xF12, "marchid"),
            (CSR_MIMPID, 0xF13, "mimpid"),
            (CSR_MHARTID, 0xF14, "mhartid"),
        ];

        for (c, expected_addr, expected_name) in required_csrs {
            assert_eq!(c, expected_addr);
            assert_eq!(csr_name(c), Some(expected_name));
            assert_eq!(parse_csr(expected_name), Some(c));
            assert_eq!(parse_csr(&expected_name.to_ascii_uppercase()), Some(c));
        }

        assert_eq!(parse_csr("0x300"), Some(CSR_MSTATUS));
        assert_eq!(parse_csr("0x1000"), None);
        assert_eq!(csr_name(0x999), None);

        // Verify architectural status & interrupt bit positions
        assert_eq!(STATUS_SIE, 1 << 1);
        assert_eq!(STATUS_MIE, 1 << 3);
        assert_eq!(STATUS_SPIE, 1 << 5);
        assert_eq!(STATUS_MPIE, 1 << 7);
        assert_eq!(STATUS_SPP, 1 << 8);
        assert_eq!(STATUS_MPP_MASK, 0b11 << 11);
        assert_eq!(STATUS_SUM, 1 << 18);
        assert_eq!(STATUS_MXR, 1 << 19);
        assert_eq!(MIE_SSIE, 1 << 1);
        assert_eq!(MIE_MSIE, 1 << 3);
        assert_eq!(MIE_STIE, 1 << 5);
        assert_eq!(MIE_MTIE, 1 << 7);
        assert_eq!(MIE_SEIE, 1 << 9);
        assert_eq!(MIE_MEIE, 1 << 11);
    }

    #[test]
    fn test_lui_auipc_sign_extension_rv64() {
        // `lui a0, 0x10000` -> 0x10000537 (UART0_BASE = +0x1000_0000)
        let raw_pos = 0x1000_0537u32;
        let op_pos = decode_u32(raw_pos).unwrap();
        assert_eq!(op_pos, Instr::Lui { rd: 10, imm: 0x1000_0000 });
        assert_eq!(encode_u32(&op_pos).unwrap(), raw_pos);

        // `lui a0, 0x80000` -> 0x80000537 (DRAM_BASE sign-extended from bit 31 = -0x8000_0000)
        let raw_neg = 0x8000_0537u32;
        let op_neg = decode_u32(raw_neg).unwrap();
        assert_eq!(op_neg, Instr::Lui { rd: 10, imm: -0x8000_0000 });
        assert_eq!(encode_u32(&op_neg).unwrap(), raw_neg);

        // `auipc sp, 0xfffff` -> -4096
        let auipc_neg = Instr::Auipc { rd: 2, imm: -4096 };
        let word = encode_u32(&auipc_neg).unwrap();
        assert_eq!(word, 0xffff_f117);
        assert_eq!(decode_u32(word).unwrap(), auipc_neg);
    }

    #[test]
    fn test_jumps_and_branches_boundary_offsets() {
        for offset in [-1_048_576i64, -4, 0, 4, 1_048_574] {
            let jal = Instr::Jal { rd: 1, offset };
            let raw = encode_u32(&jal).unwrap();
            assert_eq!(decode_u32(raw).unwrap(), jal);
        }

        for offset in [-2048i64, -1, 0, 1, 2047] {
            let jalr = Instr::Jalr {
                rd: 1,
                rs1: 5,
                offset,
            };
            let raw = encode_u32(&jalr).unwrap();
            assert_eq!(decode_u32(raw).unwrap(), jalr);
        }

        for offset in [-4096i64, -8, 0, 12, 4094] {
            let branches = [
                Instr::Beq { rs1: 10, rs2: 11, offset },
                Instr::Bne { rs1: 10, rs2: 11, offset },
                Instr::Blt { rs1: 10, rs2: 11, offset },
                Instr::Bge { rs1: 10, rs2: 11, offset },
                Instr::Bltu { rs1: 10, rs2: 11, offset },
                Instr::Bgeu { rs1: 10, rs2: 11, offset },
            ];
            for br in branches {
                let raw = encode_u32(&br).unwrap();
                assert_eq!(decode_u32(raw).unwrap(), br);
            }
        }
    }

    #[test]
    fn test_loads_and_stores_roundtrip_and_sign_ext() {
        for offset in [-2048i64, -16, 0, 24, 2047] {
            let ops = [
                Instr::Lb { rd: 5, rs1: 2, offset },
                Instr::Lh { rd: 6, rs1: 2, offset },
                Instr::Lw { rd: 7, rs1: 2, offset },
                Instr::Ld { rd: 8, rs1: 2, offset },
                Instr::Lbu { rd: 9, rs1: 2, offset },
                Instr::Lhu { rd: 10, rs1: 2, offset },
                Instr::Lwu { rd: 11, rs1: 2, offset },
                Instr::Sb { rs1: 2, rs2: 12, offset },
                Instr::Sh { rs1: 2, rs2: 13, offset },
                Instr::Sw { rs1: 2, rs2: 14, offset },
                Instr::Sd { rs1: 2, rs2: 15, offset },
            ];
            for op in ops {
                let raw = encode_u32(&op).unwrap();
                assert_eq!(decode_u32(raw).unwrap(), op);
            }
        }
    }

    #[test]
    fn test_rv64i_alu_imm_and_word_shifts() {
        let ops = [
            Instr::Addi { rd: 10, rs1: 11, imm: -2048 },
            Instr::Addi { rd: 10, rs1: 11, imm: 2047 },
            Instr::Slti { rd: 10, rs1: 11, imm: -1 },
            Instr::Sltiu { rd: 10, rs1: 11, imm: 1 },
            Instr::Xori { rd: 10, rs1: 11, imm: -1 },
            Instr::Ori { rd: 10, rs1: 11, imm: 0x555 },
            Instr::Andi { rd: 10, rs1: 11, imm: -16 },
            Instr::Slli { rd: 10, rs1: 11, shamt: 0 },
            Instr::Slli { rd: 10, rs1: 11, shamt: 63 },
            Instr::Srli { rd: 10, rs1: 11, shamt: 63 },
            Instr::Srai { rd: 10, rs1: 11, shamt: 63 },
            Instr::Addiw { rd: 10, rs1: 11, imm: -100 },
            Instr::Slliw { rd: 10, rs1: 11, shamt: 31 },
            Instr::Srliw { rd: 10, rs1: 11, shamt: 31 },
            Instr::Sraiw { rd: 10, rs1: 11, shamt: 31 },
        ];
        for op in ops {
            let raw = encode_u32(&op).unwrap();
            assert_eq!(decode_u32(raw).unwrap(), op);
        }

        // RV64I SLLIW with shamt[5] == 1 (bit 25 = 1) must be IllegalInstruction
        let illegal_slliw = (1u32 << 25) | (11 << 15) | (0b001 << 12) | (10 << 7) | 0b0011011;
        assert_eq!(
            decode_u32(illegal_slliw),
            Err(Exception::IllegalInstruction(illegal_slliw))
        );
    }

    #[test]
    fn test_rv64i_and_rv64m_register_ops_roundtrip() {
        let ops = [
            Instr::Add { rd: 1, rs1: 2, rs2: 3 },
            Instr::Sub { rd: 4, rs1: 5, rs2: 6 },
            Instr::Sll { rd: 7, rs1: 8, rs2: 9 },
            Instr::Slt { rd: 10, rs1: 11, rs2: 12 },
            Instr::Sltu { rd: 13, rs1: 14, rs2: 15 },
            Instr::Xor { rd: 16, rs1: 17, rs2: 18 },
            Instr::Srl { rd: 19, rs1: 20, rs2: 21 },
            Instr::Sra { rd: 22, rs1: 23, rs2: 24 },
            Instr::Or { rd: 25, rs1: 26, rs2: 27 },
            Instr::And { rd: 28, rs1: 29, rs2: 30 },
            Instr::Addw { rd: 1, rs1: 2, rs2: 3 },
            Instr::Subw { rd: 4, rs1: 5, rs2: 6 },
            Instr::Sllw { rd: 7, rs1: 8, rs2: 9 },
            Instr::Srlw { rd: 10, rs1: 11, rs2: 12 },
            Instr::Sraw { rd: 13, rs1: 14, rs2: 15 },
            // All 13 RV64M instructions
            Instr::Mul { rd: 10, rs1: 11, rs2: 12 },
            Instr::Mulh { rd: 10, rs1: 11, rs2: 12 },
            Instr::Mulhsu { rd: 10, rs1: 11, rs2: 12 },
            Instr::Mulhu { rd: 10, rs1: 11, rs2: 12 },
            Instr::Div { rd: 10, rs1: 11, rs2: 12 },
            Instr::Divu { rd: 10, rs1: 11, rs2: 12 },
            Instr::Rem { rd: 10, rs1: 11, rs2: 12 },
            Instr::Remu { rd: 10, rs1: 11, rs2: 12 },
            Instr::Mulw { rd: 10, rs1: 11, rs2: 12 },
            Instr::Divw { rd: 10, rs1: 11, rs2: 12 },
            Instr::Divuw { rd: 10, rs1: 11, rs2: 12 },
            Instr::Remw { rd: 10, rs1: 11, rs2: 12 },
            Instr::Remuw { rd: 10, rs1: 11, rs2: 12 },
        ];
        for op in ops {
            let raw = encode_u32(&op).unwrap();
            assert_eq!(decode_u32(raw).unwrap(), op);
        }
    }

    #[test]
    fn test_rv64a_all_22_atomics_and_aq_rl_flags() {
        for (aq, rl) in [(false, false), (true, false), (false, true), (true, true)] {
            let ops = [
                Instr::LrW { rd: 10, rs1: 11, aq, rl },
                Instr::ScW { rd: 10, rs1: 11, rs2: 12, aq, rl },
                Instr::AmoswapW { rd: 10, rs1: 11, rs2: 12, aq, rl },
                Instr::AmoaddW { rd: 10, rs1: 11, rs2: 12, aq, rl },
                Instr::AmoxorW { rd: 10, rs1: 11, rs2: 12, aq, rl },
                Instr::AmoandW { rd: 10, rs1: 11, rs2: 12, aq, rl },
                Instr::AmoorW { rd: 10, rs1: 11, rs2: 12, aq, rl },
                Instr::AmominW { rd: 10, rs1: 11, rs2: 12, aq, rl },
                Instr::AmomaxW { rd: 10, rs1: 11, rs2: 12, aq, rl },
                Instr::AmominuW { rd: 10, rs1: 11, rs2: 12, aq, rl },
                Instr::AmomaxuW { rd: 10, rs1: 11, rs2: 12, aq, rl },
                Instr::LrD { rd: 10, rs1: 11, aq, rl },
                Instr::ScD { rd: 10, rs1: 11, rs2: 12, aq, rl },
                Instr::AmoswapD { rd: 10, rs1: 11, rs2: 12, aq, rl },
                Instr::AmoaddD { rd: 10, rs1: 11, rs2: 12, aq, rl },
                Instr::AmoxorD { rd: 10, rs1: 11, rs2: 12, aq, rl },
                Instr::AmoandD { rd: 10, rs1: 11, rs2: 12, aq, rl },
                Instr::AmoorD { rd: 10, rs1: 11, rs2: 12, aq, rl },
                Instr::AmominD { rd: 10, rs1: 11, rs2: 12, aq, rl },
                Instr::AmomaxD { rd: 10, rs1: 11, rs2: 12, aq, rl },
                Instr::AmominuD { rd: 10, rs1: 11, rs2: 12, aq, rl },
                Instr::AmomaxuD { rd: 10, rs1: 11, rs2: 12, aq, rl },
            ];
            for op in ops {
                let raw = encode_u32(&op).unwrap();
                assert_eq!(decode_u32(raw).unwrap(), op);
            }
        }

        // LR.W with non-zero rs2 must fault as IllegalInstruction
        let bad_lr = encode_u32(&Instr::LrW {
            rd: 10,
            rs1: 11,
            aq: false,
            rl: false,
        })
        .unwrap()
            | (1 << 20);
        assert_eq!(decode_u32(bad_lr), Err(Exception::IllegalInstruction(bad_lr)));
    }

    #[test]
    fn test_zicsr_zifencei_and_privileged_system_ops() {
        let ops = [
            Instr::Fence,
            Instr::FenceI,
            Instr::Ecall,
            Instr::Ebreak,
            Instr::Mret,
            Instr::Sret,
            Instr::Wfi,
            Instr::SfenceVma { rs1: 0, rs2: 0 },
            Instr::SfenceVma { rs1: 10, rs2: 11 },
            Instr::Csrrw {
                rd: 10,
                rs1: 11,
                csr: CSR_MSTATUS,
            },
            Instr::Csrrs {
                rd: 10,
                rs1: 0,
                csr: CSR_SATP,
            },
            Instr::Csrrc {
                rd: 5,
                rs1: 6,
                csr: CSR_SIE,
            },
            Instr::Csrrwi {
                rd: 0,
                zimm: 31,
                csr: CSR_SSTATUS,
            },
            Instr::Csrrsi {
                rd: 10,
                zimm: 8,
                csr: CSR_MIE,
            },
            Instr::Csrrci {
                rd: 12,
                zimm: 2,
                csr: CSR_SIP,
            },
        ];
        for op in ops {
            let raw = encode_u32(&op).unwrap();
            assert_eq!(decode_u32(raw).unwrap(), op);
            assert!(op != Instr::Fence || !op.is_terminator());
        }
        assert!(Instr::Mret.is_terminator());
        assert!(Instr::SfenceVma { rs1: 0, rs2: 0 }.is_terminator());
    }

    #[test]
    fn test_encode_validation_errors() {
        // Out-of-range register
        assert!(encode_u32(&Instr::Add { rd: 32, rs1: 0, rs2: 0 }).is_err());
        // Unaligned branch & JAL
        assert!(encode_u32(&Instr::Beq { rs1: 1, rs2: 2, offset: 3 }).is_err());
        assert!(encode_u32(&Instr::Jal { rd: 1, offset: -3 }).is_err());
        // Out-of-range branch & JAL & I-imm
        assert!(encode_u32(&Instr::Beq { rs1: 1, rs2: 2, offset: 4096 }).is_err());
        assert!(encode_u32(&Instr::Jal { rd: 1, offset: 1_048_576 }).is_err());
        assert!(encode_u32(&Instr::Addi { rd: 1, rs1: 1, imm: 2048 }).is_err());
        assert!(encode_u32(&Instr::Addi { rd: 1, rs1: 1, imm: -2049 }).is_err());
        // Unaligned LUI (low 12 bits non-zero) & out of 32-bit signed range
        assert!(encode_u32(&Instr::Lui { rd: 1, imm: 0x1001 }).is_err());
        assert!(encode_u32(&Instr::Lui { rd: 1, imm: 1i64 << 35 }).is_err());
        // Shift out of range
        assert!(encode_u32(&Instr::Slli { rd: 1, rs1: 1, shamt: 64 }).is_err());
        assert!(encode_u32(&Instr::Slliw { rd: 1, rs1: 1, shamt: 32 }).is_err());
        // CSR & zimm out of range
        assert!(encode_u32(&Instr::Csrrw { rd: 1, rs1: 2, csr: 0x1000 }).is_err());
        assert!(encode_u32(&Instr::Csrrwi { rd: 1, zimm: 32, csr: CSR_MSTATUS }).is_err());
    }

    #[test]
    fn test_rvc_quadrant0_decompression() {
        // 0x0000 is canonical illegal instruction
        assert_eq!(decode_rvc(0x0000), Err(Exception::IllegalInstruction(0)));

        // C.ADDI4SPN: rd' = s0 (0), nzuimm = 16 (bit4=1 at pos 11) -> 0x0800
        assert_eq!(
            decode_rvc(0x0800).unwrap(),
            Instr::Addi { rd: 8, rs1: 2, imm: 16 }
        );

        // C.LW: funct3=010 (0x4000), uimm[5:3]=1 (1<<10 = 0x0400 -> offset=8), rs1'=s0(0), rd'=a0(2 -> 2<<2=0x0008)
        assert_eq!(
            decode_rvc(0x4408).unwrap(),
            Instr::Lw { rd: 10, rs1: 8, offset: 8 }
        );

        // C.LD (RV64C): funct3=011 (0x6000), uimm[7:6]=1 (1<<5=0x0020 -> offset=64), rs1'=s1(1<<7=0x0080), rd'=a1(3<<2=0x000c)
        assert_eq!(
            decode_rvc(0x60ac).unwrap(),
            Instr::Ld { rd: 11, rs1: 9, offset: 64 }
        );

        // C.SW: funct3=110 (0xc000), offset=4 (bit2 at pos 6 = 0x0040), rs1'=a0(2<<7=0x0100), rs2'=a1(3<<2=0x000c)
        assert_eq!(
            decode_rvc(0xc14c).unwrap(),
            Instr::Sw { rs1: 10, rs2: 11, offset: 4 }
        );

        // C.SD (RV64C): funct3=111 (0xe000), offset=16 (uimm[5:3]=2 -> 2<<10=0x0800), rs1'=a0(0x0100), rs2'=a2(4<<2=0x0010)
        assert_eq!(
            decode_rvc(0xe910).unwrap(),
            Instr::Sd { rs1: 10, rs2: 12, offset: 16 }
        );
    }

    #[test]
    fn test_rvc_quadrant1_control_and_alu() {
        // C.NOP: 0x0001 -> addi zero, zero, 0
        assert_eq!(
            decode_rvc(0x0001).unwrap(),
            Instr::Addi { rd: 0, rs1: 0, imm: 0 }
        );

        // C.ADDI a0, -1: funct3=000, bit12=1 (0x1000), rd=10 (0x0500), imm[4:0]=0x1f (0x007c), op=01 -> 0x157d
        assert_eq!(
            decode_rvc(0x157d).unwrap(),
            Instr::Addi { rd: 10, rs1: 10, imm: -1 }
        );

        // C.ADDIW a0, 5 (RV64C): funct3=001 (0x2000), rd=10 (0x0500), imm=5 (0x0014), op=01 -> 0x2515
        assert_eq!(
            decode_rvc(0x2515).unwrap(),
            Instr::Addiw { rd: 10, rs1: 10, imm: 5 }
        );
        // C.ADDIW with rd=0 is reserved
        assert!(decode_rvc(0x2005).is_err());

        // C.LI a0, -32: funct3=010 (0x4000), bit12=1 (0x1000), rd=10 (0x0500), imm[4:0]=0, op=01 -> 0x5501
        assert_eq!(
            decode_rvc(0x5501).unwrap(),
            Instr::Addi { rd: 10, rs1: 0, imm: -32 }
        );

        // C.ADDI16SP sp, -16: funct3=011 (0x6000), bit12=1 (0x1000), rd=2 (0x0100), bits 8:4 all 1s (0x007c), op=01 -> 0x717d
        assert_eq!(
            decode_rvc(0x717d).unwrap(),
            Instr::Addi { rd: 2, rs1: 2, imm: -16 }
        );
        // C.ADDI16SP with nzimm=0 is reserved (0x6101)
        assert!(decode_rvc(0x6101).is_err());

        // C.LUI a0, 0xfffff (-4096): funct3=011 (0x6000), bit12=1 (0x1000), rd=10 (0x0500), imm=0x1f (0x007c), op=01 -> 0x757d
        assert_eq!(
            decode_rvc(0x757d).unwrap(),
            Instr::Lui { rd: 10, imm: -4096 }
        );
        // C.LUI with nzimm=0 is reserved
        assert!(decode_rvc(0x6501).is_err());

        // C.SUBW a0, a1 (RV64C): funct3=100 (0x8000), bit12=1 (0x1000), funct2=11 (0x0c00), rs1'=a0(2<<7=0x0100), sub_op=00, rs2'=a1(3<<2=0x000c), op=01 -> 0x9d0d
        assert_eq!(
            decode_rvc(0x9d0d).unwrap(),
            Instr::Subw { rd: 10, rs1: 10, rs2: 11 }
        );
        // C.ADDW a0, a1 (RV64C): sub_op=01 (0x0020) -> 0x9d2d
        assert_eq!(
            decode_rvc(0x9d2d).unwrap(),
            Instr::Addw { rd: 10, rs1: 10, rs2: 11 }
        );

        // C.J -2 (all offset bits 1): funct3=101 (0xa000), bits 12:2 all 1 (0x1ffc), op=01 -> 0xbffd
        assert_eq!(
            decode_rvc(0xbffd).unwrap(),
            Instr::Jal { rd: 0, offset: -2 }
        );

        // C.BEQZ a0, -2: funct3=110 (0xc000), bits 12:10=111 (0x1c00), rs1'=a0 (0x0100), bits 6:2=11111 (0x007c), op=01 -> 0xdd7d
        assert_eq!(
            decode_rvc(0xdd7d).unwrap(),
            Instr::Beq { rs1: 10, rs2: 0, offset: -2 }
        );
        // C.BNEZ a0, 4: funct3=111 (0xe000), rs1'=a0 (0x0100), bit2 in pos 4 (0x0010), op=01 -> 0xe111
        assert_eq!(
            decode_rvc(0xe111).unwrap(),
            Instr::Bne { rs1: 10, rs2: 0, offset: 4 }
        );
    }

    #[test]
    fn test_rvc_quadrant2_stack_and_register_ops() {
        // C.SLLI a0, 33 (6-bit shamt in RV64C): funct3=000, bit12=1 (0x1000), rd=10 (0x0500), shamt[4:0]=1 (0x0004), op=10 -> 0x1506
        assert_eq!(
            decode_rvc(0x1506).unwrap(),
            Instr::Slli { rd: 10, rs1: 10, shamt: 33 }
        );

        // C.LDSP ra, 8(sp): funct3=011 (0x6000), rd=1 (0x0080), uimm[4:3]=1 (1<<5=0x0020), op=10 -> 0x60a2
        assert_eq!(
            decode_rvc(0x60a2).unwrap(),
            Instr::Ld { rd: 1, rs1: 2, offset: 8 }
        );
        // C.LDSP with rd=0 reserved
        assert!(decode_rvc(0x6022).is_err());

        // C.JR ra (`ret` in RVC! 0x8082)
        assert_eq!(
            decode_rvc(0x8082).unwrap(),
            Instr::Jalr { rd: 0, rs1: 1, offset: 0 }
        );
        // C.JR x0 reserved
        assert!(decode_rvc(0x8002).is_err());

        // C.MV a0, a1: 0x852e (rd=10 -> 0x0500, rs2=11 -> 11<<2=0x002c, op=10 -> 0x852e)
        assert_eq!(
            decode_rvc(0x852e).unwrap(),
            Instr::Add { rd: 10, rs1: 0, rs2: 11 }
        );

        // C.EBREAK: 0x9002
        assert_eq!(decode_rvc(0x9002).unwrap(), Instr::Ebreak);

        // C.JALR a0: bit12=1 (0x9000), rd_rs1=10 (0x0500), rs2=0, op=10 -> 0x9502
        assert_eq!(
            decode_rvc(0x9502).unwrap(),
            Instr::Jalr { rd: 1, rs1: 10, offset: 0 }
        );

        // C.ADD a0, a1: 0x952e
        assert_eq!(
            decode_rvc(0x952e).unwrap(),
            Instr::Add { rd: 10, rs1: 10, rs2: 11 }
        );

        // C.SDSP ra, 8(sp): funct3=111 (0xe000), uimm[5:3]=1 (1<<10=0x0400), rs2=1 (0x0004), op=10 -> 0xe406
        assert_eq!(
            decode_rvc(0xe406).unwrap(),
            Instr::Sd { rs1: 2, rs2: 1, offset: 8 }
        );
    }

    #[test]
    fn test_mixed_rvc_and_u32_byte_stream_decoding() {
        let mut stream = Vec::new();
        // 1) RVC `c.nop` (2 bytes: 0x0001)
        stream.extend_from_slice(&0x0001u16.to_le_bytes());
        // 2) 32-bit `lui a0, 0x10000` (4 bytes: 0x1000_0537)
        stream.extend_from_slice(&0x1000_0537u32.to_le_bytes());
        // 3) RVC `c.jr ra` / `ret` (2 bytes: 0x8082)
        stream.extend_from_slice(&0x8082u16.to_le_bytes());

        let d0 = decode(&stream[0..]).unwrap();
        assert_eq!(d0.len, 2);
        assert!(d0.is_compressed());
        assert_eq!(d0.op, Instr::Addi { rd: 0, rs1: 0, imm: 0 });

        let d1 = decode(&stream[2..]).unwrap();
        assert_eq!(d1.len, 4);
        assert!(!d1.is_compressed());
        assert_eq!(d1.op, Instr::Lui { rd: 10, imm: 0x1000_0000 });

        let d2 = decode(&stream[6..]).unwrap();
        assert_eq!(d2.len, 2);
        assert_eq!(d2.op, Instr::Jalr { rd: 0, rs1: 1, offset: 0 });

        // Truncated stream checks
        assert!(decode(&[]).is_err());
        assert!(decode(&[0x37, 0x05]).is_err()); // 32-bit opcode with only 2 bytes
    }

    #[test]
    fn test_disassembler_idioms_targets_and_csrs() {
        let mk = |op: Instr| DecodedInstr { op, raw: 0, len: 4 };
        let pc = 0x8000_0100u64;

        assert_eq!(
            disassemble(pc, &mk(Instr::Addi { rd: 0, rs1: 0, imm: 0 })),
            "nop"
        );
        assert_eq!(
            disassemble(pc, &mk(Instr::Jalr { rd: 0, rs1: 1, offset: 0 })),
            "ret"
        );
        assert_eq!(
            disassemble(pc, &mk(Instr::Jalr { rd: 0, rs1: 5, offset: 0 })),
            "jr t0"
        );
        assert_eq!(
            disassemble(pc, &mk(Instr::Addi { rd: 10, rs1: 0, imm: 42 })),
            "li a0, 42"
        );
        assert_eq!(
            disassemble(pc, &mk(Instr::Addi { rd: 10, rs1: 11, imm: 0 })),
            "mv a0, a1"
        );
        assert_eq!(
            disassemble(pc, &mk(Instr::Add { rd: 10, rs1: 0, rs2: 11 })),
            "mv a0, a1"
        );
        assert_eq!(
            disassemble(pc, &mk(Instr::Lui { rd: 10, imm: 0x1000_0000 })),
            "lui a0, 0x10000"
        );
        assert_eq!(
            disassemble(pc, &mk(Instr::Jal { rd: 0, offset: -16 })),
            "j 0x800000f0"
        );
        assert_eq!(
            disassemble(pc, &mk(Instr::Bne { rs1: 10, rs2: 0, offset: 32 })),
            "bne a0, zero, 0x80000120"
        );
        assert_eq!(
            disassemble(pc, &mk(Instr::Csrrs { rd: 10, rs1: 0, csr: CSR_MSTATUS })),
            "csrr a0, mstatus"
        );
        assert_eq!(
            disassemble(pc, &mk(Instr::Csrrw { rd: 0, rs1: 10, csr: CSR_SATP })),
            "csrw satp, a0"
        );
        assert_eq!(
            disassemble(
                pc,
                &mk(Instr::AmoswapD {
                    rd: 10,
                    rs1: 11,
                    rs2: 12,
                    aq: true,
                    rl: true
                })
            ),
            "amoswap.d.aqrl a0, a2, (a1)"
        );
        assert_eq!(
            disassemble(pc, &mk(Instr::SfenceVma { rs1: 0, rs2: 0 })),
            "sfence.vma"
        );
    }

    #[test]
    fn test_disassembler_loads_stores_and_alu() {
        let mk = |op: Instr| DecodedInstr { op, raw: 0, len: 4 };
        let pc = 0x8000_0000u64;

        assert_eq!(
            disassemble(pc, &mk(Instr::Ld { rd: 1, rs1: 2, offset: 24 })),
            "ld ra, 24(sp)"
        );
        assert_eq!(
            disassemble(pc, &mk(Instr::Sd { rs1: 2, rs2: 8, offset: -16 })),
            "sd s0, -16(sp)"
        );
        assert_eq!(
            disassemble(pc, &mk(Instr::Lwu { rd: 10, rs1: 11, offset: 4 })),
            "lwu a0, 4(a1)"
        );
        assert_eq!(
            disassemble(pc, &mk(Instr::Addiw { rd: 10, rs1: 10, imm: -1 })),
            "addiw a0, a0, -1"
        );
        assert_eq!(
            disassemble(pc, &mk(Instr::Srai { rd: 12, rs1: 13, shamt: 63 })),
            "srai a2, a3, 63"
        );
        assert_eq!(
            disassemble(pc, &mk(Instr::Mulhsu { rd: 5, rs1: 6, rs2: 7 })),
            "mulhsu t0, t1, t2"
        );
        assert_eq!(
            disassemble(pc, &mk(Instr::LrD { rd: 10, rs1: 11, aq: true, rl: false })),
            "lr.d.aq a0, (a1)"
        );
        assert_eq!(
            disassemble(pc, &mk(Instr::Csrrwi { rd: 0, zimm: 5, csr: CSR_SSTATUS })),
            "csrwi sstatus, 5"
        );
        assert_eq!(
            disassemble(pc, &mk(Instr::Csrrw { rd: 10, rs1: 11, csr: 0x7c0 })),
            "csrrw a0, 0x7c0, a1"
        );
    }

    #[test]
    fn test_rvc_q1_shifts_and_logic_operations() {
        // C.SRLI s0, 35 (6-bit shamt in RV64C): funct3=100(0x8000), bit12=1(0x1000), funct2=00, rs1'=s0(0), shamt[4:0]=3(0x000c), op=01 -> 0x900d
        assert_eq!(
            decode_rvc(0x900d).unwrap(),
            Instr::Srli { rd: 8, rs1: 8, shamt: 35 }
        );
        // C.SRAI s1, 63: funct3=100(0x8000), bit12=1(0x1000), funct2=01(0x0400), rs1'=s1(0x0080), shamt[4:0]=31(0x007c), op=01 -> 0x94fd
        assert_eq!(
            decode_rvc(0x94fd).unwrap(),
            Instr::Srai { rd: 9, rs1: 9, shamt: 63 }
        );
        // C.ANDI a0, -4: funct3=100(0x8000), bit12=1(0x1000), funct2=10(0x0800), rs1'=a0(0x0100), imm[4:0]=28(0x0070), op=01 -> 0x9971
        assert_eq!(
            decode_rvc(0x9971).unwrap(),
            Instr::Andi { rd: 10, rs1: 10, imm: -4 }
        );
        // C.SUB / C.XOR / C.OR / C.AND between a0 (rs1'=2) and a1 (rs2'=3)
        assert_eq!(
            decode_rvc(0x8d0d).unwrap(),
            Instr::Sub { rd: 10, rs1: 10, rs2: 11 }
        );
        assert_eq!(
            decode_rvc(0x8d2d).unwrap(),
            Instr::Xor { rd: 10, rs1: 10, rs2: 11 }
        );
        assert_eq!(
            decode_rvc(0x8d4d).unwrap(),
            Instr::Or { rd: 10, rs1: 10, rs2: 11 }
        );
        assert_eq!(
            decode_rvc(0x8d6d).unwrap(),
            Instr::And { rd: 10, rs1: 10, rs2: 11 }
        );
        // Reserved sub_op=10 with bit12=1 -> IllegalInstruction
        assert!(decode_rvc(0x9d4d).is_err());
    }

    #[test]
    fn test_rvc_lwsp_and_swsp_offsets() {
        // C.LWSP a0, 68(sp): funct3=010(0x4000), bit12=0, rd=10(0x0500), uimm[4:2]=1(0x0010), uimm[7:6]=1(0x0004), op=10 -> 0x4516
        assert_eq!(
            decode_rvc(0x4516).unwrap(),
            Instr::Lw { rd: 10, rs1: 2, offset: 68 }
        );
        // C.LWSP x0 reserved
        assert!(decode_rvc(0x4016).is_err());

        // C.SWSP a1, 68(sp): funct3=110(0xc000), uimm[5:2]=1(1<<9=0x0200), uimm[7:6]=1(1<<7=0x0080), rs2=11(0x002c), op=10 -> 0xc2ae
        assert_eq!(
            decode_rvc(0xc2ae).unwrap(),
            Instr::Sw { rs1: 2, rs2: 11, offset: 68 }
        );
    }

    #[test]
    fn test_illegal_32bit_encodings_rejected() {
        // 48-bit+ instruction prefix (low 5 bits all 1s)
        assert_eq!(
            decode_u32(0x0000_001f),
            Err(Exception::IllegalInstruction(0x0000_001f))
        );
        // Compressed low 2 bits passed to decode_u32
        assert_eq!(
            decode_u32(0x0000_0001),
            Err(Exception::IllegalInstruction(0x0000_0001))
        );
        // Invalid branch funct3 = 0b010
        let bad_branch = 0b1100011 | (0b010 << 12);
        assert_eq!(
            decode_u32(bad_branch),
            Err(Exception::IllegalInstruction(bad_branch))
        );
        // Invalid load funct3 = 0b111
        let bad_load = 0b0000011 | (0b111 << 12);
        assert_eq!(
            decode_u32(bad_load),
            Err(Exception::IllegalInstruction(bad_load))
        );
        // Invalid store funct3 = 0b100
        let bad_store = 0b0100011 | (0b100 << 12);
        assert_eq!(
            decode_u32(bad_store),
            Err(Exception::IllegalInstruction(bad_store))
        );
        // Invalid SYSTEM funct3 = 0b000 with unknown immediate
        let bad_sys = 0xdead_0073;
        assert_eq!(
            decode_u32(bad_sys),
            Err(Exception::IllegalInstruction(bad_sys))
        );
    }

    #[test]
    fn test_instr_register_accessors_for_pipeline() {
        let add = Instr::Add { rd: 10, rs1: 11, rs2: 12 };
        assert_eq!(add.rd(), Some(10));
        assert_eq!(add.rs1(), Some(11));
        assert_eq!(add.rs2(), Some(12));
        assert!(!add.is_terminator());

        let sd = Instr::Sd { rs1: 2, rs2: 8, offset: 16 };
        assert_eq!(sd.rd(), None);
        assert_eq!(sd.rs1(), Some(2));
        assert_eq!(sd.rs2(), Some(8));

        let lui = Instr::Lui { rd: 5, imm: 0x1000 };
        assert_eq!(lui.rd(), Some(5));
        assert_eq!(lui.rs1(), None);
        assert_eq!(lui.rs2(), None);

        let sfence = Instr::SfenceVma { rs1: 10, rs2: 11 };
        assert_eq!(sfence.rd(), None);
        assert_eq!(sfence.rs1(), Some(10));
        assert_eq!(sfence.rs2(), Some(11));
        assert!(sfence.is_terminator());
    }

    #[test]
    fn test_pmp_csr_table_and_satp_constants() {
        for i in 0u16..16 {
            let addr = CSR_PMPADDR0 + i;
            let name = format!("pmpaddr{i}");
            assert_eq!(csr_name(addr), Some(name.as_str()));
            assert_eq!(parse_csr(&name), Some(addr));
        }
        assert_eq!(csr_name(CSR_PMPCFG2), Some("pmpcfg2"));
        assert_eq!(SATP_MODE_SHIFT, 60);
        assert_eq!(SATP_MODE_SV39, 8);
        assert_eq!(SATP_PPN_MASK, 0x0fff_ffff_ffff);
    }

    #[test]
    fn test_trap_from_conversions_and_display() {
        let t_exc: Trap = Exception::InstructionPageFault.into();
        assert!(!t_exc.is_interrupt());
        assert_eq!(t_exc.cause_code(), 12);
        assert_eq!(format!("{t_exc}"), "Exception(InstructionPageFault)");

        let t_ill: Trap = Exception::IllegalInstruction(0x1234_5678).into();
        assert_eq!(format!("{t_ill}"), "Exception(IllegalInstruction(0x12345678))");

        let t_int: Trap = Interrupt::SupervisorExternal.into();
        assert!(t_int.is_interrupt());
        assert_eq!(t_int.cause_code(), (1u64 << 63) | 9);
        assert_eq!(format!("{t_int}"), "Interrupt(SupervisorExternal)");
    }

    #[test]
    fn test_realistic_m_to_s_mode_boot_stub_sequence() {
        // Simulates a classic SimCore Lab 2 M-mode -> S-mode delegation & mret boot sequence
        let program = [
            Instr::Lui { rd: 2, imm: -0x7fff_0000 }, // sp setup
            Instr::Csrrs { rd: 5, rs1: 0, csr: CSR_MSTATUS },
            Instr::Addi { rd: 7, rs1: 0, imm: 1 },
            Instr::Slli { rd: 7, rs1: 7, shamt: 11 }, // MPP = Supervisor (1 << 11)
            Instr::Or { rd: 5, rs1: 5, rs2: 7 },
            Instr::Csrrw { rd: 0, rs1: 5, csr: CSR_MSTATUS },
            Instr::Auipc { rd: 6, imm: 0 },
            Instr::Addi { rd: 6, rs1: 6, imm: 24 },
            Instr::Csrrw { rd: 0, rs1: 6, csr: CSR_MEPC },
            Instr::SfenceVma { rs1: 0, rs2: 0 },
            Instr::Mret,
        ];

        let mut bytes = Vec::new();
        for instr in &program {
            let word = encode_u32(instr).unwrap();
            bytes.extend_from_slice(&word.to_le_bytes());
        }

        let mut offset = 0usize;
        for expected in &program {
            let dec = decode(&bytes[offset..]).unwrap();
            assert_eq!(dec.len, 4);
            assert_eq!(&dec.op, expected);
            let asm = disassemble(0x8000_0000 + offset as u64, &dec);
            assert!(!asm.is_empty());
            offset += dec.len as usize;
        }
        assert_eq!(offset, bytes.len());
    }

    #[test]
    fn test_rvc_cj_and_cb_every_bit_position() {
        // Verify every bit of C.J offset[11|4|9:8|10|6|7|3:1|5] in raw16[12:2]
        let cj_bit_map: &[(u16, i64)] = &[
            (1 << 12, -2048), // bit 11 (sign bit)
            (1 << 8, 1024),   // bit 10
            (1 << 10, 512),   // bit 9
            (1 << 9, 256),    // bit 8
            (1 << 6, 128),    // bit 7
            (1 << 7, 64),     // bit 6
            (1 << 2, 32),     // bit 5
            (1 << 11, 16),    // bit 4
            (1 << 5, 8),      // bit 3
            (1 << 4, 4),      // bit 2
            (1 << 3, 2),      // bit 1
        ];
        for &(raw_bit, expected_offset) in cj_bit_map {
            let raw16 = 0xa001 | raw_bit; // funct3=101, op=01
            assert_eq!(
                decode_rvc(raw16).unwrap(),
                Instr::Jal {
                    rd: 0,
                    offset: expected_offset
                }
            );
        }

        // Verify every bit of C.BEQZ offset[8|4:3] in [12:10] and offset[7:6|2:1|5] in [6:2]
        let cb_bit_map: &[(u16, i64)] = &[
            (1 << 12, -256), // bit 8 (sign bit)
            (1 << 6, 128),   // bit 7
            (1 << 5, 64),    // bit 6
            (1 << 2, 32),    // bit 5
            (1 << 11, 16),   // bit 4
            (1 << 10, 8),    // bit 3
            (1 << 4, 4),     // bit 2
            (1 << 3, 2),     // bit 1
        ];
        for &(raw_bit, expected_offset) in cb_bit_map {
            let raw16 = 0xc001 | raw_bit; // funct3=110 (C.BEQZ), rs1'=s0(8), op=01
            assert_eq!(
                decode_rvc(raw16).unwrap(),
                Instr::Beq {
                    rs1: 8,
                    rs2: 0,
                    offset: expected_offset
                }
            );
        }
    }

    #[test]
    fn test_rvc_addi16sp_and_addi4spn_every_bit_position() {
        // Verify C.ADDI16SP nzimm[9] at 12, [4] at 6, [6] at 5, [8:7] at 4:3, [5] at 2
        let addi16sp_bits: &[(u16, i64)] = &[
            (1 << 12, -512), // bit 9 (sign bit)
            (1 << 4, 256),   // bit 8
            (1 << 3, 128),   // bit 7
            (1 << 5, 64),    // bit 6
            (1 << 2, 32),    // bit 5
            (1 << 6, 16),    // bit 4
        ];
        for &(raw_bit, expected_imm) in addi16sp_bits {
            let raw16 = 0x6101 | raw_bit; // funct3=011, rd=2, op=01
            assert_eq!(
                decode_rvc(raw16).unwrap(),
                Instr::Addi {
                    rd: 2,
                    rs1: 2,
                    imm: expected_imm
                }
            );
        }

        // Verify C.ADDI4SPN uimm[5:4] at 12:11, [9:6] at 10:7, [2] at 6, [3] at 5
        let addi4spn_bits: &[(u16, i64)] = &[
            (1 << 10, 512), // bit 9
            (1 << 9, 256),  // bit 8
            (1 << 8, 128),  // bit 7
            (1 << 7, 64),   // bit 6
            (1 << 12, 32),  // bit 5
            (1 << 11, 16),  // bit 4
            (1 << 5, 8),    // bit 3
            (1 << 6, 4),    // bit 2
        ];
        for &(raw_bit, expected_imm) in addi4spn_bits {
            let raw16 = raw_bit; // funct3=000, rd'=s0(8), op=00
            assert_eq!(
                decode_rvc(raw16).unwrap(),
                Instr::Addi {
                    rd: 8,
                    rs1: 2,
                    imm: expected_imm
                }
            );
        }
    }

    #[test]
    fn test_disassembler_system_and_branch_variants() {
        let mk = |op: Instr| DecodedInstr { op, raw: 0, len: 4 };
        let pc = 0x8000_1000u64;

        assert_eq!(disassemble(pc, &mk(Instr::Fence)), "fence");
        assert_eq!(disassemble(pc, &mk(Instr::FenceI)), "fence.i");
        assert_eq!(disassemble(pc, &mk(Instr::Ecall)), "ecall");
        assert_eq!(disassemble(pc, &mk(Instr::Ebreak)), "ebreak");
        assert_eq!(disassemble(pc, &mk(Instr::Mret)), "mret");
        assert_eq!(disassemble(pc, &mk(Instr::Sret)), "sret");
        assert_eq!(disassemble(pc, &mk(Instr::Wfi)), "wfi");
        assert_eq!(
            disassemble(pc, &mk(Instr::SfenceVma { rs1: 10, rs2: 11 })),
            "sfence.vma a0, a1"
        );
        assert_eq!(
            disassemble(pc, &mk(Instr::Bltu { rs1: 5, rs2: 6, offset: -4 })),
            "bltu t0, t1, 0x80000ffc"
        );
        assert_eq!(
            disassemble(pc, &mk(Instr::Csrrsi { rd: 10, zimm: 2, csr: CSR_SSTATUS })),
            "csrrsi a0, sstatus, 2"
        );
        assert_eq!(
            disassemble(pc, &mk(Instr::Csrrci { rd: 10, zimm: 8, csr: CSR_MSTATUS })),
            "csrrci a0, mstatus, 8"
        );
    }

    #[test]
    fn test_zba_all_8_instructions_encode_decode_disasm() {
        let pc = 0x8000_2000u64;
        let cases: &[(Instr, &str)] = &[
            (
                Instr::AddUw { rd: 10, rs1: 11, rs2: 12 },
                "add.uw a0, a1, a2",
            ),
            (
                Instr::Sh1add { rd: 10, rs1: 11, rs2: 12 },
                "sh1add a0, a1, a2",
            ),
            (
                Instr::Sh1addUw { rd: 10, rs1: 11, rs2: 12 },
                "sh1add.uw a0, a1, a2",
            ),
            (
                Instr::Sh2add { rd: 10, rs1: 11, rs2: 12 },
                "sh2add a0, a1, a2",
            ),
            (
                Instr::Sh2addUw { rd: 10, rs1: 11, rs2: 12 },
                "sh2add.uw a0, a1, a2",
            ),
            (
                Instr::Sh3add { rd: 10, rs1: 11, rs2: 12 },
                "sh3add a0, a1, a2",
            ),
            (
                Instr::Sh3addUw { rd: 10, rs1: 11, rs2: 12 },
                "sh3add.uw a0, a1, a2",
            ),
            (
                Instr::SlliUw { rd: 10, rs1: 11, shamt: 63 },
                "slli.uw a0, a1, 63",
            ),
        ];

        for (op, expected_asm) in cases {
            let raw = encode_u32(op).unwrap();
            let decoded = decode(&raw.to_le_bytes()).unwrap();
            assert_eq!(decoded.len, 4);
            assert_eq!(&decoded.op, op);
            assert_eq!(disassemble(pc, &decoded), *expected_asm);
            assert!(!op.is_terminator());
            assert_eq!(op.rd(), Some(10));
            assert_eq!(op.rs1(), Some(11));
        }
        assert_eq!(
            Instr::Sh3add { rd: 10, rs1: 11, rs2: 12 }.rs2(),
            Some(12)
        );
        assert_eq!(
            Instr::SlliUw { rd: 10, rs1: 11, shamt: 3 }.rs2(),
            None
        );
        assert!(encode_u32(&Instr::SlliUw { rd: 10, rs1: 11, shamt: 64 }).is_err());
    }

    #[test]
    fn test_zbb_r_type_and_rotates_encode_decode_disasm() {
        let pc = 0x8000_2100u64;
        let cases: &[(Instr, &str)] = &[
            (Instr::Andn { rd: 10, rs1: 11, rs2: 12 }, "andn a0, a1, a2"),
            (Instr::Orn { rd: 10, rs1: 11, rs2: 12 }, "orn a0, a1, a2"),
            (Instr::Xnor { rd: 10, rs1: 11, rs2: 12 }, "xnor a0, a1, a2"),
            (Instr::Max { rd: 10, rs1: 11, rs2: 12 }, "max a0, a1, a2"),
            (Instr::Maxu { rd: 10, rs1: 11, rs2: 12 }, "maxu a0, a1, a2"),
            (Instr::Min { rd: 10, rs1: 11, rs2: 12 }, "min a0, a1, a2"),
            (Instr::Minu { rd: 10, rs1: 11, rs2: 12 }, "minu a0, a1, a2"),
            (Instr::Rol { rd: 10, rs1: 11, rs2: 12 }, "rol a0, a1, a2"),
            (Instr::Rolw { rd: 10, rs1: 11, rs2: 12 }, "rolw a0, a1, a2"),
            (Instr::Ror { rd: 10, rs1: 11, rs2: 12 }, "ror a0, a1, a2"),
            (Instr::Rorw { rd: 10, rs1: 11, rs2: 12 }, "rorw a0, a1, a2"),
            (Instr::Rori { rd: 10, rs1: 11, shamt: 63 }, "rori a0, a1, 63"),
            (Instr::Roriw { rd: 10, rs1: 11, shamt: 31 }, "roriw a0, a1, 31"),
        ];

        for (op, expected_asm) in cases {
            let raw = encode_u32(op).unwrap();
            let decoded = decode(&raw.to_le_bytes()).unwrap();
            assert_eq!(decoded.len, 4);
            assert_eq!(&decoded.op, op);
            assert_eq!(disassemble(pc, &decoded), *expected_asm);
            assert!(!op.is_terminator());
            assert_eq!(op.rd(), Some(10));
            assert_eq!(op.rs1(), Some(11));
        }

        assert_eq!(Instr::Andn { rd: 10, rs1: 11, rs2: 12 }.rs2(), Some(12));
        assert_eq!(Instr::Rori { rd: 10, rs1: 11, shamt: 7 }.rs2(), None);
        assert_eq!(Instr::Roriw { rd: 10, rs1: 11, shamt: 7 }.rs2(), None);
        assert!(encode_u32(&Instr::Rori { rd: 10, rs1: 11, shamt: 64 }).is_err());
        assert!(encode_u32(&Instr::Roriw { rd: 10, rs1: 11, shamt: 32 }).is_err());
    }

    #[test]
    fn test_zbb_unary_bitmanip_and_exact_rv64_encodings() {
        // Verify exact canonical RV64 base encodings (rd=0, rs1=0)
        assert_eq!(encode_u32(&Instr::OrcB { rd: 0, rs1: 0 }).unwrap(), 0x2870_5013);
        assert_eq!(encode_u32(&Instr::Rev8 { rd: 0, rs1: 0 }).unwrap(), 0x6b80_5013);
        assert_eq!(encode_u32(&Instr::ZextH { rd: 0, rs1: 0 }).unwrap(), 0x0800_403b);

        let pc = 0x8000_2200u64;
        let unary_cases: &[(Instr, &str)] = &[
            (Instr::Clz { rd: 10, rs1: 11 }, "clz a0, a1"),
            (Instr::Clzw { rd: 10, rs1: 11 }, "clzw a0, a1"),
            (Instr::Ctz { rd: 10, rs1: 11 }, "ctz a0, a1"),
            (Instr::Ctzw { rd: 10, rs1: 11 }, "ctzw a0, a1"),
            (Instr::Cpop { rd: 10, rs1: 11 }, "cpop a0, a1"),
            (Instr::Cpopw { rd: 10, rs1: 11 }, "cpopw a0, a1"),
            (Instr::SextB { rd: 10, rs1: 11 }, "sext.b a0, a1"),
            (Instr::SextH { rd: 10, rs1: 11 }, "sext.h a0, a1"),
            (Instr::ZextH { rd: 10, rs1: 11 }, "zext.h a0, a1"),
            (Instr::OrcB { rd: 10, rs1: 11 }, "orc.b a0, a1"),
            (Instr::Rev8 { rd: 10, rs1: 11 }, "rev8 a0, a1"),
        ];

        for (op, expected_asm) in unary_cases {
            let raw = encode_u32(op).unwrap();
            let decoded = decode(&raw.to_le_bytes()).unwrap();
            assert_eq!(&decoded.op, op);
            assert_eq!(disassemble(pc, &decoded), *expected_asm);
            assert_eq!(op.rd(), Some(10));
            assert_eq!(op.rs1(), Some(11));
            assert_eq!(op.rs2(), None);
            assert!(!op.is_terminator());
        }

        // Non-zero rs2 on zext.h (0x0810_403b) and invalid unary sub-op (0x6030_1013) must fault
        assert_eq!(
            decode_u32(0x0810_403b),
            Err(Exception::IllegalInstruction(0x0810_403b))
        );
        assert_eq!(
            decode_u32(0x6030_1013),
            Err(Exception::IllegalInstruction(0x6030_1013))
        );
    }

    #[test]
    fn test_zicond_czero_eqz_and_nez_encode_decode_disasm() {
        // Verify opcode=0x33, funct3=0x5/0x7, funct7=0x07
        assert_eq!(
            encode_u32(&Instr::CzeroEqz { rd: 0, rs1: 0, rs2: 0 }).unwrap(),
            0x0e00_5033
        );
        assert_eq!(
            encode_u32(&Instr::CzeroNez { rd: 0, rs1: 0, rs2: 0 }).unwrap(),
            0x0e00_7033
        );

        let pc = 0x8000_2300u64;
        let eqz = Instr::CzeroEqz { rd: 10, rs1: 11, rs2: 12 };
        let nez = Instr::CzeroNez { rd: 13, rs1: 14, rs2: 15 };

        for (op, expected_asm, rd, rs1, rs2) in [
            (eqz, "czero.eqz a0, a1, a2", 10, 11, 12),
            (nez, "czero.nez a3, a4, a5", 13, 14, 15),
        ] {
            let raw = encode_u32(&op).unwrap();
            let decoded = decode(&raw.to_le_bytes()).unwrap();
            assert_eq!(decoded.op, op);
            assert_eq!(disassemble(pc, &decoded), expected_asm);
            assert_eq!(op.rd(), Some(rd));
            assert_eq!(op.rs1(), Some(rs1));
            assert_eq!(op.rs2(), Some(rs2));
            assert!(!op.is_terminator());
        }
    }

    #[test]
    fn test_zbs_all_8_single_bit_ops_and_sv48_mode() {
        assert_eq!(SATP_MODE_SV39, 8);
        assert_eq!(SATP_MODE_SV48, 9);

        // Verify exact base encodings (rd=0, rs1=0, rs2/shamt=0) per ratified Zbs v1.0
        assert_eq!(encode_u32(&Instr::Bclr { rd: 0, rs1: 0, rs2: 0 }).unwrap(), 0x4800_1033);
        assert_eq!(encode_u32(&Instr::Bext { rd: 0, rs1: 0, rs2: 0 }).unwrap(), 0x4800_5033);
        assert_eq!(encode_u32(&Instr::Binv { rd: 0, rs1: 0, rs2: 0 }).unwrap(), 0x6800_1033);
        assert_eq!(encode_u32(&Instr::Bset { rd: 0, rs1: 0, rs2: 0 }).unwrap(), 0x2800_1033);
        assert_eq!(encode_u32(&Instr::Bclri { rd: 0, rs1: 0, shamt: 0 }).unwrap(), 0x4800_1013);
        assert_eq!(encode_u32(&Instr::Bexti { rd: 0, rs1: 0, shamt: 0 }).unwrap(), 0x4800_5013);
        assert_eq!(encode_u32(&Instr::Binvi { rd: 0, rs1: 0, shamt: 0 }).unwrap(), 0x6800_1013);
        assert_eq!(encode_u32(&Instr::Bseti { rd: 0, rs1: 0, shamt: 0 }).unwrap(), 0x2800_1013);

        let pc = 0x8000_2400u64;
        let r_cases: &[(Instr, &str)] = &[
            (Instr::Bclr { rd: 10, rs1: 11, rs2: 12 }, "bclr a0, a1, a2"),
            (Instr::Bext { rd: 10, rs1: 11, rs2: 12 }, "bext a0, a1, a2"),
            (Instr::Binv { rd: 10, rs1: 11, rs2: 12 }, "binv a0, a1, a2"),
            (Instr::Bset { rd: 10, rs1: 11, rs2: 12 }, "bset a0, a1, a2"),
        ];
        for (op, expected_asm) in r_cases {
            let raw = encode_u32(op).unwrap();
            let decoded = decode(&raw.to_le_bytes()).unwrap();
            assert_eq!(&decoded.op, op);
            assert_eq!(disassemble(pc, &decoded), *expected_asm);
            assert_eq!(op.rd(), Some(10));
            assert_eq!(op.rs1(), Some(11));
            assert_eq!(op.rs2(), Some(12));
            assert!(!op.is_terminator());
        }

        let imm_cases: &[(Instr, &str)] = &[
            (Instr::Bclri { rd: 10, rs1: 11, shamt: 63 }, "bclri a0, a1, 63"),
            (Instr::Bexti { rd: 10, rs1: 11, shamt: 63 }, "bexti a0, a1, 63"),
            (Instr::Binvi { rd: 10, rs1: 11, shamt: 63 }, "binvi a0, a1, 63"),
            (Instr::Bseti { rd: 10, rs1: 11, shamt: 63 }, "bseti a0, a1, 63"),
        ];
        for (op, expected_asm) in imm_cases {
            let raw = encode_u32(op).unwrap();
            let decoded = decode(&raw.to_le_bytes()).unwrap();
            assert_eq!(&decoded.op, op);
            assert_eq!(disassemble(pc, &decoded), *expected_asm);
            assert_eq!(op.rd(), Some(10));
            assert_eq!(op.rs1(), Some(11));
            assert_eq!(op.rs2(), None);
            assert!(!op.is_terminator());
        }

        // Reject shamt >= 64 on all 4 immediate Zbs ops
        assert!(encode_u32(&Instr::Bclri { rd: 1, rs1: 2, shamt: 64 }).is_err());
        assert!(encode_u32(&Instr::Bexti { rd: 1, rs1: 2, shamt: 64 }).is_err());
        assert!(encode_u32(&Instr::Binvi { rd: 1, rs1: 2, shamt: 64 }).is_err());
        assert!(encode_u32(&Instr::Bseti { rd: 1, rs1: 2, shamt: 64 }).is_err());
    }

    #[test]
    fn test_rvc_exhaustive_all_65536_encodings() {
        let mut valid_count = 0usize;
        let mut illegal_count = 0usize;

        for raw16 in 0u16..=u16::MAX {
            let res = decode_rvc(raw16);
            if (raw16 & 0b11) == 0b11 || raw16 == 0 {
                assert_eq!(res, Err(Exception::IllegalInstruction(raw16 as u32)));
                illegal_count += 1;
                continue;
            }

            match res {
                Ok(op) => {
                    valid_count += 1;
                    if let Some(r) = op.rd() {
                        assert!(r < 32, "invalid rd {r} for 0x{raw16:04x}");
                    }
                    if let Some(r) = op.rs1() {
                        assert!(r < 32, "invalid rs1 {r} for 0x{raw16:04x}");
                    }
                    if let Some(r) = op.rs2() {
                        assert!(r < 32, "invalid rs2 {r} for 0x{raw16:04x}");
                    }

                    let encoded32 = encode_u32(&op).expect("expanded RVC instruction must encode");
                    assert_eq!(
                        decode_u32(encoded32),
                        Ok(op),
                        "RVC 0x{raw16:04x} roundtrip mismatch"
                    );

                    let pkt = DecodedInstr {
                        op,
                        raw: raw16 as u32,
                        len: 2,
                    };
                    assert!(pkt.is_compressed());
                    assert!(!disassemble(0x8000_0000, &pkt).is_empty());
                }
                Err(Exception::IllegalInstruction(raw)) => {
                    assert_eq!(raw, raw16 as u32);
                    illegal_count += 1;
                }
                Err(other) => panic!("unexpected exception {other:?} for 0x{raw16:04x}"),
            }
        }

        // Verify key reserved RVC encodings fault explicitly
        assert_eq!(decode_rvc(0x0004), Err(Exception::IllegalInstruction(0x0004))); // C.ADDI4SPN nzimm=0
        assert_eq!(decode_rvc(0x2005), Err(Exception::IllegalInstruction(0x2005))); // C.ADDIW rd=0
        assert_eq!(decode_rvc(0x6101), Err(Exception::IllegalInstruction(0x6101))); // C.ADDI16SP nzimm=0
        assert_eq!(decode_rvc(0x6501), Err(Exception::IllegalInstruction(0x6501))); // C.LUI nzimm=0
        assert_eq!(decode_rvc(0x4002), Err(Exception::IllegalInstruction(0x4002))); // C.LWSP rd=0
        assert_eq!(decode_rvc(0x6002), Err(Exception::IllegalInstruction(0x6002))); // C.LDSP rd=0
        assert_eq!(decode_rvc(0x8002), Err(Exception::IllegalInstruction(0x8002))); // C.JR rs1=0
        assert_eq!(decode_rvc(0x9c41), Err(Exception::IllegalInstruction(0x9c41))); // Q1 subop=10 bit12=1
        assert_eq!(decode_rvc(0x9c61), Err(Exception::IllegalInstruction(0x9c61))); // Q1 subop=11 bit12=1

        assert!(valid_count > 0 && illegal_count > 0);
        assert_eq!(valid_count + illegal_count, 65_536);
    }

    #[test]
    fn test_csr_and_reg_parsing_edge_cases() {
        let pmp_consts = [
            CSR_PMPADDR0,
            CSR_PMPADDR1,
            CSR_PMPADDR2,
            CSR_PMPADDR3,
            CSR_PMPADDR4,
            CSR_PMPADDR5,
            CSR_PMPADDR6,
            CSR_PMPADDR7,
            CSR_PMPADDR8,
            CSR_PMPADDR9,
            CSR_PMPADDR10,
            CSR_PMPADDR11,
            CSR_PMPADDR12,
            CSR_PMPADDR13,
            CSR_PMPADDR14,
            CSR_PMPADDR15,
        ];
        for (i, &addr) in pmp_consts.iter().enumerate() {
            assert_eq!(addr, 0x3B0 + i as u16);
            let name = format!("pmpaddr{i}");
            assert_eq!(csr_name(addr), Some(name.as_str()));
            assert_eq!(parse_csr(&name), Some(addr));
        }

        assert_eq!(parse_csr("0X300"), Some(CSR_MSTATUS));
        assert_eq!(parse_csr(" 0x0180 "), Some(CSR_SATP));
        assert_eq!(parse_csr("0x+300"), None);
        assert_eq!(parse_csr("0x-1"), None);
        assert_eq!(parse_csr("0x"), None);
        assert_eq!(parse_csr("0x1000"), None);
        assert_eq!(parse_csr("x\u{00e9}"), None);

        assert_eq!(parse_reg("  X31 "), Some(31));
        assert_eq!(parse_reg("ZERO"), Some(0));
        assert_eq!(parse_reg("s11"), Some(27));
        assert_eq!(parse_reg("x\u{00e9}"), None);
        assert_eq!(parse_reg("zero0"), None);
    }

    #[test]
    fn test_rva23_and_system_illegal_boundaries() {
        // RV32-only rev8 (0x6980_5013) must be rejected on RV64
        assert_eq!(
            decode_u32(0x6980_5013),
            Err(Exception::IllegalInstruction(0x6980_5013))
        );
        // sfence.vma with non-zero rd (rd=1) must be rejected
        assert_eq!(
            decode_u32(0x1200_00f3),
            Err(Exception::IllegalInstruction(0x1200_00f3))
        );
        // ecall / ebreak / mret / sret / wfi with non-zero rd or rs1 must be rejected
        for bad_sys in [
            0x0000_00f3u32, // ecall with rd=1
            0x0010_8073u32, // ebreak with rs1=1
            0x3020_00f3u32, // mret with rd=1
            0x1020_8073u32, // sret with rs1=1
            0x1050_00f3u32, // wfi with rd=1
            0x3000_4073u32, // Zicsr funct3=0b100 (reserved)
        ] {
            assert_eq!(decode_u32(bad_sys), Err(Exception::IllegalInstruction(bad_sys)));
        }

        // Disassembler HINT and offset-jalr preservation
        let mk = |op: Instr| DecodedInstr { op, raw: 0, len: 4 };
        assert_eq!(
            disassemble(0x8000_0000, &mk(Instr::Addi { rd: 0, rs1: 10, imm: 0 })),
            "addi zero, a0, 0"
        );
        assert_eq!(
            disassemble(0x8000_0000, &mk(Instr::Jalr { rd: 0, rs1: 1, offset: 4 })),
            "jalr zero, 4(ra)"
        );
    }
}
