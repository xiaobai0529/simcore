//! XiangShan / NEMU-Style `DiffTest` Lockstep Architectural Cosimulation Engine.
//!
//! Compares an optimized/accelerated Device Under Test (DUT — e.g. Basic-Block Decode Cache,
//! fast-path SoftTLB, or SBI accelerator) instruction-by-instruction against a golden
//! reference architectural model (`REF`). Immediately halts and emits a hex-level
//! [`DiffMismatchReport`] with trailing retired instruction trace on the very first
//! single-bit architectural divergence, or certifies `100% Lockstep Equivalence`.

use std::collections::{BTreeSet, VecDeque};
use std::fmt;

/// Standard RISC-V RV64 ABI names for general-purpose registers `x0..x31`.
pub const RV64_GPR_ABI_NAMES: [&str; 32] = [
    "zero", "ra", "sp", "gp", "tp", "t0", "t1", "t2", "s0", "s1", "a0", "a1", "a2", "a3", "a4",
    "a5", "a6", "a7", "s2", "s3", "s4", "s5", "s6", "s7", "s8", "s9", "s10", "s11", "t3", "t4",
    "t5", "t6",
];

/// Complete architectural state frame captured at an instruction commit boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchStateFrame {
    /// Hardware thread (Hart) identifier.
    pub hart_id: usize,
    /// Architectural retired instruction count (`minstret` / commit sequence).
    pub instret: u64,
    /// Next architectural program counter (`pc`) after instruction commit/trap entry.
    pub pc: u64,
    /// Encoded privilege mode (`0` = U-Mode, `1` = S-Mode, `3` = M-Mode).
    pub priv_mode: u8,
    /// Architectural general-purpose registers `x0..x31`.
    pub gpr: [u64; 32],
    /// Machine status register (`0x300`).
    pub mstatus: u64,
    /// Supervisor status register (`0x100`).
    pub sstatus: u64,
    /// Supervisor address translation and protection register (`0x180`).
    pub satp: u64,
    /// Machine exception program counter (`0x341`).
    pub mepc: u64,
    /// Supervisor exception program counter (`0x141`).
    pub sepc: u64,
    /// Machine trap cause register (`0x342`).
    pub mcause: u64,
    /// Supervisor trap cause register (`0x142`).
    pub scause: u64,
}

impl Default for ArchStateFrame {
    fn default() -> Self {
        Self {
            hart_id: 0,
            instret: 0,
            pc: 0x8000_0000,
            priv_mode: 3, // Machine mode reset state
            gpr: [0; 32],
            mstatus: 0,
            sstatus: 0,
            satp: 0,
            mepc: 0,
            sepc: 0,
            mcause: 0,
            scause: 0,
        }
    }
}

/// Retired instruction record retained in the `DiffTest` trailing trace ring buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetiredTraceEntry {
    /// Hart identifier that retired the instruction.
    pub hart_id: usize,
    /// Retired instruction counter (`instret`) at commit.
    pub instret: u64,
    /// Architectural PC where the instruction was fetched (or post-commit PC if omitted).
    pub pc: u64,
    /// Raw 16/32-bit machine encoding (`0` if not supplied).
    pub raw_inst: u32,
    /// Human-readable disassembly or annotation.
    pub disasm: String,
}

/// Single architectural register or CSR divergence between golden `REF` and `DUT`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldDiff {
    /// Architectural register or CSR name (e.g. `"pc"`, `"x10 (a0)"`, `"satp"`).
    pub field_name: String,
    /// Golden reference (`REF`) expected 64-bit value.
    pub expected: u64,
    /// Device Under Test (`DUT`) actual 64-bit value.
    pub actual: u64,
    /// Bitwise XOR difference (`expected ^ actual`).
    pub xor_mask: u64,
}

impl FieldDiff {
    /// Number of differing bits (`popcount(expected ^ actual)`), ideal for spotting 1-bit bugs.
    pub fn flipped_bits(&self) -> u32 {
        self.xor_mask.count_ones()
    }
}

/// Detailed diagnostic report emitted immediately upon the first architectural mismatch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffMismatchReport {
    /// Hart ID where divergence occurred.
    pub hart_id: usize,
    /// Exact retired instruction sequence number (`instret`) of divergence.
    pub instret: u64,
    /// Instruction fetch PC of the diverging commit, if provided.
    pub commit_pc: Option<u64>,
    /// Golden reference next `pc`.
    pub expected_pc: u64,
    /// DUT actual next `pc`.
    pub actual_pc: u64,
    /// Non-empty list of all architectural state fields that diverged at this commit.
    pub diffs: Vec<FieldDiff>,
    /// Chronological ring-buffer dump of the most recently retired instructions up to divergence.
    pub trailing_trace: Vec<RetiredTraceEntry>,
}

impl DiffMismatchReport {
    /// Renders a human-readable XiangShan/NEMU-style cosimulation failure report.
    pub fn format_report(&self) -> String {
        use std::fmt::Write;
        let mut out = String::new();
        let _ = writeln!(
            out,
            "=== [DiffTest] ARCHITECTURAL DIVERGENCE DETECTED (hart={}, instret={}) ===",
            self.hart_id, self.instret
        );
        if let Some(cpc) = self.commit_pc {
            let _ = writeln!(out, "Commit PC   : 0x{cpc:016x}");
        }
        let _ = writeln!(
            out,
            "Next PC     : expected=0x{:016x}  actual=0x{:016x}",
            self.expected_pc, self.actual_pc
        );
        let _ = writeln!(out, "--- State Diffs ({}) ---", self.diffs.len());
        for d in &self.diffs {
            let _ = writeln!(
                out,
                "  {:<12} expected=0x{:016x}  actual=0x{:016x}  xor=0x{:016x} ({} bit(s))",
                d.field_name,
                d.expected,
                d.actual,
                d.xor_mask,
                d.flipped_bits()
            );
        }
        if !self.trailing_trace.is_empty() {
            let _ = writeln!(
                out,
                "--- Trailing Retired Instruction Ring Buffer ({} entries) ---",
                self.trailing_trace.len()
            );
            for t in &self.trailing_trace {
                let _ = writeln!(
                    out,
                    "  [hart {} | #{:<6}] 0x{:016x}: ({:08x}) {}",
                    t.hart_id, t.instret, t.pc, t.raw_inst, t.disasm
                );
            }
        }
        out
    }
}

impl fmt::Display for DiffMismatchReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.format_report())
    }
}

/// Formal summary certifying zero divergences across a completed cosimulation run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EquivalenceCertificate {
    /// Total instructions verified in lockstep with zero divergence.
    pub verified_instructions: u64,
    /// Distinct hardware threads (`hart_id`) verified.
    pub harts_verified: usize,
    /// Final verified architectural PC, if at least one instruction retired.
    pub final_pc: Option<u64>,
    /// Human-readable certification banner (`100% Lockstep Equivalence across N instructions`).
    pub banner: String,
}

impl fmt::Display for EquivalenceCertificate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.banner)
    }
}

/// XiangShan/NEMU-style lockstep architectural cosimulation engine.
#[derive(Debug, Clone)]
pub struct DiffTestEngine {
    ring_capacity: usize,
    trace_ring: VecDeque<RetiredTraceEntry>,
    verified_instructions: u64,
    observed_harts: BTreeSet<usize>,
    last_pc: Option<u64>,
    first_mismatch: Option<DiffMismatchReport>,
    /// Optional one-shot GPR exemption for non-deterministic MMIO peripheral reads (e.g. `mtime`).
    exempt_gpr_once: Option<u8>,
}

impl DiffTestEngine {
    /// Creates a new [`DiffTestEngine`] retaining up to `ring_capacity` trailing instructions.
    pub fn new(ring_capacity: usize) -> Self {
        Self {
            ring_capacity: ring_capacity.max(1),
            trace_ring: VecDeque::with_capacity(ring_capacity.max(1)),
            verified_instructions: 0,
            observed_harts: BTreeSet::new(),
            last_pc: None,
            first_mismatch: None,
            exempt_gpr_once: None,
        }
    }

    /// Exempts a single destination GPR (`x1..x31`) on the very next commit (NEMU `difftest_skip_ref`
    /// idiom when reading asynchronous MMIO registers whose value is synchronized into REF).
    /// Note: `x0` (`zero`) is never exempted because RV64 hardwires `x0 == 0`.
    pub fn skip_gpr_diff_once(&mut self, rd: u8) {
        if rd > 0 && rd < 32 {
            self.exempt_gpr_once = Some(rd);
        }
    }

    /// Compares `dut` against `ref_model` at a single retired instruction commit boundary,
    /// recording optional `(commit_pc, raw_inst, disasm)` metadata in the trailing ring buffer.
    pub fn step_with_trace(
        &mut self,
        dut: &ArchStateFrame,
        ref_model: &ArchStateFrame,
        commit_trace: Option<(u64, u32, &str)>,
    ) -> Result<(), DiffMismatchReport> {
        if let Some(existing) = &self.first_mismatch {
            return Err(existing.clone());
        }

        let (commit_pc, raw_inst, disasm) = match commit_trace {
            Some((cpc, raw, text)) => (Some(cpc), raw, text.to_string()),
            None => (None, 0, String::from("<commit>")),
        };

        if self.trace_ring.len() == self.ring_capacity {
            self.trace_ring.pop_front();
        }
        self.trace_ring.push_back(RetiredTraceEntry {
            hart_id: ref_model.hart_id,
            instret: ref_model.instret,
            pc: commit_pc.unwrap_or(ref_model.pc),
            raw_inst,
            disasm,
        });

        let exempt_gpr = self.exempt_gpr_once.take();
        let mut diffs = Vec::new();

        Self::check_u64(&mut diffs, "hart_id", ref_model.hart_id as u64, dut.hart_id as u64);
        Self::check_u64(&mut diffs, "instret", ref_model.instret, dut.instret);
        Self::check_u64(&mut diffs, "pc", ref_model.pc, dut.pc);
        Self::check_u64(
            &mut diffs,
            "priv_mode",
            ref_model.priv_mode as u64,
            dut.priv_mode as u64,
        );

        for idx in 0..32usize {
            if exempt_gpr == Some(idx as u8) {
                continue;
            }
            if ref_model.gpr[idx] != dut.gpr[idx] {
                let name = format!("x{} ({})", idx, RV64_GPR_ABI_NAMES[idx]);
                diffs.push(FieldDiff {
                    field_name: name,
                    expected: ref_model.gpr[idx],
                    actual: dut.gpr[idx],
                    xor_mask: ref_model.gpr[idx] ^ dut.gpr[idx],
                });
            }
        }

        Self::check_u64(&mut diffs, "mstatus", ref_model.mstatus, dut.mstatus);
        Self::check_u64(&mut diffs, "sstatus", ref_model.sstatus, dut.sstatus);
        Self::check_u64(&mut diffs, "satp", ref_model.satp, dut.satp);
        Self::check_u64(&mut diffs, "mepc", ref_model.mepc, dut.mepc);
        Self::check_u64(&mut diffs, "sepc", ref_model.sepc, dut.sepc);
        Self::check_u64(&mut diffs, "mcause", ref_model.mcause, dut.mcause);
        Self::check_u64(&mut diffs, "scause", ref_model.scause, dut.scause);

        if !diffs.is_empty() {
            let report = DiffMismatchReport {
                hart_id: ref_model.hart_id,
                instret: ref_model.instret,
                commit_pc,
                expected_pc: ref_model.pc,
                actual_pc: dut.pc,
                diffs,
                trailing_trace: self.trace_ring.iter().cloned().collect(),
            };
            self.first_mismatch = Some(report.clone());
            return Err(report);
        }

        self.verified_instructions += 1;
        self.observed_harts.insert(ref_model.hart_id);
        self.last_pc = Some(ref_model.pc);
        Ok(())
    }

    /// Compares `dut` and `ref_model` frames without explicit disassembly metadata.
    pub fn compare_frames(
        &mut self,
        dut: &ArchStateFrame,
        ref_model: &ArchStateFrame,
    ) -> Result<(), DiffMismatchReport> {
        self.step_with_trace(dut, ref_model, None)
    }

    /// Number of instructions successfully verified in lockstep so far.
    pub fn verified_instructions(&self) -> u64 {
        self.verified_instructions
    }

    /// Current trailing retired instruction ring-buffer snapshot.
    pub fn trailing_trace(&self) -> Vec<RetiredTraceEntry> {
        self.trace_ring.iter().cloned().collect()
    }

    /// Produces an [`EquivalenceCertificate`] (`100% Lockstep Equivalence across N instructions`)
    /// if no divergence occurred, or returns the recorded [`DiffMismatchReport`].
    pub fn certify(&self) -> Result<EquivalenceCertificate, DiffMismatchReport> {
        if let Some(err) = &self.first_mismatch {
            return Err(err.clone());
        }
        let n = self.verified_instructions;
        Ok(EquivalenceCertificate {
            verified_instructions: n,
            harts_verified: self.observed_harts.len(),
            final_pc: self.last_pc,
            banner: format!("100% Lockstep Equivalence across {n} instructions"),
        })
    }

    #[inline]
    fn check_u64(diffs: &mut Vec<FieldDiff>, name: &str, expected: u64, actual: u64) {
        if expected != actual {
            diffs.push(FieldDiff {
                field_name: String::from(name),
                expected,
                actual,
                xor_mask: expected ^ actual,
            });
        }
    }
}

impl Default for DiffTestEngine {
    fn default() -> Self {
        Self::new(32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn advance_mock_frame(frame: &mut ArchStateFrame, step: u64) {
        frame.instret = step;
        frame.pc = 0x8000_0000 + step * 4;
        let reg = ((step % 31) + 1) as usize;
        frame.gpr[reg] = frame.gpr[reg].wrapping_add(0x1337_0000 ^ step);
        if step % 50 == 0 {
            frame.sstatus ^= 0x2; // Toggle SIE
            frame.satp = 0x8000_0000_0008_0002;
        }
    }

    #[test]
    fn difftest_certifies_100_percent_lockstep_equivalence_on_matching_stream() {
        let mut engine = DiffTestEngine::new(16);
        let mut dut = ArchStateFrame::default();
        let mut golden = ArchStateFrame::default();

        for step in 1..=500u64 {
            let fetch_pc = golden.pc;
            advance_mock_frame(&mut dut, step);
            advance_mock_frame(&mut golden, step);
            engine
                .step_with_trace(&dut, &golden, Some((fetch_pc, 0x0015_0513, "addi a0, a0, 1")))
                .expect("lockstep frames must match");
        }

        let cert = engine.certify().expect("certification must succeed");
        assert_eq!(cert.verified_instructions, 500);
        assert_eq!(cert.harts_verified, 1);
        assert_eq!(
            cert.banner,
            "100% Lockstep Equivalence across 500 instructions"
        );
    }

    #[test]
    fn difftest_catches_single_bit_injected_register_bug_at_exact_instret() {
        let mut engine = DiffTestEngine::new(8);
        let mut dut = ArchStateFrame::default();
        let mut golden = ArchStateFrame::default();

        let mut caught = None;
        for step in 1..=250u64 {
            let fetch_pc = golden.pc;
            advance_mock_frame(&mut dut, step);
            advance_mock_frame(&mut golden, step);

            // Inject a single 1-bit flip in x10 (a0) on DUT at exact instret = 137!
            if step == 137 {
                dut.gpr[10] ^= 1u64 << 42;
            }

            if let Err(report) = engine.step_with_trace(
                &dut,
                &golden,
                Some((fetch_pc, 0x00a5_0533, "add a0, a0, a0")),
            ) {
                caught = Some(report);
                break;
            }
        }

        let report = caught.expect("DiffTest must halt on 1-bit divergence");
        assert_eq!(report.instret, 137);
        assert_eq!(report.diffs.len(), 1);
        assert_eq!(report.diffs[0].field_name, "x10 (a0)");
        assert_eq!(report.diffs[0].xor_mask, 1u64 << 42);
        assert_eq!(report.diffs[0].flipped_bits(), 1);
        assert_eq!(report.trailing_trace.len(), 8);
        assert_eq!(report.trailing_trace.last().unwrap().instret, 137);

        let formatted = report.format_report();
        assert!(formatted.contains("instret=137"));
        assert!(formatted.contains("x10 (a0)"));
        assert!(formatted.contains("(1 bit(s))"));
    }

    #[test]
    fn difftest_detects_privileged_csr_and_pc_divergence_on_trap_delivery() {
        let mut engine = DiffTestEngine::new(12);
        let golden = ArchStateFrame {
            instret: 1,
            priv_mode: 1, // S-mode trap entry
            pc: 0x8000_1000, // stvec
            sepc: 0x8000_0040,
            scause: 8, // EnvCallFromU
            ..ArchStateFrame::default()
        };

        let mut dut = golden.clone();
        dut.pc = 0x8000_1004; // Wrong vectored trap offset bug!
        dut.scause = 9; // Wrong cause code bug!

        let err = engine
            .step_with_trace(&dut, &golden, Some((0x8000_0040, 0x0000_0073, "ecall")))
            .unwrap_err();
        assert_eq!(err.instret, 1);
        assert_eq!(err.diffs.len(), 2);
        assert_eq!(err.diffs[0].field_name, "pc");
        assert_eq!(err.diffs[1].field_name, "scause");
    }

    #[test]
    fn difftest_mmio_gpr_exemption_allows_synced_peripheral_reads() {
        let mut engine = DiffTestEngine::new(4);
        let mut dut = ArchStateFrame::default();
        let mut golden = ArchStateFrame::default();

        dut.instret = 1;
        golden.instret = 1;
        dut.pc = 0x8000_0004;
        golden.pc = 0x8000_0004;
        // DUT reads live UART/CLINT value into x11 (a1) before syncing to REF:
        dut.gpr[11] = 0xdead_beef;
        golden.gpr[11] = 0x0000_0000;

        engine.skip_gpr_diff_once(11);
        assert!(engine.compare_frames(&dut, &golden).is_ok());

        // Exemption is strictly one-shot: next mismatch on x11 IS caught!
        dut.instret = 2;
        golden.instret = 2;
        assert!(engine.compare_frames(&dut, &golden).is_err());
    }

    #[test]
    fn difftest_freezes_on_very_first_divergence_preserving_root_cause() {
        let mut engine = DiffTestEngine::new(6);
        let mut dut = ArchStateFrame::default();
        let mut golden = ArchStateFrame::default();

        for step in 1..=5u64 {
            advance_mock_frame(&mut dut, step);
            advance_mock_frame(&mut golden, step);
            if step == 3 {
                dut.mstatus ^= 0x8; // MIE bit mismatch at instret=3
            }
            let _ = engine.compare_frames(&dut, &golden);
        }

        let err = engine.certify().unwrap_err();
        assert_eq!(err.instret, 3);
        assert_eq!(err.diffs[0].field_name, "mstatus");
        assert_eq!(engine.verified_instructions(), 2);
    }

    #[test]
    fn difftest_supports_multi_hart_interleaved_lockstep_verification() {
        let mut engine = DiffTestEngine::new(16);
        for hart in 0..4usize {
            for step in 1..=25u64 {
                let mut frame = ArchStateFrame {
                    hart_id: hart,
                    instret: step,
                    pc: 0x8000_0000 + (hart as u64) * 0x1000 + step * 4,
                    ..ArchStateFrame::default()
                };
                frame.gpr[10] = (hart as u64) << 16 | step;
                engine.compare_frames(&frame, &frame).unwrap();
            }
        }
        let cert = engine.certify().unwrap();
        assert_eq!(cert.verified_instructions, 100);
        assert_eq!(cert.harts_verified, 4);
    }
}
