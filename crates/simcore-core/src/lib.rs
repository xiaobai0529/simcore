//! # `simcore-core` — Multi-Hart SMP RV64GC/IMAC Full-System CPU, Sv39 MMU, SimSBI & Decode Cache
//!
//! `simcore-core` is the execution heart of **SimCore**, built in **100% safe, zero-external-dependency
//! Rust (`#![forbid(unsafe_code)]`)** atop [`simcore_isa`] and [`simcore_hw`]:
//! - **1..=8 SMP Harts ([`HartState`], [`CsrFile`])**: Full M/S/U privilege model, shared
//!   `mstatus`/`sstatus` & `mie`/`sie` + live hardware `mip`/`sip`, Direct & Vectored `mtvec`/`stvec`,
//!   `WFI` sleep/wakeup, per-privilege cycle accounting, and `LR/SC` reservation tracking.
//! - **Sv39 Hardware MMU & Non-Intrusive OS Introspector ([`mmu`])**: Canonical 39-bit VA check,
//!   3-level PTW (`1 GiB` / `2 MiB` / `4 KiB`), misaligned superpage detection, `U`/`SUM`/`MXR`/`MPRV`,
//!   hardware `A`/`D` bit updates, `TlbProfiler` integration, and side-effect-free [`Machine::inspect_sv39_mappings`].
//! - **Spec-Accurate Execution & SMP Atomics ([`exec`])**: RV64I + RV64M + RV64A (cross-hart `LR/SC`
//!   invalidation + all 18 `AMO` ops) + RVC (`IALIGN=16`, cross-page parcel fetch) + Zicsr + Zifencei +
//!   `SiFive Test` Finisher MMIO (`0x0010_0000`).
//! - **Built-in `SimSBI` v0.2/v1.0 Firmware ([`sbi`])**: Legacy `0x00..0x08`, Base `0x10`,
//!   `TIME`, `sPI` IPI, `RFENCE`, `HSM` SMP boot (`hart_start`/`stop`/`get_status`), and `SRST`.
//! - **Basic-Block Decode Cache ([`decode_cache`])**: Direct-mapped 16-instruction block cache with
//!   `O(1)` epoch & per-page self-modifying-code invalidation.
//! - **Telemetry, Breakpoints & Time-Travel Hooks ([`machine`])**: [`StepTrace`], [`TrapRecord`],
//!   [`DisasmLine`], `BTreeSet` PC breakpoints, `boot_with_dtb`, and [`CoreStateSnapshot`].
//!
//! ## Quick Example
//! ```
//! use simcore_core::{Machine, MachineConfig, MachineExit, StopReason};
//! use simcore_hw::DRAM_BASE;
//! use simcore_isa::{encode_u32, Instr};
//!
//! let mut machine = Machine::new(MachineConfig::default());
//! let code: Vec<u8> = [
//!     Instr::Addi { rd: 10, rs1: 0, imm: 42 },
//!     Instr::Ebreak,
//! ]
//! .iter()
//! .flat_map(|i| encode_u32(i).unwrap().to_le_bytes())
//! .collect();
//!
//! machine.load_flat_binary(DRAM_BASE, &code).unwrap();
//! let outcome = machine.run_steps(16);
//! assert_eq!(
//!     outcome.reason,
//!     StopReason::Exited(MachineExit::Ebreak { hart_id: 0, exit_code: 42 })
//! );
//! ```

#![forbid(unsafe_code)]

pub mod csr_file;
pub mod decode_cache;
pub mod exec;
pub mod hart;
pub mod machine;
pub mod mmu;
pub mod sbi;

pub use csr_file::{
    CsrFile, ALL_INT_MASK, DEFAULT_SMODE_MEDELEG, DEFAULT_SMODE_MIDELEG, MISA_RV64IMACSU,
    MSTATUS_WRITABLE_MASK, MSTATUS_XLEN_FIXED, SIMCORE_MARCHID, SIMCORE_MIMPID, SSTATUS_READ_MASK,
    SSTATUS_WRITABLE_MASK, STATUS_FS_MASK, STATUS_SD_BIT, S_INT_MASK,
};
pub use decode_cache::{
    DecodeCache, DecodeCacheStats, DecodedBlock, DEFAULT_DECODE_CACHE_SLOTS, MAX_BLOCK_INSTRS,
};
pub use exec::{
    step_hart_once, HartStepOutcome, SIFIVE_TEST_BASE, SIFIVE_TEST_FAIL, SIFIVE_TEST_PASS,
    SIFIVE_TEST_RESET, SIFIVE_TEST_SIZE,
};
pub use hart::{BlockCursor, HartState, SoftTlbEntry};
pub use machine::{
    CoreStateSnapshot, DisasmLine, Machine, MachineConfig, RunOutcome, StepResult, StepTrace,
    StopReason, TrapRecord, MAX_TRAP_LOG_ENTRIES,
};
pub use mmu::{
    effective_data_priv, format_pte_flags, inspect_sv39_page_table, is_canonical_sv39,
    peek_translate_vaddr, translate_vaddr, MmuAccessKind, PageTableMapping, PageTableReport, PTE_A,
    PTE_D, PTE_G, PTE_R, PTE_U, PTE_V, PTE_W, PTE_X,
};
pub use sbi::{
    handle_sbi_ecall, is_modern_sbi_eid, is_supported_sbi_eid, MachineExit, SbiOutcome,
    SBI_EID_BASE, SBI_EID_DBCN, SBI_EID_HSM, SBI_EID_IPI, SBI_EID_LEGACY_CLEAR_IPI,
    SBI_EID_LEGACY_GETCHAR, SBI_EID_LEGACY_PUTCHAR, SBI_EID_LEGACY_SET_TIMER,
    SBI_EID_LEGACY_SHUTDOWN, SBI_EID_RFENCE, SBI_EID_SRST, SBI_EID_TIME,
    SBI_ERR_ALREADY_AVAILABLE, SBI_ERR_FAILED, SBI_ERR_INVALID_ADDRESS, SBI_ERR_INVALID_PARAM,
    SBI_ERR_NOT_SUPPORTED, SBI_SPEC_VERSION_1_0, SBI_SUCCESS,
};

#[cfg(test)]
mod tests {
    use super::*;
    use simcore_hw::{
        validate_fdt, BusAccessKind, CLINT_BASE, CLINT_MTIMECMP_OFFSET, DRAM_BASE, PLIC_BASE,
        PLIC_SENABLE_OFFSET, SECTOR_SIZE, UART0_BASE, UART0_IRQ, VIRTIO0_BASE, VIRTIO_DMA_CMD,
        VIRTIO_DMA_PADDR_HIGH, VIRTIO_DMA_PADDR_LOW, VIRTIO_DMA_SECTOR_LOW,
    };
    use simcore_isa::{
        encode_u32, Exception, Instr, Interrupt, PrivMode, CSR_CYCLE, CSR_MCAUSE, CSR_MCOUNTEREN,
        CSR_MEDELEG, CSR_MEPC, CSR_MHARTID, CSR_MIE, CSR_MISA, CSR_MSTATUS, CSR_MTVEC, CSR_SATP,
        CSR_SCAUSE, CSR_SCOUNTEREN, CSR_SEPC, CSR_SIE, CSR_SSTATUS, CSR_STVEC, CSR_TIME, MIE_MTIE,
        MIE_SEIE, MIE_SSIE, MIE_STIE, SATP_MODE_SHIFT, SATP_MODE_SV39, STATUS_MIE, STATUS_MPP_MASK,
        STATUS_MPP_SHIFT, STATUS_MPRV, STATUS_MXR, STATUS_SIE, STATUS_SUM, STATUS_TSR, STATUS_TVM,
        STATUS_TW, TRAP_INTERRUPT_BIT,
    };

    /// Encodes a slice of 32-bit `Instr`s into little-endian bytes for test loading.
    fn assemble_words(instrs: &[Instr]) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(instrs.len() * 4);
        for op in instrs {
            let word = encode_u32(op).expect("valid RV64 instruction encoding");
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        bytes
    }

    fn boot_program(instrs: &[Instr]) -> Machine {
        let mut m = Machine::new(MachineConfig::default().with_dram_size(2 * 1024 * 1024));
        let bin = assemble_words(instrs);
        m.load_flat_binary(DRAM_BASE, &bin).unwrap();
        m
    }

    // ========================================================================
    // 1. LUI/AUIPC Convention, RV64I ALU, Branches, Word Ops & Loads/Stores
    // ========================================================================

    #[test]
    fn test_lui_and_auipc_preshifted_convention_no_double_shift() {
        let mut m = boot_program(&[
            Instr::Lui {
                rd: 10,
                imm: 0x1000_0000,
            },
            Instr::Lui {
                rd: 11,
                imm: -0x8000_0000,
            },
            Instr::Auipc {
                rd: 12,
                imm: 0x2000,
            },
            Instr::Auipc {
                rd: 13,
                imm: -0x1000,
            },
            Instr::Ebreak,
        ]);

        let out = m.run_steps(20);
        assert_eq!(
            out.reason,
            StopReason::Exited(MachineExit::Ebreak {
                hart_id: 0,
                exit_code: 0x1000_0000
            })
        );
        assert_eq!(m.harts[0].read_gpr(10), 0x0000_0000_1000_0000);
        assert_eq!(m.harts[0].read_gpr(11), 0xFFFF_FFFF_8000_0000);
        assert_eq!(m.harts[0].read_gpr(12), 0x8000_2008);
        assert_eq!(m.harts[0].read_gpr(13), 0x7FFF_F00C);
    }

    #[test]
    fn test_rv64i_alu_word_sign_extension_and_x0_hardwired() {
        let mut m = boot_program(&[
            Instr::Addi {
                rd: 0,
                rs1: 0,
                imm: 123,
            },
            Instr::Lui {
                rd: 11,
                imm: -0x8000_0000,
            },
            Instr::Addiw {
                rd: 11,
                rs1: 11,
                imm: -1,
            },
            Instr::Addiw {
                rd: 12,
                rs1: 11,
                imm: 1,
            },
            Instr::Srliw {
                rd: 13,
                rs1: 12,
                shamt: 0,
            },
            Instr::Sraiw {
                rd: 14,
                rs1: 12,
                shamt: 31,
            },
            Instr::Addi {
                rd: 15,
                rs1: 0,
                imm: -5,
            },
            Instr::Slti {
                rd: 16,
                rs1: 15,
                imm: 0,
            },
            Instr::Sltiu {
                rd: 17,
                rs1: 15,
                imm: 0,
            },
            Instr::Addw {
                rd: 18,
                rs1: 11,
                rs2: 16,
            },
            Instr::Subw {
                rd: 19,
                rs1: 12,
                rs2: 16,
            },
            Instr::Ebreak,
        ]);

        m.run_steps(50);
        let h = &m.harts[0];
        assert_eq!(h.read_gpr(0), 0);
        assert_eq!(h.read_gpr(11), 0x0000_0000_7FFF_FFFF);
        assert_eq!(h.read_gpr(12), 0xFFFF_FFFF_8000_0000);
        assert_eq!(h.read_gpr(13), 0xFFFF_FFFF_8000_0000);
        assert_eq!(h.read_gpr(14), 0xFFFF_FFFF_FFFF_FFFF);
        assert_eq!(h.read_gpr(16), 1);
        assert_eq!(h.read_gpr(17), 0);
        assert_eq!(h.read_gpr(18), 0xFFFF_FFFF_8000_0000);
        assert_eq!(h.read_gpr(19), 0x0000_0000_7FFF_FFFF);
    }

    #[test]
    fn test_all_six_conditional_branches_signed_vs_unsigned_edges() {
        // Compare t0 = -1 (0xFFFF...FFFF) vs t1 = 1 across blt, bge, bltu, bgeu, beq, bne
        let mut m = boot_program(&[
            Instr::Addi {
                rd: 5,
                rs1: 0,
                imm: -1,
            }, // t0 = -1
            Instr::Addi {
                rd: 6,
                rs1: 0,
                imm: 1,
            }, // t1 = +1
            Instr::Addi {
                rd: 10,
                rs1: 0,
                imm: 0,
            }, // mask = 0
            // 1) blt (-1 < 1) -> taken!
            Instr::Blt {
                rs1: 5,
                rs2: 6,
                offset: 8,
            },
            Instr::Jal { rd: 0, offset: 8 },
            Instr::Ori {
                rd: 10,
                rs1: 10,
                imm: 1 << 0,
            },
            // 2) bgeu (-1 as u64 >= 1) -> taken!
            Instr::Bgeu {
                rs1: 5,
                rs2: 6,
                offset: 8,
            },
            Instr::Jal { rd: 0, offset: 8 },
            Instr::Ori {
                rd: 10,
                rs1: 10,
                imm: 1 << 1,
            },
            // 3) bltu (1 < -1 as u64) -> taken!
            Instr::Bltu {
                rs1: 6,
                rs2: 5,
                offset: 8,
            },
            Instr::Jal { rd: 0, offset: 8 },
            Instr::Ori {
                rd: 10,
                rs1: 10,
                imm: 1 << 2,
            },
            // 4) bge (1 >= -1) -> taken!
            Instr::Bge {
                rs1: 6,
                rs2: 5,
                offset: 8,
            },
            Instr::Jal { rd: 0, offset: 8 },
            Instr::Ori {
                rd: 10,
                rs1: 10,
                imm: 1 << 3,
            },
            // 5) bne (-1 != 1) -> taken!
            Instr::Bne {
                rs1: 5,
                rs2: 6,
                offset: 8,
            },
            Instr::Jal { rd: 0, offset: 8 },
            Instr::Ori {
                rd: 10,
                rs1: 10,
                imm: 1 << 4,
            },
            // 6) beq (-1 == -1) -> taken!
            Instr::Beq {
                rs1: 5,
                rs2: 5,
                offset: 8,
            },
            Instr::Jal { rd: 0, offset: 8 },
            Instr::Ori {
                rd: 10,
                rs1: 10,
                imm: 1 << 5,
            },
            Instr::Ebreak,
        ]);

        let out = m.run_steps(60);
        assert_eq!(
            out.reason,
            StopReason::Exited(MachineExit::Ebreak {
                hart_id: 0,
                exit_code: 0b11_1111
            })
        );
    }

    #[test]
    fn test_loads_and_stores_all_widths_and_sign_ext() {
        let mut m = boot_program(&[
            Instr::Auipc {
                rd: 5,
                imm: 0x1000,
            },
            Instr::Addi {
                rd: 6,
                rs1: 0,
                imm: -0x80,
            },
            Instr::Sb {
                rs1: 5,
                rs2: 6,
                offset: 0,
            },
            Instr::Lb {
                rd: 10,
                rs1: 5,
                offset: 0,
            },
            Instr::Lbu {
                rd: 11,
                rs1: 5,
                offset: 0,
            },
            Instr::Sh {
                rs1: 5,
                rs2: 6,
                offset: 2,
            },
            Instr::Lh {
                rd: 12,
                rs1: 5,
                offset: 2,
            },
            Instr::Lhu {
                rd: 13,
                rs1: 5,
                offset: 2,
            },
            Instr::Sw {
                rs1: 5,
                rs2: 6,
                offset: 4,
            },
            Instr::Lw {
                rd: 14,
                rs1: 5,
                offset: 4,
            },
            Instr::Lwu {
                rd: 15,
                rs1: 5,
                offset: 4,
            },
            Instr::Sd {
                rs1: 5,
                rs2: 6,
                offset: 8,
            },
            Instr::Ld {
                rd: 16,
                rs1: 5,
                offset: 8,
            },
            Instr::Ebreak,
        ]);

        m.run_steps(50);
        let h = &m.harts[0];
        assert_eq!(h.read_gpr(10) as i64, -128);
        assert_eq!(h.read_gpr(11), 0x80);
        assert_eq!(h.read_gpr(12) as i64, -128);
        assert_eq!(h.read_gpr(13), 0xFF80);
        assert_eq!(h.read_gpr(14) as i64, -128);
        assert_eq!(h.read_gpr(15), 0xFFFF_FF80);
        assert_eq!(h.read_gpr(16) as i64, -128);
    }

    // ========================================================================
    // 2. RV64M Full 13 Instructions & Signed Overflow / Div-By-Zero Spec Rules
    // ========================================================================

    #[test]
    fn test_rv64m_overflow_div_by_zero_and_128bit_high_multiplies() {
        let mut m = boot_program(&[
            Instr::Addi {
                rd: 5,
                rs1: 0,
                imm: 0,
            },
            Instr::Addi {
                rd: 6,
                rs1: 0,
                imm: -1,
            },
            Instr::Addi {
                rd: 7,
                rs1: 0,
                imm: 1,
            },
            Instr::Slli {
                rd: 7,
                rs1: 7,
                shamt: 63,
            },
            Instr::Lui {
                rd: 28,
                imm: -0x8000_0000,
            },
            Instr::Div {
                rd: 10,
                rs1: 7,
                rs2: 6,
            },
            Instr::Rem {
                rd: 11,
                rs1: 7,
                rs2: 6,
            },
            Instr::Div {
                rd: 12,
                rs1: 7,
                rs2: 5,
            },
            Instr::Divu {
                rd: 13,
                rs1: 7,
                rs2: 5,
            },
            Instr::Rem {
                rd: 14,
                rs1: 7,
                rs2: 5,
            },
            Instr::Remu {
                rd: 15,
                rs1: 7,
                rs2: 5,
            },
            Instr::Divw {
                rd: 16,
                rs1: 28,
                rs2: 6,
            },
            Instr::Remw {
                rd: 17,
                rs1: 28,
                rs2: 6,
            },
            Instr::Divuw {
                rd: 18,
                rs1: 28,
                rs2: 5,
            },
            Instr::Remuw {
                rd: 19,
                rs1: 28,
                rs2: 5,
            },
            Instr::Mulh {
                rd: 20,
                rs1: 6,
                rs2: 6,
            },
            Instr::Mulhsu {
                rd: 21,
                rs1: 6,
                rs2: 6,
            },
            Instr::Mulhu {
                rd: 22,
                rs1: 6,
                rs2: 6,
            },
            Instr::Ebreak,
        ]);

        m.run_steps(60);
        let h = &m.harts[0];
        assert_eq!(h.read_gpr(10), i64::MIN as u64);
        assert_eq!(h.read_gpr(11), 0);
        assert_eq!(h.read_gpr(12), u64::MAX);
        assert_eq!(h.read_gpr(13), u64::MAX);
        assert_eq!(h.read_gpr(14), i64::MIN as u64);
        assert_eq!(h.read_gpr(15), i64::MIN as u64);
        assert_eq!(h.read_gpr(16), 0xFFFF_FFFF_8000_0000);
        assert_eq!(h.read_gpr(17), 0);
        assert_eq!(h.read_gpr(18), u64::MAX);
        assert_eq!(h.read_gpr(19), 0xFFFF_FFFF_8000_0000);
        assert_eq!(h.read_gpr(20), 0);
        assert_eq!(h.read_gpr(21), u64::MAX);
        assert_eq!(h.read_gpr(22), u64::MAX - 1);
    }

    // ========================================================================
    // 3. RVC Compressed Execution, Link PC+2, & Disassembly Window
    // ========================================================================

    #[test]
    fn test_rvc_2byte_pc_advancement_c_jalr_link_and_disasm_window() {
        let mut m = Machine::new(MachineConfig::default());
        let mut stream = Vec::new();
        // 0x8000_0000: c.li a0, 10 (2B: 0x4529)
        stream.extend_from_slice(&0x4529u16.to_le_bytes());
        // 0x8000_0002: auipc t0, 0 -> 0x8000_0002
        stream.extend_from_slice(
            &encode_u32(&Instr::Auipc { rd: 5, imm: 0 })
                .unwrap()
                .to_le_bytes(),
        );
        // 0x8000_0006: addi t0, t0, 12 -> sub_fn at 0x8000_000E
        stream.extend_from_slice(
            &encode_u32(&Instr::Addi {
                rd: 5,
                rs1: 5,
                imm: 12,
            })
            .unwrap()
            .to_le_bytes(),
        );
        // 0x8000_000A: c.jalr t0 (2B: 0x9282) -> links ra = 0x8000_000C!
        stream.extend_from_slice(&0x9282u16.to_le_bytes());
        // 0x8000_000C: c.ebreak (2B: 0x9002)
        stream.extend_from_slice(&0x9002u16.to_le_bytes());
        // 0x8000_000E (sub_fn): c.addi a0, 5 (2B: 0x0515)
        stream.extend_from_slice(&0x0515u16.to_le_bytes());
        // 0x8000_0010: c.jr ra (2B: 0x8082) -> returns to 0x8000_000C!
        stream.extend_from_slice(&0x8082u16.to_le_bytes());

        m.load_flat_binary(DRAM_BASE, &stream).unwrap();

        let win = m.disassemble_window(DRAM_BASE, 8);
        assert_eq!(win[0].pc, DRAM_BASE);
        assert_eq!(win[0].len, 2);
        assert_eq!(win[0].raw_hex().len(), 6);
        assert!(win[0].is_pc);

        let mut saw_call = false;
        let mut saw_ret = false;
        let out = m.run_steps_with_hook(20, |_, step| {
            if let Some(t) = step.primary_trace() {
                saw_call |= t.is_call;
                saw_ret |= t.is_ret;
            }
            true
        });

        assert_eq!(
            out.reason,
            StopReason::Exited(MachineExit::Ebreak {
                hart_id: 0,
                exit_code: 15
            })
        );
        assert_eq!(m.harts[0].read_gpr(1), DRAM_BASE + 0x0C);
        assert!(saw_call);
        assert!(saw_ret);
    }

    #[test]
    fn test_jalr_rd_equals_rs1_aliasing() {
        let mut m = boot_program(&[
            Instr::Auipc { rd: 1, imm: 0 },
            Instr::Jalr {
                rd: 1,
                rs1: 1,
                offset: 12,
            },
            Instr::Addi {
                rd: 10,
                rs1: 0,
                imm: 99,
            },
            Instr::Addi {
                rd: 10,
                rs1: 1,
                imm: 0,
            },
            Instr::Ebreak,
        ]);

        m.run_steps(20);
        assert_eq!(m.harts[0].read_gpr(10), DRAM_BASE + 8);
    }

    #[test]
    fn test_misaligned_and_unmapped_physical_access_faults_set_exact_tval() {
        let mut m = Machine::new(MachineConfig::default());
        m.harts[0]
            .csrs
            .write_unchecked(CSR_MTVEC, DRAM_BASE + 0x200, 0);

        // 1) Misaligned 4-byte Load at 0x8000_1002 -> LoadAddrMisaligned (4), mtval = 0x8000_1002
        let prog = assemble_words(&[
            Instr::Auipc {
                rd: 5,
                imm: 0x1000,
            },
            Instr::Lw {
                rd: 10,
                rs1: 5,
                offset: 2,
            },
        ]);
        m.load_flat_binary(DRAM_BASE, &prog).unwrap();
        m.run_steps(2);
        assert_eq!(m.harts[0].csrs.mcause, Exception::LoadAddrMisaligned.cause_code());
        assert_eq!(m.harts[0].csrs.mtval, DRAM_BASE + 0x1002);

        // 2) Unmapped Store at 0x0000_4000 -> StoreAccessFault (7), mtval = 0x4000
        m.harts[0].pc = DRAM_BASE;
        let prog2 = assemble_words(&[
            Instr::Lui {
                rd: 5,
                imm: 0x4000,
            },
            Instr::Sd {
                rs1: 5,
                rs2: 0,
                offset: 0,
            },
        ]);
        m.load_flat_binary(DRAM_BASE, &prog2).unwrap();
        m.run_steps(2);
        assert_eq!(m.harts[0].csrs.mcause, Exception::StoreAccessFault.cause_code());
        assert_eq!(m.harts[0].csrs.mtval, 0x4000);

        // 3) Odd PC -> InstructionAddrMisaligned (0)
        m.harts[0].pc = DRAM_BASE | 1;
        m.step_cycle();
        assert_eq!(
            m.harts[0].csrs.mcause,
            Exception::InstructionAddrMisaligned.cause_code()
        );
        assert_eq!(m.harts[0].csrs.mtval, DRAM_BASE | 1);
    }

    // ========================================================================
    // 4. CSR Shared Views, M -> S -> U Transitions, Delegation & Counters
    // ========================================================================

    #[test]
    fn test_mstatus_sstatus_shared_view_and_csr_privilege_checks() {
        let mut m = Machine::new(MachineConfig::default());
        let init_mstatus = STATUS_MIE | STATUS_SIE | STATUS_SUM | (1u64 << STATUS_MPP_SHIFT);
        m.harts[0].csrs.write_unchecked(CSR_MSTATUS, init_mstatus, 0);

        let sstat = m.harts[0].csrs.read_sstatus();
        assert_ne!(sstat & STATUS_SIE, 0);
        assert_ne!(sstat & STATUS_SUM, 0);
        assert_eq!(sstat & STATUS_MIE, 0);
        assert_eq!(sstat & STATUS_MPP_MASK, 0);

        m.harts[0].csrs.write_sstatus(sstat & !STATUS_SIE);
        assert_eq!(m.harts[0].csrs.mstatus & STATUS_SIE, 0);
        assert_ne!(m.harts[0].csrs.mstatus & STATUS_MIE, 0);
        assert_eq!(
            (m.harts[0].csrs.mstatus & STATUS_MPP_MASK) >> STATUS_MPP_SHIFT,
            1
        );

        assert!(m.harts[0]
            .csrs
            .read_checked(
                CSR_MHARTID,
                PrivMode::Machine,
                true,
                0x1234,
                Default::default(),
                0,
                true
            )
            .is_err());
        assert!(m.harts[0]
            .csrs
            .read_checked(
                CSR_CYCLE,
                PrivMode::User,
                false,
                0x1234,
                Default::default(),
                0,
                true
            )
            .is_ok());
        assert!(m.harts[0]
            .csrs
            .read_checked(
                CSR_MISA,
                PrivMode::Supervisor,
                false,
                0x1234,
                Default::default(),
                0,
                true
            )
            .is_err());
    }

    #[test]
    fn test_mcounteren_and_scounteren_access_control_and_sparse_csr_blob() {
        let mut m = Machine::new(MachineConfig::default());
        m.bus.clint.set_mtime(9876);

        // `time` CSR reflects live CLINT `mtime` when enabled
        assert_eq!(
            m.harts[0]
                .csrs
                .read_checked(
                    CSR_TIME,
                    PrivMode::User,
                    false,
                    0,
                    Default::default(),
                    m.bus.clint.mtime(),
                    true
                )
                .unwrap(),
            9876
        );

        // Clear scounteren -> User cannot read `time`, but Supervisor still can!
        m.harts[0].csrs.write_unchecked(CSR_SCOUNTEREN, 0, 0);
        assert!(m.harts[0]
            .csrs
            .read_checked(CSR_TIME, PrivMode::User, false, 0, Default::default(), 9876, true)
            .is_err());
        assert!(m.harts[0]
            .csrs
            .read_checked(
                CSR_TIME,
                PrivMode::Supervisor,
                false,
                0,
                Default::default(),
                9876,
                true
            )
            .is_ok());

        // Clear mcounteren -> Supervisor also blocked!
        m.harts[0].csrs.write_unchecked(CSR_MCOUNTEREN, 0, 0);
        assert!(m.harts[0]
            .csrs
            .read_checked(
                CSR_TIME,
                PrivMode::Supervisor,
                false,
                0,
                Default::default(),
                9876,
                true
            )
            .is_err());

        // Verify sparse CSR export/restore & dump_named
        m.harts[0].csrs.write_unchecked(CSR_SATP, (8u64 << 60) | 0x80002, 0);
        let blob = m.harts[0].csrs.export_sparse_blob();
        let named = m.harts[0].csrs.dump_named(Default::default(), 9876, true);
        assert!(named.iter().any(|(n, _, v)| *n == "satp" && *v == ((8u64 << 60) | 0x80002)));

        let mut restored = CsrFile::new(0, PrivMode::Machine, true);
        restored.restore_sparse_blob(&blob);
        assert_eq!(restored.satp, (8u64 << 60) | 0x80002);
    }

    #[test]
    fn test_full_m_to_s_to_u_transitions_medeleg_ecall_and_priv_cycles() {
        let cfg = MachineConfig::default().with_halt_on_ebreak(true);
        let mut m = Machine::new(cfg);

        let m_init = assemble_words(&[
            Instr::Auipc { rd: 5, imm: 0 },
            Instr::Addi {
                rd: 5,
                rs1: 5,
                imm: 0x200,
            },
            Instr::Csrrw {
                rd: 0,
                rs1: 5,
                csr: CSR_MTVEC,
            },
            Instr::Auipc { rd: 5, imm: 0 },
            Instr::Addi {
                rd: 5,
                rs1: 5,
                imm: 0x100 - 0x0C,
            },
            Instr::Csrrw {
                rd: 0,
                rs1: 5,
                csr: CSR_STVEC,
            },
            Instr::Addi {
                rd: 5,
                rs1: 0,
                imm: 1 << 8,
            },
            Instr::Csrrw {
                rd: 0,
                rs1: 5,
                csr: CSR_MEDELEG,
            },
            Instr::Addi {
                rd: 5,
                rs1: 0,
                imm: 0x400,
            },
            Instr::Slli {
                rd: 5,
                rs1: 5,
                shamt: 1,
            },
            Instr::Csrrs {
                rd: 0,
                rs1: 5,
                csr: CSR_MSTATUS,
            },
            Instr::Auipc { rd: 5, imm: 0 },
            Instr::Addi {
                rd: 5,
                rs1: 5,
                imm: 0x40 - 0x2C,
            },
            Instr::Csrrw {
                rd: 0,
                rs1: 5,
                csr: CSR_MEPC,
            },
            Instr::Mret,
        ]);

        let s_entry = assemble_words(&[
            Instr::Addi {
                rd: 5,
                rs1: 0,
                imm: 1 << 8,
            },
            Instr::Csrrc {
                rd: 0,
                rs1: 5,
                csr: CSR_SSTATUS,
            },
            Instr::Auipc { rd: 5, imm: 0 },
            Instr::Addi {
                rd: 5,
                rs1: 5,
                imm: 0x80 - 0x48,
            },
            Instr::Csrrw {
                rd: 0,
                rs1: 5,
                csr: CSR_SEPC,
            },
            Instr::Sret,
        ]);

        let u_code = assemble_words(&[
            Instr::Addi {
                rd: 17,
                rs1: 0,
                imm: 64,
            },
            Instr::Addi {
                rd: 10,
                rs1: 0,
                imm: 40,
            },
            Instr::Ecall,
            Instr::Addi {
                rd: 10,
                rs1: 10,
                imm: 1,
            },
            Instr::Ebreak,
        ]);

        let s_handler = assemble_words(&[
            Instr::Csrrs {
                rd: 8,
                rs1: 0,
                csr: CSR_SCAUSE,
            },
            Instr::Addi {
                rd: 10,
                rs1: 10,
                imm: 1,
            },
            Instr::Addi {
                rd: 17,
                rs1: 0,
                imm: 99,
            },
            Instr::Ecall,
            Instr::Csrrs {
                rd: 6,
                rs1: 0,
                csr: CSR_SEPC,
            },
            Instr::Addi {
                rd: 6,
                rs1: 6,
                imm: 4,
            },
            Instr::Csrrw {
                rd: 0,
                rs1: 6,
                csr: CSR_SEPC,
            },
            Instr::Sret,
        ]);

        let m_handler = assemble_words(&[
            Instr::Csrrs {
                rd: 9,
                rs1: 0,
                csr: CSR_MCAUSE,
            },
            Instr::Addi {
                rd: 10,
                rs1: 10,
                imm: 1,
            },
            Instr::Csrrs {
                rd: 7,
                rs1: 0,
                csr: CSR_MEPC,
            },
            Instr::Addi {
                rd: 7,
                rs1: 7,
                imm: 4,
            },
            Instr::Csrrw {
                rd: 0,
                rs1: 7,
                csr: CSR_MEPC,
            },
            Instr::Mret,
        ]);

        m.load_flat_binary(DRAM_BASE, &m_init).unwrap();
        m.load_flat_binary(DRAM_BASE + 0x40, &s_entry).unwrap();
        m.load_flat_binary(DRAM_BASE + 0x80, &u_code).unwrap();
        m.load_flat_binary(DRAM_BASE + 0x100, &s_handler).unwrap();
        m.load_flat_binary(DRAM_BASE + 0x200, &m_handler).unwrap();

        let out = m.run_steps(200);
        assert_eq!(
            out.reason,
            StopReason::Exited(MachineExit::Ebreak {
                hart_id: 0,
                exit_code: 43
            })
        );
        assert_eq!(m.harts[0].priv_mode, PrivMode::User);
        assert_eq!(m.harts[0].read_gpr(8), 8);
        assert_eq!(m.harts[0].read_gpr(9), 9);
        assert_eq!(m.trap_log.len(), 2);
        assert_eq!(m.trap_log[0].cause_name, "EnvCallFromU");
        assert_eq!(m.trap_log[1].cause_name, "EnvCallFromS");

        let (mc, sc, uc) = m.aggregate_priv_cycles();
        assert!(mc > 0 && sc > 0 && uc > 0);
    }

    #[test]
    fn test_tvm_tsr_tw_privileged_traps() {
        let mut m = Machine::new(MachineConfig::default());
        m.harts[0].priv_mode = PrivMode::Supervisor;
        m.harts[0]
            .csrs
            .write_unchecked(CSR_MSTATUS, STATUS_TVM | STATUS_TSR | STATUS_TW, 0);
        m.harts[0]
            .csrs
            .write_unchecked(CSR_MTVEC, DRAM_BASE + 0x100, 0);

        let prog = assemble_words(&[Instr::Csrrs {
            rd: 10,
            rs1: 0,
            csr: CSR_SATP,
        }]);
        m.load_flat_binary(DRAM_BASE, &prog).unwrap();
        m.step_cycle();
        assert_eq!(m.harts[0].priv_mode, PrivMode::Machine);
        assert_eq!(
            m.harts[0].csrs.mcause,
            Exception::IllegalInstruction(0).cause_code()
        );

        m.harts[0].priv_mode = PrivMode::Supervisor;
        m.harts[0].pc = DRAM_BASE;
        m.load_flat_binary(DRAM_BASE, &assemble_words(&[Instr::Sret]))
            .unwrap();
        m.step_cycle();
        assert_eq!(m.harts[0].csrs.mcause, 2);

        m.harts[0].priv_mode = PrivMode::Supervisor;
        m.harts[0].pc = DRAM_BASE;
        m.load_flat_binary(DRAM_BASE, &assemble_words(&[Instr::Wfi]))
            .unwrap();
        m.step_cycle();
        assert_eq!(m.harts[0].csrs.mcause, 2);
    }

    // ========================================================================
    // 5. CLINT Timer & PLIC External Interrupts (M-Mode, S-Mode, Vectored)
    // ========================================================================

    #[test]
    fn test_clint_timer_interrupt_in_m_mode_vectored_mtvec() {
        let cfg = MachineConfig::default().with_halt_on_ebreak(true);
        let mut m = Machine::new(cfg);

        m.bus
            .write_u64(CLINT_BASE + CLINT_MTIMECMP_OFFSET, 12)
            .unwrap();
        m.harts[0]
            .csrs
            .write_unchecked(CSR_MTVEC, (DRAM_BASE + 0x100) | 1, 0);
        m.harts[0].csrs.write_unchecked(CSR_MIE, MIE_MTIE, 0);
        m.harts[0].csrs.write_unchecked(CSR_MSTATUS, STATUS_MIE, 0);

        let main_code = assemble_words(&[
            Instr::Wfi,
            Instr::Addi {
                rd: 10,
                rs1: 10,
                imm: 5,
            },
            Instr::Ebreak,
        ]);
        // Vectored MachineTimer (code 7) jumps to 0x8000_0100 + 4*7 = 0x8000_011C!
        let isr_at_11c = assemble_words(&[
            Instr::Lui {
                rd: 5,
                imm: (CLINT_BASE + CLINT_MTIMECMP_OFFSET) as i64,
            },
            Instr::Addi {
                rd: 6,
                rs1: 0,
                imm: -1,
            },
            Instr::Sd {
                rs1: 5,
                rs2: 6,
                offset: 0,
            },
            Instr::Addi {
                rd: 10,
                rs1: 0,
                imm: 100,
            },
            Instr::Mret,
        ]);

        m.load_flat_binary(DRAM_BASE, &main_code).unwrap();
        m.load_flat_binary(DRAM_BASE + 0x11C, &isr_at_11c).unwrap();

        let out = m.run_steps(100);
        assert_eq!(
            out.reason,
            StopReason::Exited(MachineExit::Ebreak {
                hart_id: 0,
                exit_code: 105
            })
        );
        assert_eq!(
            m.harts[0].csrs.mcause,
            TRAP_INTERRUPT_BIT | Interrupt::MachineTimer.code()
        );
        assert_eq!(m.trap_log[0].cause_name, "MachineTimer");
    }

    #[test]
    fn test_s_mode_timer_interrupt_via_simsbi_time_extension() {
        let cfg = MachineConfig::default()
            .with_boot_mode(PrivMode::Supervisor)
            .with_halt_on_ebreak(true);
        let mut m = Machine::new(cfg);

        m.harts[0]
            .csrs
            .write_unchecked(CSR_STVEC, DRAM_BASE + 0x100, 0);
        m.harts[0].csrs.write_unchecked(CSR_SIE, MIE_STIE, 0);
        m.harts[0].csrs.write_unchecked(CSR_SSTATUS, STATUS_SIE, 0);
        m.harts[0].write_gpr(17, SBI_EID_TIME);
        m.harts[0].write_gpr(16, 0);
        m.harts[0].write_gpr(10, 15);

        let s_main = assemble_words(&[
            Instr::Ecall,
            Instr::Wfi,
            Instr::Addi {
                rd: 10,
                rs1: 20,
                imm: 0,
            },
            Instr::Ebreak,
        ]);

        let s_isr = assemble_words(&[
            Instr::Addi {
                rd: 10,
                rs1: 0,
                imm: -1,
            },
            Instr::Ecall,
            Instr::Addi {
                rd: 20,
                rs1: 0,
                imm: 77,
            },
            Instr::Sret,
        ]);

        m.load_flat_binary(DRAM_BASE, &s_main).unwrap();
        m.load_flat_binary(DRAM_BASE + 0x100, &s_isr).unwrap();

        let out = m.run_steps(100);
        assert_eq!(
            out.reason,
            StopReason::Exited(MachineExit::Ebreak {
                hart_id: 0,
                exit_code: 77
            })
        );
        assert_eq!(
            m.harts[0].csrs.scause,
            TRAP_INTERRUPT_BIT | Interrupt::SupervisorTimer.code()
        );
    }

    #[test]
    fn test_plic_uart_rx_external_interrupt_in_s_mode() {
        let cfg = MachineConfig::default()
            .with_boot_mode(PrivMode::Supervisor)
            .with_halt_on_ebreak(true);
        let mut m = Machine::new(cfg);

        m.bus.write_u8(UART0_BASE + 1, 1).unwrap();
        m.bus
            .write_u32(PLIC_BASE + 4 * (UART0_IRQ as u64), 3)
            .unwrap();
        m.bus
            .write_u32(PLIC_BASE + PLIC_SENABLE_OFFSET, 1 << UART0_IRQ)
            .unwrap();

        m.harts[0]
            .csrs
            .write_unchecked(CSR_STVEC, DRAM_BASE + 0x100, 0);
        m.harts[0].csrs.write_unchecked(CSR_SIE, MIE_SEIE, 0);
        m.harts[0].csrs.write_unchecked(CSR_SSTATUS, STATUS_SIE, 0);

        let s_main = assemble_words(&[
            Instr::Wfi,
            Instr::Addi {
                rd: 10,
                rs1: 21,
                imm: 0,
            },
            Instr::Ebreak,
        ]);
        let s_ext_isr = assemble_words(&[
            Instr::Lui {
                rd: 5,
                imm: (PLIC_BASE + 0x20_1000) as i64,
            },
            Instr::Lw {
                rd: 6,
                rs1: 5,
                offset: 4,
            },
            Instr::Lui {
                rd: 7,
                imm: UART0_BASE as i64,
            },
            Instr::Lbu {
                rd: 21,
                rs1: 7,
                offset: 0,
            },
            Instr::Sw {
                rs1: 5,
                rs2: 6,
                offset: 4,
            },
            Instr::Sret,
        ]);

        m.load_flat_binary(DRAM_BASE, &s_main).unwrap();
        m.load_flat_binary(DRAM_BASE + 0x100, &s_ext_isr).unwrap();

        // Cycle 0 retires `wfi` (entering WFI); subsequent cycles idle in `all_wfi`
        let sr0 = m.step_cycle();
        assert!(!sr0.all_wfi && m.harts[0].wfi);
        for _ in 0..2 {
            let sr = m.step_cycle();
            assert!(sr.all_wfi);
        }

        m.bus.uart.push_rx(b"Q");
        let out = m.run_steps(50);
        assert_eq!(
            out.reason,
            StopReason::Exited(MachineExit::Ebreak {
                hart_id: 0,
                exit_code: b'Q' as u64
            })
        );
        assert_eq!(m.trap_log.last().unwrap().cause_name, "SupervisorExternal");
    }

    // ========================================================================
    // 6. Sv39 3-Level MMU, Cross-Page Fetch, SFENCE.VMA & Page Table Inspector
    // ========================================================================

    fn map_sv39_4k(
        m: &mut Machine,
        root_pa: u64,
        l1_pa: u64,
        l0_pa: u64,
        va: u64,
        pa: u64,
        flags: u64,
    ) {
        let vpn2 = (va >> 30) & 0x1FF;
        let vpn1 = (va >> 21) & 0x1FF;
        let vpn0 = (va >> 12) & 0x1FF;

        let pte2 = ((l1_pa >> 12) << 10) | PTE_V;
        let pte1 = ((l0_pa >> 12) << 10) | PTE_V;
        let pte0 = ((pa >> 12) << 10) | flags | PTE_V;

        m.bus
            .dram
            .write64((root_pa - DRAM_BASE + vpn2 * 8) as usize, pte2)
            .unwrap();
        m.bus
            .dram
            .write64((l1_pa - DRAM_BASE + vpn1 * 8) as usize, pte1)
            .unwrap();
        m.bus
            .dram
            .write64((l0_pa - DRAM_BASE + vpn0 * 8) as usize, pte0)
            .unwrap();
    }

    #[test]
    fn test_sv39_three_level_walk_ad_bits_tlb_and_inspect_mappings() {
        let mut m = Machine::new(MachineConfig::default().with_dram_size(4 * 1024 * 1024));
        let root_pa = DRAM_BASE + 0x10_000;
        let l1_pa = DRAM_BASE + 0x11_000;
        let l0_pa = DRAM_BASE + 0x12_000;
        let data_pa0 = DRAM_BASE + 0x20_000;
        let data_pa1 = DRAM_BASE + 0x21_000;

        let hi_va0 = 0xFFFF_FFFF_C000_0000u64;
        let hi_va1 = hi_va0 + 0x1000;
        map_sv39_4k(
            &mut m,
            root_pa,
            l1_pa,
            l0_pa,
            hi_va0,
            data_pa0,
            PTE_R | PTE_W,
        );
        map_sv39_4k(
            &mut m,
            root_pa,
            l1_pa,
            l0_pa,
            hi_va1,
            data_pa1,
            PTE_R | PTE_W,
        );

        let id_l1_pa = DRAM_BASE + 0x13_000;
        let vpn2_id = (DRAM_BASE >> 30) & 0x1FF;
        let vpn1_id = (DRAM_BASE >> 21) & 0x1FF;
        m.bus
            .dram
            .write64(
                (root_pa - DRAM_BASE + vpn2_id * 8) as usize,
                ((id_l1_pa >> 12) << 10) | PTE_V,
            )
            .unwrap();
        m.bus
            .dram
            .write64(
                (id_l1_pa - DRAM_BASE + vpn1_id * 8) as usize,
                ((DRAM_BASE >> 12) << 10) | PTE_V | PTE_R | PTE_W | PTE_X | PTE_G | PTE_A | PTE_D,
            )
            .unwrap();

        let satp = (SATP_MODE_SV39 << SATP_MODE_SHIFT) | (1u64 << 44) | (root_pa >> 12);
        m.harts[0].csrs.satp = satp;

        let report = m.inspect_sv39_mappings(0);
        assert_eq!(report.mode, "Sv39");
        assert_eq!(report.asid, 1);
        assert_eq!(report.leaf_pte_count, 3);
        assert_eq!(report.mappings.len(), 2);
        assert_eq!(report.mappings[0].va_start, DRAM_BASE);
        assert_eq!(report.mappings[0].size_kb(), 2048);
        assert_eq!(report.mappings[0].level, 1);
        assert_eq!(report.mappings[0].flags_str, "DAG-XWRV");

        assert_eq!(report.mappings[1].va_start, hi_va0);
        assert_eq!(report.mappings[1].size_bytes, 8192);
        assert_eq!(report.mappings[1].level, 0);
        assert_eq!(report.mappings[1].flags_str, "-----WRV");
        assert_eq!(m.bus.cache.tlb.stats.accesses, 0);

        let pa_load = translate_vaddr(
            &mut m.bus,
            hi_va0 + 0x18,
            MmuAccessKind::Load,
            PrivMode::Supervisor,
            0,
            satp,
        )
        .unwrap();
        assert_eq!(pa_load, data_pa0 + 0x18);
        let pte_after_load = m.bus.dram.read64((l0_pa - DRAM_BASE) as usize).unwrap();
        assert_ne!(pte_after_load & PTE_A, 0);
        assert_eq!(pte_after_load & PTE_D, 0);

        let _ = translate_vaddr(
            &mut m.bus,
            hi_va0 + 0x18,
            MmuAccessKind::Store,
            PrivMode::Supervisor,
            0,
            satp,
        )
        .unwrap();
        let pte_after_store = m.bus.dram.read64((l0_pa - DRAM_BASE) as usize).unwrap();
        assert_ne!(pte_after_store & (PTE_A | PTE_D), 0);
        assert_eq!(m.bus.cache.tlb.stats.misses, 1);
        assert_eq!(m.bus.cache.tlb.stats.hits, 1);
    }

    #[test]
    fn test_sv39_permissions_sum_mxr_mprv_canonical_and_misaligned_superpage() {
        let mut m = Machine::new(MachineConfig::default().with_dram_size(4 * 1024 * 1024));
        let root_pa = DRAM_BASE + 0x10_000;
        let l1_pa = DRAM_BASE + 0x11_000;
        let l0_pa = DRAM_BASE + 0x12_000;
        let u_page_pa = DRAM_BASE + 0x30_000;
        let xonly_pa = DRAM_BASE + 0x31_000;

        let u_va = 0x0000_0000_0040_0000u64;
        let x_va = 0x0000_0000_0040_1000u64;
        map_sv39_4k(
            &mut m,
            root_pa,
            l1_pa,
            l0_pa,
            u_va,
            u_page_pa,
            PTE_U | PTE_R | PTE_W | PTE_X,
        );
        map_sv39_4k(&mut m, root_pa, l1_pa, l0_pa, x_va, xonly_pa, PTE_X);

        m.bus
            .dram
            .write64(
                (root_pa - DRAM_BASE + 8) as usize,
                (((DRAM_BASE + 0x1000) >> 12) << 10) | PTE_V | PTE_R | PTE_W,
            )
            .unwrap();

        let satp = (SATP_MODE_SV39 << SATP_MODE_SHIFT) | (root_pa >> 12);

        assert_eq!(
            translate_vaddr(
                &mut m.bus,
                0x0000_0040_0000_0000,
                MmuAccessKind::Load,
                PrivMode::Supervisor,
                0,
                satp
            ),
            Err(Exception::LoadPageFault)
        );
        assert_eq!(
            translate_vaddr(
                &mut m.bus,
                u_va,
                MmuAccessKind::Load,
                PrivMode::Supervisor,
                0,
                satp
            ),
            Err(Exception::LoadPageFault)
        );
        assert_eq!(
            translate_vaddr(
                &mut m.bus,
                u_va,
                MmuAccessKind::Load,
                PrivMode::Supervisor,
                STATUS_SUM,
                satp
            ),
            Ok(u_page_pa)
        );
        assert_eq!(
            translate_vaddr(
                &mut m.bus,
                u_va,
                MmuAccessKind::Fetch,
                PrivMode::Supervisor,
                STATUS_SUM,
                satp
            ),
            Err(Exception::InstructionPageFault)
        );
        assert_eq!(
            translate_vaddr(
                &mut m.bus,
                x_va,
                MmuAccessKind::Load,
                PrivMode::Supervisor,
                0,
                satp
            ),
            Err(Exception::LoadPageFault)
        );
        assert_eq!(
            translate_vaddr(
                &mut m.bus,
                x_va,
                MmuAccessKind::Load,
                PrivMode::Supervisor,
                STATUS_MXR,
                satp
            ),
            Ok(xonly_pa)
        );
        assert_eq!(
            translate_vaddr(
                &mut m.bus,
                0x4000_0000,
                MmuAccessKind::Store,
                PrivMode::Supervisor,
                0,
                satp
            ),
            Err(Exception::StorePageFault)
        );

        let mstatus_mprv_u = STATUS_MPRV;
        assert_eq!(
            translate_vaddr(
                &mut m.bus,
                x_va,
                MmuAccessKind::Load,
                effective_data_priv(PrivMode::Machine, mstatus_mprv_u),
                mstatus_mprv_u,
                satp
            ),
            Err(Exception::LoadPageFault)
        );
    }

    #[test]
    fn test_rvc_and_32bit_split_across_noncontiguous_sv39_pages() {
        let mut m = Machine::new(
            MachineConfig::default()
                .with_boot_mode(PrivMode::Supervisor)
                .with_dram_size(4 * 1024 * 1024)
                .with_halt_on_ebreak(true),
        );
        let root_pa = DRAM_BASE + 0x10_000;
        let l1_pa = DRAM_BASE + 0x11_000;
        let l0_pa = DRAM_BASE + 0x12_000;
        let code_pa0 = DRAM_BASE + 0x20_000;
        let code_pa1 = DRAM_BASE + 0x55_000; // Non-contiguous physical frame!
        let va0 = 0x0000_0000_1000_0000u64;
        let va1 = va0 + 0x1000;

        // First test: only va0 mapped, 2-byte `c.ebreak` at `va0 + 0xFFE` succeeds without faulting `va1`!
        map_sv39_4k(&mut m, root_pa, l1_pa, l0_pa, va0, code_pa0, PTE_R | PTE_X);
        m.bus
            .dram
            .write16((code_pa0 - DRAM_BASE + 0xFFE) as usize, 0x9002)
            .unwrap();
        m.harts[0].csrs.satp = (SATP_MODE_SV39 << SATP_MODE_SHIFT) | (root_pa >> 12);
        m.harts[0].pc = va0 + 0xFFE;
        m.harts[0].write_gpr(10, 777);
        assert_eq!(
            m.run_steps(5).reason,
            StopReason::Exited(MachineExit::Ebreak {
                hart_id: 0,
                exit_code: 777
            })
        );

        // Second test: 32-bit `addi a0, zero, 99` split across `va0 + 0xFFE` (pa0) and `va1 + 0x000` (pa1)!
        m.exit = None;
        map_sv39_4k(&mut m, root_pa, l1_pa, l0_pa, va1, code_pa1, PTE_R | PTE_X);
        let word_addi = encode_u32(&Instr::Addi {
            rd: 10,
            rs1: 0,
            imm: 99,
        })
        .unwrap();
        let word_ebreak = encode_u32(&Instr::Ebreak).unwrap();
        m.bus
            .dram
            .write16((code_pa0 - DRAM_BASE + 0xFFE) as usize, word_addi as u16)
            .unwrap();
        m.bus
            .dram
            .write16((code_pa1 - DRAM_BASE) as usize, (word_addi >> 16) as u16)
            .unwrap();
        m.bus
            .dram
            .write32((code_pa1 - DRAM_BASE + 2) as usize, word_ebreak)
            .unwrap();

        m.harts[0].pc = va0 + 0xFFE;
        assert_eq!(
            m.run_steps(10).reason,
            StopReason::Exited(MachineExit::Ebreak {
                hart_id: 0,
                exit_code: 99
            })
        );
    }

    #[test]
    fn test_sfence_vma_selective_asid_and_vpn_tlb_flush() {
        let mut m = Machine::new(
            MachineConfig::default()
                .with_boot_mode(PrivMode::Supervisor)
                .with_halt_on_ebreak(true),
        );
        // Seed two TLB entries with ASID=1 and ASID=2
        assert!(!m.bus.cache.record_tlb_lookup(0x100, 1));
        assert!(!m.bus.cache.record_tlb_lookup(0x200, 2));
        assert!(m.bus.cache.record_tlb_lookup(0x100, 1));

        // Execute `sfence.vma zero, a1` where a1 = 1 -> flushes ASID 1 only, keeping ASID 2 warm!
        m.harts[0].write_gpr(11, 1);
        let prog = assemble_words(&[Instr::SfenceVma { rs1: 0, rs2: 11 }, Instr::Ebreak]);
        m.load_flat_binary(DRAM_BASE, &prog).unwrap();
        m.run_steps(10);

        assert!(!m.bus.cache.record_tlb_lookup(0x100, 1)); // ASID 1 missed (was flushed)
        assert!(m.bus.cache.record_tlb_lookup(0x200, 2)); // ASID 2 hit (remained resident!)
    }

    // ========================================================================
    // 7. SimSBI Extensions, RFENCE/DBCN & VirtIO-MMIO Driven by Guest CPU
    // ========================================================================

    #[test]
    fn test_simsbi_base_console_rfence_dbcn_srst_and_sifive_finisher() {
        let mut m = Machine::new(MachineConfig::default().with_boot_mode(PrivMode::Supervisor));
        m.bus.uart.push_rx(b"K");

        let prog = assemble_words(&[
            // Base probe_extension(SBI_EID_HSM)
            Instr::Addi {
                rd: 17,
                rs1: 0,
                imm: SBI_EID_BASE as i64,
            },
            Instr::Addi {
                rd: 16,
                rs1: 0,
                imm: 3,
            },
            Instr::Lui {
                rd: 10,
                imm: (SBI_EID_HSM & !0xFFF) as i64,
            },
            Instr::Addi {
                rd: 10,
                rs1: 10,
                imm: (SBI_EID_HSM & 0xFFF) as i64,
            },
            Instr::Ecall,
            Instr::Addi {
                rd: 18,
                rs1: 11,
                imm: 0,
            },
            // Legacy getchar + putchar ('K')
            Instr::Addi {
                rd: 17,
                rs1: 0,
                imm: SBI_EID_LEGACY_GETCHAR as i64,
            },
            Instr::Ecall,
            Instr::Addi {
                rd: 17,
                rs1: 0,
                imm: SBI_EID_LEGACY_PUTCHAR as i64,
            },
            Instr::Ecall,
            // DBCN write_byte ('!')
            Instr::Lui {
                rd: 17,
                imm: (SBI_EID_DBCN & !0xFFF) as i64,
            },
            Instr::Addi {
                rd: 17,
                rs1: 17,
                imm: (SBI_EID_DBCN & 0xFFF) as i64,
            },
            Instr::Addi {
                rd: 16,
                rs1: 0,
                imm: 2,
            },
            Instr::Addi {
                rd: 10,
                rs1: 0,
                imm: b'!' as i64,
            },
            Instr::Ecall,
            // RFENCE remote_sfence_vma (fid=1)
            Instr::Lui {
                rd: 17,
                imm: (SBI_EID_RFENCE & !0xFFF) as i64,
            },
            Instr::Addi {
                rd: 17,
                rs1: 17,
                imm: (SBI_EID_RFENCE & 0xFFF) as i64,
            },
            Instr::Addi {
                rd: 16,
                rs1: 0,
                imm: 1,
            },
            Instr::Ecall,
            // SRST sbi_system_reset(type=0, reason=42)
            Instr::Lui {
                rd: 17,
                imm: 0x5352_5000,
            },
            Instr::Addi {
                rd: 17,
                rs1: 17,
                imm: 0x354,
            },
            Instr::Addi {
                rd: 16,
                rs1: 0,
                imm: 0,
            },
            Instr::Addi {
                rd: 10,
                rs1: 0,
                imm: 0,
            },
            Instr::Addi {
                rd: 11,
                rs1: 0,
                imm: 42,
            },
            Instr::Ecall,
        ]);
        m.load_flat_binary(DRAM_BASE, &prog).unwrap();

        let out = m.run_steps(60);
        assert_eq!(
            out.reason,
            StopReason::Exited(MachineExit::Shutdown { code: 42 })
        );
        assert_eq!(m.harts[0].read_gpr(18), 1);
        assert_eq!(m.bus.uart.tx_string(), "K!");

        // Verify SiFive Test Finisher PASS & FAIL
        let mut m_pass = boot_program(&[
            Instr::Lui {
                rd: 5,
                imm: SIFIVE_TEST_BASE as i64,
            },
            Instr::Lui { rd: 6, imm: 0x5000 },
            Instr::Addi {
                rd: 6,
                rs1: 6,
                imm: 0x555,
            },
            Instr::Sw {
                rs1: 5,
                rs2: 6,
                offset: 0,
            },
        ]);
        assert_eq!(
            m_pass.run_steps(10).reason,
            StopReason::Exited(MachineExit::FinisherPass)
        );
        assert!(m_pass.exit.unwrap().is_success());

        let mut m_fail = boot_program(&[
            Instr::Lui {
                rd: 5,
                imm: SIFIVE_TEST_BASE as i64,
            },
            Instr::Lui {
                rd: 6,
                imm: 0x0009_3000,
            },
            Instr::Addi {
                rd: 6,
                rs1: 6,
                imm: 0x333,
            },
            Instr::Sw {
                rs1: 5,
                rs2: 6,
                offset: 0,
            },
        ]);
        assert_eq!(
            m_fail.run_steps(10).reason,
            StopReason::Exited(MachineExit::FinisherFail { code: 9 })
        );
    }

    #[test]
    fn test_virtio_blk_dma_driven_by_rv64_cpu_instructions() {
        let mut disk = vec![0u8; 4 * SECTOR_SIZE];
        disk[SECTOR_SIZE..SECTOR_SIZE + 8]
            .copy_from_slice(&0xCAFE_BABE_1234_5678u64.to_le_bytes());
        let mut m = Machine::with_disk_image(MachineConfig::default(), disk);

        // Guest CPU triggers VirtIO direct DMA read of sector 1 into 0x8000_4000 and loads u64 into a0!
        let dma_buf = DRAM_BASE + 0x4000;
        let prog = assemble_words(&[
            Instr::Lui {
                rd: 5,
                imm: VIRTIO0_BASE as i64,
            },
            Instr::Addi {
                rd: 6,
                rs1: 0,
                imm: 1,
            },
            Instr::Sw {
                rs1: 5,
                rs2: 6,
                offset: VIRTIO_DMA_SECTOR_LOW as i64,
            },
            Instr::Auipc {
                rd: 7,
                imm: 0x4000,
            }, // PC = 0x0C -> 0x8000_400C
            Instr::Addi {
                rd: 7,
                rs1: 7,
                imm: -0x0C,
            }, // 0x8000_4000
            Instr::Sw {
                rs1: 5,
                rs2: 7,
                offset: VIRTIO_DMA_PADDR_LOW as i64,
            },
            Instr::Sw {
                rs1: 5,
                rs2: 0,
                offset: VIRTIO_DMA_PADDR_HIGH as i64,
            },
            Instr::Sw {
                rs1: 5,
                rs2: 6,
                offset: VIRTIO_DMA_CMD as i64,
            }, // CMD = 1 (Read)
            Instr::Ld {
                rd: 10,
                rs1: 7,
                offset: 0,
            },
            Instr::Ebreak,
        ]);
        m.load_flat_binary(DRAM_BASE, &prog).unwrap();

        let out = m.run_steps(40);
        assert_eq!(
            out.reason,
            StopReason::Exited(MachineExit::Ebreak {
                hart_id: 0,
                exit_code: 0xCAFE_BABE_1234_5678
            })
        );
        assert_eq!(
            m.bus.read_u64(dma_buf, BusAccessKind::Load).unwrap(),
            0xCAFE_BABE_1234_5678
        );
    }

    // ========================================================================
    // 8. Multi-Hart SMP HSM Wake + LR/SC & AMO Atomic Contention
    // ========================================================================

    #[test]
    fn test_rv64a_all_word_and_doubleword_amo_operations() {
        let mut m = boot_program(&[
            Instr::Auipc {
                rd: 5,
                imm: 0x1000,
            },
            Instr::Addi {
                rd: 6,
                rs1: 0,
                imm: 10,
            },
            Instr::Sd {
                rs1: 5,
                rs2: 6,
                offset: 0,
            },
            Instr::Addi {
                rd: 7,
                rs1: 0,
                imm: 15,
            },
            Instr::AmoaddD {
                rd: 10,
                rs1: 5,
                rs2: 7,
                aq: true,
                rl: true,
            },
            Instr::Addi {
                rd: 7,
                rs1: 0,
                imm: -5,
            },
            Instr::AmoswapD {
                rd: 11,
                rs1: 5,
                rs2: 7,
                aq: false,
                rl: false,
            },
            Instr::Addi {
                rd: 7,
                rs1: 0,
                imm: 3,
            },
            Instr::AmomaxD {
                rd: 12,
                rs1: 5,
                rs2: 7,
                aq: false,
                rl: false,
            },
            Instr::Addi {
                rd: 7,
                rs1: 0,
                imm: -1,
            },
            Instr::AmominuW {
                rd: 13,
                rs1: 5,
                rs2: 7,
                aq: false,
                rl: false,
            },
            Instr::Ld {
                rd: 14,
                rs1: 5,
                offset: 0,
            },
            Instr::Ebreak,
        ]);

        m.run_steps(40);
        let h = &m.harts[0];
        assert_eq!(h.read_gpr(10), 10);
        assert_eq!(h.read_gpr(11), 25);
        assert_eq!(h.read_gpr(12) as i64, -5);
        assert_eq!(h.read_gpr(13), 3);
        assert_eq!(h.read_gpr(14), 3);
    }

    #[test]
    fn test_sibling_hart_normal_store_clears_lr_reservation() {
        let cfg = MachineConfig::default()
            .with_num_harts(2)
            .with_start_all_harts(true);
        let mut m = Machine::new(cfg);
        let lock_addr = DRAM_BASE + 0x1000;
        m.harts[0].write_gpr(5, lock_addr);
        m.harts[1].write_gpr(5, lock_addr);
        m.harts[1].pc = DRAM_BASE + 0x100;

        // Hart 0 does lr.w, nop, sc.w (expecting rd=1 failure because Hart 1 stores a byte at lock_addr+3!)
        let h0 = assemble_words(&[
            Instr::LrW {
                rd: 6,
                rs1: 5,
                aq: true,
                rl: false,
            },
            Instr::Addi {
                rd: 0,
                rs1: 0,
                imm: 0,
            },
            Instr::ScW {
                rd: 10,
                rs1: 5,
                rs2: 6,
                aq: false,
                rl: true,
            },
            Instr::Ebreak,
        ]);
        let h1 = assemble_words(&[
            Instr::Addi {
                rd: 7,
                rs1: 0,
                imm: 0x55,
            },
            Instr::Sb {
                rs1: 5,
                rs2: 7,
                offset: 3,
            }, // Same 8-byte reservation granule -> invalidates Hart 0!
            Instr::Wfi,
        ]);
        m.load_flat_binary(DRAM_BASE, &h0).unwrap();
        m.load_flat_binary(DRAM_BASE + 0x100, &h1).unwrap();

        let out = m.run_steps(20);
        assert_eq!(
            out.reason,
            StopReason::Exited(MachineExit::Ebreak {
                hart_id: 0,
                exit_code: 1
            })
        );
    }

    #[test]
    fn test_smp_two_harts_hsm_wake_and_contended_lrd_scd_plus_amoadd() {
        let cfg = MachineConfig::default()
            .with_num_harts(2)
            .with_boot_mode(PrivMode::Supervisor)
            .with_dram_size(2 * 1024 * 1024);
        let mut m = Machine::new(cfg);
        assert!(m.harts[0].started);
        assert!(!m.harts[1].started);

        let shared_base = DRAM_BASE + 0x2000;
        let worker_entry = DRAM_BASE + 0x0200;

        let hart0_boot = assemble_words(&[
            Instr::Lui {
                rd: 17,
                imm: (SBI_EID_HSM & !0xFFF) as i64,
            },
            Instr::Addi {
                rd: 17,
                rs1: 17,
                imm: (SBI_EID_HSM & 0xFFF) as i64,
            },
            // fid = 2 (hart_get_status), a0 = 1
            Instr::Addi {
                rd: 16,
                rs1: 0,
                imm: 2,
            },
            Instr::Addi {
                rd: 10,
                rs1: 0,
                imm: 1,
            },
            Instr::Ecall,
            Instr::Addi {
                rd: 25,
                rs1: 11,
                imm: 0,
            },
            // fid = 0 (hart_start), a0 = 1, a1 = 0x8000_0200, a2 = 0x8000_2000
            Instr::Addi {
                rd: 16,
                rs1: 0,
                imm: 0,
            },
            Instr::Addi {
                rd: 10,
                rs1: 0,
                imm: 1,
            },
            Instr::Auipc { rd: 11, imm: 0 }, // PC = 0x20
            Instr::Addi {
                rd: 11,
                rs1: 11,
                imm: 0x200 - 0x20,
            },
            Instr::Auipc {
                rd: 12,
                imm: 0x2000,
            }, // PC = 0x28
            Instr::Addi {
                rd: 12,
                rs1: 12,
                imm: -0x28,
            },
            Instr::Ecall,
            Instr::Addi {
                rd: 10,
                rs1: 0,
                imm: 0,
            },
            Instr::Addi {
                rd: 11,
                rs1: 12,
                imm: 0,
            },
            Instr::Jal {
                rd: 0,
                offset: 0x200 - 0x3C,
            },
        ]);

        // Exact instruction offsets from `0x200`:
        // 0x200: beq a0, zero, +12 -> 0x20C
        // 0x204: addi t0, zero, 1
        // 0x208: sd t0, 16(a1)
        // 0x20C: ld t0, 16(a1)
        // 0x210: beq t0, zero, -4  -> 0x20C
        // 0x214: addi s0, zero, 200
        // 0x218: addi s1, zero, 3
        // 0x21C: addi t4, a1, 8
        // 0x220: addi t5, a1, 32
        // 0x224: lr.d t0, (a1)
        // 0x228: addi t1, t0, 1
        // 0x22C: sc.d t2, t1, (a1)
        // 0x230: beq t2, zero, +16 -> 0x240!
        // 0x234: addi t3, zero, 1
        // 0x238: amoadd.d zero, t3, (t5)
        // 0x23C: jal zero, -24     -> 0x224!
        // 0x240: amoadd.d zero, s1, (t4)
        // 0x244: addi s0, s0, -1
        // 0x248: bne s0, zero, -36 -> 0x224!
        // 0x24C: beq a0, zero, +28 -> 0x268!
        // 0x250..0x264: Hart 1 marks done (+0x18) & calls sbi_hart_stop()
        // 0x268..0x274: Hart 0 waits for done, loads final count into a0, ebreak!
        let worker_code = assemble_words(&[
            Instr::Beq {
                rs1: 10,
                rs2: 0,
                offset: 12,
            },
            Instr::Addi {
                rd: 5,
                rs1: 0,
                imm: 1,
            },
            Instr::Sd {
                rs1: 11,
                rs2: 5,
                offset: 0x10,
            },
            Instr::Ld {
                rd: 5,
                rs1: 11,
                offset: 0x10,
            },
            Instr::Beq {
                rs1: 5,
                rs2: 0,
                offset: -4,
            },
            Instr::Addi {
                rd: 8,
                rs1: 0,
                imm: 200,
            },
            Instr::Addi {
                rd: 9,
                rs1: 0,
                imm: 3,
            },
            Instr::Addi {
                rd: 29,
                rs1: 11,
                imm: 8,
            },
            Instr::Addi {
                rd: 30,
                rs1: 11,
                imm: 0x20,
            },
            Instr::LrD {
                rd: 5,
                rs1: 11,
                aq: true,
                rl: false,
            },
            Instr::Addi {
                rd: 6,
                rs1: 5,
                imm: 1,
            },
            Instr::ScD {
                rd: 7,
                rs1: 11,
                rs2: 6,
                aq: false,
                rl: true,
            },
            Instr::Beq {
                rs1: 7,
                rs2: 0,
                offset: 16,
            },
            Instr::Addi {
                rd: 28,
                rs1: 0,
                imm: 1,
            },
            Instr::AmoaddD {
                rd: 0,
                rs1: 30,
                rs2: 28,
                aq: false,
                rl: false,
            },
            Instr::Jal {
                rd: 0,
                offset: -24,
            },
            Instr::AmoaddD {
                rd: 0,
                rs1: 29,
                rs2: 9,
                aq: true,
                rl: true,
            },
            Instr::Addi {
                rd: 8,
                rs1: 8,
                imm: -1,
            },
            Instr::Bne {
                rs1: 8,
                rs2: 0,
                offset: -36,
            },
            Instr::Beq {
                rs1: 10,
                rs2: 0,
                offset: 28,
            },
            Instr::Addi {
                rd: 5,
                rs1: 0,
                imm: 1,
            },
            Instr::Sd {
                rs1: 11,
                rs2: 5,
                offset: 0x18,
            },
            Instr::Lui {
                rd: 17,
                imm: (SBI_EID_HSM & !0xFFF) as i64,
            },
            Instr::Addi {
                rd: 17,
                rs1: 17,
                imm: (SBI_EID_HSM & 0xFFF) as i64,
            },
            Instr::Addi {
                rd: 16,
                rs1: 0,
                imm: 1,
            },
            Instr::Ecall,
            Instr::Ld {
                rd: 5,
                rs1: 11,
                offset: 0x18,
            },
            Instr::Beq {
                rs1: 5,
                rs2: 0,
                offset: -4,
            },
            Instr::Ld {
                rd: 10,
                rs1: 11,
                offset: 0,
            },
            Instr::Ebreak,
        ]);

        m.load_flat_binary(DRAM_BASE, &hart0_boot).unwrap();
        m.load_flat_binary(worker_entry, &worker_code).unwrap();

        let out = m.run_steps(20_000);
        assert_eq!(
            out.reason,
            StopReason::Exited(MachineExit::Ebreak {
                hart_id: 0,
                exit_code: 400
            })
        );
        assert_eq!(m.harts[0].read_gpr(25), 1, "Hart 1 initially STOPPED");
        assert!(!m.harts[1].started, "Hart 1 stopped itself cleanly via HSM");

        let lrsc_total = m.bus.read_u64(shared_base, BusAccessKind::Load).unwrap();
        let amo_total = m
            .bus
            .read_u64(shared_base + 8, BusAccessKind::Load)
            .unwrap();
        let sc_retries = m
            .bus
            .read_u64(shared_base + 0x20, BusAccessKind::Load)
            .unwrap();
        assert_eq!(lrsc_total, 400, "zero lost updates on contended lr.d/sc.d");
        assert_eq!(amo_total, 1200, "zero lost updates on contended amoadd.d");
        assert!(sc_retries > 0, "expected cross-hart SC contention retries");
    }

    #[test]
    fn test_simsbi_ipi_wakes_secondary_hart_from_wfi() {
        let cfg = MachineConfig::default()
            .with_num_harts(2)
            .with_boot_mode(PrivMode::Supervisor)
            .with_start_all_harts(true);
        let mut m = Machine::new(cfg);

        m.harts[1].csrs.write_unchecked(CSR_SIE, MIE_SSIE, 0);
        m.harts[1].pc = DRAM_BASE + 0x100;

        let h0 = assemble_words(&[
            Instr::Addi {
                rd: 5,
                rs1: 0,
                imm: 5,
            },
            Instr::Addi {
                rd: 5,
                rs1: 5,
                imm: -1,
            },
            Instr::Bne {
                rs1: 5,
                rs2: 0,
                offset: -4,
            },
            Instr::Lui {
                rd: 17,
                imm: (SBI_EID_IPI & !0xFFF) as i64,
            },
            Instr::Addi {
                rd: 17,
                rs1: 17,
                imm: (SBI_EID_IPI & 0xFFF) as i64,
            },
            Instr::Addi {
                rd: 16,
                rs1: 0,
                imm: 0,
            },
            Instr::Addi {
                rd: 10,
                rs1: 0,
                imm: 0b10,
            },
            Instr::Addi {
                rd: 11,
                rs1: 0,
                imm: 0,
            },
            Instr::Ecall,
            Instr::Wfi,
        ]);

        let h1 = assemble_words(&[
            Instr::Wfi,
            Instr::Addi {
                rd: 10,
                rs1: 0,
                imm: 88,
            },
            Instr::Ebreak,
        ]);

        m.load_flat_binary(DRAM_BASE, &h0).unwrap();
        m.load_flat_binary(DRAM_BASE + 0x100, &h1).unwrap();

        let out = m.run_steps(100);
        assert_eq!(
            out.reason,
            StopReason::Exited(MachineExit::Ebreak {
                hart_id: 1,
                exit_code: 88
            })
        );
        assert_eq!(m.bus.clint.msip_for(1), 1);
    }

    // ========================================================================
    // 9. Basic-Block Decode Cache Equivalence, Hit Rate & Self-Modifying Code
    // ========================================================================

    #[test]
    fn test_decode_cache_functional_equivalence_and_hit_statistics() {
        let prog = assemble_words(&[
            Instr::Addi {
                rd: 10,
                rs1: 0,
                imm: 0,
            },
            Instr::Addi {
                rd: 11,
                rs1: 0,
                imm: 50,
            },
            Instr::Add {
                rd: 10,
                rs1: 10,
                rs2: 11,
            },
            Instr::Slli {
                rd: 12,
                rs1: 11,
                shamt: 2,
            },
            Instr::Xor {
                rd: 10,
                rs1: 10,
                rs2: 12,
            },
            Instr::Addi {
                rd: 11,
                rs1: 11,
                imm: -1,
            },
            Instr::Bne {
                rs1: 11,
                rs2: 0,
                offset: -16,
            },
            Instr::Ebreak,
        ]);

        let mut m_uncached = Machine::new(MachineConfig::default().with_decode_cache(false));
        let mut m_cached = Machine::new(MachineConfig::default().with_decode_cache(true));
        m_uncached.load_flat_binary(DRAM_BASE, &prog).unwrap();
        m_cached.load_flat_binary(DRAM_BASE, &prog).unwrap();

        let out_u = m_uncached.run_steps(1000);
        let out_c = m_cached.run_steps(1000);

        assert_eq!(out_u.reason, out_c.reason);
        assert_eq!(out_u.total_cycles, out_c.total_cycles);
        assert_eq!(out_u.total_instret, out_c.total_instret);
        assert_eq!(m_uncached.harts[0].gpr, m_cached.harts[0].gpr);
        assert_eq!(
            m_uncached.bus.cache.l1i.stats,
            m_cached.bus.cache.l1i.stats
        );

        assert_eq!(m_uncached.decode_cache.stats.hits, 0);
        assert!(m_cached.decode_cache.stats.hits > 240);
        assert!(m_cached.decode_cache.stats.hit_rate() > 0.95);
    }

    #[test]
    fn test_decode_cache_self_modifying_code_and_fence_i_invalidation() {
        let patched_word = encode_u32(&Instr::Addi {
            rd: 10,
            rs1: 10,
            imm: 100,
        })
        .unwrap();

        let main_prog = assemble_words(&[
            Instr::Addi {
                rd: 10,
                rs1: 0,
                imm: 0,
            },
            Instr::Jal {
                rd: 1,
                offset: 0x40 - 4,
            },
            Instr::Auipc { rd: 5, imm: 0 },
            Instr::Addi {
                rd: 5,
                rs1: 5,
                imm: 0x40 - 8,
            },
            Instr::Lui {
                rd: 6,
                imm: ((patched_word.wrapping_add(0x800)) & 0xFFFF_F000) as i32 as i64,
            },
            Instr::Addiw {
                rd: 6,
                rs1: 6,
                imm: ((patched_word as i32) << 20 >> 20) as i64,
            },
            Instr::Sw {
                rs1: 5,
                rs2: 6,
                offset: 0,
            },
            Instr::FenceI,
            Instr::Jal {
                rd: 1,
                offset: 0x40 - 0x20,
            },
            Instr::Ebreak,
        ]);

        let target_fn = assemble_words(&[
            Instr::Addi {
                rd: 10,
                rs1: 10,
                imm: 1,
            },
            Instr::Jalr {
                rd: 0,
                rs1: 1,
                offset: 0,
            },
        ]);

        let mut m = Machine::new(MachineConfig::default().with_decode_cache(true));
        m.load_flat_binary(DRAM_BASE, &main_prog).unwrap();
        m.load_flat_binary(DRAM_BASE + 0x40, &target_fn).unwrap();

        let out = m.run_steps(50);
        assert_eq!(
            out.reason,
            StopReason::Exited(MachineExit::Ebreak {
                hart_id: 0,
                exit_code: 101
            })
        );
        assert!(m.decode_cache.stats.invalidations >= 2);
    }

    // ========================================================================
    // 10. Breakpoints, DTB Boot, Reset & Deterministic Time-Travel Snapshots
    // ========================================================================

    #[test]
    fn test_breakpoints_pause_step_past_and_retrigger_in_loop() {
        let mut m = boot_program(&[
            Instr::Addi {
                rd: 10,
                rs1: 0,
                imm: 0,
            },
            Instr::Addi {
                rd: 11,
                rs1: 0,
                imm: 3,
            },
            Instr::Addi {
                rd: 10,
                rs1: 10,
                imm: 10,
            },
            Instr::Addi {
                rd: 11,
                rs1: 11,
                imm: -1,
            },
            Instr::Bne {
                rs1: 11,
                rs2: 0,
                offset: -8,
            },
            Instr::Ebreak,
        ]);

        let bp_pc = DRAM_BASE + 0x08;
        m.add_breakpoint(bp_pc);

        let r1 = m.run_steps(100);
        assert_eq!(
            r1.reason,
            StopReason::Breakpoint {
                hart_id: 0,
                pc: bp_pc
            }
        );
        assert_eq!(m.harts[0].read_gpr(10), 0);

        let r2 = m.run_steps(100);
        assert_eq!(
            r2.reason,
            StopReason::Breakpoint {
                hart_id: 0,
                pc: bp_pc
            }
        );
        assert_eq!(m.harts[0].read_gpr(10), 10);

        assert!(m.remove_breakpoint(bp_pc));
        let r3 = m.run_steps(100);
        assert_eq!(
            r3.reason,
            StopReason::Exited(MachineExit::Ebreak {
                hart_id: 0,
                exit_code: 30
            })
        );
    }

    #[test]
    fn test_boot_with_dtb_lightweight_and_full_snapshots_and_reset() {
        let cfg = MachineConfig::default()
            .with_num_harts(4)
            .with_boot_mode(PrivMode::Supervisor)
            .with_dram_size(4 * 1024 * 1024);
        let mut m = Machine::new(cfg);

        let prog = assemble_words(&[
            Instr::Lwu {
                rd: 20,
                rs1: 11,
                offset: 0,
            },
            Instr::Lui {
                rd: 5,
                imm: UART0_BASE as i64,
            },
            Instr::Addi {
                rd: 6,
                rs1: 0,
                imm: b'A' as i64,
            },
            Instr::Sb {
                rs1: 5,
                rs2: 6,
                offset: 0,
            },
            Instr::Addi {
                rd: 6,
                rs1: 0,
                imm: b'B' as i64,
            },
            Instr::Sb {
                rs1: 5,
                rs2: 6,
                offset: 0,
            },
            Instr::Addi {
                rd: 6,
                rs1: 0,
                imm: b'C' as i64,
            },
            Instr::Sb {
                rs1: 5,
                rs2: 6,
                offset: 0,
            },
            Instr::Addi {
                rd: 10,
                rs1: 20,
                imm: 0,
            },
            Instr::Ebreak,
        ]);
        m.load_flat_binary(DRAM_BASE, &prog).unwrap();
        let dtb_pa = m.boot_with_dtb(DRAM_BASE);
        assert_eq!(m.dtb_addr(), Some(dtb_pa));
        assert_eq!(m.harts[0].read_gpr(10), 0);
        assert_eq!(m.harts[0].read_gpr(11), dtb_pa);

        let dtb_len_be = m.bus.peek_bytes(dtb_pa + 4, 4);
        let totalsize =
            u32::from_be_bytes([dtb_len_be[0], dtb_len_be[1], dtb_len_be[2], dtb_len_be[3]])
                as usize;
        let dtb_blob = m.bus.peek_bytes(dtb_pa, totalsize);
        let (_, paths, _) = validate_fdt(&dtb_blob).expect("valid 4-hart FDT in DRAM");
        assert!(paths.iter().any(|p| p == "/cpus/cpu@3"));

        m.run_steps(4);
        assert_eq!(m.bus.uart.tx_string(), "A");
        let snap = m.export_core_snapshot();
        let light = m.export_lightweight_snapshot();
        assert!(light.dram_bytes.is_none());

        let final_1 = m.run_steps(50);
        assert_eq!(m.bus.uart.tx_string(), "ABC");

        m.restore_core_snapshot(&snap);
        assert!(!m.is_halted());
        assert_eq!(m.bus.uart.tx_string(), "A");
        let final_2 = m.run_steps(50);
        assert_eq!(final_1, final_2);
        assert_eq!(m.bus.uart.tx_string(), "ABC");
        assert_eq!(m.harts[0].read_gpr(10), 0xedfe_0dd0);

        m.reset();
        assert_eq!(m.cycles, 0);
        assert_eq!(m.total_instret, 0);
        assert!(!m.is_halted());
        assert_eq!(m.bus.uart.tx_string(), "");
    }

    #[test]
    fn test_smp_decode_cache_slot_collision_lockstep_regression() {
        // Hart 0 executes a multi-instruction loop block at `0x8000_0000` (`slot == 0`), while
        // Hart 1 concurrently executes a DIFFERENT multi-instruction loop block at `0x8000_1000`
        // (`((0x8000_1000 >> 1) & 2047) == 0`, colliding on `slot == 0` every cycle!).
        // Verify bit-identical GPRs, cycles, and instret between `enable_decode_cache = true` vs `false`.
        let h0_block = assemble_words(&[
            // 0x8000_0000 (loop0: 6 instructions): a0 += 7; a1 ^= a0; s0 -= 1; bnez s0, loop0; ebreak
            Instr::Addi {
                rd: 10,
                rs1: 10,
                imm: 7,
            },
            Instr::Xor {
                rd: 11,
                rs1: 11,
                rs2: 10,
            },
            Instr::Slli {
                rd: 12,
                rs1: 10,
                shamt: 1,
            },
            Instr::Add {
                rd: 13,
                rs1: 13,
                rs2: 12,
            },
            Instr::Addi {
                rd: 8,
                rs1: 8,
                imm: -1,
            },
            Instr::Bne {
                rs1: 8,
                rs2: 0,
                offset: -20,
            },
            Instr::Ebreak,
        ]);

        let h1_block = assemble_words(&[
            // 0x8000_1000 (loop1: completely different ops on same registers!):
            // a0 += 100; a1 |= 0x55; a2 -= 3; a3 += a0; s0 -= 1; bnez s0, loop1; wfi
            Instr::Addi {
                rd: 10,
                rs1: 10,
                imm: 100,
            },
            Instr::Ori {
                rd: 11,
                rs1: 11,
                imm: 0x55,
            },
            Instr::Addi {
                rd: 12,
                rs1: 12,
                imm: -3,
            },
            Instr::Sub {
                rd: 13,
                rs1: 13,
                rs2: 10,
            },
            Instr::Addi {
                rd: 8,
                rs1: 8,
                imm: -1,
            },
            Instr::Bne {
                rs1: 8,
                rs2: 0,
                offset: -20,
            },
            Instr::Wfi,
        ]);

        let run_variant = |enable_dc: bool| -> Machine {
            let cfg = MachineConfig::default()
                .with_num_harts(2)
                .with_start_all_harts(true)
                .with_decode_cache(enable_dc);
            let mut m = Machine::new(cfg);
            m.load_flat_binary(DRAM_BASE, &h0_block).unwrap();
            m.load_flat_binary(DRAM_BASE + 0x1000, &h1_block).unwrap();
            m.harts[0].pc = DRAM_BASE;
            m.harts[0].write_gpr(8, 25); // 25 iterations
            m.harts[1].pc = DRAM_BASE + 0x1000;
            m.harts[1].write_gpr(8, 20); // 20 iterations -> enters WFI before Hart 0 halts!
            let out = m.run_steps(500);
            assert_eq!(
                out.reason,
                StopReason::Exited(MachineExit::Ebreak {
                    hart_id: 0,
                    exit_code: 25 * 7
                })
            );
            m
        };

        let m_uncached = run_variant(false);
        let m_cached = run_variant(true);

        assert_eq!(m_uncached.cycles, m_cached.cycles);
        assert_eq!(m_uncached.total_instret, m_cached.total_instret);
        assert_eq!(m_uncached.harts[0].gpr, m_cached.harts[0].gpr);
        assert_eq!(m_uncached.harts[1].gpr, m_cached.harts[1].gpr);
        assert_eq!(m_cached.harts[1].read_gpr(10), 20 * 100);
        assert_eq!(m_cached.harts[1].read_gpr(11), 0x55);
        assert_eq!(m_cached.harts[1].read_gpr(12) as i64, -60);
    }

    #[test]
    fn test_sv39_soft_tlb_uitlb_udtlb_coupled_fast_path_equivalence() {
        // Run an S-mode Sv39 virtual-memory loop exercising both `uITLB` (code page) and
        // read/write `uDTLB` (data page with initial A=0, D=0!) across 200 iterations,
        // verifying 100% bit-exact GPRs, DRAM, PTE A/D bits, L1I, L1D, L2, and TLB stats!
        let run_sv39_variant = |enable_dc: bool| -> Machine {
            let mut m = Machine::new(
                MachineConfig::default()
                    .with_boot_mode(PrivMode::Supervisor)
                    .with_dram_size(4 * 1024 * 1024)
                    .with_decode_cache(enable_dc)
                    .with_halt_on_ebreak(true),
            );
            let root_pa = DRAM_BASE + 0x10_000;
            let l1_pa = DRAM_BASE + 0x11_000;
            let l0_pa = DRAM_BASE + 0x12_000;
            let code_pa = DRAM_BASE + 0x20_000;
            let data_pa = DRAM_BASE + 0x30_000;
            let code_va = 0x0000_0000_2000_0000u64;
            let data_va = 0x0000_0000_2000_1000u64;

            // Leave PTE_A and PTE_D = 0 initially so hardware A/D updates are tested too!
            map_sv39_4k(&mut m, root_pa, l1_pa, l0_pa, code_va, code_pa, PTE_R | PTE_X);
            map_sv39_4k(&mut m, root_pa, l1_pa, l0_pa, data_va, data_pa, PTE_R | PTE_W);

            let loop_prog = assemble_words(&[
                // t0 = data_va, a0 = 0, a1 = 200
                Instr::Lui {
                    rd: 5,
                    imm: data_va as i64,
                },
                Instr::Addi {
                    rd: 10,
                    rs1: 0,
                    imm: 0,
                },
                Instr::Addi {
                    rd: 11,
                    rs1: 0,
                    imm: 200,
                },
                // loop:
                Instr::Ld {
                    rd: 6,
                    rs1: 5,
                    offset: 0,
                },
                Instr::Add {
                    rd: 6,
                    rs1: 6,
                    rs2: 11,
                },
                Instr::Sd {
                    rs1: 5,
                    rs2: 6,
                    offset: 0,
                },
                Instr::Add {
                    rd: 10,
                    rs1: 10,
                    rs2: 6,
                },
                Instr::Addi {
                    rd: 11,
                    rs1: 11,
                    imm: -1,
                },
                Instr::Bne {
                    rs1: 11,
                    rs2: 0,
                    offset: -20,
                },
                Instr::Ebreak,
            ]);
            m.load_flat_binary(code_pa, &loop_prog).unwrap();
            m.harts[0].csrs.satp =
                (SATP_MODE_SV39 << SATP_MODE_SHIFT) | (7u64 << 44) | (root_pa >> 12);
            m.harts[0].pc = code_va;
            m.bus.cache.reset_stats();

            let out = m.run_steps(5000);
            assert!(matches!(out.reason, StopReason::Exited(MachineExit::Ebreak { .. })));
            m
        };

        let m_ref = run_sv39_variant(false);
        let m_dut = run_sv39_variant(true);

        assert_eq!(m_ref.cycles, m_dut.cycles);
        assert_eq!(m_ref.total_instret, m_dut.total_instret);
        assert_eq!(m_ref.harts[0].gpr, m_dut.harts[0].gpr);
        assert_eq!(m_ref.bus.dram.as_slice(), m_dut.bus.dram.as_slice());
        assert_eq!(m_ref.bus.cache.tlb.stats, m_dut.bus.cache.tlb.stats);
        assert_eq!(m_ref.bus.cache.l1i.stats, m_dut.bus.cache.l1i.stats);
        assert_eq!(m_ref.bus.cache.l1d.stats, m_dut.bus.cache.l1d.stats);
        assert_eq!(m_ref.bus.cache.l2.stats, m_dut.bus.cache.l2.stats);
    }
}
