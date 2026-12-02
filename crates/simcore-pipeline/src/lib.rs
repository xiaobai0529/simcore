//! # `simcore-pipeline`
//!
//! **Cycle-Accurate Microarchitectural Pipeline Timing Simulator, Hardware Branch Predictor Suite,
//! and Multi-Core SMP MESI Cache Coherency Analyzer for SimCore.**
//!
//! **SimCore 周期级微架构流水线时序模拟器、硬件分支预测器套件与多核 SMP MESI 缓存一致性分析引擎。**
//!
//! Pure `std` Rust implementation with **zero external crate dependencies**, designed to bridge
//! **Computer Architecture** and **Operating Systems** in SimCore's CLI profiler and Web Studio:
//!
//! 1. **[`branch`] — Hardware Branch Predictor Suite**:
//!    - Five selectable direction predictors: [`PredictorKind::AlwaysNotTaken`], [`PredictorKind::Btfnt`],
//!      [`PredictorKind::Bimodal`], [`PredictorKind::GShare`], and [`PredictorKind::Tournament`].
//!    - Set-associative LRU **BTB (Branch Target Buffer)** and **16-entry circular RAS (Return Address Stack)**.
//! 2. **[`pipeline`] — 5-Stage Scalar & Dual-Issue Superscalar Pipeline Engine**:
//!    - Models classic 5-stage `IF-ID-EX-MEM-WB` (`issue_width = 1`) and SiFive U74-style 2-way in-order
//!      superscalar execution (`issue_width = 2`).
//!    - Tracks RAW scoreboard hazards (`enable_forwarding` bypass vs full `EX/MEM` stalls), Load-Use stalls,
//!      multi-cycle `Mul`/`Div` latencies, memory hierarchy stalls, control-flow flushes, and renders
//!      64-entry bounded ASCII waterfall timing diagrams via [`PipelineSim::render_ascii_waterfall`].
//! 3. **[`mesi`] — Multi-Core (`1..=8`) SMP MESI Snooping Cache Coherency Simulator**:
//!    - Private set-associative LRU 64B L1D caches per hart connected over an Illinois MESI snooping bus
//!      (`BusRd`, `BusRdX`, `BusUpgr`, cache-to-cache interventions, dirty writebacks, remote invalidations,
//!      and hardware false-sharing / ping-pong cache line hotspot detection).
//! 4. **[`ooo`] — 4-Wide Out-of-Order (`OoO`) Superscalar Core Simulator**:
//!    - Models `RAT` + 96-entry Physical Register File (`PRF`) renaming (eliminating `WAR`/`WAW` hazards),
//!      64-entry Reorder Buffer (`ROB`), 32-entry Dynamic Issue Queue (`IQ`), 16-entry Load-Store Queue
//!      (`LSQ`) with 1-cycle Store-to-Load Forwarding (`STLF`), and side-by-side shootout benchmarking via
//!      [`compare_microarchitectures`].

#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod branch;
pub mod mesi;
pub mod ooo;
pub mod pipeline;

pub use branch::{BranchPredictor, BranchPredictorConfig, BranchStats, PredictorKind};
pub use mesi::{
    BusTransaction, CoherencyEvent, FalseSharingHotspot, MesiCoherencySim, MesiState, MesiStats,
    CACHE_LINE_BYTES, MAX_SMP_CORES,
};
pub use ooo::{
    compare_microarchitectures, compare_microarchitectures_mem, MicroarchEntry, MicroarchShootout,
    OooConfig, OooCoreSim, OooStageRecord, OooStats,
};
pub use pipeline::{
    OpClass, PipelineConfig, PipelineSim, PipelineStageRecord, PipelineStats, TraceInstr,
    PIPELINE_HISTORY_CAPACITY,
};

#[cfg(test)]
mod integration_tests {
    use super::*;

    #[test]
    fn test_zero_sample_metrics_have_no_nan() {
        let p_stats = PipelineStats::default();
        assert_eq!(p_stats.ipc(), 0.0);
        assert_eq!(p_stats.cpi(), 0.0);

        let b_stats = BranchStats::default();
        assert_eq!(b_stats.accuracy(), 1.0);
        assert_eq!(b_stats.accuracy_pct(), 100.0);
        assert_eq!(b_stats.btb_hit_rate(), 1.0);
        assert_eq!(b_stats.ras_hit_rate(), 1.0);

        let m_stats = MesiStats::default();
        assert_eq!(m_stats.hit_rate(), 1.0);
        assert_eq!(m_stats.bus_transactions(), 0);

        let sim = PipelineSim::new(PipelineConfig::default());
        let empty_wf = sim.render_ascii_waterfall(10);
        assert!(empty_wf.contains("no retired instructions"));
    }

    #[test]
    fn test_pipeline_predictor_comparison_on_nested_loop_kernel() {
        // Simulate an OS memset/checksum loop: 30 outer iterations x 4 inner iterations
        let run_with = |predictor: PredictorKind| -> PipelineStats {
            let mut sim = PipelineSim::new(PipelineConfig {
                issue_width: 1,
                enable_forwarding: true,
                predictor,
                mul_latency: 3,
                div_latency: 12,
                branch_mispred_penalty: 3,
            });
            for _outer in 0..30 {
                for inner in 0..4 {
                    sim.retire_trace(TraceInstr::load(0x8000_0100, Some(5), Some(10), 0));
                    sim.retire_trace(TraceInstr::alu(0x8000_0104, Some(10), Some(10), None));
                    sim.retire_trace(TraceInstr::alu(0x8000_0108, Some(6), Some(6), Some(5)));
                    sim.retire_trace(TraceInstr::cond_branch(
                        0x8000_010c,
                        Some(10),
                        Some(11),
                        inner < 3,
                        0x8000_0100,
                    ));
                }
            }
            *sim.stats()
        };

        let s_ant = run_with(PredictorKind::AlwaysNotTaken);
        let s_btfnt = run_with(PredictorKind::Btfnt);
        let s_bim = run_with(PredictorKind::Bimodal);
        let s_gsh = run_with(PredictorKind::GShare);
        let s_trn = run_with(PredictorKind::Tournament);

        // AlwaysNotTaken flushes on all 90 taken back-edges; BTFNT/Bimodal flush on 30 loop exits;
        // GShare & Tournament learn the 4-trip inner loop and incur far fewer flush cycles!
        assert!(s_ant.control_flush_cycles > s_btfnt.control_flush_cycles);
        assert!(s_bim.control_flush_cycles > s_gsh.control_flush_cycles);
        assert!(s_bim.control_flush_cycles > s_trn.control_flush_cycles);
        assert!(s_gsh.ipc() > s_bim.ipc());
        assert!(s_trn.ipc() > s_bim.ipc());
    }

    #[test]
    fn test_pipeline_call_ret_ras_zero_mispredictions_on_ret() {
        let mut sim = PipelineSim::new(PipelineConfig::classic_5stage());

        // Warmup & execute 5 calls to `callee = 0x8000_2000` and `ret` back to `0x8000_1004`
        for _ in 0..5 {
            // jal ra, 0x8000_2000 at PC=0x8000_1000
            sim.retire_trace(TraceInstr::jump(
                0x8000_1000,
                Some(1),
                None,
                true,
                false,
                0x8000_2000,
            ));
            // callee body
            sim.retire_trace(TraceInstr::alu(0x8000_2000, Some(10), Some(10), None));
            // ret (`jalr zero, 0(ra)`) -> returns to 0x8000_1004 via RAS!
            sim.retire_trace(TraceInstr::jump(
                0x8000_2004,
                Some(0),
                Some(1),
                false,
                true,
                0x8000_1004,
            ));
        }

        assert_eq!(sim.branch_stats().ras_hits, 5);
        assert_eq!(sim.branch_stats().ras_misses, 0);
        assert_eq!(sim.branch_stats().mispredictions, 0);
        assert_eq!(sim.stats().control_flush_cycles, 0);
    }

    #[test]
    fn test_rvc_compressed_2byte_call_links_pc_plus_2_in_ras() {
        let mut sim = PipelineSim::new(PipelineConfig::classic_5stage());

        // Compressed `c.jalr ra` (len = 2) at PC = 0x8000_0002 -> return link must be 0x8000_0004!
        sim.retire_trace(TraceInstr {
            pc: 0x8000_0002,
            len: 2,
            rd: Some(1),
            rs1: Some(5),
            rs2: None,
            class: OpClass::Jump {
                is_call: true,
                is_ret: false,
                target: 0x8000_0400,
            },
            extra_mem_stall: 0,
        });
        // `c.jr ra` (len = 2) returning to 0x8000_0004
        sim.retire_trace(TraceInstr {
            pc: 0x8000_0400,
            len: 2,
            rd: None,
            rs1: Some(1),
            rs2: None,
            class: OpClass::Jump {
                is_call: false,
                is_ret: true,
                target: 0x8000_0004,
            },
            extra_mem_stall: 0,
        });

        assert_eq!(sim.branch_stats().ras_hits, 1);
        assert_eq!(sim.branch_stats().mispredictions, 0);
    }

    #[test]
    fn test_atomic_and_csr_and_fence_flush_classes() {
        let mut dual = PipelineSim::new(PipelineConfig::dual_issue());

        // Atomic (`amoswap.w.aq a0, a1, (a2)`) produces `rd` from memory (triggers 1-cycle load-use on immediate consumer!)
        dual.retire_trace(TraceInstr {
            pc: 0x8000_3000,
            len: 4,
            rd: Some(10),
            rs1: Some(12),
            rs2: Some(11),
            class: OpClass::Atomic,
            extra_mem_stall: 0,
        });
        dual.retire_trace(TraceInstr::alu(0x8000_3004, Some(13), Some(10), None));
        assert!(dual.stats().load_use_stalls >= 1);

        // CSR (`csrrs a4, mstatus, zero`) serializes dual-issue packet
        dual.retire_trace(TraceInstr {
            pc: 0x8000_3008,
            len: 4,
            rd: Some(14),
            rs1: Some(0),
            rs2: None,
            class: OpClass::Csr,
            extra_mem_stall: 0,
        });

        // FenceFlush (`sfence.vma`) injects flush penalty cycles
        let before_flush = dual.stats().control_flush_cycles;
        dual.retire_trace(TraceInstr {
            pc: 0x8000_300c,
            len: 4,
            rd: None,
            rs1: None,
            rs2: None,
            class: OpClass::FenceFlush,
            extra_mem_stall: 0,
        });
        dual.retire_trace(TraceInstr::alu(0x8000_3010, Some(15), Some(14), None));
        assert_eq!(
            dual.stats().control_flush_cycles,
            before_flush + dual.config().branch_mispred_penalty as u64
        );
    }

    #[test]
    fn test_dual_issue_non_pipelined_div_allows_independent_alu_but_stalls_second_div() {
        let mut dual = PipelineSim::new(PipelineConfig::dual_issue());

        // Slot 0: div x1, x2, x3 (12 cycles on MDU)
        // Slot 1: add x4, x5, x6 (independent ALU -> co-issues with zero structural stall!)
        dual.retire_trace(TraceInstr::div(0x6000, Some(1), Some(2), Some(3)));
        dual.retire_trace(TraceInstr::alu(0x6004, Some(4), Some(5), Some(6)));
        assert_eq!(dual.stats().structural_stalls, 0);

        // Next packet: second independent `div x7, x8, x9` must wait for busy non-pipelined divider!
        dual.retire_trace(TraceInstr::div(0x6008, Some(7), Some(8), Some(9)));
        assert!(dual.stats().structural_stalls >= 10);
    }

    #[test]
    fn test_mesi_exclusive_to_shared_clean_intervention_no_writeback() {
        let mut mesi = MesiCoherencySim::default_smp(2);
        let addr = 0x8000_8000;

        // Core 0 reads -> Exclusive (clean)
        let ev0 = mesi.access(0, addr, false);
        assert_eq!(ev0.new_state, MesiState::Exclusive);
        assert!(!ev0.writeback);

        // Core 1 reads -> Core 0 intervenes E -> S cleanly WITHOUT dirty memory writeback!
        let ev1 = mesi.access(1, addr, false);
        assert_eq!(ev1.new_state, MesiState::Shared);
        assert_eq!(ev1.intervention_from, Some(0));
        assert!(!ev1.writeback);
        assert_eq!(mesi.stats().interventions, 1);
        assert_eq!(mesi.stats().writebacks, 0);
        assert_eq!(
            mesi.core_states(addr),
            vec![MesiState::Shared, MesiState::Shared]
        );
    }

    #[test]
    fn test_mesi_single_core_smp_never_enters_shared() {
        let mut mesi = MesiCoherencySim::default_smp(1);
        let addr = 0x8000_9000;

        let r1 = mesi.access(0, addr, false);
        assert_eq!(r1.new_state, MesiState::Exclusive);

        let w1 = mesi.access(0, addr, true);
        assert_eq!(w1.new_state, MesiState::Modified);
        assert!(w1.local_hit);

        assert_eq!(mesi.stats().invalidations, 0);
        assert_eq!(mesi.stats().interventions, 0);
        assert_eq!(mesi.stats().ping_pong_events, 0);
    }

    #[test]
    fn test_coupled_mesi_and_pipeline_smp_false_sharing_cycle_impact() {
        // End-to-end architectural demonstration: feed MESI coherence miss penalties directly
        // into 4 per-hart PipelineSim engines!
        let run_smp_experiment = |stride_bytes: u64| -> u64 {
            let mut mesi = MesiCoherencySim::default_smp(4);
            let mut cores: Vec<PipelineSim> = (0..4)
                .map(|_| PipelineSim::new(PipelineConfig::dual_issue()))
                .collect();

            for _iter in 0..20 {
                for (hart, core) in cores.iter_mut().enumerate().take(4usize) {
                    let addr = 0x8001_0000 + (hart as u64) * stride_bytes;
                    let ld_ev = mesi.access(hart, addr, false);
                    let st_ev = mesi.access(hart, addr, true);

                    let ld_extra = ld_ev.latency_cycles.saturating_sub(1);
                    let st_extra = st_ev.latency_cycles.saturating_sub(1);

                    core.retire_trace(TraceInstr::load(0x1000, Some(5), Some(10), ld_extra));
                    core.retire_trace(TraceInstr::alu(0x1004, Some(5), Some(5), None));
                    core.retire_trace(TraceInstr::store(
                        0x1008,
                        Some(10),
                        Some(5),
                        st_extra,
                    ));
                }
            }
            cores.iter().map(|c| c.stats().total_cycles).max().unwrap()
        };

        let false_shared_cycles = run_smp_experiment(8); // 8B stride -> all 4 harts share 1 64B line!
        let cache_padded_cycles = run_smp_experiment(64); // 64B stride -> private 64B line per hart!

        assert!(
            false_shared_cycles > cache_padded_cycles * 2,
            "False sharing ({false_shared_cycles} cycles) should drastically slow down SMP execution vs 64B padding ({cache_padded_cycles} cycles)"
        );
    }

    #[test]
    fn test_reset_restores_clean_initial_state_across_all_subsystems() {
        let mut sim = PipelineSim::new(PipelineConfig::dual_issue());
        sim.retire_trace(TraceInstr::load(0x1000, Some(1), Some(2), 5));
        sim.retire_trace(TraceInstr::cond_branch(
            0x1004,
            Some(1),
            Some(2),
            true,
            0x1000,
        ));
        assert!(sim.stats().retired_instrs > 0);
        assert!(!sim.history().is_empty());

        sim.reset();
        assert_eq!(sim.stats(), &PipelineStats::default());
        assert_eq!(sim.branch_stats(), &BranchStats::default());
        assert!(sim.history().is_empty());

        let mut mesi = MesiCoherencySim::default_smp(4);
        let _ = mesi.access(0, 0x8000_0000, true);
        let _ = mesi.access(1, 0x8000_0008, true);
        assert!(mesi.stats().total_accesses > 0);

        mesi.reset();
        assert_eq!(mesi.stats(), &MesiStats::default());
        assert_eq!(mesi.false_sharing_events(), 0);
        assert_eq!(mesi.line_state(0, 0x8000_0000), MesiState::Invalid);
    }

    #[test]
    fn test_end_to_end_microarch_shootout_kernel_context_switch_and_loop() {
        // Realistic OS kernel workload: save/reload trap frame slots (STLF!), compute scheduler
        // priority (`mul` + `alu` with register reuse triggering WAR/WAW), and branch back!
        let mut trace_mem = Vec::new();
        let mut plain_trace = Vec::new();
        let sp_base = 0x8007_f000u64;

        for round in 0..24u64 {
            let base_pc = 0x8000_4000 + round * 40;
            let items = [
                TraceInstr::store(base_pc, Some(2), Some(10), 0).with_mem_addr(sp_base),
                TraceInstr::store(base_pc + 4, Some(2), Some(11), 0).with_mem_addr(sp_base + 8),
                TraceInstr::mul(base_pc + 8, Some(12), Some(10), Some(11))
                    .with_mem_addr(0),
                // Reuse x10 & x11 immediately -> WAR/WAW renamed cleanly on 4-Wide OoO!
                (TraceInstr::load(base_pc + 12, Some(10), Some(2), 3), Some(sp_base)),
                (TraceInstr::load(base_pc + 16, Some(11), Some(2), 3), Some(sp_base + 8)),
                (TraceInstr::alu(base_pc + 20, Some(13), Some(10), Some(11)), None),
                (TraceInstr::alu(base_pc + 24, Some(14), Some(14), Some(1)), None),
                (TraceInstr::alu(base_pc + 28, Some(15), Some(15), Some(1)), None),
                (
                    TraceInstr::cond_branch(
                        base_pc + 32,
                        Some(14),
                        Some(16),
                        round < 23,
                        0x8000_4000,
                    ),
                    None,
                ),
            ];
            for (ti, mut addr) in items {
                if !matches!(ti.class, OpClass::Load | OpClass::Store | OpClass::Atomic) {
                    addr = None;
                }
                plain_trace.push(ti);
                trace_mem.push((ti, addr));
            }
        }

        let s_plain = compare_microarchitectures(&plain_trace);
        assert!(s_plain.ooo_4wide.total_cycles < s_plain.superscalar_2wide.total_cycles);
        assert!(s_plain.superscalar_2wide.total_cycles < s_plain.in_order_5stage.total_cycles);
        assert!(s_plain.stats_ooo.war_waw_eliminated > 0);

        let s_mem = compare_microarchitectures_mem(&trace_mem);
        assert_eq!(s_mem.stats_ooo.stlf_hits, 48);
        assert!(s_mem.ooo_4wide.total_cycles < s_plain.ooo_4wide.total_cycles);
        assert!(s_mem.ooo_4wide.speedup_vs_5stage > 2.2);
    }
}
