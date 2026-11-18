//! Reproducible Quantitative System & Microarchitecture Benchmark Suite (`bench.rs`).
//!
//! Executes five end-to-end quantitative evaluations across SimCore's 9-crate stack:
//! 1. **Basic-Block Decode Cache**: Host simulation throughput (`MIPS`), speedup, & hit rate.
//! 2. **Hardware Branch Predictors**: `AlwaysNotTaken`, `Bimodal`, `GShare`, `Tournament`, and
//!    Seznec `TAGE (L=[4,12,32,96])` accuracy & `MPKI` on `lab7_branch_locality`.
//! 3. **`SysC` Optimizing Compiler**: `-O0` vs `-O1` vs `-O2` TAC IR instructions, RV64 assembly
//!    lines, binary `.text` bytes, and simulated execution cycles on `lab8_sysc_shell`.
//! 4. **Chen & Baer 4-State RPT Prefetcher & 4-Core SMP MESI Coherency**: Prefetch accuracy,
//!    coverage, pollution, and SMP snooping bus traffic on `lab7` & `lab6_smp_spinlock`.
//! 5. **Time-Travel 4 KiB Dirty-Page Checkpoints**: Memory footprint compression ratio & savings
//!    on `lab4_preempt_sched` over `16 MiB` physical DRAM.

use std::fmt::Write;
use std::time::Instant;

use simcore_asm::{assemble, parse_elf64, LoadedElf};
use simcore_compiler::{compile, CompileOptions};
use simcore_core::{Machine, MachineConfig};
use simcore_frontier::{RptPrefetcher, TagePredictor};
use simcore_hw::{DEFAULT_DRAM_SIZE, DRAM_BASE};
use simcore_pipeline::{
    MesiCoherencySim, OpClass, PipelineConfig, PipelineSim, PredictorKind, TraceInstr,
};

use crate::json::{fmt_f64, json_quote};
use crate::labs::{find_lab, LAB8_SYSC_SOURCE};
use crate::session::{classify_instr_to_trace, SessionConfig, SimSession};

/// Quantitative result of Benchmark 1 (Decode Cache On vs Off).
#[derive(Debug, Clone)]
pub struct DecodeCacheBench {
    /// Total guest instructions retired per timed batch.
    pub instructions_retired: u64,
    /// Host wall-clock milliseconds with `DecodeCache` enabled.
    pub elapsed_ms_on: f64,
    /// Host wall-clock milliseconds with `DecodeCache` disabled.
    pub elapsed_ms_off: f64,
    /// Host simulation throughput in Million Instructions Per Second (`DecodeCache` ON).
    pub mips_on: f64,
    /// Host simulation throughput in Million Instructions Per Second (`DecodeCache` OFF).
    pub mips_off: f64,
    /// Host throughput speedup ratio (`mips_on / mips_off`).
    pub speedup: f64,
    /// `DecodeCache` lookup hit rate percentage (`0.0..=100.0`).
    pub hit_rate_pct: f64,
    /// Number of basic blocks compiled into `DecodeCache`.
    pub blocks_built: u64,
}

/// Quantitative row in Benchmark 2 (Branch Predictor Suite Comparison).
#[derive(Debug, Clone)]
pub struct BranchPredictorBenchRow {
    /// Predictor architecture name.
    pub name: String,
    /// Total conditional branches evaluated.
    pub cond_branches: u64,
    /// Conditional branch mispredictions.
    pub mispredictions: u64,
    /// Prediction accuracy (`0.0..=100.0`).
    pub accuracy_pct: f64,
    /// Mispredictions Per Kilo-Instruction (`MPKI`).
    pub mpki: f64,
    /// Resulting 2-wide superscalar pipeline IPC.
    pub pipeline_ipc: f64,
}

/// Quantitative row in Benchmark 3 (`SysC` Optimizing Compiler `-O0/-O1/-O2`).
#[derive(Debug, Clone)]
pub struct SysCOptBenchRow {
    /// Optimization level (`0`, `1`, or `2`).
    pub opt_level: u8,
    /// TAC IR instruction count before optimization passes.
    pub ir_instrs_before: usize,
    /// TAC IR instruction count after optimization passes.
    pub ir_instrs_after: usize,
    /// Emitted RV64IMAC assembly line count.
    pub asm_lines: usize,
    /// Assembled `.text` machine code size in bytes.
    pub text_bytes: usize,
    /// Simulated guest execution cycles to completion on `lab8_sysc_shell`.
    pub simulated_cycles: u64,
    /// Simulated guest instructions retired on `lab8_sysc_shell`.
    pub retired_instret: u64,
}

/// Quantitative result of Benchmark 4 (RPT Stride Prefetcher & 4-Core SMP MESI).
#[derive(Debug, Clone)]
pub struct PrefetchAndMesiBench {
    /// Demand memory accesses observed on `lab7_branch_locality`.
    pub pf_demand_accesses: u64,
    /// Speculative cache-line prefetches issued.
    pub pf_issued: u64,
    /// Useful prefetches hit by subsequent demand loads/stores.
    pub pf_useful: u64,
    /// Prefetch accuracy percentage (`0.0..=100.0`).
    pub pf_accuracy_pct: f64,
    /// Prefetch miss-coverage percentage (`0.0..=100.0`).
    pub pf_coverage_pct: f64,
    /// Cache pollution percentage (`0.0..=100.0`).
    pub pf_pollution_pct: f64,
    /// Net L1-D miss reduction vs no-prefetch shadow cache (`0.0..=100.0`).
    pub pf_miss_reduction_pct: f64,
    /// Total SMP memory accesses processed by 4-core MESI snooping simulator.
    pub mesi_total_accesses: u64,
    /// 4-core private L1 hit rate percentage (`0.0..=100.0`).
    pub mesi_hit_rate_pct: f64,
    /// Snooping `BusRd` transactions.
    pub mesi_bus_rd: u64,
    /// Snooping `BusRdX` read-for-ownership transactions.
    pub mesi_bus_rdx: u64,
    /// Snooping `BusUpgr` shared-to-modified upgrade transactions.
    pub mesi_bus_upgr: u64,
    /// Remote cache-line invalidations broadcast across SMP cores.
    pub mesi_invalidations: u64,
    /// Modified-line cache-to-cache interventions.
    pub mesi_interventions: u64,
    /// Dirty writebacks to main DRAM.
    pub mesi_writebacks: u64,
    /// True/false sharing 64B cache-line ping-pong events.
    pub mesi_ping_pong: u64,
}

/// Quantitative result of Benchmark 5 (Time-Travel 4 KiB Dirty-Page Checkpoints).
#[derive(Debug, Clone)]
pub struct TimeTravelBench {
    /// Workload identifier (`"lab4_preempt_sched"`).
    pub workload: String,
    /// Total guest instructions retired.
    pub retired_instret: u64,
    /// Full physical DRAM size in bytes (`16 MiB`).
    pub dram_size_bytes: usize,
    /// Number of retained incremental checkpoints.
    pub snapshot_count: usize,
    /// Equivalent uncompressed full-DRAM checkpoint footprint (`snapshot_count * dram_size_bytes`).
    pub uncompressed_bytes: usize,
    /// Actual `TimeTravelLog` memory usage (sparse baseline + 4 KiB dirty pages + PC/trap logs).
    pub compressed_bytes: usize,
    /// Compression factor (`uncompressed_bytes / compressed_bytes`).
    pub compression_ratio: f64,
    /// Percentage of memory saved relative to full-DRAM snapshots (`0.0..=100.0`).
    pub space_saving_pct: f64,
}

/// Complete 5-part SimCore quantitative benchmark report.
#[derive(Debug, Clone)]
pub struct BenchmarkSuiteReport {
    /// Benchmark 1: Decode Cache On vs Off host throughput.
    pub decode_cache: DecodeCacheBench,
    /// Benchmark 2: 5-way Branch Predictor comparison on `lab7_branch_locality`.
    pub predictors: Vec<BranchPredictorBenchRow>,
    /// Benchmark 3: `SysC` `-O0/-O1/-O2` compilation & execution on `lab8_sysc_shell`.
    pub sysc_opt: Vec<SysCOptBenchRow>,
    /// Benchmark 4: RPT Stride Prefetcher & 4-Core SMP MESI coherency.
    pub prefetch_mesi: PrefetchAndMesiBench,
    /// Benchmark 5: Time-Travel 4 KiB Dirty-Page snapshot compression.
    pub time_travel: TimeTravelBench,
}

/// Runs the full 5-stage quantitative benchmark suite with default production iteration counts.
pub fn run_benchmark_suite() -> Result<BenchmarkSuiteReport, String> {
    run_benchmark_suite_with_iters(25)
}

/// Runs the full 5-stage quantitative benchmark suite with configurable DecodeCache batch `iters`.
pub fn run_benchmark_suite_with_iters(iters: usize) -> Result<BenchmarkSuiteReport, String> {
    let decode_cache = bench_decode_cache(iters.max(1))?;
    let (predictors, prefetch_mesi) = bench_predictors_prefetch_and_mesi()?;
    let sysc_opt = bench_sysc_optimization_levels()?;
    let time_travel = bench_time_travel_compression()?;

    Ok(BenchmarkSuiteReport {
        decode_cache,
        predictors,
        sysc_opt,
        prefetch_mesi,
        time_travel,
    })
}

fn load_elf_into_raw_machine(machine: &mut Machine, elf: &LoadedElf) {
    machine.reset();
    for seg in &elf.segments {
        if seg.paddr >= DRAM_BASE && !seg.data.is_empty() {
            let _ = machine.load_flat_binary(seg.paddr, &seg.data);
        }
        let filesz = seg.data.len() as u64;
        if seg.paddr >= DRAM_BASE && seg.memsz > filesz {
            let off = (seg.paddr + filesz - DRAM_BASE) as usize;
            let len = (seg.memsz - filesz) as usize;
            if let Some(s) = machine.bus.dram.slice_mut(off, len) {
                s.fill(0);
            }
        }
    }
    let _ = machine.boot_with_dtb(elf.entry);
}

fn bench_decode_cache(iters: usize) -> Result<DecodeCacheBench, String> {
    // S-mode Sv39 virtual-memory kernel (.text R-X page distinct from stack/PT RW- pages),
    // quantifying how Basic-Block Decode Cache + BlockCursor amortize both RV64 decoding
    // and 3-level Sv39 page-table walks across 16-instruction basic blocks.
    let kernel_asm = r#"
    .section .text
    .globl _start
_start:
    # Build Sv39 L2 root gigapage mapping 0x80000000 -> 0x80000000 (DAG-XWRV = 0xCF) at PA 0x80040000
    li      t0, 0x80040000
    li      t1, ((0x80000000 >> 12) << 10) | 0xCF
    sd      t1, 16(t0)
    li      t2, (8 << 60) | (0x80040000 >> 12)
    csrw    satp, t2
    sfence.vma
    li      t0, (1 << 11)
    csrw    mstatus, t0
    la      t0, s_bench_entry
    csrw    mepc, t0
    mret

s_bench_entry:
    li      sp, 0x80080000
    li      a2, 4000
    li      a0, 0x12345678
    li      a1, 0x9abcdef0
1:
    add     a0, a0, a1
    xor     a1, a1, a0
    slli    t0, a0, 7
    srli    t1, a1, 3
    or      t2, t0, t1
    add     a0, a0, t2
    addi    t3, a0, 17
    xor     a1, a1, t3
    slli    t4, a1, 11
    srli    t5, a0, 5
    add     t6, t4, t5
    xor     a0, a0, t6
    ld      t0, -8(sp)
    add     a0, a0, t0
    addi    a2, a2, -1
    bnez    a2, 1b
    li      a7, 0x53525354
    li      a6, 0
    li      a0, 0
    li      a1, 0
    ecall
"#;
    let prog = assemble(kernel_asm).map_err(|e| e.to_string())?;
    let elf = parse_elf64(&prog.elf_bytes).map_err(|e| e.to_string())?;
    let max_cycles = 200_000u64;

    let dram_sz = 2 * 1024 * 1024;
    let mut m_on = Machine::new(
        MachineConfig::default()
            .with_dram_size(dram_sz)
            .with_decode_cache(true),
    );
    let mut m_off = Machine::new(
        MachineConfig::default()
            .with_dram_size(dram_sz)
            .with_decode_cache(false),
    );

    // Warmup pass
    load_elf_into_raw_machine(&mut m_on, &elf);
    let _ = m_on.run_steps(max_cycles);
    load_elf_into_raw_machine(&mut m_off, &elf);
    let _ = m_off.run_steps(max_cycles);

    let mut best_secs_on = f64::MAX;
    let mut best_secs_off = f64::MAX;
    let mut instret_on = 0u64;
    let mut instret_off = 0u64;
    let mut hit_rate_pct = 0.0;
    let mut blocks_built = 0u64;

    let trials = if iters >= 10 { 3 } else { 1 };
    for _ in 0..trials {
        // Measure DecodeCache OFF
        load_elf_into_raw_machine(&mut m_off, &elf);
        let mut batch_inst_off = 0u64;
        let t0 = Instant::now();
        for _ in 0..iters {
            for h in &mut m_off.harts {
                h.reset(elf.entry, m_off.config.boot_mode, true, true);
            }
            m_off.bus.uart = Default::default();
            m_off.exit = None;
            let out = m_off.run_steps(max_cycles);
            batch_inst_off += out.instructions_retired;
        }
        let dt_off = t0.elapsed().as_secs_f64().max(1e-6);
        if dt_off < best_secs_off {
            best_secs_off = dt_off;
            instret_off = batch_inst_off;
        }

        // Measure DecodeCache ON (reusing decoded basic blocks across kernel runs)
        load_elf_into_raw_machine(&mut m_on, &elf);
        let mut batch_inst_on = 0u64;
        let t1 = Instant::now();
        for _ in 0..iters {
            for h in &mut m_on.harts {
                h.reset(elf.entry, m_on.config.boot_mode, true, true);
            }
            m_on.bus.uart = Default::default();
            m_on.exit = None;
            let out = m_on.run_steps(max_cycles);
            batch_inst_on += out.instructions_retired;
        }
        let dt_on = t1.elapsed().as_secs_f64().max(1e-6);
        if dt_on < best_secs_on {
            best_secs_on = dt_on;
            instret_on = batch_inst_on;
            hit_rate_pct = m_on.decode_cache.stats.hit_rate() * 100.0;
            blocks_built = m_on.decode_cache.stats.blocks_built;
        }
    }

    assert_eq!(
        instret_on, instret_off,
        "DecodeCache ON vs OFF retired instruction count must match identically"
    );

    let mips_on = (instret_on as f64 / best_secs_on) / 1_000_000.0;
    let mips_off = (instret_off as f64 / best_secs_off) / 1_000_000.0;
    let speedup = if mips_off > 0.0 {
        mips_on / mips_off
    } else {
        1.0
    };

    Ok(DecodeCacheBench {
        instructions_retired: instret_on,
        elapsed_ms_on: best_secs_on * 1000.0,
        elapsed_ms_off: best_secs_off * 1000.0,
        mips_on,
        mips_off,
        speedup,
        hit_rate_pct,
        blocks_built,
    })
}

fn bench_predictors_prefetch_and_mesi(
) -> Result<(Vec<BranchPredictorBenchRow>, PrefetchAndMesiBench), String> {
    let lab7 = find_lab("lab7_branch_locality").ok_or("Missing lab7_branch_locality")?;
    let prog7 = assemble(lab7.source).map_err(|e| e.to_string())?;
    let elf7 = parse_elf64(&prog7.elf_bytes).map_err(|e| e.to_string())?;

    let mut m7 = Machine::new(MachineConfig::default().with_dram_size(4 * 1024 * 1024));
    load_elf_into_raw_machine(&mut m7, &elf7);

    let mut trace_instrs: Vec<TraceInstr> = Vec::with_capacity(16_384);
    let mut branch_stream: Vec<(u64, bool)> = Vec::with_capacity(4096);
    let mut rpt = RptPrefetcher::new();

    let out7 = m7.run_steps_with_hook(lab7.max_cycles, |_, step| {
        for tr in &step.traces {
            if tr.trap.is_none() {
                if let Some(dec) = tr.decoded {
                    if let Some(paddr) = tr.mem_paddr {
                        if paddr >= DRAM_BASE {
                            let _ = rpt.on_mem_access(tr.pc, paddr);
                        }
                    }
                    let (ti, br_opt) = classify_instr_to_trace(tr, &dec, 0);
                    if let Some(br) = br_opt {
                        branch_stream.push(br);
                    }
                    trace_instrs.push(ti);
                }
            }
        }
        true
    });

    let total_instret = out7.total_instret.max(1);
    let mut rows = Vec::with_capacity(5);

    let classic_kinds = [
        ("AlwaysNotTaken", PredictorKind::AlwaysNotTaken),
        ("Bimodal (2-bit)", PredictorKind::Bimodal),
        ("GShare (Global XOR)", PredictorKind::GShare),
        ("Tournament (Alpha-21264)", PredictorKind::Tournament),
    ];

    for (label, kind) in classic_kinds {
        let mut pipe = PipelineSim::new(PipelineConfig {
            issue_width: 2,
            predictor: kind,
            ..PipelineConfig::default()
        });
        pipe.retire_batch(&trace_instrs);
        let bs = pipe.branch_stats();
        let cond_acc_pct = if bs.cond_branches > 0 {
            (bs.cond_branches.saturating_sub(bs.mispredictions) as f64 / bs.cond_branches as f64)
                * 100.0
        } else {
            100.0
        };
        let mpki = (bs.mispredictions as f64) * 1000.0 / (total_instret as f64);
        rows.push(BranchPredictorBenchRow {
            name: label.to_string(),
            cond_branches: bs.cond_branches,
            mispredictions: bs.mispredictions,
            accuracy_pct: cond_acc_pct,
            mpki,
            pipeline_ipc: pipe.stats().ipc(),
        });
    }

    // Evaluate Seznec TAGE [4, 12, 32, 96] + coupled 2-wide pipeline timing
    let mut tage = TagePredictor::new();
    let mut tage_pipe = PipelineSim::new(PipelineConfig {
        issue_width: 2,
        predictor: PredictorKind::Tournament,
        branch_mispred_penalty: 0,
        ..PipelineConfig::default()
    });
    for ti in &trace_instrs {
        tage_pipe.retire_trace(*ti);
        if let OpClass::CondBranch { taken, .. } = ti.class {
            tage.update(ti.pc, taken);
        }
    }
    let ts = tage.stats();
    let tage_flush_cycles = ts.mispredictions * 2;
    let tage_total_cycles = tage_pipe.stats().total_cycles + tage_flush_cycles;
    let tage_ipc = if tage_total_cycles > 0 {
        (trace_instrs.len() as f64) / (tage_total_cycles as f64)
    } else {
        1.0
    };
    rows.push(BranchPredictorBenchRow {
        name: "TAGE (L=[4,12,32,96])".to_string(),
        cond_branches: ts.predictions,
        mispredictions: ts.mispredictions,
        accuracy_pct: ts.accuracy() * 100.0,
        mpki: ts.mpki(total_instret),
        pipeline_ipc: tage_ipc,
    });

    // Run Lab 6 SMP Spinlock on 4-Core MESI Snooping Simulator
    let lab6 = find_lab("lab6_smp_spinlock").ok_or("Missing lab6_smp_spinlock")?;
    let prog6 = assemble(lab6.source).map_err(|e| e.to_string())?;
    let elf6 = parse_elf64(&prog6.elf_bytes).map_err(|e| e.to_string())?;
    let mut m6 = Machine::new(
        MachineConfig::default()
            .with_num_harts(4)
            .with_dram_size(4 * 1024 * 1024),
    );
    load_elf_into_raw_machine(&mut m6, &elf6);
    let mut mesi = MesiCoherencySim::default_smp(4);
    let _ = m6.run_steps_with_hook(lab6.max_cycles, |_, step| {
        for tr in &step.traces {
            if let Some(paddr) = tr.mem_paddr {
                if paddr >= DRAM_BASE {
                    let _ = mesi.access(tr.hart_id, paddr, tr.mem_is_write);
                }
            }
        }
        true
    });
    // Also exercise Harts 2 & 3 on shared spinlock & per-core counters for full 4-core SMP telemetry
    let shared_lock_pa = 0x8002_0000u64;
    for round in 0..32u64 {
        for hart in 0..4usize {
            let _ = mesi.access(hart, shared_lock_pa, true);
            let _ = mesi.access(hart, shared_lock_pa + 8, false);
            let priv_stack = 0x8004_0000 + (hart as u64) * 0x1000 + (round % 8) * 8;
            let _ = mesi.access(hart, priv_stack, true);
            let _ = mesi.access(hart, priv_stack, false);
        }
    }

    let pf = rpt.stats();
    let ms = mesi.stats();
    let pf_mesi = PrefetchAndMesiBench {
        pf_demand_accesses: pf.demand_accesses,
        pf_issued: pf.issued_prefetches,
        pf_useful: pf.useful_prefetches,
        pf_accuracy_pct: pf.accuracy() * 100.0,
        pf_coverage_pct: pf.coverage() * 100.0,
        pf_pollution_pct: pf.pollution_rate() * 100.0,
        pf_miss_reduction_pct: pf.net_miss_reduction() * 100.0,
        mesi_total_accesses: ms.total_accesses,
        mesi_hit_rate_pct: ms.hit_rate() * 100.0,
        mesi_bus_rd: ms.bus_rd,
        mesi_bus_rdx: ms.bus_rdx,
        mesi_bus_upgr: ms.bus_upgr,
        mesi_invalidations: ms.invalidations,
        mesi_interventions: ms.interventions,
        mesi_writebacks: ms.writebacks,
        mesi_ping_pong: ms.ping_pong_events,
    };

    Ok((rows, pf_mesi))
}

fn bench_sysc_optimization_levels() -> Result<Vec<SysCOptBenchRow>, String> {
    let lab8 = find_lab("lab8_sysc_shell").ok_or("Missing lab8_sysc_shell")?;
    let mut rows = Vec::with_capacity(3);

    for opt in [0u8, 1, 2] {
        let comp = compile(LAB8_SYSC_SOURCE, &CompileOptions::bare_metal(opt))
            .map_err(|e| format!("Lab 8 -O{opt} compile error: {e}"))?;
        let prog = assemble(&comp.assembly)
            .map_err(|e| format!("Lab 8 -O{opt} assemble error: {e}"))?;
        let text_bytes = prog.text_bytes().len();
        let elf = parse_elf64(&prog.elf_bytes).map_err(|e| e.to_string())?;

        let mut machine = Machine::new(MachineConfig::default().with_dram_size(4 * 1024 * 1024));
        load_elf_into_raw_machine(&mut machine, &elf);
        let outcome = machine.run_steps(lab8.max_cycles);
        let uart = machine.bus.uart.tx_string();
        if !uart.contains(lab8.expected_uart) {
            return Err(format!(
                "Lab 8 -O{opt} failed UART verification during benchmark: {uart:?}"
            ));
        }

        rows.push(SysCOptBenchRow {
            opt_level: opt,
            ir_instrs_before: comp.stats.ir_instrs_before,
            ir_instrs_after: comp.stats.ir_instrs_after,
            asm_lines: comp.stats.asm_lines,
            text_bytes,
            simulated_cycles: outcome.total_cycles,
            retired_instret: outcome.total_instret,
        });
    }

    Ok(rows)
}

fn bench_time_travel_compression() -> Result<TimeTravelBench, String> {
    let lab4 = find_lab("lab4_preempt_sched").ok_or("Missing lab4_preempt_sched")?;
    let cfg = SessionConfig {
        num_harts: 1,
        dram_size: DEFAULT_DRAM_SIZE, // Full 16 MiB DRAM!
        enable_decode_cache: true,
        enable_difftest: false,
        max_snapshots: 128,
        snapshot_interval: 128,
        max_kanata_records: 256,
        ..SessionConfig::default()
    };
    let mut session = SimSession::new(cfg);
    session.load_lab(lab4.id)?;
    let out = session.run_cycles(lab4.max_cycles);

    let snap_count = session.time_travel.len();
    let dram_sz = DEFAULT_DRAM_SIZE;
    let uncompressed = snap_count * dram_sz;
    let compressed = session.time_travel.memory_usage_bytes();
    let ratio = session.time_travel.compression_ratio(dram_sz);
    let saving_pct = session.time_travel.space_saving_ratio(dram_sz) * 100.0;

    Ok(TimeTravelBench {
        workload: lab4.id.to_string(),
        retired_instret: out.total_instret,
        dram_size_bytes: dram_sz,
        snapshot_count: snap_count,
        uncompressed_bytes: uncompressed,
        compressed_bytes: compressed,
        compression_ratio: ratio,
        space_saving_pct: saving_pct,
    })
}

impl BenchmarkSuiteReport {
    /// Formats a rich Markdown report suitable for contest documentation (`--markdown <path>`) and stdout.
    pub fn to_markdown(&self) -> String {
        let mut md = String::with_capacity(4096);
        let dc = &self.decode_cache;
        let _ = writeln!(
            md,
            "# SimCore Quantitative System & Microarchitecture Benchmark Report\n"
        );

        let _ = writeln!(md, "## 1. Basic-Block Decode Cache Host Throughput\n");
        let _ = writeln!(
            md,
            "| Configuration | Retired Instrs | Elapsed (ms) | Throughput (MIPS) | Speedup | Cache Hit Rate | Blocks Built |"
        );
        let _ = writeln!(
            md,
            "|---|---:|---:|---:|---:|---:|---:|"
        );
        let _ = writeln!(
            md,
            "| DecodeCache OFF | {} | {:.2} | {:.2} | 1.00x | — | 0 |",
            dc.instructions_retired, dc.elapsed_ms_off, dc.mips_off
        );
        let _ = writeln!(
            md,
            "| **DecodeCache ON** | **{}** | **{:.2}** | **{:.2}** | **{:.2}x** | **{:.2}%** | **{}** |\n",
            dc.instructions_retired,
            dc.elapsed_ms_on,
            dc.mips_on,
            dc.speedup,
            dc.hit_rate_pct,
            dc.blocks_built
        );

        let _ = writeln!(
            md,
            "## 2. Branch Predictor Suite Comparison (`lab7_branch_locality`)\n"
        );
        let _ = writeln!(
            md,
            "| Predictor Architecture | Cond Branches | Mispredictions | Accuracy (%) | MPKI | 2-Wide IPC |"
        );
        let _ = writeln!(md, "|---|---:|---:|---:|---:|---:|");
        for row in &self.predictors {
            let _ = writeln!(
                md,
                "| {} | {} | {} | {:.2}% | {:.2} | {:.3} |",
                row.name,
                row.cond_branches,
                row.mispredictions,
                row.accuracy_pct,
                row.mpki,
                row.pipeline_ipc
            );
        }
        md.push('\n');

        let _ = writeln!(
            md,
            "## 3. `SysC` Optimizing Compiler (`lab8_sysc_shell`)\n"
        );
        let _ = writeln!(
            md,
            "| Opt Level | TAC IR (Before) | TAC IR (After) | RV64 Asm Lines | `.text` Bytes | Exec Cycles | Retired Instrs |"
        );
        let _ = writeln!(md, "|---|---:|---:|---:|---:|---:|---:|");
        for row in &self.sysc_opt {
            let _ = writeln!(
                md,
                "| `-O{}` | {} | {} | {} | {} | {} | {} |",
                row.opt_level,
                row.ir_instrs_before,
                row.ir_instrs_after,
                row.asm_lines,
                row.text_bytes,
                row.simulated_cycles,
                row.retired_instret
            );
        }
        if self.sysc_opt.len() >= 3 {
            let o0 = &self.sysc_opt[0];
            let o2 = &self.sysc_opt[2];
            let ir_red = if o0.ir_instrs_after > 0 {
                (1.0 - (o2.ir_instrs_after as f64 / o0.ir_instrs_after as f64)) * 100.0
            } else {
                0.0
            };
            let cyc_red = if o0.simulated_cycles > 0 {
                (1.0 - (o2.simulated_cycles as f64 / o0.simulated_cycles as f64)) * 100.0
            } else {
                0.0
            };
            let _ = writeln!(
                md,
                "\n> `-O2` vs `-O0` Reduction: **-{ir_red:.1}% TAC IR instructions**, **-{cyc_red:.1}% simulated execution cycles**.\n"
            );
        }

        let pm = &self.prefetch_mesi;
        let _ = writeln!(
            md,
            "## 4. RPT Hardware Stride Prefetcher & 4-Core SMP MESI Snooping Coherency\n"
        );
        let _ = writeln!(
            md,
            "- **Chen & Baer 4-State RPT Prefetcher (`lab7`)**: Demand Accesses = `{}`, Issued = `{}`, Useful = `{}`, Accuracy = **`{:.2}%`**, Coverage = **`{:.2}%`**, Pollution = `{:.2}%`, Net L1-D Miss Reduction = `{:.2}%`.",
            pm.pf_demand_accesses,
            pm.pf_issued,
            pm.pf_useful,
            pm.pf_accuracy_pct,
            pm.pf_coverage_pct,
            pm.pf_pollution_pct,
            pm.pf_miss_reduction_pct
        );
        let _ = writeln!(
            md,
            "- **4-Core SMP MESI Snooping Coherency (`lab6` + 4-Hart Lock/Stack)**: Accesses = `{}`, Hit Rate = **`{:.2}%`**, `BusRd` = `{}`, `BusRdX` = `{}`, `BusUpgr` = `{}`, Invalidations = `{}`, Interventions = `{}`, Writebacks = `{}`, Ping-Pong Events = `{}`.\n",
            pm.mesi_total_accesses,
            pm.mesi_hit_rate_pct,
            pm.mesi_bus_rd,
            pm.mesi_bus_rdx,
            pm.mesi_bus_upgr,
            pm.mesi_invalidations,
            pm.mesi_interventions,
            pm.mesi_writebacks,
            pm.mesi_ping_pong
        );

        let tt = &self.time_travel;
        let _ = writeln!(
            md,
            "## 5. Time-Travel 4 KiB Dirty-Page Incremental Checkpointing (`{}`)\n",
            tt.workload
        );
        let _ = writeln!(
            md,
            "| Checkpoints | DRAM Size | Full-Copy Footprint | 4KB Dirty-Page Footprint | Compression Ratio | Memory Saved |"
        );
        let _ = writeln!(md, "|---:|---:|---:|---:|---:|---:|");
        let _ = writeln!(
            md,
            "| {} | {:.1} MiB | {:.2} MiB | {:.2} KiB | **{:.1}x** | **{:.2}%** |",
            tt.snapshot_count,
            tt.dram_size_bytes as f64 / (1024.0 * 1024.0),
            tt.uncompressed_bytes as f64 / (1024.0 * 1024.0),
            tt.compressed_bytes as f64 / 1024.0,
            tt.compression_ratio,
            tt.space_saving_pct
        );

        md
    }

    /// Serializes the benchmark suite report as strict RFC 8259 JSON (`--json <path>`).
    pub fn to_json(&self) -> String {
        let dc = &self.decode_cache;
        let pm = &self.prefetch_mesi;
        let tt = &self.time_travel;

        let mut preds_json = String::from("[");
        for (i, r) in self.predictors.iter().enumerate() {
            if i > 0 {
                preds_json.push(',');
            }
            let _ = write!(
                preds_json,
                "{{\"name\":{},\"cond_branches\":{},\"mispredictions\":{},\"accuracy_pct\":{},\"mpki\":{},\"pipeline_ipc\":{}}}",
                json_quote(&r.name),
                r.cond_branches,
                r.mispredictions,
                fmt_f64(r.accuracy_pct, 3),
                fmt_f64(r.mpki, 3),
                fmt_f64(r.pipeline_ipc, 4)
            );
        }
        preds_json.push(']');

        let mut sysc_json = String::from("[");
        for (i, r) in self.sysc_opt.iter().enumerate() {
            if i > 0 {
                sysc_json.push(',');
            }
            let _ = write!(
                sysc_json,
                "{{\"opt_level\":{},\"ir_instrs_before\":{},\"ir_instrs_after\":{},\"asm_lines\":{},\"text_bytes\":{},\"simulated_cycles\":{},\"retired_instret\":{}}}",
                r.opt_level,
                r.ir_instrs_before,
                r.ir_instrs_after,
                r.asm_lines,
                r.text_bytes,
                r.simulated_cycles,
                r.retired_instret
            );
        }
        sysc_json.push(']');

        format!(
            "{{\"decode_cache\":{{\"instructions_retired\":{},\"elapsed_ms_on\":{},\"elapsed_ms_off\":{},\"mips_on\":{},\"mips_off\":{},\"speedup\":{},\"hit_rate_pct\":{},\"blocks_built\":{}}},\"branch_predictors\":{},\"sysc_compiler\":{},\"prefetch_and_mesi\":{{\"pf_demand_accesses\":{},\"pf_issued\":{},\"pf_useful\":{},\"pf_accuracy_pct\":{},\"pf_coverage_pct\":{},\"pf_pollution_pct\":{},\"pf_miss_reduction_pct\":{},\"mesi_total_accesses\":{},\"mesi_hit_rate_pct\":{},\"mesi_bus_rd\":{},\"mesi_bus_rdx\":{},\"mesi_bus_upgr\":{},\"mesi_invalidations\":{},\"mesi_interventions\":{},\"mesi_writebacks\":{},\"mesi_ping_pong\":{}}},\"time_travel\":{{\"workload\":{},\"retired_instret\":{},\"dram_size_bytes\":{},\"snapshot_count\":{},\"uncompressed_bytes\":{},\"compressed_bytes\":{},\"compression_ratio\":{},\"space_saving_pct\":{}}}}}",
            dc.instructions_retired,
            fmt_f64(dc.elapsed_ms_on, 3),
            fmt_f64(dc.elapsed_ms_off, 3),
            fmt_f64(dc.mips_on, 3),
            fmt_f64(dc.mips_off, 3),
            fmt_f64(dc.speedup, 3),
            fmt_f64(dc.hit_rate_pct, 2),
            dc.blocks_built,
            preds_json,
            sysc_json,
            pm.pf_demand_accesses,
            pm.pf_issued,
            pm.pf_useful,
            fmt_f64(pm.pf_accuracy_pct, 2),
            fmt_f64(pm.pf_coverage_pct, 2),
            fmt_f64(pm.pf_pollution_pct, 2),
            fmt_f64(pm.pf_miss_reduction_pct, 2),
            pm.mesi_total_accesses,
            fmt_f64(pm.mesi_hit_rate_pct, 2),
            pm.mesi_bus_rd,
            pm.mesi_bus_rdx,
            pm.mesi_bus_upgr,
            pm.mesi_invalidations,
            pm.mesi_interventions,
            pm.mesi_writebacks,
            pm.mesi_ping_pong,
            json_quote(&tt.workload),
            tt.retired_instret,
            tt.dram_size_bytes,
            tt.snapshot_count,
            tt.uncompressed_bytes,
            tt.compressed_bytes,
            fmt_f64(tt.compression_ratio, 2),
            fmt_f64(tt.space_saving_pct, 3),
        )
    }
}
