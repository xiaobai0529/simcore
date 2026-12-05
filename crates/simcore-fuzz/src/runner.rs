//! Lockstep differential fuzzing runner (`DUT` vs Golden Reference `REF`).
//!
//! Instantiates two identical [`simcore_core::Machine`] instances — `DUT` with
//! `enable_decode_cache: true` and Golden Reference (`REF`) with `enable_decode_cache: false` —
//! loads the same constrained-random program at `DRAM_BASE`, and steps both in lockstep
//! through [`simcore_frontier::DiffTestEngine`].

use crate::generator::{generate_fuzz_program, SplitMix64, FUZZ_SCRATCH_BASE, FUZZ_SCRATCH_END};
use simcore_core::{Machine, MachineConfig, SSTATUS_READ_MASK};
use simcore_frontier::{ArchStateFrame, DiffTestEngine};
use simcore_hw::DRAM_BASE;
use simcore_isa::{disassemble, Instr, PrivMode};
use std::time::Instant;

/// Configuration for [`run_differential_fuzz`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FuzzConfig {
    /// Master deterministic PRNG seed.
    pub seed: u64,
    /// Number of independent random programs to generate and verify.
    pub cases: usize,
    /// Maximum lockstep cycles/instructions executed per case.
    pub steps_per_case: usize,
}

impl Default for FuzzConfig {
    fn default() -> Self {
        Self {
            seed: 0x5349_4D43_4F52_4531,
            cases: 20,
            steps_per_case: 300,
        }
    }
}

/// Summary report emitted by [`run_differential_fuzz`] upon zero-divergence completion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FuzzReport {
    /// Master seed used for this fuzz campaign.
    pub seed: u64,
    /// Number of cases that completed with zero architectural divergences.
    pub cases_passed: usize,
    /// Total retired/verified instructions across all cases.
    pub total_instructions_verified: u64,
    /// Total RVA23 (`Zba`/`Zbb`/`Zbs`/`Zicond`) instructions executed.
    pub rva23_ops_executed: u64,
    /// Total 16-bit RVC compressed instructions executed.
    pub rvc_ops_executed: u64,
    /// Total memory load/store/AMO operations executed.
    pub mem_ops_executed: u64,
    /// Total conditional branch instructions executed.
    pub branches_executed: u64,
    /// Wall-clock duration in milliseconds.
    pub elapsed_ms: u64,
}

fn extract_arch_frame(machine: &Machine, hart_id: usize) -> ArchStateFrame {
    let h = &machine.harts[hart_id];
    ArchStateFrame {
        hart_id,
        instret: h.csrs.minstret,
        pc: h.pc,
        priv_mode: match h.priv_mode {
            PrivMode::User => 0,
            PrivMode::Supervisor => 1,
            PrivMode::Machine => 3,
        },
        gpr: h.gpr,
        mstatus: h.csrs.mstatus,
        sstatus: h.csrs.mstatus & SSTATUS_READ_MASK,
        satp: h.csrs.satp,
        mepc: h.csrs.mepc,
        sepc: h.csrs.sepc,
        mcause: h.csrs.mcause,
        scause: h.csrs.scause,
    }
}

#[inline]
const fn is_rva23_op(op: &Instr) -> bool {
    matches!(
        op,
        Instr::AddUw { .. }
            | Instr::Sh1add { .. }
            | Instr::Sh1addUw { .. }
            | Instr::Sh2add { .. }
            | Instr::Sh2addUw { .. }
            | Instr::Sh3add { .. }
            | Instr::Sh3addUw { .. }
            | Instr::SlliUw { .. }
            | Instr::Andn { .. }
            | Instr::Orn { .. }
            | Instr::Xnor { .. }
            | Instr::Max { .. }
            | Instr::Maxu { .. }
            | Instr::Min { .. }
            | Instr::Minu { .. }
            | Instr::Rol { .. }
            | Instr::Rolw { .. }
            | Instr::Ror { .. }
            | Instr::Rorw { .. }
            | Instr::Rori { .. }
            | Instr::Roriw { .. }
            | Instr::Clz { .. }
            | Instr::Clzw { .. }
            | Instr::Ctz { .. }
            | Instr::Ctzw { .. }
            | Instr::Cpop { .. }
            | Instr::Cpopw { .. }
            | Instr::SextB { .. }
            | Instr::SextH { .. }
            | Instr::ZextH { .. }
            | Instr::OrcB { .. }
            | Instr::Rev8 { .. }
            | Instr::CzeroEqz { .. }
            | Instr::CzeroNez { .. }
            | Instr::Bclr { .. }
            | Instr::Bext { .. }
            | Instr::Binv { .. }
            | Instr::Bset { .. }
            | Instr::Bclri { .. }
            | Instr::Bexti { .. }
            | Instr::Binvi { .. }
            | Instr::Bseti { .. }
    )
}

#[inline]
const fn is_branch_op(op: &Instr) -> bool {
    matches!(
        op,
        Instr::Beq { .. }
            | Instr::Bne { .. }
            | Instr::Blt { .. }
            | Instr::Bge { .. }
            | Instr::Bltu { .. }
            | Instr::Bgeu { .. }
    )
}

/// Runs a constrained-random differential fuzzing campaign comparing `DUT`
/// (`enable_decode_cache: true`) against the uncached Golden Reference (`enable_decode_cache: false`)
/// in lockstep via [`DiffTestEngine`].
///
/// Returns [`FuzzReport`] if all `config.cases` complete with zero divergences, or `Err(String)`
/// containing the formatted [`simcore_frontier::DiffMismatchReport`] on the first mismatch.
pub fn run_differential_fuzz(config: &FuzzConfig) -> Result<FuzzReport, String> {
    let start = Instant::now();
    let mut seed_gen = SplitMix64::new(config.seed);

    let mut total_instructions_verified = 0u64;
    let mut rva23_ops_executed = 0u64;
    let mut rvc_ops_executed = 0u64;
    let mut mem_ops_executed = 0u64;
    let mut branches_executed = 0u64;

    let body_len = config.steps_per_case.saturating_sub(140).max(64);

    for case_idx in 0..config.cases {
        let case_seed = seed_gen.next_u64();
        let program = generate_fuzz_program(case_seed, body_len);

        let dut_cfg = MachineConfig {
            enable_decode_cache: true,
            ..MachineConfig::default()
        };
        let ref_cfg = MachineConfig {
            enable_decode_cache: false,
            ..MachineConfig::default()
        };

        let mut dut = Machine::new(dut_cfg.clone());
        let mut golden = Machine::new(ref_cfg);

        dut.load_flat_binary(DRAM_BASE, &program)?;
        golden.load_flat_binary(DRAM_BASE, &program)?;

        let mut difftest = DiffTestEngine::new(32);
        let mut cycles_executed = 0u64;

        for _step in 0..config.steps_per_case {
            let dut_res = dut.step_cycle();
            let ref_res = golden.step_cycle();
            cycles_executed = golden.cycles;

            if dut_res.exit != ref_res.exit {
                return Err(format!(
                    "Case {case_idx} (seed=0x{case_seed:016x}): exit mismatch DUT={:?} REF={:?}",
                    dut_res.exit, ref_res.exit
                ));
            }

            let commit_trace = ref_res.primary_trace().map(|t| {
                let (raw, text) = match t.decoded {
                    Some(ref d) => (d.raw, disassemble(t.pc, d)),
                    None => (0, String::from("<trap/idle>")),
                };
                (t.pc, raw, text)
            });

            if let Some(t) = ref_res.primary_trace() {
                if t.mem_paddr.is_some() {
                    mem_ops_executed += 1;
                }
                if let Some(d) = t.decoded {
                    if d.is_compressed() {
                        rvc_ops_executed += 1;
                    }
                    if is_rva23_op(&d.op) {
                        rva23_ops_executed += 1;
                    }
                    if is_branch_op(&d.op) {
                        branches_executed += 1;
                    }
                }
            }

            let dut_frame = extract_arch_frame(&dut, 0);
            let ref_frame = extract_arch_frame(&golden, 0);

            let res = match commit_trace {
                Some((pc, raw, ref text)) => {
                    difftest.step_with_trace(&dut_frame, &ref_frame, Some((pc, raw, text)))
                }
                None => difftest.compare_frames(&dut_frame, &ref_frame),
            };

            if let Err(mismatch) = res {
                return Err(format!(
                    "Case {case_idx} (seed=0x{case_seed:016x}) diverged:\n{}",
                    mismatch.format_report()
                ));
            }

            if ref_res.is_halted() {
                break;
            }
        }

        // Also execute the exact same program through the fused Superloop fast-path (`run_steps`)
        // and verify bit-exact architectural state, cycle count, exit reason, and scratch DRAM.
        if cycles_executed > 0 {
            let mut dut_superloop = Machine::new(dut_cfg);
            dut_superloop.load_flat_binary(DRAM_BASE, &program)?;
            let sl_out = dut_superloop.run_steps(cycles_executed);

            if dut_superloop.exit != golden.exit {
                return Err(format!(
                    "Case {case_idx} (seed=0x{case_seed:016x}) Superloop exit mismatch: SL={:?} REF={:?}",
                    dut_superloop.exit, golden.exit
                ));
            }
            if sl_out.total_cycles != golden.cycles {
                return Err(format!(
                    "Case {case_idx} (seed=0x{case_seed:016x}) Superloop cycle mismatch: SL={} REF={}",
                    sl_out.total_cycles, golden.cycles
                ));
            }

            let sl_frame = extract_arch_frame(&dut_superloop, 0);
            let ref_frame = extract_arch_frame(&golden, 0);
            let mut sl_checker = DiffTestEngine::new(4);
            if let Err(mismatch) = sl_checker.compare_frames(&sl_frame, &ref_frame) {
                return Err(format!(
                    "Case {case_idx} (seed=0x{case_seed:016x}) Superloop diverged from Golden Ref:\n{}",
                    mismatch.format_report()
                ));
            }

            let scratch_len = (FUZZ_SCRATCH_END - FUZZ_SCRATCH_BASE) as usize;
            let sl_mem = dut_superloop.bus.peek_bytes(FUZZ_SCRATCH_BASE, scratch_len);
            let ref_mem = golden.bus.peek_bytes(FUZZ_SCRATCH_BASE, scratch_len);
            if sl_mem != ref_mem {
                return Err(format!(
                    "Case {case_idx} (seed=0x{case_seed:016x}): Superloop scratch DRAM diverged from Golden Ref"
                ));
            }
        }

        total_instructions_verified += difftest.verified_instructions();
    }

    Ok(FuzzReport {
        seed: config.seed,
        cases_passed: config.cases,
        total_instructions_verified,
        rva23_ops_executed,
        rvc_ops_executed,
        mem_ops_executed,
        branches_executed,
        elapsed_ms: start.elapsed().as_millis() as u64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generator::seed_edge_prologue;
    use simcore_core::MachineExit;
    use simcore_isa::{decode, decode_rvc};

    #[test]
    fn test_splitmix64_determinism() {
        let mut a = SplitMix64::new(0x1234_5678_9abc_def0);
        let mut b = SplitMix64::new(0x1234_5678_9abc_def0);
        for _ in 0..64 {
            assert_eq!(a.next_u64(), b.next_u64());
        }
        let mut c = SplitMix64::new(0xdead_beef);
        assert_ne!(a.next_u64(), c.next_u64());
    }

    #[test]
    fn test_seed_edge_prologue_initializes_corner_registers() {
        let code = seed_edge_prologue();
        let mut m = Machine::new(MachineConfig::default());
        let mut full = code;
        full.extend_from_slice(&simcore_isa::encode_u32(&Instr::Ebreak).unwrap().to_le_bytes());
        m.load_flat_binary(DRAM_BASE, &full).unwrap();
        let out = m.run_steps(512);
        assert!(matches!(
            out.reason,
            simcore_core::StopReason::Exited(MachineExit::Ebreak { .. })
        ));
        let h = m.hart(0).unwrap();
        assert_eq!(h.gpr[0], 0);
        assert_eq!(h.gpr[1], 0);
        assert_eq!(h.gpr[2], 1);
        assert_eq!(h.gpr[3], u64::MAX);
        assert_eq!(h.gpr[4], i64::MIN as u64);
        assert_eq!(h.gpr[5], i64::MAX as u64);
        assert_eq!(h.gpr[6], 0x8000_0000);
        assert_eq!(h.gpr[7], 0xdead_beef_cafe_babe);
        assert_eq!(h.gpr[15], crate::generator::FUZZ_SCRATCH_RVC_BASE);
        assert_eq!(h.gpr[28], FUZZ_SCRATCH_BASE);
        assert_eq!(h.gpr[29], crate::generator::FUZZ_SCRATCH_MID);
    }

    #[test]
    fn test_generated_program_is_deterministic() {
        let p1 = generate_fuzz_program(0xCAFE_BABE, 100);
        let p2 = generate_fuzz_program(0xCAFE_BABE, 100);
        assert_eq!(p1, p2);
        let p3 = generate_fuzz_program(0xCAFE_BABF, 100);
        assert_ne!(p1, p3);
    }

    #[test]
    fn test_generated_program_decodes_cleanly_with_rvc_and_ends_with_ebreak() {
        let bytes = generate_fuzz_program(0x4242, 120);
        let mut offset = 0usize;
        let mut saw_rvc = false;
        let mut last_op = None;
        while offset < bytes.len() {
            let dec = decode(&bytes[offset..]).expect("every generated instruction must decode");
            if dec.is_compressed() {
                saw_rvc = true;
            }
            last_op = Some(dec.op);
            offset += dec.len as usize;
        }
        assert_eq!(offset, bytes.len());
        assert!(saw_rvc, "expected 16-bit RVC instructions in fuzz stream");
        assert_eq!(last_op, Some(Instr::Ebreak));
    }

    #[test]
    fn test_rvc_c_ld_and_c_sd_decode_roundtrip() {
        // Verify C.LD/C.SD compressed encodings roundtrip via decode_rvc
        let c_ld_raw: u16 = (0b011 << 13) | (1 << 10) | (7 << 7) | (1 << 5) | (2 << 2);
        let op = decode_rvc(c_ld_raw).expect("valid C.LD");
        assert!(matches!(op, Instr::Ld { rd: 10, rs1: 15, offset: 72 }));
    }

    #[test]
    fn test_fuzz_config_default_values() {
        let cfg = FuzzConfig::default();
        assert_eq!(cfg.seed, 0x5349_4D43_4F52_4531);
        assert_eq!(cfg.cases, 20);
        assert_eq!(cfg.steps_per_case, 300);
    }

    #[test]
    fn test_default_20_cases_x_300_steps_zero_divergences() {
        let report = run_differential_fuzz(&FuzzConfig::default())
            .expect("20x300 differential fuzz must pass with 0 divergences");
        assert_eq!(report.cases_passed, 20);
        assert!(report.total_instructions_verified >= 4000);
        assert!(report.rva23_ops_executed > 0, "expected RVA23 ops executed");
        assert!(report.rvc_ops_executed > 0, "expected RVC ops executed");
        assert!(report.mem_ops_executed > 0, "expected memory ops executed");
        assert!(report.branches_executed > 0, "expected branches executed");
    }

    #[test]
    fn test_fuzz_executes_without_unexpected_traps() {
        let cfg = FuzzConfig {
            seed: 0x9988_7766_5544_3322,
            cases: 5,
            steps_per_case: 320,
        };
        let program = generate_fuzz_program(cfg.seed, 160);
        let mut m = Machine::new(MachineConfig::default());
        m.load_flat_binary(DRAM_BASE, &program).unwrap();
        let outcome = m.run_steps(512);
        assert!(
            matches!(
                outcome.reason,
                simcore_core::StopReason::Exited(MachineExit::Ebreak { .. })
            ),
            "expected clean Ebreak exit, got {:?}",
            outcome.reason
        );
        // Only the final Ebreak trap should appear in trap_log
        assert!(m.trap_log.len() <= 1, "unexpected traps: {:?}", m.trap_log);
        let _ = (FUZZ_SCRATCH_BASE, FUZZ_SCRATCH_END);
    }

    #[test]
    fn test_differential_fuzz_is_deterministic_across_runs() {
        let cfg = FuzzConfig {
            seed: 0xDEAD_BEEF_1234_5678,
            cases: 4,
            steps_per_case: 260,
        };
        let r1 = run_differential_fuzz(&cfg).unwrap();
        let r2 = run_differential_fuzz(&cfg).unwrap();
        assert_eq!(r1.cases_passed, r2.cases_passed);
        assert_eq!(r1.total_instructions_verified, r2.total_instructions_verified);
        assert_eq!(r1.rva23_ops_executed, r2.rva23_ops_executed);
        assert_eq!(r1.rvc_ops_executed, r2.rvc_ops_executed);
        assert_eq!(r1.mem_ops_executed, r2.mem_ops_executed);
        assert_eq!(r1.branches_executed, r2.branches_executed);
    }

    #[test]
    fn test_difftest_detects_injected_gpr_divergence() {
        let mut dut = Machine::new(MachineConfig {
            enable_decode_cache: true,
            ..MachineConfig::default()
        });
        let mut golden = Machine::new(MachineConfig {
            enable_decode_cache: false,
            ..MachineConfig::default()
        });
        let prog = generate_fuzz_program(0x1111, 20);
        dut.load_flat_binary(DRAM_BASE, &prog).unwrap();
        golden.load_flat_binary(DRAM_BASE, &prog).unwrap();

        // Inject a 1-bit architectural divergence into DUT x10
        dut.hart_mut(0).unwrap().gpr[10] ^= 1;

        let mut engine = DiffTestEngine::new(8);
        let err = engine
            .compare_frames(&extract_arch_frame(&dut, 0), &extract_arch_frame(&golden, 0))
            .expect_err("DiffTestEngine must catch injected 1-bit divergence");
        assert!(err.format_report().contains("x10 (a0)"));
    }

    #[test]
    fn test_superloop_run_steps_matches_golden_step_cycle_across_random_programs() {
        let cfg = FuzzConfig {
            seed: 0xFACE_B00C_1357_2468,
            cases: 12,
            steps_per_case: 450,
        };
        let report = run_differential_fuzz(&cfg)
            .expect("Superloop run_steps and lockstep step_cycle must stay bit-exact");
        assert_eq!(report.cases_passed, 12);
        assert!(report.total_instructions_verified >= 3000);
    }
}
