//! # `simcore-core` — Multi-Hart SMP RV64GC/RVA23 Full-System CPU, Sv39 MMU, PMP, Sstc & Superloop
//!
//! `simcore-core` is the execution heart of **SimCore**, built in **100% safe, zero-external-dependency
//! Rust (`#![forbid(unsafe_code)]`)** atop [`simcore_isa`] and [`simcore_hw`]:
//! - **1..=8 SMP Harts ([`HartState`], [`CsrFile`])**: Full M/S/U privilege model, shared
//!   `mstatus`/`sstatus` & `mie`/`sie` + live hardware `mip`/`sip`, `Sstc` (`stimecmp` / `menvcfg.STCE`),
//!   16-entry Hardware `PMP` (`pmpcfg0`/`pmpcfg2`/`pmpaddr0..15`), Direct & Vectored `mtvec`/`stvec`,
//!   `WFI` sleep/wakeup, per-privilege cycle accounting, and `LR/SC` reservation tracking.
//! - **Sv39 & Sv48 Hardware MMU & Non-Intrusive OS Introspector ([`mmu`])**: Canonical 39-bit &
//!   48-bit VA checks, 3-level & 4-level PTW (`512 GiB` / `1 GiB` / `2 MiB` / `4 KiB`), misaligned
//!   superpage detection, `U`/`SUM`/`MXR`/`MPRV`, hardware `A`/`D` bit updates, PMP enforcement on
//!   PTW & data/fetch, `TlbProfiler` integration, and side-effect-free [`Machine::inspect_sv39_mappings`].
//! - **Spec-Accurate RV64IMAC + RVA22/RVA23 (`B` = `Zba`+`Zbb`+`Zbs`, `Zicond`) Execution ([`exec`])**:
//!   RV64I + RV64M + RV64A + RVC + all 42 ratified `Zba`/`Zbb`/`Zbs`/`Zicond` instructions + Zicsr +
//!   Zifencei + `GoldfishRtc` (`0x0010_1000`) + `VirtioRng` (`0x1000_2000`) + `SiFive Test` Finisher (`0x0010_0000`).
//! - **Built-in `SimSBI` v0.2/v1.0 Firmware ([`sbi`])**: Legacy `0x00..0x08`, Base `0x10`,
//!   `TIME`, `sPI` IPI, `RFENCE`, `HSM` SMP boot (`hart_start`/`stop`/`get_status`), and `SRST`.
//! - **Basic-Block Decode Cache & Macro-Op Fusion ([`decode_cache`])**: Direct-mapped 16-instruction
//!   block cache with pre-fused [`FusedOp`] macro-instructions, multi-block register-resident superloop,
//!   and `O(1)` epoch & per-page self-modifying-code invalidation.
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
    CsrFile, ALL_INT_MASK, DEFAULT_SMODE_MEDELEG, DEFAULT_SMODE_MIDELEG, MENVCFG_STCE,
    MISA_RV64IMACSU, MSTATUS_WRITABLE_MASK, MSTATUS_XLEN_FIXED, SIMCORE_MARCHID, SIMCORE_MIMPID,
    SSTATUS_READ_MASK, SSTATUS_WRITABLE_MASK, STATUS_FS_MASK, STATUS_SD_BIT, S_INT_MASK,
};
pub use decode_cache::{
    DecodeCache, DecodeCacheStats, DecodedBlock, FusedOp, DEFAULT_DECODE_CACHE_SLOTS,
    MAX_BLOCK_INSTRS,
};
pub use exec::{
    eval_rva23_op, step_hart_once, HartStepOutcome, SIFIVE_TEST_BASE, SIFIVE_TEST_FAIL,
    SIFIVE_TEST_PASS, SIFIVE_TEST_RESET, SIFIVE_TEST_SIZE,
};
pub use hart::{BlockCursor, HartState, SoftTlbEntry};
pub use machine::{
    CoreStateSnapshot, DisasmLine, Machine, MachineConfig, RunOutcome, StepResult, StepTrace,
    StopReason, TrapRecord, MAX_TRAP_LOG_ENTRIES,
};
pub use mmu::{
    effective_data_priv, extract_vpn_for_satp, format_pte_flags, inspect_sv39_page_table,
    is_canonical_sv39, is_canonical_sv48, peek_translate_vaddr, pmp_allows_full_4k_page,
    translate_vaddr, MmuAccessKind, PageTableMapping, PageTableReport, PTE_A, PTE_D, PTE_G, PTE_R,
    PTE_U, PTE_V, PTE_W, PTE_X,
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
        validate_fdt, BusAccessKind, CLINT_BASE, CLINT_MTIMECMP_OFFSET, DRAM_BASE,
        NS_PER_MTIME_TICK, PLIC_BASE, PLIC_SCLAIM_OFFSET, PLIC_SENABLE_OFFSET,
        PLIC_STHRESHOLD_OFFSET, PMP_L, PMP_R, PMP_W, PMP_X, RTC_ALARM_HIGH, RTC_ALARM_LOW,
        RTC_BASE, RTC_CLEAR_INTERRUPT, RTC_IRQ, RTC_IRQ_ENABLED, RTC_TIME_HIGH, RTC_TIME_LOW,
        SECTOR_SIZE, UART0_BASE, UART0_IRQ, VIRTIO0_BASE, VIRTIO1_BASE, VIRTIO_DMA_CMD,
        VIRTIO_DMA_PADDR_HIGH, VIRTIO_DMA_PADDR_LOW, VIRTIO_DMA_SECTOR_LOW,
    };
    use simcore_isa::{
        encode_u32, Exception, Instr, Interrupt, PrivMode, CSR_CYCLE, CSR_MCAUSE, CSR_MCOUNTEREN,
        CSR_MEDELEG, CSR_MENVCFG, CSR_MEPC, CSR_MHARTID, CSR_MIE, CSR_MIP, CSR_MISA, CSR_MSTATUS,
        CSR_MTVEC, CSR_PMPADDR0, CSR_PMPCFG0, CSR_SATP, CSR_SCAUSE, CSR_SCOUNTEREN, CSR_SEPC,
        CSR_SIE, CSR_SIP, CSR_SSCRATCH, CSR_SSTATUS, CSR_STIMECMP, CSR_STVEC, CSR_TIME, MIE_MSIE,
        MIE_MTIE, MIE_SEIE, MIE_SSIE, MIE_STIE, SATP_MODE_SHIFT, SATP_MODE_SV39, SATP_MODE_SV48,
        STATUS_MIE, STATUS_MPP_MASK, STATUS_MPP_SHIFT, STATUS_MPRV, STATUS_MXR, STATUS_SIE,
        STATUS_SUM, STATUS_TSR, STATUS_TVM, STATUS_TW, TRAP_INTERRUPT_BIT,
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

    // ========================================================================
    // 11. RVA22/RVA23 (`Zba`+`Zbb`+`Zicond`), `Sstc`, `PMP`, `RTC` & Fusion
    // ========================================================================

    #[test]
    fn test_rva23_zba_zbb_zicond_all_34_instructions_and_lockstep() {
        // Store output of each of the 34 ratified RVA22/RVA23 instructions into `out[0..38]`
        // across 8 loop iterations so both uncached `step_hart_once` AND cached `try_exec_cached_block`
        // superloop execute every single variant!
        let out_base = DRAM_BASE + 0x8000;
        let mut instrs = Vec::new();

        // Loop counter s0 (x8) = 8; s1 (x9) = out_base
        // Source test vectors:
        // x11 (a1) = 0xDEAD_BEEF_8000_0005  (upper 32 non-zero, bit 31 set, negative i64!)
        // x12 (a2) = 0x0000_0001_0000_0010  (positive base)
        // x13 (a3) = 0                      (zero for clz/ctz/czero)
        // x14 (a4) = 0x0080_0001_0000_FF81  (for orc.b, sext.b, sext.h, zext.h)
        // x15 (a5) = 0x0102_0304_0506_0708  (for rev8, rol, ror)
        // x16 (a6) = 0xFFFF_FFFF_0000_0000  (low 32 bits == 0 for clzw/ctzw/cpopw!)
        // x17 (a7) = 4                      (shift/rotate amount)
        let loop_start_idx = instrs.len();

        let mut emit_check = |slot: usize, op: Instr| {
            instrs.push(op);
            instrs.push(Instr::Sd {
                rs1: 9,
                rs2: 10,
                offset: (slot * 8) as i64,
            });
        };

        // ---- Zba (8) ----
        emit_check(0, Instr::AddUw { rd: 10, rs1: 11, rs2: 12 });
        emit_check(1, Instr::Sh1add { rd: 10, rs1: 11, rs2: 12 });
        emit_check(2, Instr::Sh1addUw { rd: 10, rs1: 11, rs2: 12 });
        emit_check(3, Instr::Sh2add { rd: 10, rs1: 11, rs2: 12 });
        emit_check(4, Instr::Sh2addUw { rd: 10, rs1: 11, rs2: 12 });
        emit_check(5, Instr::Sh3add { rd: 10, rs1: 11, rs2: 12 });
        emit_check(6, Instr::Sh3addUw { rd: 10, rs1: 11, rs2: 12 });
        emit_check(7, Instr::SlliUw { rd: 10, rs1: 11, shamt: 5 });

        // ---- Zbb (24) ----
        emit_check(8, Instr::Andn { rd: 10, rs1: 11, rs2: 12 });
        emit_check(9, Instr::Orn { rd: 10, rs1: 11, rs2: 12 });
        emit_check(10, Instr::Xnor { rd: 10, rs1: 11, rs2: 12 });
        emit_check(11, Instr::Clz { rd: 10, rs1: 13 }); // clz(0) == 64
        emit_check(12, Instr::Clz { rd: 10, rs1: 14 }); // clz(0x0080...) == 8
        emit_check(13, Instr::Clzw { rd: 10, rs1: 16 }); // clzw(low32=0) == 32
        emit_check(14, Instr::Ctz { rd: 10, rs1: 13 }); // ctz(0) == 64
        emit_check(15, Instr::Ctz { rd: 10, rs1: 12 }); // ctz(0x1_0000_0010) == 4
        emit_check(16, Instr::Ctzw { rd: 10, rs1: 16 }); // ctzw(low32=0) == 32
        emit_check(17, Instr::Cpop { rd: 10, rs1: 12 }); // cpop(2 bits) == 2
        emit_check(18, Instr::Cpopw { rd: 10, rs1: 16 }); // cpopw(low32=0) == 0
        emit_check(19, Instr::Max { rd: 10, rs1: 11, rs2: 12 }); // signed: a1 < 0 < a2 -> a2
        emit_check(20, Instr::Maxu { rd: 10, rs1: 11, rs2: 12 }); // unsigned: a1 > a2 -> a1
        emit_check(21, Instr::Min { rd: 10, rs1: 11, rs2: 12 }); // signed: a1
        emit_check(22, Instr::Minu { rd: 10, rs1: 11, rs2: 12 }); // unsigned: a2
        emit_check(23, Instr::SextB { rd: 10, rs1: 14 }); // low byte 0x81 -> -127
        emit_check(24, Instr::SextH { rd: 10, rs1: 14 }); // low half 0xFF81 -> -127
        emit_check(25, Instr::ZextH { rd: 10, rs1: 14 }); // low half 0xFF81 -> 0x0000_FF81
        emit_check(26, Instr::Rol { rd: 10, rs1: 15, rs2: 17 });
        emit_check(27, Instr::Rolw { rd: 10, rs1: 15, rs2: 17 }); // 0x0506_0708 <<< 4 = 0x5060_7080; also test sign-ext in slot 28!
        emit_check(28, Instr::Rolw { rd: 10, rs1: 14, rs2: 17 }); // 0x0000_FF81 <<< 16 via shamt? a7=4: let's also test roriw sign-ext!
        emit_check(29, Instr::Ror { rd: 10, rs1: 15, rs2: 17 });
        emit_check(30, Instr::Rori { rd: 10, rs1: 15, shamt: 8 });
        emit_check(31, Instr::Roriw { rd: 10, rs1: 11, shamt: 1 }); // 0x8000_0005 >>> 1 = 0xC000_0002 -> sign-ext 0xFFFF_FFFF_C000_0002!
        emit_check(32, Instr::Rorw { rd: 10, rs1: 11, rs2: 17 }); // 0x8000_0005 >>> 4 = 0x5800_0000
        emit_check(33, Instr::OrcB { rd: 10, rs1: 14 });
        emit_check(34, Instr::Rev8 { rd: 10, rs1: 15 });

        // ---- Zicond (2, both taken and untaken cases) ----
        emit_check(35, Instr::CzeroEqz { rd: 10, rs1: 15, rs2: 13 }); // rs2 == 0 -> 0
        emit_check(36, Instr::CzeroEqz { rd: 10, rs1: 15, rs2: 17 }); // rs2 != 0 -> rs1
        emit_check(37, Instr::CzeroNez { rd: 10, rs1: 15, rs2: 17 }); // rs2 != 0 -> 0
        emit_check(38, Instr::CzeroNez { rd: 10, rs1: 15, rs2: 13 }); // rs2 == 0 -> rs1

        instrs.push(Instr::Addi { rd: 8, rs1: 8, imm: -1 });
        let branch_idx = instrs.len();
        let back_bytes = -(((branch_idx - loop_start_idx) as i64) * 4);
        instrs.push(Instr::Bne {
            rs1: 8,
            rs2: 0,
            offset: back_bytes,
        });
        instrs.push(Instr::Ebreak);

        let prog = assemble_words(&instrs);
        let run_mode = |enable_dc: bool| -> Machine {
            let mut m = Machine::new(
                MachineConfig::default()
                    .with_dram_size(2 * 1024 * 1024)
                    .with_decode_cache(enable_dc),
            );
            m.load_flat_binary(DRAM_BASE, &prog).unwrap();
            m.harts[0].write_gpr(8, 8);
            m.harts[0].write_gpr(9, out_base);
            m.harts[0].write_gpr(11, 0xDEAD_BEEF_8000_0005);
            m.harts[0].write_gpr(12, 0x0000_0001_0000_0010);
            m.harts[0].write_gpr(13, 0);
            m.harts[0].write_gpr(14, 0x0080_0001_0000_FF81);
            m.harts[0].write_gpr(15, 0x0102_0304_0506_0708);
            m.harts[0].write_gpr(16, 0xFFFF_FFFF_0000_0000);
            m.harts[0].write_gpr(17, 4);
            let out = m.run_steps(5000);
            assert!(matches!(out.reason, StopReason::Exited(MachineExit::Ebreak { .. })));
            m
        };

        let m_ref = run_mode(false);
        let m_dut = run_mode(true);

        assert_eq!(m_ref.cycles, m_dut.cycles);
        assert_eq!(m_ref.total_instret, m_dut.total_instret);
        assert_eq!(m_ref.harts[0].gpr, m_dut.harts[0].gpr);
        assert_eq!(m_ref.bus.dram.as_slice(), m_dut.bus.dram.as_slice());

        let slot_val = |slot: usize| -> u64 {
            m_dut
                .bus
                .dram
                .read64((out_base - DRAM_BASE) as usize + slot * 8)
                .unwrap()
        };

        let a1 = 0xDEAD_BEEF_8000_0005u64;
        let a2 = 0x0000_0001_0000_0010u64;
        let a5 = 0x0102_0304_0506_0708u64;

        // Zba checks
        assert_eq!(slot_val(0), (0x8000_0005u64).wrapping_add(a2));
        assert_eq!(slot_val(1), (a1 << 1).wrapping_add(a2));
        assert_eq!(slot_val(2), (0x8000_0005u64 << 1).wrapping_add(a2));
        assert_eq!(slot_val(3), (a1 << 2).wrapping_add(a2));
        assert_eq!(slot_val(4), (0x8000_0005u64 << 2).wrapping_add(a2));
        assert_eq!(slot_val(5), (a1 << 3).wrapping_add(a2));
        assert_eq!(slot_val(6), (0x8000_0005u64 << 3).wrapping_add(a2));
        assert_eq!(slot_val(7), 0x8000_0005u64 << 5);

        // Zbb checks
        assert_eq!(slot_val(8), a1 & !a2);
        assert_eq!(slot_val(9), a1 | !a2);
        assert_eq!(slot_val(10), !(a1 ^ a2));
        assert_eq!(slot_val(11), 64);
        assert_eq!(slot_val(12), 8);
        assert_eq!(slot_val(13), 32);
        assert_eq!(slot_val(14), 64);
        assert_eq!(slot_val(15), 4);
        assert_eq!(slot_val(16), 32);
        assert_eq!(slot_val(17), 2);
        assert_eq!(slot_val(18), 0);
        assert_eq!(slot_val(19), a2);
        assert_eq!(slot_val(20), a1);
        assert_eq!(slot_val(21), a1);
        assert_eq!(slot_val(22), a2);
        assert_eq!(slot_val(23), (-127i64) as u64);
        assert_eq!(slot_val(24), (-127i64) as u64);
        assert_eq!(slot_val(25), 0x0000_FF81);
        assert_eq!(slot_val(26), a5.rotate_left(4));
        assert_eq!(slot_val(27), 0x5060_7080);
        assert_eq!(slot_val(28), 0x000F_F810);
        assert_eq!(slot_val(29), a5.rotate_right(4));
        assert_eq!(slot_val(30), a5.rotate_right(8));
        assert_eq!(slot_val(31), 0xFFFF_FFFF_C000_0002);
        assert_eq!(slot_val(32), 0x5800_0000);
        assert_eq!(slot_val(33), 0x00FF_00FF_0000_FFFF);
        assert_eq!(slot_val(34), 0x0807_0605_0403_0201);

        // Zicond checks
        assert_eq!(slot_val(35), 0);
        assert_eq!(slot_val(36), a5);
        assert_eq!(slot_val(37), 0);
        assert_eq!(slot_val(38), a5);
    }

    #[test]
    fn test_sstc_stimecmp_zero_trap_supervisor_timer_and_menvcfg_gate() {
        // 1. Verify `menvcfg.STCE == 0` gates S-mode access to `stimecmp` (`IllegalInstruction`).
        let mut m_gate = boot_program(&[
            // M-mode: `auipc t0, 0` at `0x8000_0000` -> `t0 = 0x0000_0000_8000_0000`!
            Instr::Auipc { rd: 5, imm: 0 },
            Instr::Csrrw {
                rd: 0,
                rs1: 0,
                csr: CSR_MENVCFG,
            },
            Instr::Addi {
                rd: 6,
                rs1: 5,
                imm: 0x100,
            },
            Instr::Csrrw {
                rd: 0,
                rs1: 6,
                csr: CSR_MTVEC,
            },
            Instr::Addi {
                rd: 6,
                rs1: 5,
                imm: 0x40,
            },
            Instr::Csrrw {
                rd: 0,
                rs1: 6,
                csr: CSR_MEPC,
            },
            Instr::Addi {
                rd: 7,
                rs1: 0,
                imm: 1,
            },
            Instr::Slli {
                rd: 7,
                rs1: 7,
                shamt: STATUS_MPP_SHIFT as u8,
            },
            Instr::Csrrs {
                rd: 0,
                rs1: 7,
                csr: CSR_MSTATUS,
            },
            Instr::Mret,
        ]);
        let s_fault_prog = assemble_words(&[
            Instr::Csrrw {
                rd: 0,
                rs1: 0,
                csr: CSR_STIMECMP,
            },
            Instr::Ebreak,
        ]);
        let m_handler = assemble_words(&[
            Instr::Csrrs {
                rd: 10,
                rs1: 0,
                csr: CSR_MCAUSE,
            },
            Instr::Ebreak,
        ]);
        m_gate
            .load_flat_binary(DRAM_BASE + 0x40, &s_fault_prog)
            .unwrap();
        m_gate
            .load_flat_binary(DRAM_BASE + 0x100, &m_handler)
            .unwrap();
        m_gate.config.halt_on_ebreak = true;
        let gate_out = m_gate.run_steps(50);
        assert_eq!(
            gate_out.reason,
            StopReason::Exited(MachineExit::Ebreak {
                hart_id: 0,
                exit_code: 2 // IllegalInstruction
            })
        );

        // 2. Verify `menvcfg.STCE == 1` (default on reset): S-mode programs `stimecmp` directly
        //    with ZERO M-mode SBI `ecall`s, takes `SupervisorTimer`, and clears `STIP` immediately
        //    upon writing `stimecmp = -1` (`u64::MAX`) — in lockstep across `decode_cache = false/true`!
        let s_entry = assemble_words(&[
            // stvec = DRAM_BASE + 0x200 (`auipc t0, 0` at `DRAM_BASE` -> `0x0000_0000_8000_0000`)
            Instr::Auipc { rd: 5, imm: 0 },
            Instr::Addi {
                rd: 5,
                rs1: 5,
                imm: 0x200,
            },
            Instr::Csrrw {
                rd: 0,
                rs1: 5,
                csr: CSR_STVEC,
            },
            // Program `stimecmp = 30` directly from S-mode!
            Instr::Addi {
                rd: 6,
                rs1: 0,
                imm: 30,
            },
            Instr::Csrrw {
                rd: 0,
                rs1: 6,
                csr: CSR_STIMECMP,
            },
            // Enable `sie.STIE` (bit 5) and `sstatus.SIE` (bit 1)
            Instr::Addi {
                rd: 6,
                rs1: 0,
                imm: MIE_STIE as i64,
            },
            Instr::Csrrs {
                rd: 0,
                rs1: 6,
                csr: CSR_SIE,
            },
            Instr::Csrrsi {
                rd: 0,
                zimm: STATUS_SIE as u8,
                csr: CSR_SSTATUS,
            },
            // Spin until trap handler sets `a0 (x10) != 0`
            Instr::Beq {
                rs1: 10,
                rs2: 0,
                offset: 0,
            },
            // Read `sip` into `a1 (x11)` to confirm `STIP` cleared without an `ecall`!
            Instr::Csrrs {
                rd: 11,
                rs1: 0,
                csr: CSR_SIP,
            },
            Instr::Ebreak,
        ]);

        let s_timer_handler = assemble_words(&[
            Instr::Csrrs {
                rd: 12,
                rs1: 0,
                csr: CSR_SCAUSE,
            },
            // Write `stimecmp = u64::MAX` (-1) directly to clear `STIP`
            Instr::Addi {
                rd: 7,
                rs1: 0,
                imm: -1,
            },
            Instr::Csrrw {
                rd: 0,
                rs1: 7,
                csr: CSR_STIMECMP,
            },
            Instr::Addi {
                rd: 10,
                rs1: 0,
                imm: 77,
            },
            Instr::Sret,
        ]);

        let run_sstc = |enable_dc: bool| -> Machine {
            let mut m = Machine::new(
                MachineConfig::default()
                    .with_boot_mode(PrivMode::Supervisor)
                    .with_decode_cache(enable_dc)
                    .with_halt_on_ebreak(true),
            );
            assert_eq!(m.harts[0].csrs.menvcfg & MENVCFG_STCE, MENVCFG_STCE);
            m.load_flat_binary(DRAM_BASE, &s_entry).unwrap();
            m.load_flat_binary(DRAM_BASE + 0x200, &s_timer_handler)
                .unwrap();
            let out = m.run_steps(200);
            assert_eq!(
                out.reason,
                StopReason::Exited(MachineExit::Ebreak {
                    hart_id: 0,
                    exit_code: 77
                })
            );
            m
        };

        let m_u = run_sstc(false);
        let m_c = run_sstc(true);

        assert_eq!(m_u.cycles, m_c.cycles);
        assert_eq!(m_u.total_instret, m_c.total_instret);
        assert_eq!(m_u.harts[0].gpr, m_c.harts[0].gpr);
        assert_eq!(
            m_c.harts[0].read_gpr(12),
            TRAP_INTERRUPT_BIT | Interrupt::SupervisorTimer.code()
        );
        assert_eq!(m_c.harts[0].read_gpr(11) & MIE_STIE, 0);
    }

    #[test]
    fn test_hardware_pmp_tor_napot_lock_and_smode_access_faults() {
        // Configure PMP in M-mode:
        // - Entry 0: OFF (`pmpaddr0 = 0x8000_0000 >> 2`) -> base for Entry 1 TOR
        // - Entry 1: TOR `[0x8000_0000 .. 0x8000_2000)` (`pmpaddr1 = 0x8000_2000 >> 2`), `R | X` (S-mode code)
        // - Entry 2: NAPOT 4 KiB at `0x8001_0000` (`R | W`, `X = 0`, S-mode data)
        // - `0x8002_0000` is uncovered -> M-mode allowed (`L=0`), S-mode faults!
        let run_pmp_suite = |enable_dc: bool| -> Machine {
            let mut m = Machine::new(
                MachineConfig::default()
                    .with_dram_size(2 * 1024 * 1024)
                    .with_decode_cache(enable_dc)
                    .with_halt_on_ebreak(true),
            );

            // Pre-configure CSRs in M-mode, verify M-mode bypasses unlocked PMP, then drop to S-mode!
            const PMP_MODE_TOR: u8 = 0b01 << 3;
            const PMP_MODE_NAPOT: u8 = 0b11 << 3;
            let pmpaddr0 = DRAM_BASE >> 2;
            let pmpaddr1 = (DRAM_BASE + 0x2000) >> 2;
            let pmpaddr2 = ((DRAM_BASE + 0x1_0000) >> 2) | ((4096 / 8) - 1);
            // Entry 0: OFF
            let cfg0: u64 = (((PMP_MODE_TOR | PMP_R | PMP_X) as u64) << 8) // Entry 1: TOR R|X
                | (((PMP_MODE_NAPOT | PMP_R | PMP_W) as u64) << 16); // Entry 2: NAPOT R|W

            let m_boot = assemble_words(&[
                // Write pmpaddr0, pmpaddr1, pmpaddr2, pmpcfg0 via M-mode CSR ops
                Instr::Csrrw {
                    rd: 0,
                    rs1: 20,
                    csr: CSR_PMPADDR0,
                },
                Instr::Csrrw {
                    rd: 0,
                    rs1: 21,
                    csr: CSR_PMPADDR0 + 1,
                },
                Instr::Csrrw {
                    rd: 0,
                    rs1: 22,
                    csr: CSR_PMPADDR0 + 2,
                },
                Instr::Csrrw {
                    rd: 0,
                    rs1: 23,
                    csr: CSR_PMPCFG0,
                },
                // M-mode store/load to uncovered `0x8002_0000` succeeds (`L=0`)!
                Instr::Sd {
                    rs1: 24,
                    rs2: 25,
                    offset: 0,
                },
                Instr::Ld {
                    rd: 26,
                    rs1: 24,
                    offset: 0,
                },
                // Delegate Load/Store/Instruction Access Faults (bits 1, 5, 7) to S-mode `stvec = 0x8000_1000`
                Instr::Addi {
                    rd: 5,
                    rs1: 0,
                    imm: (1 << 1) | (1 << 5) | (1 << 7),
                },
                Instr::Csrrw {
                    rd: 0,
                    rs1: 5,
                    csr: CSR_MEDELEG,
                },
                Instr::Csrrw {
                    rd: 0,
                    rs1: 27,
                    csr: CSR_STVEC,
                },
                Instr::Csrrw {
                    rd: 0,
                    rs1: 28,
                    csr: CSR_MEPC,
                },
                Instr::Addi {
                    rd: 6,
                    rs1: 0,
                    imm: 1,
                },
                Instr::Slli {
                    rd: 6,
                    rs1: 6,
                    shamt: STATUS_MPP_SHIFT as u8,
                },
                Instr::Csrrs {
                    rd: 0,
                    rs1: 6,
                    csr: CSR_MSTATUS,
                },
                Instr::Mret,
            ]);

            // S-mode test body at `0x8000_0400`:
            // 1. Permitted store+load at `0x8001_0000` (Entry 2 NAPOT R|W)
            // 2. Forbidden load at `0x8002_0000` -> LoadAccessFault (5)
            // 3. Forbidden store at `0x8000_0800` (Entry 1 TOR R|X, W=0) -> StoreAccessFault (7)
            // 4. Forbidden `jalr` to `0x8001_0000` (Entry 2 R|W, X=0) -> InstructionAccessFault (1)
            let s_body = assemble_words(&[
                Instr::Sd {
                    rs1: 29,
                    rs2: 25,
                    offset: 0,
                },
                Instr::Ld {
                    rd: 11,
                    rs1: 29,
                    offset: 0,
                },
                Instr::Ld {
                    rd: 12,
                    rs1: 24,
                    offset: 0,
                }, // faults: LoadAccessFault
                Instr::Sd {
                    rs1: 30,
                    rs2: 25,
                    offset: 0,
                }, // faults: StoreAccessFault
                Instr::Jalr {
                    rd: 1,
                    rs1: 29,
                    offset: 0,
                }, // faults: InstructionAccessFault (handler sees scause==1 and sets sepc = ra!)
                Instr::Addi {
                    rd: 10,
                    rs1: 15,
                    imm: 0,
                },
                Instr::Ebreak,
            ]);

            // S-mode trap handler at `0x8000_1000`:
            // Accumulates `(scause << (trap_count * 8))` into `x15`, increments `trap_count (x16)`.
            // If `scause == 1` (`InstructionAccessFault`), resumes at `ra (x1)`; else skips `sepc + 4`!
            let s_handler = assemble_words(&[
                Instr::Csrrs {
                    rd: 6,
                    rs1: 0,
                    csr: CSR_SCAUSE,
                },
                Instr::Slli {
                    rd: 7,
                    rs1: 16,
                    shamt: 3,
                },
                Instr::Sll {
                    rd: 7,
                    rs1: 6,
                    rs2: 7,
                },
                Instr::Or {
                    rd: 15,
                    rs1: 15,
                    rs2: 7,
                },
                Instr::Addi {
                    rd: 16,
                    rs1: 16,
                    imm: 1,
                },
                Instr::Addi {
                    rd: 7,
                    rs1: 0,
                    imm: 1,
                },
                Instr::Beq {
                    rs1: 6,
                    rs2: 7,
                    offset: 20,
                },
                // Load/Store fault: sepc += 4
                Instr::Csrrs {
                    rd: 7,
                    rs1: 0,
                    csr: CSR_SEPC,
                },
                Instr::Addi {
                    rd: 7,
                    rs1: 7,
                    imm: 4,
                },
                Instr::Csrrw {
                    rd: 0,
                    rs1: 7,
                    csr: CSR_SEPC,
                },
                Instr::Sret,
                // InstructionAccessFault: sepc = ra (x1)
                Instr::Csrrw {
                    rd: 0,
                    rs1: 1,
                    csr: CSR_SEPC,
                },
                Instr::Sret,
            ]);

            m.load_flat_binary(DRAM_BASE, &m_boot).unwrap();
            m.load_flat_binary(DRAM_BASE + 0x400, &s_body).unwrap();
            m.load_flat_binary(DRAM_BASE + 0x1000, &s_handler).unwrap();

            m.harts[0].write_gpr(20, pmpaddr0);
            m.harts[0].write_gpr(21, pmpaddr1);
            m.harts[0].write_gpr(22, pmpaddr2);
            m.harts[0].write_gpr(23, cfg0);
            m.harts[0].write_gpr(24, DRAM_BASE + 0x2_0000);
            m.harts[0].write_gpr(25, 0xCAFE_BABE_1234_5678);
            m.harts[0].write_gpr(27, DRAM_BASE + 0x1000);
            m.harts[0].write_gpr(28, DRAM_BASE + 0x400);
            m.harts[0].write_gpr(29, DRAM_BASE + 0x1_0000);
            m.harts[0].write_gpr(30, DRAM_BASE + 0x800);

            let out = m.run_steps(200);
            assert!(matches!(out.reason, StopReason::Exited(MachineExit::Ebreak { .. })));
            m
        };

        let m_u = run_pmp_suite(false);
        let m_c = run_pmp_suite(true);
        assert_eq!(m_u.harts[0].gpr, m_c.harts[0].gpr);
        assert_eq!(m_c.harts[0].read_gpr(26), 0xCAFE_BABE_1234_5678);
        assert_eq!(m_c.harts[0].read_gpr(11), 0xCAFE_BABE_1234_5678);
        assert_eq!(m_c.harts[0].read_gpr(16), 3);
        // Causes in order: byte 0 = 5 (LoadAccessFault), byte 1 = 7 (StoreAccessFault), byte 2 = 1 (InstructionAccessFault)
        assert_eq!(m_c.harts[0].read_gpr(10), 0x0001_0705);

        // Also verify `PMP_L` (`L=1`) locks CSR writes and enforces permissions EVEN in M-mode!
        let mut m_lock = boot_program(&[
            // Entry 0: Locked Read-Only NAPOT 4 KiB at `0x8001_0000` (`PMP_L | PMP_A_NAPOT | PMP_R`)
            // Entry 1: Unlocked RWX TOR covering `[0x8000_0000 .. 0x8002_0000)`? Wait: Entry 0 has higher priority!
            Instr::Csrrw {
                rd: 0,
                rs1: 20,
                csr: CSR_PMPADDR0,
            },
            Instr::Csrrw {
                rd: 0,
                rs1: 21,
                csr: CSR_PMPCFG0,
            },
            // Attempt to overwrite locked `pmpcfg0` with `0` -> must be ignored!
            Instr::Csrrw {
                rd: 0,
                rs1: 0,
                csr: CSR_PMPCFG0,
            },
            Instr::Csrrs {
                rd: 11,
                rs1: 0,
                csr: CSR_PMPCFG0,
            },
            // Attempt M-mode store to locked read-only `0x8001_0000` -> traps to `mtvec` (`mcause == 7`)!
            Instr::Sd {
                rs1: 22,
                rs2: 20,
                offset: 0,
            },
            Instr::Ebreak,
        ]);
        let lock_handler = assemble_words(&[
            Instr::Csrrs {
                rd: 10,
                rs1: 0,
                csr: CSR_MCAUSE,
            },
            Instr::Ebreak,
        ]);
        m_lock
            .load_flat_binary(DRAM_BASE + 0x200, &lock_handler)
            .unwrap();
        m_lock.config.halt_on_ebreak = true;
        let locked_napot_addr = ((DRAM_BASE + 0x1_0000) >> 2) | ((4096 / 8) - 1);
        let locked_cfg = (PMP_L | (0b11 << 3) | PMP_R) as u64;
        m_lock.harts[0].csrs.mtvec = DRAM_BASE + 0x200;
        m_lock.harts[0].write_gpr(20, locked_napot_addr);
        m_lock.harts[0].write_gpr(21, locked_cfg);
        m_lock.harts[0].write_gpr(22, DRAM_BASE + 0x1_0000);

        let lock_out = m_lock.run_steps(50);
        assert_eq!(
            lock_out.reason,
            StopReason::Exited(MachineExit::Ebreak {
                hart_id: 0,
                exit_code: Exception::StoreAccessFault.cause_code()
            })
        );
        assert_eq!(m_lock.harts[0].read_gpr(11), locked_cfg);
    }

    #[test]
    fn test_goldfish_rtc_mmio_time_latch_and_alarm_interrupt() {
        let mut m = Machine::new(
            MachineConfig::default()
                .with_boot_mode(PrivMode::Supervisor)
                .with_halt_on_ebreak(true),
        );

        let base_ns = 1_700_000_000_000_000_000u64;
        m.bus.rtc.set_epoch_ns(base_ns);
        // Configure PLIC for Goldfish RTC IRQ 11 -> Hart 0 S-mode context 1
        m.bus
            .write_u32(PLIC_BASE + (RTC_IRQ * 4) as u64, 1)
            .unwrap();
        m.bus
            .write_u32(PLIC_BASE + PLIC_SENABLE_OFFSET, 1 << RTC_IRQ)
            .unwrap();
        m.bus
            .write_u32(PLIC_BASE + PLIC_STHRESHOLD_OFFSET, 0)
            .unwrap();

        let alarm_target = base_ns + 25 * NS_PER_MTIME_TICK;
        let prog = assemble_words(&[
            // Read latched 64-bit time via `RTC_TIME_LOW` then `RTC_TIME_HIGH`
            Instr::Lwu {
                rd: 20,
                rs1: 18,
                offset: RTC_TIME_LOW as i64,
            },
            Instr::Lwu {
                rd: 21,
                rs1: 18,
                offset: RTC_TIME_HIGH as i64,
            },
            Instr::Slli {
                rd: 21,
                rs1: 21,
                shamt: 32,
            },
            Instr::Or {
                rd: 20,
                rs1: 20,
                rs2: 21,
            },
            // Program `RTC_ALARM_HIGH`, `RTC_ALARM_LOW`, and `RTC_IRQ_ENABLED = 1`
            Instr::Sw {
                rs1: 18,
                rs2: 22,
                offset: RTC_ALARM_HIGH as i64,
            },
            Instr::Sw {
                rs1: 18,
                rs2: 23,
                offset: RTC_ALARM_LOW as i64,
            },
            Instr::Addi {
                rd: 6,
                rs1: 0,
                imm: 1,
            },
            Instr::Sw {
                rs1: 18,
                rs2: 6,
                offset: RTC_IRQ_ENABLED as i64,
            },
            // Enable `sie.SEIE` and `sstatus.SIE`, then spin until IRQ handler sets `a0 = 11`
            Instr::Csrrs {
                rd: 0,
                rs1: 24,
                csr: CSR_SIE,
            },
            Instr::Csrrsi {
                rd: 0,
                zimm: STATUS_SIE as u8,
                csr: CSR_SSTATUS,
            },
            Instr::Beq {
                rs1: 10,
                rs2: 0,
                offset: 0,
            },
            Instr::Ebreak,
        ]);

        let irq_handler = assemble_words(&[
            // Claim PLIC IRQ, clear RTC interrupt, complete PLIC IRQ, return claimed ID in `a0`
            Instr::Lwu {
                rd: 10,
                rs1: 19,
                offset: 0,
            },
            Instr::Addi {
                rd: 6,
                rs1: 0,
                imm: 1,
            },
            Instr::Sw {
                rs1: 18,
                rs2: 6,
                offset: RTC_CLEAR_INTERRUPT as i64,
            },
            Instr::Sw {
                rs1: 19,
                rs2: 10,
                offset: 0,
            },
            Instr::Sret,
        ]);

        m.load_flat_binary(DRAM_BASE, &prog).unwrap();
        m.load_flat_binary(DRAM_BASE + 0x200, &irq_handler).unwrap();
        m.harts[0].csrs.stvec = DRAM_BASE + 0x200;
        m.harts[0].write_gpr(18, RTC_BASE);
        m.harts[0].write_gpr(19, PLIC_BASE + PLIC_SCLAIM_OFFSET);
        m.harts[0].write_gpr(22, alarm_target >> 32);
        m.harts[0].write_gpr(23, alarm_target & 0xFFFF_FFFF);
        m.harts[0].write_gpr(24, MIE_SEIE);

        m.run_steps(10);
        let snap = m.export_core_snapshot();
        assert!(snap.rtc.alarm_running());

        let out1 = m.run_steps(200);
        assert_eq!(
            out1.reason,
            StopReason::Exited(MachineExit::Ebreak {
                hart_id: 0,
                exit_code: RTC_IRQ as u64
            })
        );
        assert_eq!(m.harts[0].read_gpr(20), base_ns);

        // Deterministic Time-Travel restore replays the exact RTC alarm cycle!
        m.restore_core_snapshot(&snap);
        let out2 = m.run_steps(200);
        assert_eq!(out1, out2);
    }

    #[test]
    fn test_macro_op_fusion_pairs_and_superloop_equivalence() {
        // Exercises all 4 macro-op fusion patterns (`LiConst` via `lui+addi` & `lui+addiw`,
        // `AuipcAddi`, `ShiftLeftAdd`, `AddiBranchZero` for `bnez` & `beqz`) + sub-word loads/stores
        // under Sv39 virtual memory across 400 loop iterations!
        let run_fusion_bench = |enable_dc: bool| -> Machine {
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
            let code_va = 0x0000_0000_4000_0000u64;
            let data_va = 0x0000_0000_4000_1000u64;

            map_sv39_4k(&mut m, root_pa, l1_pa, l0_pa, code_va, code_pa, PTE_R | PTE_X);
            map_sv39_4k(&mut m, root_pa, l1_pa, l0_pa, data_va, data_pa, PTE_R | PTE_W);

            let prog = assemble_words(&[
                // Fusion 1 (`AuipcAddi`): x5 = code_va + 0x1000 = data_va
                Instr::Auipc { rd: 5, imm: 0x1000 },
                Instr::Addi {
                    rd: 5,
                    rs1: 5,
                    imm: 0,
                },
                // Counter x11 = 400; acc x10 = 0
                Instr::Addi {
                    rd: 11,
                    rs1: 0,
                    imm: 400,
                },
                Instr::Addi {
                    rd: 10,
                    rs1: 0,
                    imm: 0,
                },
                // loop (offset 0x10):
                // Fusion 2 (`LiConst` 64-bit): x6 = 0x1234_5000 + 0x678
                Instr::Lui {
                    rd: 6,
                    imm: 0x1234_5000,
                },
                Instr::Addi {
                    rd: 6,
                    rs1: 6,
                    imm: 0x678,
                },
                // Fusion 3 (`LiConst` 32-bit sign-ext): x7 = -0x8000_0000 + 3
                Instr::Lui {
                    rd: 7,
                    imm: -0x8000_0000,
                },
                Instr::Addiw {
                    rd: 7,
                    rs1: 7,
                    imm: 3,
                },
                // Fusion 4 (`ShiftLeftAdd`): x12 = (x11 << 3) + x6
                Instr::Slli {
                    rd: 12,
                    rs1: 11,
                    shamt: 3,
                },
                Instr::Add {
                    rd: 12,
                    rs1: 12,
                    rs2: 6,
                },
                // Sub-word store & signed load (`sh` + `lh` + `sb` + `lb`)
                Instr::Sh {
                    rs1: 5,
                    rs2: 12,
                    offset: 0,
                },
                Instr::Lh {
                    rd: 13,
                    rs1: 5,
                    offset: 0,
                },
                Instr::Sb {
                    rs1: 5,
                    rs2: 11,
                    offset: 4,
                },
                Instr::Lb {
                    rd: 14,
                    rs1: 5,
                    offset: 4,
                },
                Instr::Add {
                    rd: 10,
                    rs1: 10,
                    rs2: 13,
                },
                Instr::Xor {
                    rd: 10,
                    rs1: 10,
                    rs2: 7,
                },
                Instr::Add {
                    rd: 10,
                    rs1: 10,
                    rs2: 14,
                },
                // Fusion 5 (`AddiBranchZero`): x11 -= 1; bnez x11, loop (-56 bytes)
                Instr::Addi {
                    rd: 11,
                    rs1: 11,
                    imm: -1,
                },
                Instr::Bne {
                    rs1: 11,
                    rs2: 0,
                    offset: -56,
                },
                // Fusion 6 (`AddiBranchZero` beqz): x11 += 0; beqz x11, exit (+8)
                Instr::Addi {
                    rd: 15,
                    rs1: 0,
                    imm: 1,
                },
                Instr::Addi {
                    rd: 15,
                    rs1: 15,
                    imm: -1,
                },
                Instr::Beq {
                    rs1: 15,
                    rs2: 0,
                    offset: 8,
                },
                Instr::Addi {
                    rd: 10,
                    rs1: 0,
                    imm: 999,
                },
                Instr::Ebreak,
            ]);

            m.load_flat_binary(code_pa, &prog).unwrap();
            m.harts[0].csrs.satp =
                (SATP_MODE_SV39 << SATP_MODE_SHIFT) | (3u64 << 44) | (root_pa >> 12);
            m.harts[0].pc = code_va;
            m.bus.cache.reset_stats();

            let out = m.run_steps(20_000);
            assert!(matches!(out.reason, StopReason::Exited(MachineExit::Ebreak { .. })));
            m
        };

        let m_ref = run_fusion_bench(false);
        let m_dut = run_fusion_bench(true);

        assert_eq!(m_ref.cycles, m_dut.cycles);
        assert_eq!(m_ref.total_instret, m_dut.total_instret);
        assert_eq!(m_ref.harts[0].gpr, m_dut.harts[0].gpr);
        assert_eq!(m_ref.bus.dram.as_slice(), m_dut.bus.dram.as_slice());
        assert_eq!(m_ref.bus.cache.tlb.stats, m_dut.bus.cache.tlb.stats);
        assert_eq!(m_ref.bus.cache.l1i.stats, m_dut.bus.cache.l1i.stats);
        assert_eq!(m_ref.bus.cache.l1d.stats, m_dut.bus.cache.l1d.stats);
        assert_eq!(m_ref.bus.cache.l2.stats, m_dut.bus.cache.l2.stats);
        assert!(m_dut.decode_cache.fused_pairs_built() >= 5);
        assert!(m_dut.decode_cache.fused_pairs_executed() >= 1500);
    }

    #[test]
    fn test_sparse_csr_blob_roundtrip_locked_pmp_and_zero_reset() {
        let mut src = CsrFile::new(0, PrivMode::Machine, true);
        let clean_blob = src.export_sparse_blob();

        // Program both a locked NAPOT entry (entry 0 in pmpcfg0) and a locked TOR entry
        // (entry 9 in pmpcfg2, locking pmpaddr8 and pmpaddr9).
        let addr0 = ((DRAM_BASE + 0x1_0000) >> 2) | ((4096 / 8) - 1);
        let addr8 = DRAM_BASE >> 2;
        let addr9 = (DRAM_BASE + 0x2_0000) >> 2;
        let cfg0_locked = (PMP_L | (0b11 << 3) | PMP_R) as u64;
        let cfg2_locked = ((PMP_L | (0b01 << 3) | PMP_R | PMP_X) as u64) << 8;

        src.write_unchecked(CSR_PMPADDR0, addr0, 0);
        src.write_unchecked(CSR_PMPADDR0 + 8, addr8, 0);
        src.write_unchecked(CSR_PMPADDR0 + 9, addr9, 0);
        src.write_unchecked(CSR_PMPCFG0, cfg0_locked, 0);
        src.write_unchecked(CSR_PMPCFG0 + 2, cfg2_locked, 0);
        assert!(src.pmp_active);

        let locked_blob = src.export_sparse_blob();

        // 1. Even if a caller feeds `(CSR_PMPCFG*, ...)` BEFORE `(CSR_PMPADDR*, ...)` onto a
        //    target that already has conflicting locked PMP entries, `restore_sparse_blob`
        //    must restore exact `pmpcfg0`, `pmpcfg2`, `pmpaddr[0..16]`, and `pmp_active`!
        let mut reordered_blob = Vec::new();
        for &(k, v) in locked_blob.iter().rev() {
            reordered_blob.push((k, v));
        }

        let mut dst = CsrFile::new(0, PrivMode::Machine, true);
        dst.write_unchecked(CSR_PMPADDR0, 0xDEAD_BEEF, 0);
        dst.write_unchecked(CSR_PMPCFG0, (PMP_L | (0b11 << 3) | PMP_R | PMP_W) as u64, 0);
        dst.restore_sparse_blob(&reordered_blob);

        assert_eq!(dst.pmpcfg0, src.pmpcfg0);
        assert_eq!(dst.pmpcfg2, src.pmpcfg2);
        assert_eq!(dst.pmpaddr, src.pmpaddr);
        assert!(dst.pmp_active);

        // 2. Restoring an earlier zero-PMP sparse blob onto a `CsrFile` with locked PMP entries
        //    must cleanly clear all PMP registers and `pmp_active`!
        dst.restore_sparse_blob(&clean_blob);
        assert_eq!(dst.pmpcfg0, 0);
        assert_eq!(dst.pmpcfg2, 0);
        assert_eq!(dst.pmpaddr, [0; 16]);
        assert!(!dst.pmp_active);
    }

    // ========================================================================
    // 12. Ratified `Zbs` (8 Ops), 4-Level `Sv48` MMU & `VirtioRng`
    // ========================================================================

    #[test]
    fn test_zbs_all_8_single_bit_instructions_and_superloop_lockstep() {
        let out_base = DRAM_BASE + 0x9000;
        let mut instrs = Vec::new();
        let loop_idx = instrs.len();

        let mut emit_slot = |slot: usize, op: Instr| {
            instrs.push(op);
            instrs.push(Instr::Sd {
                rs1: 9,
                rs2: 10,
                offset: (slot * 8) as i64,
            });
        };

        // x11 = 0x8000_0000_0000_00A5 (bit 63=1, bit 7=1, bit 5=1, bit 2=1, bit 0=1)
        // x12 = 63
        // x13 = 64 + 7 = 71 (`& 63 == 7` -> verifies 6-bit masking on register index!)
        // x14 = 12 (originally 0)
        emit_slot(0, Instr::Bclr { rd: 10, rs1: 11, rs2: 12 }); // clear bit 63
        emit_slot(1, Instr::Bclr { rd: 10, rs1: 11, rs2: 13 }); // clear bit 7 (71 & 63)
        emit_slot(2, Instr::Bclri { rd: 10, rs1: 11, shamt: 5 }); // clear bit 5
        emit_slot(3, Instr::Bext { rd: 10, rs1: 11, rs2: 12 }); // extract bit 63 == 1
        emit_slot(4, Instr::Bext { rd: 10, rs1: 11, rs2: 14 }); // extract bit 12 == 0
        emit_slot(5, Instr::Bexti { rd: 10, rs1: 11, shamt: 7 }); // extract bit 7 == 1
        emit_slot(6, Instr::Bexti { rd: 10, rs1: 11, shamt: 6 }); // extract bit 6 == 0
        emit_slot(7, Instr::Binv { rd: 10, rs1: 11, rs2: 13 }); // invert bit 7 (1 -> 0)
        emit_slot(8, Instr::Binvi { rd: 10, rs1: 11, shamt: 63 }); // invert bit 63 (1 -> 0)
        emit_slot(9, Instr::Binvi { rd: 10, rs1: 11, shamt: 12 }); // invert bit 12 (0 -> 1)
        emit_slot(10, Instr::Bset { rd: 10, rs1: 11, rs2: 14 }); // set bit 12
        emit_slot(11, Instr::Bseti { rd: 10, rs1: 11, shamt: 31 }); // set bit 31

        instrs.push(Instr::Addi { rd: 8, rs1: 8, imm: -1 });
        let br_idx = instrs.len();
        instrs.push(Instr::Bne {
            rs1: 8,
            rs2: 0,
            offset: -(((br_idx - loop_idx) as i64) * 4),
        });
        instrs.push(Instr::Ebreak);

        let prog = assemble_words(&instrs);
        let run_zbs = |enable_dc: bool| -> Machine {
            let mut m = Machine::new(
                MachineConfig::default()
                    .with_dram_size(2 * 1024 * 1024)
                    .with_decode_cache(enable_dc),
            );
            m.load_flat_binary(DRAM_BASE, &prog).unwrap();
            m.harts[0].write_gpr(8, 10);
            m.harts[0].write_gpr(9, out_base);
            m.harts[0].write_gpr(11, 0x8000_0000_0000_00A5);
            m.harts[0].write_gpr(12, 63);
            m.harts[0].write_gpr(13, 71);
            m.harts[0].write_gpr(14, 12);
            let out = m.run_steps(2000);
            assert!(matches!(out.reason, StopReason::Exited(MachineExit::Ebreak { .. })));
            m
        };

        let m_ref = run_zbs(false);
        let m_dut = run_zbs(true);

        assert_eq!(m_ref.cycles, m_dut.cycles);
        assert_eq!(m_ref.total_instret, m_dut.total_instret);
        assert_eq!(m_ref.harts[0].gpr, m_dut.harts[0].gpr);
        assert_eq!(m_ref.bus.dram.as_slice(), m_dut.bus.dram.as_slice());

        let base = 0x8000_0000_0000_00A5u64;
        let rd_slot = |s: usize| {
            m_dut
                .bus
                .dram
                .read64((out_base - DRAM_BASE) as usize + s * 8)
                .unwrap()
        };
        assert_eq!(rd_slot(0), base & !(1u64 << 63));
        assert_eq!(rd_slot(1), base & !(1u64 << 7));
        assert_eq!(rd_slot(2), base & !(1u64 << 5));
        assert_eq!(rd_slot(3), 1);
        assert_eq!(rd_slot(4), 0);
        assert_eq!(rd_slot(5), 1);
        assert_eq!(rd_slot(6), 0);
        assert_eq!(rd_slot(7), base ^ (1u64 << 7));
        assert_eq!(rd_slot(8), base ^ (1u64 << 63));
        assert_eq!(rd_slot(9), base ^ (1u64 << 12));
        assert_eq!(rd_slot(10), base | (1u64 << 12));
        assert_eq!(rd_slot(11), base | (1u64 << 31));
    }

    #[test]
    fn test_sv48_four_level_page_table_high_half_va_superpages_faults_and_inspector() {
        // Verify canonical 48-bit boundary checks first
        assert!(is_canonical_sv48(0x0000_7FFF_FFFF_FFFF));
        assert!(is_canonical_sv48(0xFFFF_8000_0000_0000));
        assert!(is_canonical_sv48(0xFFFF_8000_8000_0000));
        assert!(!is_canonical_sv48(0x0000_8000_0000_0000));
        assert!(!is_canonical_sv48(0xFFFF_7FFF_FFFF_FFFF));

        // Build a 4-level Sv48 page table (`SATP_MODE_SV48 = 9`, `ASID = 0x2A`):
        // - High-half 4KiB code page: `0xFFFF_8000_8000_0000` (`VPN[3]=256, VPN[2]=2, VPN[1]=0, VPN[0]=0`)
        // - High-half 4KiB data page: `0xFFFF_8000_8000_1000` (`VPN[3]=256, VPN[2]=2, VPN[1]=0, VPN[0]=1`, initial A=0, D=0!)
        // - Low-half 2MiB megapage:   `0x0000_0010_0020_0000` (`VPN[3]=0, VPN[2]=64, VPN[1]=1` -> PA `0x8020_0000`)
        // - Misaligned 512GiB terapage at `VPN[3]=1` (`0x0000_0080_0000_0000` with non-zero PPN[0]=1 -> must fault!)
        let high_code_va = 0xFFFF_8000_8000_0000u64;
        let high_data_va = 0xFFFF_8000_8000_1000u64;
        let mega_va = 0x0000_0010_0020_0000u64;
        let misaligned_tera_va = 0x0000_0080_0000_0000u64;
        let non_canonical_va = 0x0000_8000_8000_0000u64;

        let setup_sv48_machine = |enable_dc: bool| -> Machine {
            let mut m = Machine::new(
                MachineConfig::default()
                    .with_boot_mode(PrivMode::Supervisor)
                    .with_dram_size(8 * 1024 * 1024)
                    .with_decode_cache(enable_dc)
                    .with_halt_on_ebreak(true),
            );

            let l3_root = DRAM_BASE + 0x10_000;
            let l2_high = DRAM_BASE + 0x11_000;
            let l1_high = DRAM_BASE + 0x12_000;
            let l0_high = DRAM_BASE + 0x13_000;
            let l2_low = DRAM_BASE + 0x14_000;
            let l1_low = DRAM_BASE + 0x15_000;

            let code_pa = DRAM_BASE + 0x40_000;
            let data_pa = DRAM_BASE + 0x41_000;
            let mega_pa = DRAM_BASE + 0x20_0000; // 2 MiB-aligned physical address!

            let write_pte = |m: &mut Machine, table_pa: u64, idx: u64, target_pa: u64, flags: u64| {
                let pte = ((target_pa >> 12) << 10) | flags;
                m.bus
                    .dram
                    .write64((table_pa + idx * 8 - DRAM_BASE) as usize, pte)
                    .unwrap();
            };

            // High-half 4-level chain: L3[256] -> L2[2] -> L1[0] -> L0[0..=1]
            write_pte(&mut m, l3_root, 256, l2_high, PTE_V);
            write_pte(&mut m, l2_high, 2, l1_high, PTE_V);
            write_pte(&mut m, l1_high, 0, l0_high, PTE_V);
            write_pte(&mut m, l0_high, 0, code_pa, PTE_V | PTE_R | PTE_X);
            write_pte(&mut m, l0_high, 1, data_pa, PTE_V | PTE_R | PTE_W);

            // Low-half 2 MiB megapage: L3[0] -> L2[64] -> L1[1] (leaf!)
            write_pte(&mut m, l3_root, 0, l2_low, PTE_V);
            write_pte(&mut m, l2_low, 64, l1_low, PTE_V);
            write_pte(&mut m, l1_low, 1, mega_pa, PTE_V | PTE_R | PTE_W | PTE_A | PTE_D);

            // Misaligned 512 GiB terapage at L3[1] (`PPN` has low bits != 0)
            write_pte(
                &mut m,
                l3_root,
                1,
                DRAM_BASE + 0x1000,
                PTE_V | PTE_R | PTE_A,
            );

            // Seed megapage word at `mega_pa + 0x1238`
            m.bus
                .dram
                .write64((mega_pa + 0x1238 - DRAM_BASE) as usize, 0x4848_5356_3438_0001)
                .unwrap();

            let satp_val = (SATP_MODE_SV48 << SATP_MODE_SHIFT) | (0x2Au64 << 44) | (l3_root >> 12);
            // Verify `CSR_SATP` WARL write accepts `SATP_MODE_SV48` (`9`)!
            assert!(m.harts[0].csrs.write_unchecked(CSR_SATP, satp_val, 0));
            assert_eq!(m.harts[0].csrs.satp, satp_val);

            // Direct translation checks for non-canonical & misaligned 512 GiB terapage faults
            assert_eq!(
                translate_vaddr(
                    &mut m.bus,
                    non_canonical_va,
                    MmuAccessKind::Load,
                    PrivMode::Supervisor,
                    m.harts[0].csrs.mstatus,
                    satp_val
                ),
                Err(Exception::LoadPageFault)
            );
            assert_eq!(
                translate_vaddr(
                    &mut m.bus,
                    misaligned_tera_va,
                    MmuAccessKind::Load,
                    PrivMode::Supervisor,
                    m.harts[0].csrs.mstatus,
                    satp_val
                ),
                Err(Exception::LoadPageFault)
            );
            assert_eq!(
                peek_translate_vaddr(
                    &m.bus.dram,
                    high_code_va + 0x24,
                    satp_val,
                    PrivMode::Supervisor
                ),
                Some(code_pa + 0x24)
            );

            // Run a 150-iteration S-mode loop AT high-half 48-bit VA `0xFFFF_8000_8000_0000`
            // exercising `SoftTlb` (`uITLB` + `uDTLB`), `Zbs`, `SfenceVma` selective 36-bit VPN flush,
            // and reading from the 2 MiB megapage (`(mega_va + 0x1000) + 0x238`)!
            let prog = assemble_words(&[
                // x10 = *(u64*)((mega_va + 0x1000) + 0x238)
                Instr::Ld {
                    rd: 10,
                    rs1: 20,
                    offset: 0x238,
                },
                // Selective sfence.vma on high_data_va (36-bit VPN!) before loop
                Instr::SfenceVma { rs1: 21, rs2: 0 },
                // loop (150 iterations): read/add/store at `high_data_va`, toggle bit 16 via Zbs `binvi`
                Instr::Ld {
                    rd: 6,
                    rs1: 21,
                    offset: 0,
                },
                Instr::Add {
                    rd: 6,
                    rs1: 6,
                    rs2: 22,
                },
                Instr::Binvi {
                    rd: 6,
                    rs1: 6,
                    shamt: 16,
                },
                Instr::Sd {
                    rs1: 21,
                    rs2: 6,
                    offset: 0,
                },
                Instr::Add {
                    rd: 10,
                    rs1: 10,
                    rs2: 6,
                },
                Instr::Addi {
                    rd: 22,
                    rs1: 22,
                    imm: -1,
                },
                Instr::Bne {
                    rs1: 22,
                    rs2: 0,
                    offset: -24,
                },
                Instr::Ebreak,
            ]);

            m.load_flat_binary(code_pa, &prog).unwrap();
            m.harts[0].pc = high_code_va;
            m.harts[0].write_gpr(20, mega_va + 0x1000);
            m.harts[0].write_gpr(21, high_data_va);
            m.harts[0].write_gpr(22, 150);
            m.bus.cache.reset_stats();

            let out = m.run_steps(5000);
            assert!(matches!(out.reason, StopReason::Exited(MachineExit::Ebreak { .. })));
            m
        };

        let m_ref = setup_sv48_machine(false);
        let m_dut = setup_sv48_machine(true);

        assert_eq!(m_ref.cycles, m_dut.cycles);
        assert_eq!(m_ref.total_instret, m_dut.total_instret);
        assert_eq!(m_ref.harts[0].gpr, m_dut.harts[0].gpr);
        assert_eq!(m_ref.bus.dram.as_slice(), m_dut.bus.dram.as_slice());
        assert_eq!(m_ref.bus.cache.tlb.stats, m_dut.bus.cache.tlb.stats);
        assert_eq!(m_ref.bus.cache.l1i.stats, m_dut.bus.cache.l1i.stats);
        assert_eq!(m_ref.bus.cache.l1d.stats, m_dut.bus.cache.l1d.stats);
        assert_eq!(m_ref.bus.cache.l2.stats, m_dut.bus.cache.l2.stats);

        // Verify non-intrusive page table inspector reports `"Sv48"` and lists both low-half & high-half mappings
        let report = m_dut.inspect_sv39_mappings(0);
        assert_eq!(report.mode, "Sv48");
        assert_eq!(report.asid, 0x2A);
        assert_eq!(report.leaf_pte_count, 3); // 1x 2MiB megapage + 2x 4KiB high-half pages (misaligned terapage skipped!)
        assert!(report
            .mappings
            .iter()
            .any(|e| e.va_start == mega_va && e.level == 1 && e.size_bytes == 2 * 1024 * 1024));
        assert!(report
            .mappings
            .iter()
            .any(|e| e.va_start == high_code_va && e.level == 0));
        assert!(report
            .mappings
            .iter()
            .any(|e| e.va_start == high_data_va && e.level == 0 && e.flags_str.starts_with("DA")));
    }

    #[test]
    fn test_virtio_rng_entropy_mmio_and_core_snapshot_roundtrip() {
        let mut m = Machine::new(MachineConfig::default().with_halt_on_ebreak(true));
        m.bus.virtio_rng.set_seed(0x1337_C0DE_CAFE_F00D);

        // Read 3 consecutive 64-bit SplitMix64 entropy words from `VIRTIO1_BASE + 0x100`
        let prog = assemble_words(&[
            Instr::Ld {
                rd: 11,
                rs1: 20,
                offset: 0x100,
            },
            Instr::Ld {
                rd: 12,
                rs1: 20,
                offset: 0x100,
            },
            Instr::Ld {
                rd: 13,
                rs1: 20,
                offset: 0x100,
            },
            Instr::Xor {
                rd: 10,
                rs1: 12,
                rs2: 13,
            },
            Instr::Ebreak,
        ]);

        m.load_flat_binary(DRAM_BASE, &prog).unwrap();
        m.harts[0].write_gpr(20, VIRTIO1_BASE);

        // Execute the first entropy read (`x11`), then capture both full and lightweight snapshots!
        let step1 = m.step_cycle();
        assert!(step1.exit.is_none());
        let first_entropy = m.harts[0].read_gpr(11);
        assert_ne!(first_entropy, 0);
        assert_eq!(m.bus.virtio_rng.bytes_generated(), 8);

        let full_snap = m.export_core_snapshot();
        let light_snap = m.export_lightweight_snapshot();
        assert_eq!(full_snap.virtio_rng, light_snap.virtio_rng);

        let out_first = m.run_steps(20);
        let r12_first = m.harts[0].read_gpr(12);
        let r13_first = m.harts[0].read_gpr(13);
        assert_ne!(r12_first, first_entropy);
        assert_ne!(r13_first, r12_first);

        // Restore snapshot taken after word 1 and verify words 2 & 3 replay bit-for-bit!
        m.restore_core_snapshot(&full_snap);
        assert_eq!(m.bus.virtio_rng.bytes_generated(), 8);
        let out_replay = m.run_steps(20);
        assert_eq!(out_first, out_replay);
        assert_eq!(m.harts[0].read_gpr(12), r12_first);
        assert_eq!(m.harts[0].read_gpr(13), r13_first);
    }

    #[test]
    fn test_mip_rmw_no_seip_latch_and_sbi_rfence_validation() {
        let mut m = Machine::new(MachineConfig::default().with_halt_on_ebreak(true));

        // 1. Trigger live PLIC `SEIP` via UART RX byte + `stimecmp = 0` (`Sstc` `STIP` high),
        //    then execute M-mode `csrrsi rd, mip, 2` (set `SSIP` while `SEIP` & `STIP` are live!).
        //    Verify `rd` observes `SEIP | STIP`, while `mip_sw` ONLY sets `SSIP` (does NOT latch
        //    hardware `SEIP` or read-only `Sstc` `STIP`)!
        m.bus
            .write_u32(PLIC_BASE + (UART0_IRQ * 4) as u64, 1)
            .unwrap();
        m.bus
            .write_u32(PLIC_BASE + PLIC_SENABLE_OFFSET, 1 << UART0_IRQ)
            .unwrap();
        m.bus
            .write_u32(PLIC_BASE + PLIC_STHRESHOLD_OFFSET, 0)
            .unwrap();
        m.bus.write_u8(UART0_BASE + 1, 1).unwrap(); // Enable UART RX interrupt (IER_RX)
        m.bus.uart.push_rx(b"X");
        let _ = m.bus.sync_irqs();
        m.harts[0].csrs.stimecmp = 0;

        let prog = assemble_words(&[
            Instr::Csrrsi {
                rd: 20,
                zimm: MIE_SSIE as u8,
                csr: CSR_MIP,
            },
            // Test SimSBI `SBI_EID_RFENCE` with out-of-range `hart_mask_base = 99` -> `SBI_ERR_INVALID_PARAM`
            Instr::Lui {
                rd: 17,
                imm: ((SBI_EID_RFENCE + 0x800) & !0xFFF) as i32 as i64,
            },
            Instr::Addiw {
                rd: 17,
                rs1: 17,
                imm: ((SBI_EID_RFENCE as i32) << 20 >> 20) as i64,
            },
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
            Instr::Addi {
                rd: 11,
                rs1: 0,
                imm: 99,
            },
            Instr::Ecall,
            Instr::Ebreak,
        ]);
        m.load_flat_binary(DRAM_BASE, &prog).unwrap();
        let out = m.run_steps(30);
        assert!(matches!(out.reason, StopReason::Exited(MachineExit::Ebreak { .. })));

        // `x20` read live `SEIP | STIP`
        let old_mip = m.harts[0].read_gpr(20);
        assert_ne!(old_mip & MIE_SEIE, 0);
        assert_ne!(old_mip & MIE_STIE, 0);
        // `mip_sw` ONLY latched `SSIP` — NOT `SEIP` and NOT `STIP`!
        assert_eq!(m.harts[0].csrs.mip_sw, MIE_SSIE);
        // `a0` returned `SBI_ERR_INVALID_PARAM` for out-of-bounds `hart_mask_base`!
        assert_eq!(m.harts[0].read_gpr(10), SBI_ERR_INVALID_PARAM as u64);
    }

    #[test]
    fn test_goldfish_rtc_u64_max_alarm_burst_no_overflow() {
        let code = assemble_words(&[
            Instr::Addi {
                rd: 10,
                rs1: 0,
                imm: 200,
            },
            Instr::Addi {
                rd: 10,
                rs1: 10,
                imm: -1,
            },
            Instr::Bne {
                rs1: 10,
                rs2: 0,
                offset: -4,
            },
            Instr::Ebreak,
        ]);

        let mut m_ref = Machine::new(
            MachineConfig::default()
                .with_decode_cache(false)
                .with_halt_on_ebreak(true),
        );
        let mut m_dut = Machine::new(
            MachineConfig::default()
                .with_decode_cache(true)
                .with_halt_on_ebreak(true),
        );

        for m in [&mut m_ref, &mut m_dut] {
            m.load_flat_binary(DRAM_BASE, &code).unwrap();
            m.bus
                .write_u32(RTC_BASE + RTC_ALARM_HIGH, u32::MAX)
                .unwrap();
            m.bus
                .write_u32(RTC_BASE + RTC_ALARM_LOW, u32::MAX)
                .unwrap();
            m.bus.write_u32(RTC_BASE + RTC_IRQ_ENABLED, 1).unwrap();
            m.harts[0].csrs.mie = MIE_SEIE | simcore_isa::MIE_MEIE;
            assert!(m.bus.rtc.alarm_running());
            assert_eq!(m.bus.rtc.alarm_ns(), u64::MAX);
        }

        let out_ref = m_ref.run_steps(1000);
        let out_dut = m_dut.run_steps(1000);
        assert_eq!(
            out_ref.reason,
            StopReason::Exited(MachineExit::Ebreak {
                hart_id: 0,
                exit_code: 0
            })
        );
        assert_eq!(out_ref, out_dut);
        assert_eq!(m_ref.harts[0].gpr, m_dut.harts[0].gpr);
        assert!(!m_dut.bus.rtc.has_interrupt());
        assert!(m_dut.decode_cache.stats.hits > 100);
    }

    #[test]
    fn test_sstc_burst_avoids_stale_mtimecmp_when_mtie_disabled() {
        let mut instrs = vec![
            Instr::Addi {
                rd: 5,
                rs1: 5,
                imm: 1,
            },
            Instr::Jal { rd: 0, offset: -4 },
        ];
        instrs.resize(
            16,
            Instr::Addi {
                rd: 0,
                rs1: 0,
                imm: 0,
            },
        );
        // Trap handler at DRAM_BASE + 0x40
        instrs.push(Instr::Addi {
            rd: 10,
            rs1: 0,
            imm: 0x55,
        });
        instrs.push(Instr::Ebreak);
        let code = assemble_words(&instrs);

        let mut m_ref = Machine::new(
            MachineConfig::default()
                .with_boot_mode(PrivMode::Supervisor)
                .with_sbi(true)
                .with_decode_cache(false)
                .with_halt_on_ebreak(true),
        );
        let mut m_dut = Machine::new(
            MachineConfig::default()
                .with_boot_mode(PrivMode::Supervisor)
                .with_sbi(true)
                .with_decode_cache(true)
                .with_halt_on_ebreak(true),
        );

        for m in [&mut m_ref, &mut m_dut] {
            m.load_flat_binary(DRAM_BASE, &code).unwrap();
            m.bus.clint.set_mtimecmp_for(0, 1); // stale expired CLINT cmp while MTIE == 0
            m.harts[0].csrs.stvec = DRAM_BASE + 0x40;
            m.harts[0].csrs.mstatus |= STATUS_SIE;
            m.harts[0].csrs.mie = MIE_STIE;
            m.harts[0].csrs.menvcfg = MENVCFG_STCE;
            m.harts[0].csrs.stimecmp = 120;
        }

        let out_ref = m_ref.run_steps(400);
        let out_dut = m_dut.run_steps(400);
        assert_eq!(
            out_ref.reason,
            StopReason::Exited(MachineExit::Ebreak {
                hart_id: 0,
                exit_code: 0x55
            })
        );
        assert_eq!(out_ref.reason, out_dut.reason);
        assert_eq!(out_ref.total_cycles, out_dut.total_cycles);
        assert_eq!(m_ref.harts[0].gpr, m_dut.harts[0].gpr);
        assert_eq!(
            m_dut.harts[0].csrs.scause,
            Interrupt::SupervisorTimer.cause_code()
        );
        assert!(out_dut.total_cycles >= 120);
        assert!(m_dut.decode_cache.stats.hits > 100);
    }

    #[test]
    fn test_mprv_user_sv39_data_isolation_and_reserved_pte_faults() {
        let root_pa = DRAM_BASE + 0x10_000;
        let l1_pa = DRAM_BASE + 0x11_000;
        let l0_pa = DRAM_BASE + 0x12_000;
        let pa_u = DRAM_BASE + 0x20_000;
        let pa_s = DRAM_BASE + 0x21_000;

        let va_u = 0x0000_0000_4000_0000u64;
        let va_s = 0x0000_0000_4000_1000u64;
        let va_rsv_wx = 0x0000_0000_4000_2000u64;
        let va_rsv_hi = 0x0000_0000_4000_3000u64;
        let satp = (SATP_MODE_SV39 << SATP_MODE_SHIFT) | (root_pa >> 12);
        let sentinel = 0xCAFE_BEEF_1122_3344u64;

        let mut instrs = vec![
            Instr::Csrrw {
                rd: 0,
                rs1: 18,
                csr: CSR_MTVEC,
            }, // +0x00
            Instr::Csrrw {
                rd: 0,
                rs1: 5,
                csr: CSR_SATP,
            }, // +0x04
            Instr::Csrrs {
                rd: 0,
                rs1: 6,
                csr: CSR_MSTATUS,
            }, // +0x08: enable MPRV (MPP = 0 = User)
            Instr::Ld {
                rd: 11,
                rs1: 7,
                offset: 0,
            }, // +0x0c: loop load U page
            Instr::Addi {
                rd: 19,
                rs1: 19,
                imm: -1,
            }, // +0x10
            Instr::Bne {
                rs1: 19,
                rs2: 0,
                offset: -8,
            }, // +0x14 -> +0x0c
            Instr::Csrrc {
                rd: 0,
                rs1: 6,
                csr: CSR_MSTATUS,
            }, // +0x18: disable MPRV
            Instr::Ld {
                rd: 12,
                rs1: 8,
                offset: 0,
            }, // +0x1c: load physical pa_u directly
            Instr::Csrrs {
                rd: 0,
                rs1: 6,
                csr: CSR_MSTATUS,
            }, // +0x20: re-enable MPRV (User)
            Instr::Ld {
                rd: 13,
                rs1: 9,
                offset: 0,
            }, // +0x24: load S-only va_s -> must LoadPageFault
            Instr::Ebreak, // +0x28: unreachable
        ];
        instrs.resize(
            32,
            Instr::Addi {
                rd: 0,
                rs1: 0,
                imm: 0,
            },
        );
        // Trap handler at DRAM_BASE + 0x80
        instrs.push(Instr::Addi {
            rd: 10,
            rs1: 0,
            imm: 0x77,
        });
        instrs.push(Instr::Ebreak);
        let code = assemble_words(&instrs);

        let mut m_ref = Machine::new(
            MachineConfig::default()
                .with_dram_size(4 * 1024 * 1024)
                .with_decode_cache(false)
                .with_halt_on_ebreak(true),
        );
        let mut m_dut = Machine::new(
            MachineConfig::default()
                .with_dram_size(4 * 1024 * 1024)
                .with_decode_cache(true)
                .with_halt_on_ebreak(true),
        );

        for m in [&mut m_ref, &mut m_dut] {
            m.load_flat_binary(DRAM_BASE, &code).unwrap();
            map_sv39_4k(
                m,
                root_pa,
                l1_pa,
                l0_pa,
                va_u,
                pa_u,
                PTE_R | PTE_W | PTE_U | PTE_A | PTE_D,
            );
            map_sv39_4k(
                m,
                root_pa,
                l1_pa,
                l0_pa,
                va_s,
                pa_s,
                PTE_R | PTE_W | PTE_A | PTE_D,
            );
            map_sv39_4k(
                m,
                root_pa,
                l1_pa,
                l0_pa,
                va_rsv_wx,
                pa_u,
                PTE_W | PTE_X | PTE_U | PTE_A,
            );
            map_sv39_4k(
                m,
                root_pa,
                l1_pa,
                l0_pa,
                va_rsv_hi,
                pa_u,
                (1u64 << 54) | PTE_R | PTE_U | PTE_A,
            );
            m.bus
                .dram
                .write64((pa_u - DRAM_BASE) as usize, sentinel)
                .unwrap();
            m.bus
                .dram
                .write64((pa_s - DRAM_BASE) as usize, 0x1111_2222_3333_4444)
                .unwrap();

            m.harts[0].write_gpr(5, satp);
            m.harts[0].write_gpr(6, STATUS_MPRV);
            m.harts[0].write_gpr(7, va_u);
            m.harts[0].write_gpr(8, pa_u);
            m.harts[0].write_gpr(9, va_s);
            m.harts[0].write_gpr(18, DRAM_BASE + 0x80);
            m.harts[0].write_gpr(19, 4);
        }

        let out_ref = m_ref.run_steps(200);
        let out_dut = m_dut.run_steps(200);
        assert_eq!(
            out_ref.reason,
            StopReason::Exited(MachineExit::Ebreak {
                hart_id: 0,
                exit_code: 0x77
            })
        );
        assert_eq!(out_ref.reason, out_dut.reason);
        assert_eq!(m_ref.harts[0].gpr, m_dut.harts[0].gpr);
        assert_eq!(m_dut.harts[0].read_gpr(11), sentinel);
        assert_eq!(m_dut.harts[0].read_gpr(12), sentinel);
        assert_eq!(m_dut.harts[0].read_gpr(13), 0);
        assert_eq!(
            m_dut.harts[0].csrs.mcause,
            Exception::LoadPageFault.cause_code()
        );
        assert_eq!(m_dut.harts[0].csrs.mtval, va_s);
        assert_eq!(m_dut.harts[0].csrs.mepc, DRAM_BASE + 0x24);

        // Verify reserved PTE combinations (`R=0, W=1, X=1` and reserved upper bit 54) fault
        assert_eq!(
            translate_vaddr(
                &mut m_dut.bus,
                va_rsv_wx,
                MmuAccessKind::Load,
                PrivMode::User,
                0,
                satp
            ),
            Err(Exception::LoadPageFault)
        );
        assert_eq!(
            translate_vaddr(
                &mut m_dut.bus,
                va_rsv_hi,
                MmuAccessKind::Load,
                PrivMode::User,
                0,
                satp
            ),
            Err(Exception::LoadPageFault)
        );
    }

    #[test]
    fn test_same_hart_store_clears_lr_reservation_slow_and_fast_path() {
        let addr = DRAM_BASE + 0x2000;
        for enable_dc in [false, true] {
            let cfg = MachineConfig::default()
                .with_decode_cache(enable_dc)
                .with_dram_size(2 * 1024 * 1024);
            let mut m = Machine::new(cfg);
            m.bus
                .write_u64(addr, 0x1111_2222_3333_4444)
                .expect("init target qword");

            // Case A runs a 2-iteration loop (`s1 = 2 -> 1`) so iteration 2 hits the cached
            // basic-block fast path on `addi + sw` after `uDTLB` is warmed.
            let mut prog = Vec::new();
            prog.push(Instr::Auipc {
                rd: 8, // s0 = DRAM_BASE + 0x2000
                imm: 0x2000,
            });
            prog.extend_from_slice(&[
                // Warm uDTLB write slot on the target 4 KiB page before Case A.
                Instr::Sw {
                    rs1: 8,
                    rs2: 0,
                    offset: 16,
                },
                Instr::Addi {
                    rd: 9, // s1 = 2
                    rs1: 0,
                    imm: 2,
                },
                Instr::Addi {
                    rd: 18, // s2 = fail count accumulator
                    rs1: 0,
                    imm: 0,
                },
            ]);

            let loop_start = prog.len() * 4;
            prog.extend_from_slice(&[
                // loop_start:
                Instr::LrD {
                    rd: 5, // t0
                    rs1: 8,
                    aq: true,
                    rl: false,
                },
                Instr::Addi {
                    rd: 6, // t1 = 0x77
                    rs1: 0,
                    imm: 0x77,
                },
                Instr::Sw {
                    rs1: 8,
                    rs2: 6,
                    offset: 4, // Same 8-byte reservation granule -> must clear lr_reservation!
                },
                Instr::Addi {
                    rd: 7, // t2 = 0x222
                    rs1: 0,
                    imm: 0x222,
                },
                Instr::ScD {
                    rd: 28, // t3 (must equal 1 = failure)
                    rs1: 8,
                    rs2: 7,
                    aq: false,
                    rl: true,
                },
                Instr::Add {
                    rd: 18,
                    rs1: 18,
                    rs2: 28,
                },
                Instr::Addi {
                    rd: 9,
                    rs1: 9,
                    imm: -1,
                },
            ]);
            let bne_off = (loop_start as i64) - ((prog.len() * 4) as i64);
            prog.push(Instr::Bne {
                rs1: 9,
                rs2: 0,
                offset: bne_off,
            });

            // Case B: lr.d on `addr` -> sd to `addr + 8` (different granule) -> sc.d must succeed!
            prog.extend_from_slice(&[
                Instr::LrD {
                    rd: 12, // a2 captures preserved post-Case-A qword
                    rs1: 8,
                    aq: true,
                    rl: false,
                },
                Instr::Addi {
                    rd: 6,
                    rs1: 0,
                    imm: 0x99,
                },
                Instr::Sd {
                    rs1: 8,
                    rs2: 6,
                    offset: 8, // Distinct 8-byte granule -> must NOT invalidate `addr`!
                },
                Instr::Addi {
                    rd: 7,
                    rs1: 0,
                    imm: 0x555,
                },
                Instr::ScD {
                    rd: 11, // a1 (must equal 0 = success)
                    rs1: 8,
                    rs2: 7,
                    aq: false,
                    rl: true,
                },
                Instr::Addi {
                    rd: 10, // a0 = s2 (expected 2 failures)
                    rs1: 18,
                    imm: 0,
                },
                Instr::Ebreak,
            ]);

            let bin = assemble_words(&prog);
            m.load_flat_binary(DRAM_BASE, &bin).unwrap();
            let out = m.run_steps(500);
            assert_eq!(
                out.reason,
                StopReason::Exited(MachineExit::Ebreak {
                    hart_id: 0,
                    exit_code: 2
                })
            );
            assert_eq!(m.harts[0].read_gpr(11), 0, "Case B sc.d should succeed");
            assert_eq!(
                m.harts[0].read_gpr(12),
                0x0000_0077_3333_4444,
                "failed sc.d must not overwrite reserved qword"
            );
            assert_eq!(
                m.bus.read_u64(addr, BusAccessKind::Load).unwrap(),
                0x555
            );
            assert_eq!(
                m.bus.read_u64(addr + 8, BusAccessKind::Load).unwrap(),
                0x99
            );
            if enable_dc {
                assert!(m.decode_cache.stats.hits > 0);
            }
        }
    }

    #[test]
    fn test_smp_hsm_stop_restart_hygiene_and_ipi_rfence_mask_validation() {
        let li32 = |rd: u8, val: u32| -> [Instr; 2] {
            let lo = ((val as i32) << 20) >> 20;
            let hi = (val as i64) - (lo as i64);
            [
                Instr::Lui { rd, imm: hi },
                Instr::Addiw {
                    rd,
                    rs1: rd,
                    imm: lo as i64,
                },
            ]
        };

        let cfg = MachineConfig::default()
            .with_num_harts(3)
            .with_boot_mode(PrivMode::Supervisor)
            .with_dram_size(2 * 1024 * 1024);
        let mut m = Machine::new(cfg);

        let shared_base = DRAM_BASE + 0x2000;
        let entry1 = DRAM_BASE + 0x0200;
        let entry2 = DRAM_BASE + 0x0400;

        // Hart 0 boot code
        let mut h0 = Vec::new();
        h0.push(Instr::Auipc {
            rd: 18, // s2 = DRAM_BASE + 0x2000
            imm: 0x2000,
        });
        // 1. IPI with bit 0 (valid) + bit 3 (out of range on 3 harts) -> SBI_ERR_INVALID_PARAM
        //    and must not set SSIP/MSIP on Hart 0.
        h0.extend_from_slice(&li32(17, SBI_EID_IPI as u32));
        h0.push(Instr::Addi {
            rd: 16,
            rs1: 0,
            imm: 0,
        });
        h0.push(Instr::Addi {
            rd: 10,
            rs1: 0,
            imm: 0b1001,
        });
        h0.push(Instr::Addi {
            rd: 11,
            rs1: 0,
            imm: 0,
        });
        h0.push(Instr::Ecall);
        h0.push(Instr::Addi {
            rd: 19, // s3 = IPI return code
            rs1: 10,
            imm: 0,
        });
        h0.push(Instr::Csrrs {
            rd: 20, // s4 = sip after rejected IPI
            rs1: 0,
            csr: CSR_SIP,
        });
        // 2. RFENCE with bit 3 invalid -> SBI_ERR_INVALID_PARAM
        h0.extend_from_slice(&li32(17, SBI_EID_RFENCE as u32));
        h0.push(Instr::Addi {
            rd: 16,
            rs1: 0,
            imm: 1,
        });
        h0.push(Instr::Addi {
            rd: 10,
            rs1: 0,
            imm: 0b1000,
        });
        h0.push(Instr::Addi {
            rd: 11,
            rs1: 0,
            imm: 0,
        });
        h0.push(Instr::Ecall);
        h0.push(Instr::Addi {
            rd: 21, // s5 = RFENCE invalid-mask return code
            rs1: 10,
            imm: 0,
        });
        // 3. RFENCE unsupported fid = 9 -> SBI_ERR_NOT_SUPPORTED
        h0.push(Instr::Addi {
            rd: 16,
            rs1: 0,
            imm: 9,
        });
        h0.push(Instr::Addi {
            rd: 10,
            rs1: 0,
            imm: 0b001,
        });
        h0.push(Instr::Ecall);
        h0.push(Instr::Addi {
            rd: 22, // s6 = RFENCE unsupported-fid return code
            rs1: 10,
            imm: 0,
        });

        // 4. Start Hart 1 at entry1 (0x8000_0200) with opaque = 0x111
        h0.extend_from_slice(&li32(17, SBI_EID_HSM as u32));
        h0.push(Instr::Addi {
            rd: 16,
            rs1: 0,
            imm: 0,
        });
        h0.push(Instr::Addi {
            rd: 10,
            rs1: 0,
            imm: 1,
        });
        let pc_e1 = (h0.len() * 4) as i64;
        h0.push(Instr::Auipc { rd: 11, imm: 0 });
        h0.push(Instr::Addi {
            rd: 11,
            rs1: 11,
            imm: 0x200 - pc_e1,
        });
        h0.push(Instr::Addi {
            rd: 12,
            rs1: 0,
            imm: 0x111,
        });
        h0.push(Instr::Ecall);

        // Wait for Hart 1 phase 1 flag at +8(s2)
        let wait_p1 = (h0.len() * 4) as i64;
        h0.push(Instr::Ld {
            rd: 5,
            rs1: 18,
            offset: 8,
        });
        let beq_p1 = wait_p1 - ((h0.len() * 4) as i64);
        h0.push(Instr::Beq {
            rs1: 5,
            rs2: 0,
            offset: beq_p1,
        });

        // Poll sbi_hart_get_status(1) until a1 == 1 (STOPPED)
        let poll_s1 = (h0.len() * 4) as i64;
        h0.push(Instr::Addi {
            rd: 16,
            rs1: 0,
            imm: 2,
        });
        h0.push(Instr::Addi {
            rd: 10,
            rs1: 0,
            imm: 1,
        });
        h0.push(Instr::Ecall);
        h0.push(Instr::Addi {
            rd: 5,
            rs1: 0,
            imm: 1,
        });
        let bne_s1 = poll_s1 - ((h0.len() * 4) as i64);
        h0.push(Instr::Bne {
            rs1: 11,
            rs2: 5,
            offset: bne_s1,
        });

        // 5. Restart Hart 1 at entry2 (0x8000_0400) with opaque = 0x222
        h0.push(Instr::Addi {
            rd: 16,
            rs1: 0,
            imm: 0,
        });
        h0.push(Instr::Addi {
            rd: 10,
            rs1: 0,
            imm: 1,
        });
        let pc_e2 = (h0.len() * 4) as i64;
        h0.push(Instr::Auipc { rd: 11, imm: 0 });
        h0.push(Instr::Addi {
            rd: 11,
            rs1: 11,
            imm: 0x400 - pc_e2,
        });
        h0.push(Instr::Addi {
            rd: 12,
            rs1: 0,
            imm: 0x222,
        });
        h0.push(Instr::Ecall);

        // Wait for Hart 1 phase 2 flag at +16(s2)
        let wait_p2 = (h0.len() * 4) as i64;
        h0.push(Instr::Ld {
            rd: 5,
            rs1: 18,
            offset: 16,
        });
        let beq_p2 = wait_p2 - ((h0.len() * 4) as i64);
        h0.push(Instr::Beq {
            rs1: 5,
            rs2: 0,
            offset: beq_p2,
        });

        // Poll sbi_hart_get_status(1) until STOPPED again
        let poll_s2 = (h0.len() * 4) as i64;
        h0.push(Instr::Addi {
            rd: 16,
            rs1: 0,
            imm: 2,
        });
        h0.push(Instr::Addi {
            rd: 10,
            rs1: 0,
            imm: 1,
        });
        h0.push(Instr::Ecall);
        h0.push(Instr::Addi {
            rd: 5,
            rs1: 0,
            imm: 1,
        });
        let bne_s2 = poll_s2 - ((h0.len() * 4) as i64);
        h0.push(Instr::Bne {
            rs1: 11,
            rs2: 5,
            offset: bne_s2,
        });

        h0.push(Instr::Addi {
            rd: 10,
            rs1: 0,
            imm: 0,
        });
        h0.push(Instr::Ebreak);

        // Hart 1 entry_1 (0x8000_0200): populate S-mode CSRs + timer + IPI to self, then stop
        let mut h1_e1 = vec![
            Instr::Auipc {
                rd: 18, // s2 = 0x8000_2000
                imm: 0x2000,
            },
            Instr::Addi {
                rd: 18,
                rs1: 18,
                imm: -0x200,
            },
            Instr::Addi {
                rd: 5,
                rs1: 18,
                imm: 0x400,
            },
            Instr::Csrrw {
                rd: 0,
                rs1: 5,
                csr: CSR_STVEC,
            },
            Instr::Addi {
                rd: 5,
                rs1: 0,
                imm: 0x5A5,
            },
            Instr::Csrrw {
                rd: 0,
                rs1: 5,
                csr: CSR_SSCRATCH,
            },
            Instr::Addi {
                rd: 5,
                rs1: 0,
                imm: (MIE_STIE | MIE_SSIE) as i64,
            },
            Instr::Csrrw {
                rd: 0,
                rs1: 5,
                csr: CSR_SIE,
            },
        ];
        h1_e1.extend_from_slice(&li32(17, SBI_EID_TIME as u32));
        h1_e1.push(Instr::Addi {
            rd: 16,
            rs1: 0,
            imm: 0,
        });
        h1_e1.push(Instr::Addi {
            rd: 10,
            rs1: 0,
            imm: 1,
        });
        h1_e1.push(Instr::Ecall);
        // Send IPI to self (hart 1) before stopping to verify stop/start clears pending MSIP/SSIP
        h1_e1.extend_from_slice(&li32(17, SBI_EID_IPI as u32));
        h1_e1.push(Instr::Addi {
            rd: 16,
            rs1: 0,
            imm: 0,
        });
        h1_e1.push(Instr::Addi {
            rd: 10,
            rs1: 0,
            imm: 0b010,
        });
        h1_e1.push(Instr::Addi {
            rd: 11,
            rs1: 0,
            imm: 0,
        });
        h1_e1.push(Instr::Ecall);
        // Mark phase 1 done and stop Hart 1
        h1_e1.push(Instr::Addi {
            rd: 5,
            rs1: 0,
            imm: 1,
        });
        h1_e1.push(Instr::Sd {
            rs1: 18,
            rs2: 5,
            offset: 8,
        });
        h1_e1.push(Instr::Fence);
        h1_e1.extend_from_slice(&li32(17, SBI_EID_HSM as u32));
        h1_e1.push(Instr::Addi {
            rd: 16,
            rs1: 0,
            imm: 1,
        });
        h1_e1.push(Instr::Ecall);
        h1_e1.push(Instr::Wfi);

        // Hart 1 entry_2 (0x8000_0400): record restarted GPR/CSR state, mark phase 2 done, stop
        let h1_e2 = vec![
            Instr::Auipc {
                rd: 18, // s2 = 0x8000_2000
                imm: 0x2000,
            },
            Instr::Addi {
                rd: 18,
                rs1: 18,
                imm: -0x400,
            },
            Instr::Sd {
                rs1: 18,
                rs2: 10,
                offset: 24,
            },
            Instr::Sd {
                rs1: 18,
                rs2: 11,
                offset: 32,
            },
            Instr::Csrrs {
                rd: 5,
                rs1: 0,
                csr: CSR_STVEC,
            },
            Instr::Sd {
                rs1: 18,
                rs2: 5,
                offset: 40,
            },
            Instr::Csrrs {
                rd: 5,
                rs1: 0,
                csr: CSR_SSCRATCH,
            },
            Instr::Sd {
                rs1: 18,
                rs2: 5,
                offset: 48,
            },
            Instr::Csrrs {
                rd: 5,
                rs1: 0,
                csr: CSR_SIE,
            },
            Instr::Sd {
                rs1: 18,
                rs2: 5,
                offset: 56,
            },
            Instr::Csrrs {
                rd: 5,
                rs1: 0,
                csr: CSR_SIP,
            },
            Instr::Sd {
                rs1: 18,
                rs2: 5,
                offset: 64,
            },
            Instr::Addi {
                rd: 5,
                rs1: 0,
                imm: 1,
            },
            Instr::Sd {
                rs1: 18,
                rs2: 5,
                offset: 16,
            },
            Instr::Fence,
            li32(17, SBI_EID_HSM as u32)[0],
            li32(17, SBI_EID_HSM as u32)[1],
            Instr::Addi {
                rd: 16,
                rs1: 0,
                imm: 1,
            },
            Instr::Ecall,
            Instr::Wfi,
        ];

        m.load_flat_binary(DRAM_BASE, &assemble_words(&h0)).unwrap();
        m.load_flat_binary(entry1, &assemble_words(&h1_e1)).unwrap();
        m.load_flat_binary(entry2, &assemble_words(&h1_e2)).unwrap();

        let out = m.run_steps(20_000);
        assert_eq!(
            out.reason,
            StopReason::Exited(MachineExit::Ebreak {
                hart_id: 0,
                exit_code: 0
            })
        );
        assert_eq!(
            m.harts[0].read_gpr(19),
            SBI_ERR_INVALID_PARAM as u64,
            "IPI with out-of-range mask bit must return SBI_ERR_INVALID_PARAM"
        );
        assert_eq!(
            m.harts[0].read_gpr(20) & MIE_SSIE,
            0,
            "rejected IPI must not mutate lower harts"
        );
        assert_eq!(m.bus.clint.msip_for(0), 0);
        assert_eq!(
            m.harts[0].read_gpr(21),
            SBI_ERR_INVALID_PARAM as u64,
            "RFENCE with out-of-range mask bit must return SBI_ERR_INVALID_PARAM"
        );
        assert_eq!(
            m.harts[0].read_gpr(22),
            SBI_ERR_NOT_SUPPORTED as u64,
            "RFENCE with unsupported fid must return SBI_ERR_NOT_SUPPORTED"
        );

        let mut read_q = |off: u64| m.bus.read_u64(shared_base + off, BusAccessKind::Load).unwrap();
        assert_eq!(read_q(24), 1, "restarted hart receives hart_id = 1");
        assert_eq!(read_q(32), 0x222, "restarted hart receives new opaque");
        assert_eq!(read_q(40), 0, "stvec cleared across HSM restart");
        assert_eq!(read_q(48), 0, "sscratch cleared across HSM restart");
        assert_eq!(read_q(56), 0, "sie cleared across HSM restart");
        assert_eq!(read_q(64) & MIE_SSIE, 0, "stale SSIP cleared across HSM restart");
        assert_eq!(m.harts[1].csrs.stimecmp, u64::MAX);
        assert!(!m.harts[1].csrs.sbi_timer_armed);
        assert_eq!(m.bus.clint.mtimecmp_for(1), u64::MAX);
        assert_eq!(m.bus.clint.msip_for(1), 0);
        assert!(!m.harts[1].started);
    }

    #[test]
    fn test_smp_clint_mmio_msip_wakes_wfi_and_quad_hart_contended_atomics() {
        let mut results = Vec::new();
        for enable_dc in [false, true] {
            let cfg = MachineConfig::default()
                .with_num_harts(4)
                .with_start_all_harts(true)
                .with_decode_cache(enable_dc)
                .with_dram_size(2 * 1024 * 1024);
            let mut m = Machine::new(cfg);

            for hart in &mut m.harts[1..4] {
                hart.csrs.write_unchecked(CSR_MIE, MIE_MSIE, 0);
                hart.pc = DRAM_BASE + 0x0200;
            }

            let shared_base = DRAM_BASE + 0x2000;
            let sec_entry = DRAM_BASE + 0x0200;
            let worker_addr = DRAM_BASE + 0x0300;

            // Hart 0: pause briefly so harts 1..3 execute `wfi`, then ring CLINT MMIO MSIP 1..3
            let mut h0 = vec![
                Instr::Addi {
                    rd: 5,
                    rs1: 0,
                    imm: 8,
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
                    rd: 5,
                    imm: CLINT_BASE as i64,
                },
                Instr::Addi {
                    rd: 6,
                    rs1: 0,
                    imm: 1,
                },
                Instr::Sw {
                    rs1: 5,
                    rs2: 6,
                    offset: 4,
                },
                Instr::Sw {
                    rs1: 5,
                    rs2: 6,
                    offset: 8,
                },
                Instr::Sw {
                    rs1: 5,
                    rs2: 6,
                    offset: 12,
                },
            ];
            let j_off = 0x300 - ((h0.len() * 4) as i64);
            h0.push(Instr::Jal {
                rd: 0,
                offset: j_off,
            });

            // Harts 1..3 entry (0x8000_0200): sleep in WFI, clear own CLINT MSIP, increment woken_count
            let mut sec = vec![
                Instr::Wfi,
                Instr::Csrrs {
                    rd: 10,
                    rs1: 0,
                    csr: CSR_MHARTID,
                },
                Instr::Lui {
                    rd: 5,
                    imm: CLINT_BASE as i64,
                },
                Instr::Slli {
                    rd: 6,
                    rs1: 10,
                    shamt: 2,
                },
                Instr::Add {
                    rd: 5,
                    rs1: 5,
                    rs2: 6,
                },
                Instr::Sw {
                    rs1: 5,
                    rs2: 0,
                    offset: 0,
                },
                Instr::Auipc {
                    rd: 18, // s2 = 0x8000_2018 -> -0x218 + 0x2018?
                    imm: 0x2000,
                },
            ];
            // Adjust: `auipc` at sec[6] has PC = 0x8000_0200 + 24 -> add (-0x200 - 24) = -0x218
            sec.push(Instr::Addi {
                rd: 18,
                rs1: 18,
                imm: -0x218,
            });
            sec.push(Instr::Addi {
                rd: 5,
                rs1: 18,
                imm: 0x20,
            });
            sec.push(Instr::Addi {
                rd: 6,
                rs1: 0,
                imm: 1,
            });
            sec.push(Instr::AmoaddD {
                rd: 0,
                rs1: 5,
                rs2: 6,
                aq: true,
                rl: true,
            });
            let sec_j = (0x300 - 0x200) - ((sec.len() * 4) as i64);
            sec.push(Instr::Jal {
                rd: 0,
                offset: sec_j,
            });

            // Shared 4-hart worker (0x8000_0300): 50 contended spinlock + 50 amoadd.d iterations each
            let mut worker = vec![
                Instr::Auipc {
                    rd: 18, // s2 = 0x8000_2000
                    imm: 0x2000,
                },
                Instr::Addi {
                    rd: 18,
                    rs1: 18,
                    imm: -0x300,
                },
                Instr::Addi {
                    rd: 28, // t3 = 50 iterations per hart
                    rs1: 0,
                    imm: 50,
                },
                Instr::Addi {
                    rd: 29, // t4 = 1
                    rs1: 0,
                    imm: 1,
                },
            ];
            let loop_top = worker.len() * 4;
            let acq_pc = worker.len() * 4;
            worker.push(Instr::AmoswapW {
                rd: 30, // t5
                rs1: 18,
                rs2: 29,
                aq: true,
                rl: false,
            });
            let acq_bne = (acq_pc as i64) - ((worker.len() * 4) as i64);
            worker.push(Instr::Bne {
                rs1: 30,
                rs2: 0,
                offset: acq_bne,
            });
            worker.extend_from_slice(&[
                Instr::Ld {
                    rd: 31,
                    rs1: 18,
                    offset: 8,
                },
                Instr::Addi {
                    rd: 31,
                    rs1: 31,
                    imm: 1,
                },
                Instr::Sd {
                    rs1: 18,
                    rs2: 31,
                    offset: 8,
                },
                Instr::AmoswapW {
                    rd: 0,
                    rs1: 18,
                    rs2: 0,
                    aq: false,
                    rl: true,
                },
                Instr::Addi {
                    rd: 5,
                    rs1: 18,
                    imm: 0x10,
                },
                Instr::AmoaddD {
                    rd: 0,
                    rs1: 5,
                    rs2: 29,
                    aq: true,
                    rl: true,
                },
                Instr::Addi {
                    rd: 28,
                    rs1: 28,
                    imm: -1,
                },
            ]);
            let loop_bne = (loop_top as i64) - ((worker.len() * 4) as i64);
            worker.push(Instr::Bne {
                rs1: 28,
                rs2: 0,
                offset: loop_bne,
            });
            // Mark done
            worker.push(Instr::Addi {
                rd: 5,
                rs1: 18,
                imm: 0x18,
            });
            worker.push(Instr::AmoaddD {
                rd: 0,
                rs1: 5,
                rs2: 29,
                aq: true,
                rl: true,
            });
            worker.push(Instr::Csrrs {
                rd: 10,
                rs1: 0,
                csr: CSR_MHARTID,
            });
            let h0_branch_idx = worker.len();
            worker.push(Instr::Beq {
                rs1: 10,
                rs2: 0,
                offset: 8, // +8 skips `wfi` + `j -4` directly into Hart 0 wait loop
            });
            worker.push(Instr::Wfi);
            worker.push(Instr::Jal { rd: 0, offset: -4 });
            // Verify branch target offset cleanly matches (2 instructions skipped = +12? wait: beq=4, wfi=4, jal=4 -> 12!)
            let _ = h0_branch_idx;
            worker[h0_branch_idx] = Instr::Beq {
                rs1: 10,
                rs2: 0,
                offset: 12,
            };

            let wait_done = worker.len() * 4;
            worker.push(Instr::Ld {
                rd: 5,
                rs1: 18,
                offset: 0x18,
            });
            worker.push(Instr::Addi {
                rd: 6,
                rs1: 0,
                imm: 4,
            });
            let wait_bne = (wait_done as i64) - ((worker.len() * 4) as i64);
            worker.push(Instr::Bne {
                rs1: 5,
                rs2: 6,
                offset: wait_bne,
            });
            worker.push(Instr::Ld {
                rd: 10,
                rs1: 18,
                offset: 8,
            });
            worker.push(Instr::Ebreak);

            m.load_flat_binary(DRAM_BASE, &assemble_words(&h0)).unwrap();
            m.load_flat_binary(sec_entry, &assemble_words(&sec)).unwrap();
            m.load_flat_binary(worker_addr, &assemble_words(&worker))
                .unwrap();

            let out = m.run_steps(40_000);
            assert_eq!(
                out.reason,
                StopReason::Exited(MachineExit::Ebreak {
                    hart_id: 0,
                    exit_code: 200
                })
            );
            let locked = m.bus.read_u64(shared_base + 8, BusAccessKind::Load).unwrap();
            let amo = m
                .bus
                .read_u64(shared_base + 0x10, BusAccessKind::Load)
                .unwrap();
            let done = m
                .bus
                .read_u64(shared_base + 0x18, BusAccessKind::Load)
                .unwrap();
            let woken = m
                .bus
                .read_u64(shared_base + 0x20, BusAccessKind::Load)
                .unwrap();
            assert_eq!(locked, 200);
            assert_eq!(amo, 200);
            assert_eq!(done, 4);
            assert_eq!(woken, 3, "all 3 secondary harts woke cleanly via CLINT MMIO MSIP");
            for hid in 0..4 {
                assert_eq!(m.bus.clint.msip_for(hid), 0);
            }
            results.push((locked, amo, woken));
        }
        assert_eq!(results[0], results[1]);
    }

    #[test]
    fn test_soft_tlb_superloop_l1d_mru_dirty_line_switch_writeback_parity() {
        // Reproduce dirty line A -> clean load hit line B -> store line B -> Set-1 eviction:
        // verifies `record_l1d_fast` preserves L1-D dirty bits and L2 writeback parity!
        let code = assemble_words(&[
            // Preload line B (Set 1: x20 + 0x40) clean in L1-D before 2-iteration loop.
            Instr::Ld {
                rd: 10,
                rs1: 20,
                offset: 0x40,
            },
            // Outer loop (x25 = 2 iterations so iter 1 runs inside `try_exec_cached_block` superloop!)
            // 1. Store to line A (Set 0: x20 + 0) -> `mru_l1d_line = A`, `mru_l1d_dirty = true`
            Instr::Sd {
                rs1: 20,
                rs2: 24,
                offset: 0,
            },
            // 2. Clean Load hit on line B (Set 1: x20 + 0x40) -> MUST clear `mru_l1d_dirty` for line B!
            Instr::Ld {
                rd: 11,
                rs1: 20,
                offset: 0x40,
            },
            // 3. Store to line B (Set 1: x20 + 0x40) -> MUST reach `CacheProfiler` and mark line B dirty!
            Instr::Sd {
                rs1: 20,
                rs2: 24,
                offset: 0x40,
            },
            // 4. Touch 4 conflicting Set-1 lines (`x20 + 0x40 + k * 0x1000`, k=1..=4) to evict line B!
            Instr::Add {
                rd: 21,
                rs1: 20,
                rs2: 22,
            }, // x21 = DRAM_BASE + 0x21000
            Instr::Addi {
                rd: 23,
                rs1: 0,
                imm: 4,
            },
            // inner eviction loop (4 ops):
            Instr::Ld {
                rd: 12,
                rs1: 21,
                offset: 0x40,
            },
            Instr::Add {
                rd: 21,
                rs1: 21,
                rs2: 22,
            },
            Instr::Addi {
                rd: 23,
                rs1: 23,
                imm: -1,
            },
            Instr::Bne {
                rs1: 23,
                rs2: 0,
                offset: -12,
            },
            Instr::Addi {
                rd: 25,
                rs1: 25,
                imm: -1,
            },
            // Jump back to outer loop start (PC index 1 vs 11 -> offset = -40)
            Instr::Bne {
                rs1: 25,
                rs2: 0,
                offset: -40,
            },
            Instr::Addi {
                rd: 10,
                rs1: 11,
                imm: 0,
            },
            Instr::Ebreak,
        ]);

        let run_l1d_parity = |enable_dc: bool| -> Machine {
            let mut m = Machine::new(
                MachineConfig::default()
                    .with_dram_size(4 * 1024 * 1024)
                    .with_decode_cache(enable_dc)
                    .with_halt_on_ebreak(true),
            );
            m.load_flat_binary(DRAM_BASE, &code).unwrap();
            m.harts[0].write_gpr(20, DRAM_BASE + 0x2_0000);
            m.harts[0].write_gpr(22, 0x1000);
            m.harts[0].write_gpr(24, 0x5555_6666_7777_8888);
            m.harts[0].write_gpr(25, 2);
            m.bus.cache.reset_stats();
            let out = m.run_steps(500);
            assert!(matches!(out.reason, StopReason::Exited(MachineExit::Ebreak { .. })));
            m
        };

        let m_ref = run_l1d_parity(false);
        let m_dut = run_l1d_parity(true);

        assert_eq!(m_ref.cycles, m_dut.cycles);
        assert_eq!(m_ref.total_instret, m_dut.total_instret);
        assert_eq!(m_ref.harts[0].gpr, m_dut.harts[0].gpr);
        assert_eq!(m_ref.bus.cache.l1i.stats, m_dut.bus.cache.l1i.stats);
        assert_eq!(m_ref.bus.cache.l1d.stats, m_dut.bus.cache.l1d.stats);
        assert_eq!(m_ref.bus.cache.l2.stats, m_dut.bus.cache.l2.stats);
        assert!(m_dut.bus.cache.l1d.stats.writebacks >= 2);
    }

    #[test]
    fn test_sv48_nonleaf_reserved_bits_mode_switch_and_superpage_faults() {
        let mut m = Machine::new(
            MachineConfig::default()
                .with_boot_mode(PrivMode::Supervisor)
                .with_dram_size(8 * 1024 * 1024)
                .with_halt_on_ebreak(true),
        );

        let l3_root = DRAM_BASE + 0x10_000;
        let l2_bad_u = DRAM_BASE + 0x11_000;
        let l1_bad_a = DRAM_BASE + 0x12_000;
        let l0_bad_d = DRAM_BASE + 0x13_000;
        let data_pa = DRAM_BASE + 0x30_000;

        let write_pte = |m: &mut Machine, table_pa: u64, idx: u64, target_pa: u64, flags: u64| {
            let pte = ((target_pa >> 12) << 10) | flags;
            m.bus
                .dram
                .write64((table_pa + idx * 8 - DRAM_BASE) as usize, pte)
                .unwrap();
        };

        // Branch 0 (VPN[3]=0 -> VA 0x0): non-leaf L3 has PTE_U set -> must page-fault!
        write_pte(&mut m, l3_root, 0, l2_bad_u, PTE_V | PTE_U);
        write_pte(&mut m, l2_bad_u, 0, l1_bad_a, PTE_V);
        write_pte(&mut m, l1_bad_a, 0, l0_bad_d, PTE_V);
        write_pte(&mut m, l0_bad_d, 0, data_pa, PTE_V | PTE_R | PTE_W | PTE_A | PTE_D);

        // Branch 1 (VPN[3]=1 -> VA 0x0000_0080_0000_0000): non-leaf L2 has PTE_A set -> must page-fault!
        let l2_b1 = DRAM_BASE + 0x14_000;
        write_pte(&mut m, l3_root, 1, l2_b1, PTE_V);
        write_pte(&mut m, l2_b1, 0, l1_bad_a, PTE_V | PTE_A);

        // Branch 2 (VPN[3]=2 -> VA 0x0000_0100_0000_0000): non-leaf L1 has PTE_D set -> must page-fault!
        let l2_b2 = DRAM_BASE + 0x15_000;
        let l1_b2 = DRAM_BASE + 0x16_000;
        write_pte(&mut m, l3_root, 2, l2_b2, PTE_V);
        write_pte(&mut m, l2_b2, 0, l1_b2, PTE_V);
        write_pte(&mut m, l1_b2, 0, l0_bad_d, PTE_V | PTE_D);

        // Branch 3 (VPN[3]=3 -> VA 0x0000_0180_4000_0000, VPN[2]=1): misaligned 1 GiB gigapage (PPN[1]=1) -> fault!
        let l2_b3 = DRAM_BASE + 0x17_000;
        write_pte(&mut m, l3_root, 3, l2_b3, PTE_V);
        write_pte(
            &mut m,
            l2_b3,
            1,
            DRAM_BASE + 0x20_0000, // misaligned for 1 GiB (bits [29:12] != 0)
            PTE_V | PTE_R | PTE_A,
        );

        let satp_sv48 = (SATP_MODE_SV48 << SATP_MODE_SHIFT) | (root_pa_to_satp(l3_root));
        fn root_pa_to_satp(pa: u64) -> u64 {
            pa >> 12
        }

        for (va, kind, expected) in [
            (0x0000_0000_0000_0000u64, MmuAccessKind::Load, Exception::LoadPageFault),
            (0x0000_0080_0000_0000u64, MmuAccessKind::Store, Exception::StorePageFault),
            (0x0000_0100_0000_0000u64, MmuAccessKind::Fetch, Exception::InstructionPageFault),
            (0x0000_0180_4000_0000u64, MmuAccessKind::Load, Exception::LoadPageFault),
        ] {
            assert_eq!(
                translate_vaddr(&mut m.bus, va, kind, PrivMode::Supervisor, 0, satp_sv48),
                Err(expected)
            );
            assert_eq!(
                peek_translate_vaddr(&m.bus.dram, va, satp_sv48, PrivMode::Supervisor),
                None
            );
        }

        // Inspector must reject all 3 non-leaf D/A/U branches and the misaligned gigapage!
        let report = inspect_sv39_page_table(&m.bus.dram, 0, satp_sv48);
        assert_eq!(report.mode, "Sv48");
        assert_eq!(report.leaf_pte_count, 0);
        assert!(report.mappings.is_empty());

        // Now verify dynamic `Sv39 -> Sv48 -> Sv39` `satp` mode switches under `SoftTlb`!
        let sv39_root = DRAM_BASE + 0x18_000;
        let sv39_l1 = DRAM_BASE + 0x19_000;
        let sv39_l0 = DRAM_BASE + 0x1A_000;
        let sv48_l2_code = DRAM_BASE + 0x1B_000;
        let sv48_l2_hi = DRAM_BASE + 0x1C_000;
        let sv48_l1_hi = DRAM_BASE + 0x1D_000;
        let sv48_l0_hi = DRAM_BASE + 0x1E_000;
        let code_pa = DRAM_BASE + 0x40_000;
        let sv39_data_pa = DRAM_BASE + 0x41_000;
        let sv48_data_pa = DRAM_BASE + 0x42_000;

        let code_va = 0x0000_0000_4000_0000u64;
        let sv39_data_va = 0x0000_0000_4000_1000u64;
        let sv48_hi_va = 0xFFFF_8000_8000_1000u64; // VPN[3]=256, VPN[2]=2, VPN[1]=0, VPN[0]=1

        map_sv39_4k(
            &mut m,
            sv39_root,
            sv39_l1,
            sv39_l0,
            code_va,
            code_pa,
            PTE_R | PTE_X | PTE_A,
        );
        map_sv39_4k(
            &mut m,
            sv39_root,
            sv39_l1,
            sv39_l0,
            sv39_data_va,
            sv39_data_pa,
            PTE_R | PTE_W | PTE_A | PTE_D,
        );

        // Reuse sv39_l1/sv39_l0 as L1/L0 for low code_va in Sv48 (`L3[4]??` No, code_va VPN[3]=0 -> clean L3[10]?? wait L3[0] was bad_u -> clear L3[0]!).
        write_pte(&mut m, l3_root, 0, sv48_l2_code, PTE_V);
        write_pte(&mut m, sv48_l2_code, 1, sv39_l1, PTE_V); // VPN[2]=1 (0x4000_0000) -> sv39_l1 (maps code_va & sv39_data_va!)
        write_pte(&mut m, l3_root, 256, sv48_l2_hi, PTE_V);
        write_pte(&mut m, sv48_l2_hi, 2, sv48_l1_hi, PTE_V);
        write_pte(&mut m, sv48_l1_hi, 0, sv48_l0_hi, PTE_V);
        write_pte(
            &mut m,
            sv48_l0_hi,
            1,
            sv48_data_pa,
            PTE_V | PTE_R | PTE_W | PTE_A | PTE_D,
        );

        m.bus
            .dram
            .write64((sv39_data_pa - DRAM_BASE) as usize, 0x1111_0000_0000_2222)
            .unwrap();
        m.bus
            .dram
            .write64((sv48_data_pa - DRAM_BASE) as usize, 0x3333_4444_5555_6666)
            .unwrap();

        let satp_sv39 = (SATP_MODE_SV39 << SATP_MODE_SHIFT) | (1u64 << 44) | (sv39_root >> 12);
        let satp_sv48_exec = (SATP_MODE_SV48 << SATP_MODE_SHIFT) | (2u64 << 44) | (l3_root >> 12);

        let prog = assemble_words(&[
            // Populate `uDTLB` under Sv39 with `sv39_data_va`
            Instr::Ld {
                rd: 11,
                rs1: 20,
                offset: 0,
            },
            // Switch `satp` to Sv48 (`MODE = 9`) and read canonical high-half VA `0xFFFF_8000_8000_1000`
            Instr::Csrrw {
                rd: 0,
                rs1: 22,
                csr: CSR_SATP,
            },
            Instr::Ld {
                rd: 12,
                rs1: 23,
                offset: 0,
            },
            // Switch back to Sv39 (`MODE = 8`) and verify `sv48_hi_va` fails as non-canonical under Sv39!
            Instr::Csrrw {
                rd: 0,
                rs1: 21,
                csr: CSR_SATP,
            },
            Instr::Add {
                rd: 10,
                rs1: 11,
                rs2: 12,
            },
            Instr::Ebreak,
        ]);

        let run_switch = |enable_dc: bool| -> Machine {
            let mut m_run = m.clone();
            m_run.config.enable_decode_cache = enable_dc;
            m_run.decode_cache.set_enabled(enable_dc);
            m_run.load_flat_binary(code_pa, &prog).unwrap();
            m_run.harts[0].csrs.satp = satp_sv39;
            m_run.harts[0].pc = code_va;
            m_run.harts[0].write_gpr(20, sv39_data_va);
            m_run.harts[0].write_gpr(21, satp_sv39);
            m_run.harts[0].write_gpr(22, satp_sv48_exec);
            m_run.harts[0].write_gpr(23, sv48_hi_va);
            m_run.bus.cache.reset_stats();
            let out = m_run.run_steps(200);
            assert!(matches!(out.reason, StopReason::Exited(MachineExit::Ebreak { .. })));
            m_run
        };

        let m_u = run_switch(false);
        let m_c = run_switch(true);
        assert_eq!(m_u.harts[0].gpr, m_c.harts[0].gpr);
        assert_eq!(m_u.cycles, m_c.cycles);
        assert_eq!(m_c.harts[0].read_gpr(10), 0x4444_4444_5555_8888);
    }

    #[test]
    fn test_intensive_rva23_b_sstc_sv48_softtlb_fused_superloop_lockstep() {
        // High-half Sv48 workload exercising all 4 macro-op fusions, Zba/Zbb/Zbs/Zicond,
        // `sfence.vma`, and live `Sstc` `stimecmp` timer interrupts inside `run_steps`!
        let high_code_va = 0xFFFF_8000_8000_0000u64;
        let high_trap_va = 0xFFFF_8000_8000_0400u64;
        let high_data_va = 0xFFFF_8000_8000_1000u64;

        let main_prog = assemble_words(&[
            // Program `stvec` and `stimecmp = 120`, enable `sie.STIE` and `sstatus.SIE`
            Instr::Csrrw {
                rd: 0,
                rs1: 20, // high_trap_va
                csr: CSR_STVEC,
            },
            Instr::Csrrw {
                rd: 0,
                rs1: 21, // 120
                csr: CSR_STIMECMP,
            },
            Instr::Addi {
                rd: 5,
                rs1: 0,
                imm: MIE_STIE as i64,
            },
            Instr::Csrrs {
                rd: 0,
                rs1: 5,
                csr: CSR_SIE,
            },
            Instr::Csrrsi {
                rd: 0,
                zimm: STATUS_SIE as u8,
                csr: CSR_SSTATUS,
            },
            // `AuipcAddi`: x5 = PC(0xFFFF_8000_8000_0014) + (0x1000 - 0x14) = high_data_va
            Instr::Auipc { rd: 5, imm: 0x1000 },
            Instr::Addi {
                rd: 5,
                rs1: 5,
                imm: -0x14,
            },
            Instr::Addi {
                rd: 8, // loop counter = 160 iterations
                rs1: 0,
                imm: 160,
            },
            Instr::Addi {
                rd: 10, // acc
                rs1: 0,
                imm: 1,
            },
            // Loop start (PC offset = 36):
            // `LiConst`: x6 = 0x1234_5000 + 0x678
            Instr::Lui {
                rd: 6,
                imm: 0x1234_5000,
            },
            Instr::Addi {
                rd: 6,
                rs1: 6,
                imm: 0x678,
            },
            // RVA23 Zba + Zbb + Zbs + Zicond sequence
            Instr::Sh3addUw {
                rd: 7,
                rs1: 8,
                rs2: 6,
            },
            Instr::Rev8 { rd: 7, rs1: 7 },
            Instr::OrcB { rd: 9, rs1: 7 },
            Instr::Cpopw { rd: 9, rs1: 9 },
            Instr::Rolw {
                rd: 7,
                rs1: 7,
                rs2: 9,
            },
            Instr::Bseti {
                rd: 7,
                rs1: 7,
                shamt: 17,
            },
            Instr::Binvi {
                rd: 7,
                rs1: 7,
                shamt: 63,
            },
            Instr::Bext {
                rd: 11,
                rs1: 7,
                rs2: 9,
            },
            Instr::CzeroEqz {
                rd: 12,
                rs1: 7,
                rs2: 11,
            },
            Instr::CzeroNez {
                rd: 13,
                rs1: 6,
                rs2: 11,
            },
            Instr::Or {
                rd: 12,
                rs1: 12,
                rs2: 13,
            },
            // `ShiftLeftAdd`: x14 = (x11 << 3) + x5 (address inside high_data_va!)
            Instr::Slli {
                rd: 14,
                rs1: 11,
                shamt: 3,
            },
            Instr::Add {
                rd: 14,
                rs1: 14,
                rs2: 5,
            },
            Instr::Sd {
                rs1: 14,
                rs2: 12,
                offset: 0,
            },
            Instr::Ld {
                rd: 15,
                rs1: 14,
                offset: 0,
            },
            Instr::Xor {
                rd: 10,
                rs1: 10,
                rs2: 15,
            },
            // `AddiBranchZero` (`bnez`): jump from index 28 back to loop start index 9 (`-19 * 4 = -76` bytes)
            Instr::Addi {
                rd: 8,
                rs1: 8,
                imm: -1,
            },
            Instr::Bne {
                rs1: 8,
                rs2: 0,
                offset: -76,
            },
            Instr::Ebreak,
        ]);

        let trap_handler = assemble_words(&[
            // Increment IRQ counter at high_data_va + 0x100 and disarm stimecmp = -1
            Instr::Addi {
                rd: 6,
                rs1: 0,
                imm: -1,
            },
            Instr::Csrrw {
                rd: 0,
                rs1: 6,
                csr: CSR_STIMECMP,
            },
            Instr::Ld {
                rd: 7,
                rs1: 5,
                offset: 0x100,
            },
            Instr::Addi {
                rd: 7,
                rs1: 7,
                imm: 1,
            },
            Instr::Sd {
                rs1: 5,
                rs2: 7,
                offset: 0x100,
            },
            Instr::SfenceVma { rs1: 0, rs2: 0 },
            Instr::Sret,
        ]);

        let run_case = |enable_dc: bool| -> Machine {
            let mut m = Machine::new(
                MachineConfig::default()
                    .with_boot_mode(PrivMode::Supervisor)
                    .with_dram_size(8 * 1024 * 1024)
                    .with_decode_cache(enable_dc)
                    .with_halt_on_ebreak(true),
            );
            let l3 = DRAM_BASE + 0x10_000;
            let l2 = DRAM_BASE + 0x11_000;
            let l1 = DRAM_BASE + 0x12_000;
            let l0 = DRAM_BASE + 0x13_000;
            let code_pa = DRAM_BASE + 0x40_000;
            let data_pa = DRAM_BASE + 0x41_000;

            let write_pte = |m: &mut Machine, table: u64, idx: u64, pa: u64, flags: u64| {
                let pte = ((pa >> 12) << 10) | flags;
                m.bus
                    .dram
                    .write64((table + idx * 8 - DRAM_BASE) as usize, pte)
                    .unwrap();
            };
            write_pte(&mut m, l3, 256, l2, PTE_V);
            write_pte(&mut m, l2, 2, l1, PTE_V);
            write_pte(&mut m, l1, 0, l0, PTE_V);
            write_pte(&mut m, l0, 0, code_pa, PTE_V | PTE_R | PTE_X | PTE_A);
            write_pte(&mut m, l0, 1, data_pa, PTE_V | PTE_R | PTE_W | PTE_A | PTE_D);

            m.load_flat_binary(code_pa, &main_prog).unwrap();
            m.load_flat_binary(code_pa + 0x400, &trap_handler).unwrap();

            m.harts[0].csrs.satp =
                (SATP_MODE_SV48 << SATP_MODE_SHIFT) | (5u64 << 44) | (l3 >> 12);
            m.harts[0].csrs.menvcfg = MENVCFG_STCE;
            m.harts[0].pc = high_code_va;
            m.harts[0].write_gpr(20, high_trap_va);
            m.harts[0].write_gpr(21, 120);
            m.bus.cache.reset_stats();

            let out = m.run_steps(20_000);
            assert!(matches!(out.reason, StopReason::Exited(MachineExit::Ebreak { .. })));
            m
        };

        let m_ref = run_case(false);
        let m_dut = run_case(true);

        assert_eq!(m_ref.cycles, m_dut.cycles);
        assert_eq!(m_ref.total_instret, m_dut.total_instret);
        assert_eq!(m_ref.harts[0].gpr, m_dut.harts[0].gpr);
        assert_eq!(m_ref.harts[0].csrs, m_dut.harts[0].csrs);
        assert_eq!(m_ref.bus.dram.as_slice(), m_dut.bus.dram.as_slice());
        assert_eq!(m_ref.bus.cache.tlb.stats, m_dut.bus.cache.tlb.stats);
        assert_eq!(m_ref.bus.cache.l1i.stats, m_dut.bus.cache.l1i.stats);
        assert_eq!(m_ref.bus.cache.l1d.stats, m_dut.bus.cache.l1d.stats);
        assert_eq!(m_ref.bus.cache.l2.stats, m_dut.bus.cache.l2.stats);
        assert_eq!(m_dut.harts[0].read_gpr(5), high_data_va);
        assert_eq!(
            m_dut.bus.dram.read64(0x41_100).unwrap(),
            1,
            "Sstc S-timer IRQ must have fired once inside Sv48 superloop"
        );
        assert!(m_dut.decode_cache.fused_pairs_executed() > 300);
    }
}
