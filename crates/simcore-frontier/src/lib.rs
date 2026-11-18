//! `simcore-frontier`: Cutting-Edge Computer Architecture & Non-Intrusive OS Observability
//! Subsystems for the **SimCore** RISC-V Full-System Simulator.
//!
//! Built in 100% safe, zero-dependency Rust (`#![forbid(unsafe_code)]`), this crate brings five
//! research-grade microarchitectural and systems-verification capabilities to SimCore:
//!
//! 1. **[`tage`] — Seznec-Inspired TAGE Championship Branch Predictor**:
//!    Base 2-bit bimodal table (`T0`) + 4 tagged geometric history banks (`L = [4, 12, 32, 96]`)
//!    using cyclic shift-register (CSR) folded index & tag hashes, longest-match provider with
//!    `altpred` weak-allocation fallback, 3-bit signed counters, 2-bit usefulness counters, and
//!    periodic graceful aging.
//! 2. **[`prefetcher`] — Chen & Baer PC-Indexed RPT Hardware Stride + Next-Line Prefetcher**:
//!    4-state finite state machine (`Init`, `Transient`, `Steady`, `NoPred`) emitting multi-degree
//!    speculative prefetches (`addr + d * stride`) while quantifying **Prefetch Coverage**,
//!    **Prefetch Accuracy**, **Late/Redundant Prefetches**, and **Cache Pollution**.
//! 3. **[`difftest`] — XiangShan/NEMU-Style `DiffTest` Lockstep Cosimulation Engine**:
//!    Instruction-commit-level golden reference verifier comparing full `ArchStateFrame` (`pc`,
//!    `priv_mode`, `x0..x31`, privileged CSRs) with a trailing retired-instruction ring buffer.
//! 4. **[`simprobe`] & [`kanata`] — eBPF-Inspired Safe `SimProbe` VM & `Kanata` v0004 Exporter**:
//!    Guaranteed-terminating static-verified kernel probe bytecode VM rendering `bpftrace`-style
//!    64-bucket `log2` latency histograms, paired with a standard `Kanata\t0004` pipeline trace
//!    exporter directly compatible with the **Konata** superscalar pipeline visualizer.
//! 5. **[`roofline`] — Berkeley Roofline Performance & Bottleneck Analyzer + `<svg>` Plotter**:
//!    Multi-ceiling (`L1` / `L2` / `DRAM` bandwidth + Peak Compute) log-log performance model
//!    computing Operational Intensity (`ops/byte`), Ridge Points, and bottleneck classifications
//!    (`MemoryBoundL1`, `MemoryBoundL2`, `MemoryBoundDRAM`, `ComputeBound`, `ControlStallBound`)
//!    with standalone dark/warm `<svg>` visualization.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod difftest;
pub mod kanata;
pub mod prefetcher;
pub mod roofline;
pub mod simprobe;
pub mod tage;

pub use difftest::{
    ArchStateFrame, DiffMismatchReport, DiffTestEngine, EquivalenceCertificate, FieldDiff,
    RetiredTraceEntry, RV64_GPR_ABI_NAMES,
};
pub use kanata::{
    parse_kanata_v0004, KanataExporter, KanataInstructionLifecycle, KanataParseError,
    ParsedKanataInsn, ParsedKanataTrace, PipelineStage, KANATA_HEADER_V0004,
};
pub use prefetcher::{
    NextLinePolicy, PrefetchAccessOutcome, PrefetchConfig, PrefetchStats, RptEntry, RptPrefetcher,
    RptState,
};
pub use roofline::{
    render_roofline_svg, BottleneckKind, RooflineCeilings, RooflineModel, WorkloadAnalysis,
    WorkloadPoint,
};
pub use simprobe::{
    verify_bytecode, CounterMap, Log2LatencyHistogram, ProbeAttachPoint, ProbeContext, ProbeOp,
    ProbeVerifyError, SimProbeProgram, SimProbeVm, MAX_PROBE_INSNS, MAX_PROBE_STACK,
    NUM_SCRATCH_SLOTS,
};
pub use tage::{
    evaluate_branch_trace, FoldedHistory, ProviderSource, TageConfig, TagePrediction,
    TagePredictor, TageStats, TageVsBimodalReport, TAGE_HISTORY_LENGTHS,
};

#[cfg(test)]
mod integration_tests {
    use super::*;

    #[test]
    fn end_to_end_os_kernel_page_clear_drives_all_four_frontier_subsystems() {
        let mut tage = TagePredictor::new();
        let mut prefetcher = RptPrefetcher::new();
        let mut difftest = DiffTestEngine::new(16);
        let mut probe_vm = SimProbeVm::new();
        let mut kanata = KanataExporter::new();

        let loop_store_pc = 0x8000_0200u64;
        let loop_branch_pc = 0x8000_0208u64;
        probe_vm.register_symbol("clear_page_loop", loop_store_pc);
        probe_vm
            .compile_and_attach(
                "page_store_counter",
                ProbeAttachPoint::OnSymbol(String::from("clear_page_loop")),
                "page_stores",
                vec![ProbeOp::Const(1), ProbeOp::MapInc],
            )
            .unwrap();

        let mut dut = ArchStateFrame::default();
        let mut ref_m = ArchStateFrame::default();
        let mut cycle = 0u64;
        let mut instret = 0u64;

        // Simulate clearing 4 pages (64 cache lines per loop * 4 pages):
        for page in 0..4u64 {
            let page_base = 0x8020_0000 + page * 4096;
            for step in 0..64u64 {
                let addr = page_base + step * 64;
                prefetcher.on_mem_access(loop_store_pc, addr);

                probe_vm.on_pc(&ProbeContext {
                    pc: loop_store_pc,
                    cycle,
                    ..ProbeContext::default()
                });

                kanata.record_lifecycle(&KanataInstructionLifecycle {
                    sim_id: instret,
                    thread_id: 0,
                    pc: loop_store_pc,
                    disasm: String::from("sd zero, 0(a0)"),
                    if_cycle: cycle,
                    id_cycle: Some(cycle + 1),
                    ex_cycle: Some(cycle + 2),
                    mem_cycle: Some(cycle + 3),
                    wb_cycle: Some(cycle + 4),
                    end_cycle: cycle + 5,
                    flushed: false,
                    annotation: None,
                });

                instret += 1;
                cycle += 1;
                dut.instret = instret;
                ref_m.instret = instret;
                dut.pc = loop_branch_pc;
                ref_m.pc = loop_branch_pc;
                dut.gpr[10] = addr + 64;
                ref_m.gpr[10] = addr + 64;
                difftest.compare_frames(&dut, &ref_m).unwrap();

                let taken = step < 63;
                tage.update(loop_branch_pc, taken);
                instret += 1;
                cycle += 1;
                dut.instret = instret;
                ref_m.instret = instret;
                dut.pc = if taken { loop_store_pc } else { 0x8000_020c };
                ref_m.pc = dut.pc;
                difftest.compare_frames(&dut, &ref_m).unwrap();
            }
        }

        assert!(tage.stats().accuracy() > 0.95);
        assert!(prefetcher.stats().accuracy() > 0.90);
        assert_eq!(
            difftest.certify().unwrap().banner,
            format!("100% Lockstep Equivalence across {instret} instructions")
        );
        assert_eq!(probe_vm.counter_map("page_stores").unwrap().get(1), 256);

        let parsed_kanata = parse_kanata_v0004(&kanata.export()).unwrap();
        assert_eq!(parsed_kanata.retired_count, 256);

        // Feed the simulated uncached DRAM page-clear workload into the Berkeley Roofline Model!
        let mut roofline = RooflineModel::new(RooflineCeilings::ooo_4wide());
        let mem_analysis = roofline.add_workload(WorkloadPoint::new(
            "clear_page_loop",
            instret,
            256 * 64,
            cycle * 8, // Uncached DRAM write stream (`P = 0.125 ops/cyc == dram_ceil`)
        ));
        assert_eq!(mem_analysis.bottleneck, BottleneckKind::MemoryBoundDRAM);

        let svg = render_roofline_svg(&roofline, "SimCore Wave-4 Frontier Roofline");
        assert!(svg.contains("<svg") && svg.contains("clear_page_loop"));
    }
}
