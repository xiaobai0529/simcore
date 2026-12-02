//! Unified Full-System Co-Simulation Session Engine (`session.rs`).
//!
//! [`SimSession`] couples the multi-hart SMP RV64IMAC execution engine ([`Machine`]) with:
//! - Cycle-accurate 5-stage / dual-issue [`PipelineSim`] & [`MesiCoherencySim`] (`simcore-pipeline`),
//! - Seznec [`TagePredictor`], Chen & Baer [`RptPrefetcher`], XiangShan/NEMU-style lockstep
//!   [`DiffTestEngine`], eBPF-inspired [`SimProbeVm`], and [`KanataExporter`] (`simcore-frontier`),
//! - 4 KiB sparse dirty-page [`TimeTravelLog`], shadow-stack [`ExecutionProfiler`] (SVG FlameGraph
//!   & Perfetto JSON), and deterministic [`FaultInjector`] (`simcore-trace`),
//! - Built-in `SysC` optimizing compiler (`simcore-compiler`) & RV64 assembler/ELF64 loader (`simcore-asm`).

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use simcore_asm::{
    assemble, parse_elf64, AsmSymbol, ELF_MAGIC, LoadSegment, LoadedElf,
};
use simcore_compiler::{compile, CompileOptions, CompileOutput};
use simcore_core::{
    peek_translate_vaddr, CoreStateSnapshot, DisasmLine, Machine, MachineConfig, RunOutcome,
    SSTATUS_READ_MASK, StepResult, StepTrace, StopReason,
};
use simcore_frontier::{
    render_roofline_svg, ArchStateFrame, DiffMismatchReport, DiffTestEngine,
    EquivalenceCertificate, KanataExporter, KanataInstructionLifecycle, ProbeAttachPoint,
    ProbeContext, ProbeOp, RooflineCeilings, RooflineModel, RptPrefetcher, RptState, SimProbeVm,
    TagePredictor, WorkloadPoint,
};
use simcore_hw::{DEFAULT_DRAM_SIZE, DRAM_BASE};
use simcore_isa::{decode, disassemble, DecodedInstr, Instr, PrivMode};
use simcore_pipeline::{
    MesiCoherencySim, MesiState, OooCoreSim, OpClass, PipelineConfig, PipelineSim, PredictorKind,
    TraceInstr,
};
use simcore_trace::{
    apply_dram_bit_flip, apply_virtio_sector_corruption, CounterSample, ExecutionProfiler,
    FaultAction, FaultInjector, HartSnapshot, RewindPlan, SymbolTable, TimeTravelLog,
};

use crate::labs::{find_lab, LabVerificationReport, UnifiedLabSpec};

/// Configuration parameters for a [`SimSession`].
#[derive(Debug, Clone)]
pub struct SessionConfig {
    /// Number of SMP hardware threads (`1..=8`).
    pub num_harts: usize,
    /// Physical DRAM size in bytes at `0x8000_0000`.
    pub dram_size: usize,
    /// Enable Basic-Block Decode Cache on the primary DUT [`Machine`].
    pub enable_decode_cache: bool,
    /// Enable lockstep golden-reference [`DiffTestEngine`] cosimulation (`DUT` vs uncached `REF`).
    pub enable_difftest: bool,
    /// Superscalar issue width (`1` = classic 5-stage, `2` = dual-issue).
    pub issue_width: u8,
    /// Pipeline branch predictor policy.
    pub predictor: PredictorKind,
    /// Maximum 4 KiB incremental checkpoints retained in [`TimeTravelLog`].
    pub max_snapshots: usize,
    /// Checkpoint sampling interval in executed machine steps.
    pub snapshot_interval: u64,
    /// Maximum instruction lifecycles recorded in [`KanataExporter`] (`0` disables limit).
    pub max_kanata_records: usize,
}

impl Default for SessionConfig {
    fn default() -> Self {
        Self {
            num_harts: 1,
            dram_size: DEFAULT_DRAM_SIZE,
            enable_decode_cache: true,
            enable_difftest: false,
            issue_width: 2,
            predictor: PredictorKind::Tournament,
            max_snapshots: 128,
            snapshot_interval: 256,
            max_kanata_records: 2048,
        }
    }
}

impl SessionConfig {
    /// Preset tailored for interactive **SimCore Studio** (`4` SMP harts, `DiffTest` enabled,
    /// dual-issue pipeline, fine-grained 4 KiB Time-Travel checkpoints).
    pub fn studio_default() -> Self {
        Self {
            num_harts: 4,
            dram_size: DEFAULT_DRAM_SIZE,
            enable_decode_cache: true,
            enable_difftest: true,
            issue_width: 2,
            predictor: PredictorKind::Tournament,
            max_snapshots: 160,
            snapshot_interval: 512,
            max_kanata_records: 2048,
        }
    }
}

/// Reloadable boot image retained by [`SimSession`] so [`SimSession::reset`] cleanly reboots.
#[derive(Debug, Clone)]
struct BootPayload {
    entry: u64,
    segments: Vec<LoadSegment>,
    symbols: Vec<AsmSymbol>,
    lab_id: Option<String>,
    required_harts: usize,
}

impl Default for BootPayload {
    fn default() -> Self {
        Self {
            entry: DRAM_BASE,
            segments: Vec::new(),
            symbols: Vec::new(),
            lab_id: None,
            required_harts: 1,
        }
    }
}

/// Companion lightweight CPU/peripheral snapshot paired with a [`TimeTravelLog`] 4 KiB dirty-page checkpoint.
#[derive(Debug, Clone)]
struct SessionCheckpointMeta {
    step: u64,
    dut_core: CoreStateSnapshot,
    ref_core: Option<CoreStateSnapshot>,
    dut_trap_len: usize,
    ref_trap_len: usize,
}

/// Unified Full-System Co-Simulation Session.
pub struct SimSession {
    /// Session configuration.
    pub config: SessionConfig,
    /// Primary Device-Under-Test (`DUT`) full-system virtual machine.
    pub machine: Machine,
    /// Optional uncached Golden Reference (`REF`) virtual machine for lockstep `DiffTest`.
    pub ref_machine: Option<Machine>,
    /// Classic 1-wide 5-stage in-order reference pipeline simulator.
    pub scalar_pipeline: PipelineSim,
    /// Cycle-accurate 5-stage / dual-issue pipeline timing simulator.
    pub pipeline: PipelineSim,
    /// 4-wide out-of-order (`ROB=64, PRF=96, LSQ=16`) superscalar timing simulator.
    pub ooo: OooCoreSim,
    /// Multi-core SMP MESI snooping cache coherency simulator.
    pub mesi: MesiCoherencySim,
    /// Seznec TAGE geometric-history branch predictor (`L = [4, 12, 32, 96]`).
    pub tage: TagePredictor,
    /// Chen & Baer 4-state PC-indexed RPT hardware stride prefetcher.
    pub prefetcher: RptPrefetcher,
    /// XiangShan/NEMU-style lockstep architectural cosimulation engine.
    pub difftest: DiffTestEngine,
    /// eBPF-inspired safe static-verified kernel probe VM.
    pub probe_vm: SimProbeVm,
    /// Konata-compatible `Kanata\t0004` pipeline trace exporter.
    pub kanata: KanataExporter,
    /// 4 KiB sparse dirty-page incremental checkpoint & reverse-debugging log.
    pub time_travel: TimeTravelLog,
    /// Non-intrusive shadow-call-stack profiler (SVG FlameGraph & Perfetto JSON).
    pub profiler: ExecutionProfiler,
    /// Deterministic hardware fault injector.
    pub fault_injector: FaultInjector,
    /// Resolved symbol lookup table for current guest image.
    pub symbols: SymbolTable,
    /// Currently loaded built-in lab identifier, if any.
    pub active_lab_id: Option<String>,
    /// First `DiffTest` mismatch encountered during execution, if any.
    pub last_difftest_mismatch: Option<DiffMismatchReport>,
    /// Cumulative data memory traffic bytes observed for Berkeley Roofline modeling.
    pub mem_traffic_bytes: u64,

    last_rpt_state: RptState,
    kanata_recorded: usize,
    recent_disasm: BTreeMap<u64, String>,
    tracked_mesi_lines: Vec<(u64, String)>,
    exec_steps: u64,
    checkpoint_meta: BTreeMap<u64, SessionCheckpointMeta>,
    boot: BootPayload,
}

impl SimSession {
    /// Creates a new [`SimSession`] with `config`.
    pub fn new(config: SessionConfig) -> Self {
        let m_cfg = MachineConfig::default()
            .with_num_harts(config.num_harts.max(1))
            .with_dram_size(config.dram_size)
            .with_decode_cache(config.enable_decode_cache);
        let machine = Machine::new(m_cfg.clone());
        let ref_machine = if config.enable_difftest {
            Some(Machine::new(m_cfg.with_decode_cache(false)))
        } else {
            None
        };

        let pipe_cfg = PipelineConfig {
            issue_width: config.issue_width.max(1),
            predictor: config.predictor,
            ..PipelineConfig::default()
        };
        let mesi_cores = config.num_harts.clamp(4, 8);

        let mut session = Self {
            scalar_pipeline: PipelineSim::new(PipelineConfig::classic_5stage()),
            pipeline: PipelineSim::new(pipe_cfg),
            ooo: OooCoreSim::default_4wide(),
            mesi: MesiCoherencySim::default_smp(mesi_cores),
            tage: TagePredictor::new(),
            prefetcher: RptPrefetcher::new(),
            difftest: DiffTestEngine::new(64),
            probe_vm: SimProbeVm::new(),
            kanata: KanataExporter::new(),
            time_travel: TimeTravelLog::new(config.max_snapshots.max(4), config.snapshot_interval.max(1)),
            profiler: ExecutionProfiler::with_empty_symbols(),
            fault_injector: FaultInjector::new(),
            symbols: SymbolTable::new(),
            active_lab_id: None,
            last_difftest_mismatch: None,
            mem_traffic_bytes: 0,
            last_rpt_state: RptState::Init,
            kanata_recorded: 0,
            recent_disasm: BTreeMap::new(),
            tracked_mesi_lines: Vec::new(),
            exec_steps: 0,
            checkpoint_meta: BTreeMap::new(),
            boot: BootPayload::default(),
            machine,
            ref_machine,
            config,
        };
        session.reinit_observability_and_baseline();
        session
    }

    /// Creates an interactive **SimCore Studio** session pre-configured with 4 SMP harts and `DiffTest`.
    pub fn new_studio() -> Self {
        let mut s = Self::new(SessionConfig::studio_default());
        let _ = s.load_lab("lab1_hello_uart");
        s
    }

    /// Returns the number of executed step-cycles recorded in the Time-Travel timeline.
    pub fn executed_steps(&self) -> u64 {
        self.exec_steps
    }

    /// Returns the most recently observed Chen & Baer 4-state RPT prefetcher state.
    pub fn last_rpt_state(&self) -> RptState {
        self.last_rpt_state
    }

    /// Returns cached disassembly string for `pc` if recently retired.
    pub fn disasm_for_pc(&self, pc: u64) -> Option<&str> {
        self.recent_disasm.get(&pc).map(String::as_str)
    }

    /// Returns tracked 64B cache lines `(line_addr, label)` for MESI visualization.
    pub fn tracked_mesi_lines(&self) -> &[(u64, String)] {
        &self.tracked_mesi_lines
    }

    /// Loads one of the **11 Built-in Labs** (`lab1_hello_uart` .. `lab11_sv48_virtio_rng`) by ID, prefix, or number.
    pub fn load_lab(&mut self, query: &str) -> Result<UnifiedLabSpec, String> {
        let spec = find_lab(query).ok_or_else(|| format!("Unknown built-in lab '{query}'"))?;
        let target_harts = self.config.num_harts.max(spec.required_harts);
        if spec.is_sysc {
            let (_, _) = self.load_sysc_source_internal(
                spec.source,
                2,
                Some(target_harts),
                Some(spec.id.to_string()),
            )?;
        } else {
            let prog = assemble(spec.source).map_err(|e| format!("Lab {} asm error: {e}", spec.id))?;
            let elf = parse_elf64(&prog.elf_bytes)
                .map_err(|e| format!("Lab {} ELF error: {e}", spec.id))?;
            self.install_elf_payload(elf, target_harts, Some(spec.id.to_string()));
        }
        Ok(spec)
    }

    /// Assembles RV64IMAC + B + Zicond assembly text and loads the resulting ELF64 image & symbols into the session.
    pub fn load_asm_source(
        &mut self,
        source: &str,
        override_harts: Option<usize>,
    ) -> Result<LoadedElf, String> {
        let prog = assemble(source).map_err(|e| e.to_string())?;
        let elf = parse_elf64(&prog.elf_bytes).map_err(|e| e.to_string())?;
        let harts = override_harts.unwrap_or_else(|| self.config.num_harts.max(1));
        self.install_elf_payload(elf.clone(), harts, None);
        Ok(elf)
    }

    /// Compiles `SysC` source at `opt_level` (`0..=3`), assembles the emitted RV64/RVA23 code into ELF64,
    /// and boots it in the session.
    pub fn load_sysc_source(
        &mut self,
        source: &str,
        opt_level: u8,
        override_harts: Option<usize>,
    ) -> Result<(CompileOutput, LoadedElf), String> {
        self.load_sysc_source_internal(source, opt_level, override_harts, None)
    }

    fn load_sysc_source_internal(
        &mut self,
        source: &str,
        opt_level: u8,
        override_harts: Option<usize>,
        lab_id: Option<String>,
    ) -> Result<(CompileOutput, LoadedElf), String> {
        let opts = CompileOptions::bare_metal(opt_level.min(3));
        let comp = compile(source, &opts).map_err(|e| e.to_string())?;
        let prog = assemble(&comp.assembly)
            .map_err(|e| format!("Assembler error on SysC output: {e}"))?;
        let elf = parse_elf64(&prog.elf_bytes).map_err(|e| e.to_string())?;
        let harts = override_harts.unwrap_or_else(|| self.config.num_harts.max(1));
        self.install_elf_payload(elf.clone(), harts, lab_id);
        Ok((comp, elf))
    }

    /// Parses and loads an RV64 ELF64 binary image into the session.
    pub fn load_elf_bytes(
        &mut self,
        elf_bytes: &[u8],
        override_harts: Option<usize>,
    ) -> Result<LoadedElf, String> {
        let elf = parse_elf64(elf_bytes).map_err(|e| e.to_string())?;
        let harts = override_harts.unwrap_or_else(|| self.config.num_harts.max(1));
        self.install_elf_payload(elf.clone(), harts, None);
        Ok(elf)
    }

    /// Loads a raw flat binary slice at `base_paddr` (`0x8000_0000` typically) and boots at `base_paddr`.
    pub fn load_flat_binary_bytes(
        &mut self,
        bytes: &[u8],
        base_paddr: u64,
        override_harts: Option<usize>,
    ) -> Result<(), String> {
        if base_paddr < DRAM_BASE {
            return Err(format!(
                "Flat binary load address 0x{base_paddr:x} is below DRAM_BASE (0x{DRAM_BASE:x})"
            ));
        }
        let seg = LoadSegment {
            vaddr: base_paddr,
            paddr: base_paddr,
            memsz: bytes.len() as u64,
            data: bytes.to_vec(),
            flags: 0x7,
        };
        let elf = LoadedElf {
            entry: base_paddr,
            segments: vec![seg],
            symbols: vec![AsmSymbol {
                name: "_start".to_string(),
                addr: base_paddr,
                size: bytes.len() as u64,
            }],
        };
        let harts = override_harts.unwrap_or_else(|| self.config.num_harts.max(1));
        self.install_elf_payload(elf, harts, None);
        Ok(())
    }

    /// Universal loader accepting a built-in lab ID OR filesystem path (`.sc`, `.S`/`.s`, `.elf`, `.bin`).
    pub fn load_path(
        &mut self,
        path_or_lab: &str,
        opt_level: u8,
        override_harts: Option<usize>,
    ) -> Result<String, String> {
        let p = Path::new(path_or_lab);
        if !p.exists() {
            if let Some(spec) = find_lab(path_or_lab) {
                if let Some(h) = override_harts {
                    self.config.num_harts = h.max(spec.required_harts);
                }
                let loaded = self.load_lab(spec.id)?;
                return Ok(format!("Built-in {} ({})", loaded.id, loaded.title));
            }
            return Err(format!(
                "File or built-in lab not found: '{path_or_lab}'"
            ));
        }

        let bytes = fs::read(p).map_err(|e| format!("Failed to read '{path_or_lab}': {e}"))?;
        let ext = p
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();

        if bytes.starts_with(&ELF_MAGIC) || ext == "elf" {
            let elf = self.load_elf_bytes(&bytes, override_harts)?;
            Ok(format!(
                "ELF64 '{}' (entry=0x{:x}, segments={}, symbols={})",
                path_or_lab,
                elf.entry,
                elf.segments.len(),
                elf.symbols.len()
            ))
        } else if ext == "sc" {
            let src = std::str::from_utf8(&bytes)
                .map_err(|e| format!("Invalid UTF-8 in SysC file '{path_or_lab}': {e}"))?;
            let (comp, elf) = self.load_sysc_source(src, opt_level, override_harts)?;
            Ok(format!(
                "SysC -O{} '{}' (entry=0x{:x}, TAC {}->{} instrs, {} asm lines)",
                opt_level.min(3),
                path_or_lab,
                elf.entry,
                comp.stats.ir_instrs_before,
                comp.stats.ir_instrs_after,
                comp.stats.asm_lines
            ))
        } else if ext == "s" || ext == "asm" {
            let src = std::str::from_utf8(&bytes)
                .map_err(|e| format!("Invalid UTF-8 in assembly file '{path_or_lab}': {e}"))?;
            let elf = self.load_asm_source(src, override_harts)?;
            Ok(format!(
                "Assembly '{}' (entry=0x{:x}, segments={}, symbols={})",
                path_or_lab,
                elf.entry,
                elf.segments.len(),
                elf.symbols.len()
            ))
        } else {
            self.load_flat_binary_bytes(&bytes, DRAM_BASE, override_harts)?;
            Ok(format!(
                "Flat binary '{}' ({} bytes @ 0x{:x})",
                path_or_lab,
                bytes.len(),
                DRAM_BASE
            ))
        }
    }

    fn install_elf_payload(
        &mut self,
        elf: LoadedElf,
        num_harts: usize,
        lab_id: Option<String>,
    ) {
        self.boot = BootPayload {
            entry: elf.entry,
            segments: elf.segments,
            symbols: elf.symbols,
            lab_id: lab_id.clone(),
            required_harts: num_harts.max(1),
        };
        self.active_lab_id = lab_id;
        self.reset();
    }

    /// Resets the machine, reference machine (`DiffTest`), microarchitectural models, profiler,
    /// and Time-Travel checkpoints back to cycle `0` of the currently loaded boot image.
    pub fn reset(&mut self) {
        let saved_bps = self.machine.breakpoints.clone();
        let target_harts = self
            .config
            .num_harts
            .max(self.boot.required_harts)
            .clamp(1, 8);

        let dut_cfg = MachineConfig::default()
            .with_num_harts(target_harts)
            .with_dram_size(self.config.dram_size)
            .with_decode_cache(self.config.enable_decode_cache);
        self.machine = Machine::new(dut_cfg.clone());
        self.machine.breakpoints = saved_bps;

        self.ref_machine = if self.config.enable_difftest {
            Some(Machine::new(dut_cfg.with_decode_cache(false)))
        } else {
            None
        };

        for seg in &self.boot.segments {
            apply_segment_to_machine(&mut self.machine, seg);
            if let Some(ref mut rm) = self.ref_machine {
                apply_segment_to_machine(rm, seg);
            }
        }

        let entry = self.boot.entry;
        let _ = self.machine.boot_with_dtb(entry);
        if let Some(ref mut rm) = self.ref_machine {
            let _ = rm.boot_with_dtb(entry);
        }

        self.active_lab_id = self.boot.lab_id.clone();
        self.symbols = build_symbol_table_with_spans(&self.boot.symbols);
        self.reinit_observability_and_baseline();
    }

    fn reinit_observability_and_baseline(&mut self) {
        self.reset_microarch_and_tracers();

        self.exec_steps = 0;
        self.checkpoint_meta.clear();
        self.time_travel = TimeTravelLog::with_baseline(
            self.config.max_snapshots.max(4),
            self.config.snapshot_interval.max(1),
            self.machine.bus.dram.as_slice(),
        );
        let entry_pc = self.machine.harts[0].pc;
        self.time_travel.record_step(0, 0, entry_pc);
        self.capture_checkpoint_now();
    }

    fn reset_microarch_and_tracers(&mut self) {
        let pipe_cfg = PipelineConfig {
            issue_width: self.config.issue_width.max(1),
            predictor: self.config.predictor,
            ..PipelineConfig::default()
        };
        self.scalar_pipeline = PipelineSim::new(PipelineConfig::classic_5stage());
        self.pipeline = PipelineSim::new(pipe_cfg);
        self.ooo = OooCoreSim::default_4wide();
        let mesi_cores = self.machine.harts.len().clamp(4, 8);
        self.mesi = MesiCoherencySim::default_smp(mesi_cores);
        self.tage = TagePredictor::new();
        self.prefetcher = RptPrefetcher::new();
        self.difftest = DiffTestEngine::new(64);
        self.last_difftest_mismatch = None;
        self.mem_traffic_bytes = 0;
        self.last_rpt_state = RptState::Init;
        self.kanata = KanataExporter::new();
        self.kanata_recorded = 0;
        self.recent_disasm.clear();
        self.tracked_mesi_lines.clear();
        self.profiler = ExecutionProfiler::new(self.symbols.clone());

        self.probe_vm = SimProbeVm::new();
        for sym in self.symbols.entries() {
            self.probe_vm.register_symbol(&sym.name, sym.start);
        }
        let _ = self.probe_vm.compile_and_attach(
            "trap_counter",
            ProbeAttachPoint::OnTrap,
            "traps",
            vec![ProbeOp::LoadArg, ProbeOp::MapInc],
        );
        let _ = self.probe_vm.compile_and_attach(
            "syscall_counter",
            ProbeAttachPoint::OnSyscall,
            "syscalls",
            vec![ProbeOp::LoadArg, ProbeOp::MapInc],
        );
    }

    fn capture_checkpoint_now(&mut self) {
        let mut hart_snaps = Vec::with_capacity(self.machine.harts.len());
        for h in &self.machine.harts {
            let mut hs = HartSnapshot::new(h.hart_id, h.pc, h.priv_mode.as_u8());
            hs.gpr = h.gpr;
            hs.csr_blob = h.csrs.export_sparse_blob();
            hart_snaps.push(hs);
        }
        let snap_id = self.time_travel.record_snapshot(
            self.machine.cycles,
            self.exec_steps,
            hart_snaps,
            Vec::new(),
            self.machine.bus.dram.as_slice(),
        );
        self.checkpoint_meta.insert(
            snap_id,
            SessionCheckpointMeta {
                step: self.exec_steps,
                dut_core: self.machine.export_lightweight_snapshot(),
                ref_core: self
                    .ref_machine
                    .as_ref()
                    .map(Machine::export_lightweight_snapshot),
                dut_trap_len: self.machine.trap_log.len(),
                ref_trap_len: self
                    .ref_machine
                    .as_ref()
                    .map_or(0, |rm| rm.trap_log.len()),
            },
        );
        // Evict stale metadata if FIFO rolled off old snapshots in TimeTravelLog
        if let Some(oldest) = self.time_travel.get_snapshot(0) {
            let min_id = oldest.id;
            self.checkpoint_meta.retain(|&id, _| id >= min_id);
        }
    }

    /// Injects host serial RX bytes into `UART0` on both `DUT` and `REF` machines so lockstep stays identical.
    pub fn push_uart_rx(&mut self, bytes: &[u8]) {
        self.machine.bus.uart.push_rx(bytes);
        let _ = self.machine.bus.sync_irqs();
        if let Some(ref mut rm) = self.ref_machine {
            rm.bus.uart.push_rx(bytes);
            let _ = rm.bus.sync_irqs();
        }
    }

    /// Adds a hardware PC breakpoint.
    pub fn add_breakpoint(&mut self, pc: u64) {
        self.machine.add_breakpoint(pc);
    }

    /// Removes a hardware PC breakpoint.
    pub fn remove_breakpoint(&mut self, pc: u64) -> bool {
        self.machine.remove_breakpoint(pc)
    }

    /// Clears all registered PC breakpoints.
    pub fn clear_breakpoints(&mut self) {
        self.machine.clear_breakpoints();
    }

    /// Advances the session by one cycle (`step_cycle`), feeding all co-simulation observers,
    /// `TimeTravelLog`, and optional `DiffTestEngine`.
    pub fn step_one(&mut self) -> StepResult {
        self.step_one_internal(true)
    }

    fn step_one_internal(&mut self, record_timeline: bool) -> StepResult {
        if self.machine.is_halted() {
            return self.machine.step_cycle();
        }

        // Apply any scheduled deterministic fault-injection actions
        let actions = self.fault_injector.poll(self.machine.total_instret);
        for action in actions {
            apply_fault_to_machine(&mut self.machine, &action);
            if let Some(ref mut rm) = self.ref_machine {
                apply_fault_to_machine(rm, &action);
            }
        }

        let prev_step = self.exec_steps;
        let dut_step = self.machine.step_cycle();
        if dut_step.breakpoint_hit.is_some() {
            return dut_step;
        }

        if let Some(ref mut rm) = self.ref_machine {
            let _ = rm.step_cycle();
        }

        self.observe_retired_step(prev_step, &dut_step, record_timeline);

        if record_timeline {
            self.exec_steps = self.exec_steps.wrapping_add(1);
            if dut_step.traces.is_empty() {
                let pc0 = self.machine.harts[0].pc;
                self.time_travel.record_step(self.exec_steps, 0, pc0);
            } else {
                for tr in &dut_step.traces {
                    let cur_pc = self.machine.harts[tr.hart_id].pc;
                    self.time_travel
                        .record_step(self.exec_steps, tr.hart_id, cur_pc);
                }
            }
            if self.time_travel.should_snapshot(self.exec_steps) {
                self.capture_checkpoint_now();
            }
        }

        dut_step
    }

    fn observe_retired_step(
        &mut self,
        prev_step: u64,
        dut_step: &StepResult,
        record_timeline: bool,
    ) {
        for trace in &dut_step.traces {
            let mut commit_meta: Option<(u64, u32, String)> = None;

            if let Some(ref trap) = trace.trap {
                if record_timeline {
                    self.time_travel.record_trap(
                        prev_step,
                        trace.hart_id,
                        trap.epc,
                        trap.cause_code,
                        trap.is_interrupt,
                    );
                }
                self.profiler.on_trap_enter(
                    trace.hart_id,
                    trap.cause_code,
                    trap.is_interrupt,
                    trap.epc,
                );
                self.probe_vm.on_trap(&ProbeContext {
                    hart_id: trace.hart_id,
                    pc: trap.epc,
                    cycle: dut_step.cycle,
                    arg: trap.cause_code,
                    gpr: self.machine.harts[trace.hart_id].gpr,
                });
                commit_meta = Some((trap.epc, 0, format!("<trap:{}>", trap.cause_name)));
            } else if let Some(dec) = trace.decoded {
                if let Some(sysno) = trace.syscall_no {
                    self.profiler.on_syscall(sysno);
                    self.probe_vm.on_syscall(&ProbeContext {
                        hart_id: trace.hart_id,
                        pc: trace.pc,
                        cycle: dut_step.cycle,
                        arg: sysno,
                        gpr: self.machine.harts[trace.hart_id].gpr,
                    });
                }

                let is_trap_ret = matches!(dec.op, Instr::Mret | Instr::Sret);
                self.profiler.on_step(
                    trace.hart_id,
                    trace.pc,
                    trace.priv_mode.as_u8(),
                    trace.is_call,
                    trace.is_ret,
                    1,
                );
                if is_trap_ret {
                    self.profiler.on_trap_exit(trace.hart_id);
                }

                self.probe_vm.on_pc(&ProbeContext {
                    hart_id: trace.hart_id,
                    pc: trace.pc,
                    cycle: dut_step.cycle,
                    arg: 0,
                    gpr: self.machine.harts[trace.hart_id].gpr,
                });

                // Feed instruction fetch cache line on initial block boundary for SMP MESI visibility
                if trace.pc >= DRAM_BASE && (trace.pc & 0x3F) == 0 {
                    let coh_if = self.mesi.access(trace.hart_id, trace.pc, false);
                    self.track_mesi_line(coh_if.line_addr, false);
                }

                // Memory prefetcher & MESI coherency
                let mut extra_mem_stall = 0u16;
                if let Some(paddr) = trace.mem_paddr {
                    self.mem_traffic_bytes = self.mem_traffic_bytes.saturating_add(8);
                    if paddr >= DRAM_BASE {
                        let pf_out = self.prefetcher.on_mem_access(trace.pc, paddr);
                        self.last_rpt_state = pf_out.rpt_state;
                        let coh = self.mesi.access(trace.hart_id, paddr, trace.mem_is_write);
                        self.track_mesi_line(coh.line_addr, trace.mem_is_write);
                        if !coh.local_hit {
                            extra_mem_stall = 1;
                        }
                    }
                }

                let (trace_instr, cond_branch_outcome) =
                    classify_instr_to_trace(trace, &dec, extra_mem_stall);
                if let Some((br_pc, taken)) = cond_branch_outcome {
                    self.tage.update(br_pc, taken);
                }

                let disasm_str = disassemble(trace.pc, &dec);
                if self.recent_disasm.len() >= 256 {
                    if let Some(&first_k) = self.recent_disasm.keys().next() {
                        self.recent_disasm.remove(&first_k);
                    }
                }
                self.recent_disasm.insert(trace.pc, disasm_str.clone());

                self.scalar_pipeline.retire_trace(trace_instr);
                self.pipeline.retire_trace(trace_instr);
                self.ooo.retire_trace_mem(trace_instr, trace.mem_paddr);

                if self.config.max_kanata_records == 0
                    || self.kanata_recorded < self.config.max_kanata_records
                {
                    if let Some(rec) = self.pipeline.history().back() {
                        let sim_id = self.kanata_recorded as u64;
                        self.kanata_recorded += 1;
                        let stall_note = if rec.exec_cycle > rec.decode_cycle + 1 {
                            Some(String::from("RAW_STALL"))
                        } else {
                            None
                        };
                        self.kanata.record_lifecycle(&KanataInstructionLifecycle {
                            sim_id,
                            thread_id: trace.hart_id as u32,
                            pc: trace.pc,
                            disasm: disasm_str.clone(),
                            if_cycle: rec.fetch_cycle,
                            id_cycle: Some(rec.decode_cycle),
                            ex_cycle: Some(rec.exec_cycle),
                            mem_cycle: Some(rec.mem_cycle),
                            wb_cycle: Some(rec.wb_cycle),
                            end_cycle: rec.wb_cycle + 1,
                            flushed: false,
                            annotation: stall_note,
                        });
                    }
                }

                commit_meta = Some((trace.pc, dec.raw, disasm_str));
            }

            if let Some(ref rm) = self.ref_machine {
                let dut_frame = extract_arch_frame(&self.machine, trace.hart_id);
                let ref_frame = extract_arch_frame(rm, trace.hart_id);
                let meta_ref = commit_meta
                    .as_ref()
                    .map(|(pc, raw, txt)| (*pc, *raw, txt.as_str()));
                if let Err(report) = self.difftest.step_with_trace(&dut_frame, &ref_frame, meta_ref)
                {
                    if self.last_difftest_mismatch.is_none() {
                        self.last_difftest_mismatch = Some(report);
                    }
                }
            }
        }

        if dut_step.cycle % 64 == 0 && dut_step.cycle > 0 {
            let ipc = self.machine.total_instret as f64 / (dut_step.cycle as f64);
            let ic_hit = self.machine.bus.cache.l1i.stats.hit_rate();
            let dc_hit = self.machine.bus.cache.l1d.stats.hit_rate();
            let tlb_h = self.machine.bus.cache.tlb.stats.hits;
            let tlb_m = self.machine.bus.cache.tlb.stats.misses;
            self.profiler.record_counter_sample(CounterSample {
                hart_id: 0,
                cycle: dut_step.cycle,
                ipc,
                icache_hit_rate: ic_hit,
                dcache_hit_rate: dc_hit,
                tlb_hits: tlb_h,
                tlb_misses: tlb_m,
            });
        }
    }

    fn track_mesi_line(&mut self, line_addr: u64, is_write: bool) {
        if let Some(existing) = self
            .tracked_mesi_lines
            .iter_mut()
            .find(|(a, _)| *a == line_addr)
        {
            if is_write && !existing.1.contains("RW") && existing.1.starts_with("0x") {
                existing.1 = format!("0x{line_addr:08x} (RW)");
            }
            return;
        }
        if self.tracked_mesi_lines.len() >= 8 {
            return;
        }
        let label = if let Some((sym, off)) = self.symbols.lookup(line_addr) {
            if off == 0 {
                format!("0x{line_addr:08x} ({})", sym.name)
            } else {
                format!("0x{line_addr:08x} ({}+0x{:x})", sym.name, off)
            }
        } else if line_addr == DRAM_BASE {
            format!("0x{line_addr:08x} (.text)")
        } else if is_write {
            format!("0x{line_addr:08x} (.data/stack)")
        } else {
            format!("0x{line_addr:08x}")
        };
        self.tracked_mesi_lines.push((line_addr, label));
    }

    /// Runs up to `max_cycles` cycles, feeding all co-simulation engines and stopping on breakpoint,
    /// clean exit, `DiffTest` mismatch, or `max_cycles`.
    pub fn run_cycles(&mut self, max_cycles: u64) -> RunOutcome {
        if let Some(exit) = self.machine.exit {
            return RunOutcome {
                cycles_executed: 0,
                instructions_retired: 0,
                total_cycles: self.machine.cycles,
                total_instret: self.machine.total_instret,
                reason: StopReason::Exited(exit),
                last_trace: None,
            };
        }

        let start_cycles = self.machine.cycles;
        let start_instret = self.machine.total_instret;
        let mut last_trace = None;

        for _ in 0..max_cycles {
            let step = self.step_one();
            if let Some(t) = step.traces.last() {
                last_trace = Some(t.clone());
            }
            if let Some((hart_id, pc)) = step.breakpoint_hit {
                return RunOutcome {
                    cycles_executed: self.machine.cycles - start_cycles,
                    instructions_retired: self.machine.total_instret - start_instret,
                    total_cycles: self.machine.cycles,
                    total_instret: self.machine.total_instret,
                    reason: StopReason::Breakpoint { hart_id, pc },
                    last_trace,
                };
            }
            if let Some(exit) = step.exit {
                return RunOutcome {
                    cycles_executed: self.machine.cycles - start_cycles,
                    instructions_retired: self.machine.total_instret - start_instret,
                    total_cycles: self.machine.cycles,
                    total_instret: self.machine.total_instret,
                    reason: StopReason::Exited(exit),
                    last_trace,
                };
            }
            if self.last_difftest_mismatch.is_some() {
                break;
            }
        }

        RunOutcome {
            cycles_executed: self.machine.cycles - start_cycles,
            instructions_retired: self.machine.total_instret - start_instret,
            total_cycles: self.machine.cycles,
            total_instret: self.machine.total_instret,
            reason: StopReason::MaxCyclesReached,
            last_trace,
        }
    }

    /// Rewinds `n` executed steps backward via 4 KiB dirty-page checkpoint restore + deterministic replay.
    ///
    /// If `n` exceeds `self.executed_steps()`, clamps to the earliest retained checkpoint (`0` if present).
    pub fn step_back(&mut self, n: u64) -> Result<RewindPlan, String> {
        if n == 0 {
            let plan = self
                .time_travel
                .plan_rewind(self.exec_steps)
                .ok_or_else(|| "No Time-Travel checkpoint available".to_string())?;
            return Ok(plan);
        }
        let target = self.exec_steps.saturating_sub(n);
        let plan = self
            .time_travel
            .plan_rewind(target)
            .or_else(|| {
                self.time_travel
                    .get_snapshot(0)
                    .and_then(|oldest| self.time_travel.plan_rewind(oldest.instret))
            })
            .ok_or_else(|| "No retained checkpoint covers target step".to_string())?;
        self.execute_rewind_plan(plan)?;
        Ok(plan)
    }

    /// Rewinds to the most recent execution of `pc` strictly before the current step.
    pub fn reverse_to_pc(&mut self, pc: u64) -> Result<RewindPlan, String> {
        let plan = self
            .time_travel
            .reverse_to_pc(pc)
            .ok_or_else(|| format!("PC 0x{pc:x} not found in prior Time-Travel history"))?;
        self.execute_rewind_plan(plan)?;
        Ok(plan)
    }

    /// Rewinds to the exact pre-trap instruction state of the most recent trap/interrupt.
    pub fn reverse_to_last_trap(&mut self) -> Result<RewindPlan, String> {
        let plan = self
            .time_travel
            .reverse_to_last_trap()
            .ok_or_else(|| "No prior trap recorded in Time-Travel history".to_string())?;
        self.execute_rewind_plan(plan)?;
        Ok(plan)
    }

    /// Executes an arbitrary [`RewindPlan`], restoring DRAM + CPU + peripherals bit-for-bit and
    /// deterministically replaying `plan.forward_steps` cycles.
    pub fn execute_rewind_plan(&mut self, plan: RewindPlan) -> Result<(), String> {
        let (snap_id, snap_step) = {
            let snap = self
                .time_travel
                .get_snapshot(plan.snapshot_index)
                .ok_or_else(|| format!("Invalid snapshot index {}", plan.snapshot_index))?;
            (snap.id, snap.instret)
        };
        let meta = self
            .checkpoint_meta
            .get(&snap_id)
            .cloned()
            .ok_or_else(|| format!("Missing checkpoint metadata for snapshot #{snap_id}"))?;

        let saved_bps = std::mem::take(&mut self.machine.breakpoints);

        if !self
            .time_travel
            .restore_dram(plan.snapshot_index, self.machine.bus.dram.as_mut_slice())
        {
            self.machine.breakpoints = saved_bps;
            return Err("Failed to restore DUT DRAM from TimeTravelLog".to_string());
        }
        self.machine.restore_core_snapshot(&meta.dut_core);
        self.machine.trap_log.truncate(meta.dut_trap_len);

        if let (Some(ref mut rm), Some(ref rc)) = (&mut self.ref_machine, &meta.ref_core) {
            let _ = self
                .time_travel
                .restore_dram(plan.snapshot_index, rm.bus.dram.as_mut_slice());
            rm.restore_core_snapshot(rc);
            rm.trap_log.truncate(meta.ref_trap_len);
        }

        self.reset_microarch_and_tracers();
        self.exec_steps = snap_step;

        for _ in 0..plan.forward_steps {
            let _ = self.step_one_internal(false);
            self.exec_steps += 1;
        }

        let target_step = snap_step + plan.forward_steps;
        self.time_travel.truncate_after(target_step);
        self.checkpoint_meta.retain(|_, m| m.step <= target_step);
        self.machine.breakpoints = saved_bps;
        Ok(())
    }

    /// Certifies `DiffTest` lockstep equivalence across all retired instructions so far.
    pub fn certify_difftest(&self) -> Result<EquivalenceCertificate, DiffMismatchReport> {
        if let Some(ref mismatch) = self.last_difftest_mismatch {
            return Err(mismatch.clone());
        }
        self.difftest.certify()
    }

    /// Side-effect-free disassembly window centered around `hart_id`'s current PC,
    /// translating virtual addresses via `hart_id`'s active Sv39 `satp`.
    pub fn disassemble_for_hart(&self, hart_id: usize, count: usize) -> Vec<DisasmLine> {
        if count == 0 || self.machine.harts.is_empty() {
            return Vec::new();
        }
        let idx = hart_id.min(self.machine.harts.len() - 1);
        let hart = &self.machine.harts[idx];
        let aligned_center = hart.pc & !1;
        let satp = hart.csrs.satp;
        let priv_mode = hart.priv_mode;

        let lead_instrs = count / 3;
        let lead_bytes = (lead_instrs as u64) * 4;
        let mut cur_pc = if aligned_center >= DRAM_BASE && aligned_center < DRAM_BASE + lead_bytes {
            DRAM_BASE
        } else {
            aligned_center.saturating_sub(lead_bytes) & !1
        };

        let mut lines = Vec::with_capacity(count);
        for _ in 0..count {
            if cur_pc > aligned_center
                && cur_pc.wrapping_sub(aligned_center) == 2
                && lines.last().map_or(true, |l: &DisasmLine| l.pc != aligned_center)
            {
                cur_pc = aligned_center;
            }

            let paddr_opt =
                peek_translate_vaddr(&self.machine.bus.dram, cur_pc, satp, priv_mode);
            let (raw, len, text) = if let Some(pa) = paddr_opt {
                let b01 = self.machine.bus.peek_bytes(pa, 2);
                let lo16 = u16::from_le_bytes([b01[0], b01[1]]);
                if (lo16 & 0b11) != 0b11 {
                    match decode(&b01) {
                        Ok(dec) => (lo16 as u32, 2u8, disassemble(cur_pc, &dec)),
                        Err(_) => (lo16 as u32, 2u8, format!(".half 0x{lo16:04x}")),
                    }
                } else {
                    let hi_pa_opt = peek_translate_vaddr(
                        &self.machine.bus.dram,
                        cur_pc.wrapping_add(2),
                        satp,
                        priv_mode,
                    );
                    if let Some(hi_pa) = hi_pa_opt {
                        let b23 = self.machine.bus.peek_bytes(hi_pa, 2);
                        let full = [b01[0], b01[1], b23[0], b23[1]];
                        let raw32 = u32::from_le_bytes(full);
                        match decode(&full) {
                            Ok(dec) => (raw32, 4u8, disassemble(cur_pc, &dec)),
                            Err(_) => (raw32, 4u8, format!(".word 0x{raw32:08x}")),
                        }
                    } else {
                        (lo16 as u32, 2u8, format!(".half 0x{lo16:04x}"))
                    }
                }
            } else {
                (0, 4u8, "<unmapped>".to_string())
            };

            lines.push(DisasmLine {
                pc: cur_pc,
                paddr: paddr_opt,
                raw,
                len,
                text,
                is_pc: cur_pc == aligned_center,
                has_bp: self.machine.breakpoints.contains(&cur_pc),
            });

            cur_pc = cur_pc.wrapping_add(len as u64);
        }

        lines
    }

    /// Exports an interactive warm-palette SVG FlameGraph for the current execution.
    pub fn export_flamegraph_svg(&self) -> String {
        let title = match &self.active_lab_id {
            Some(id) => format!("SimCore Execution FlameGraph — {id}"),
            None => "SimCore Execution FlameGraph".to_string(),
        };
        self.profiler.render_flamegraph_svg(&title)
    }

    /// Exports Chrome `trace_event` / Perfetto JSON trace.
    pub fn export_perfetto_json(&self) -> String {
        self.profiler.export_chrome_trace_json()
    }

    /// Exports `Kanata\t0004` pipeline waterfall trace compatible with Konata.
    pub fn export_kanata_log(&self) -> String {
        self.kanata.export()
    }

    /// Exports a standalone Log-Log Berkeley Roofline `<svg>` chart plotting the active workload
    /// alongside canonical SimCore kernel regimes across L1/L2/DRAM bandwidth & 4-Wide OoO ceilings.
    pub fn export_roofline_svg(&self) -> String {
        let mut model = RooflineModel::new(RooflineCeilings::ooo_4wide());
        let active_name = match &self.active_lab_id {
            Some(id) => format!("Active ({id})"),
            None => "Active Session Workload".to_string(),
        };
        let ooo_stats = self.ooo.stats();
        if ooo_stats.retired_instrs > 0 {
            let bytes = self.mem_traffic_bytes.max(8);
            model.add_workload(WorkloadPoint::new(
                active_name,
                ooo_stats.retired_instrs,
                bytes,
                ooo_stats.total_cycles.max(1),
            ));
        } else {
            model.add_workload(WorkloadPoint::new(active_name, 1024, 256, 380));
        }

        // Canonical reference points spanning Memory-Bound, Control-Bound, and Compute-Bound regimes
        model.add_workload(WorkloadPoint::new("Lab7 Stride-64B (DRAM)", 2048, 8192, 2320));
        model.add_workload(WorkloadPoint::new("Lab10 CoW PTW (L2)", 4096, 3072, 2150));
        model.add_workload(WorkloadPoint::new("Lab9 RVA23 Zba/OoO", 8192, 512, 2680));

        let title = match &self.active_lab_id {
            Some(id) => format!("SimCore Hierarchical Roofline Model (4-Wide OoO) — {id}"),
            None => "SimCore Hierarchical Roofline Model (4-Wide OoO Core)".to_string(),
        };
        render_roofline_svg(&model, &title)
    }

    /// Returns 4-core MESI line states formatted as `["M"|"E"|"S"|"I"; 4]` for a physical cache line.
    pub fn mesi_states_4core(&self, line_addr: u64) -> [&'static str; 4] {
        let raw = self.mesi.core_states(line_addr);
        let mut out = ["I"; 4];
        for (i, st) in raw.into_iter().take(4).enumerate() {
            out[i] = match st {
                MesiState::Modified => "M",
                MesiState::Exclusive => "E",
                MesiState::Shared => "S",
                MesiState::Invalid => "I",
            };
        }
        out
    }
}

/// Runs and verifies a single built-in [`UnifiedLabSpec`] end-to-end, optionally enforcing
/// 100% `DiffTest` lockstep equivalence (`DUT` with DecodeCache vs uncached `REF`).
pub fn verify_builtin_lab(
    spec: &UnifiedLabSpec,
    enable_difftest: bool,
) -> LabVerificationReport {
    let cfg = SessionConfig {
        num_harts: spec.required_harts.max(1),
        dram_size: DEFAULT_DRAM_SIZE,
        enable_decode_cache: true,
        enable_difftest,
        max_snapshots: 32,
        snapshot_interval: 2048,
        max_kanata_records: 512,
        ..SessionConfig::default()
    };
    let mut session = SimSession::new(cfg);
    if let Err(err) = session.load_lab(spec.id) {
        return LabVerificationReport {
            id: spec.id.to_string(),
            number: spec.number,
            title: spec.title.to_string(),
            passed: false,
            cycles: 0,
            instret: 0,
            exit_code: None,
            uart_output: String::new(),
            difftest_verified: None,
            detail: format!("Load/compile failed: {err}"),
        };
    }

    let outcome = session.run_cycles(spec.max_cycles);
    let uart = session.machine.bus.uart.tx_string();
    let exit_opt = session.machine.exit;
    let exit_ok = exit_opt.is_some_and(|e| e.is_success());
    let uart_ok = uart.contains(spec.expected_uart);

    let (dt_ok, dt_verified, dt_banner) = if enable_difftest {
        match session.certify_difftest() {
            Ok(cert) => (true, Some(cert.verified_instructions), cert.banner),
            Err(mismatch) => (false, None, mismatch.format_report()),
        }
    } else {
        (true, None, String::from("Execution verified"))
    };

    let passed = exit_ok && uart_ok && dt_ok;
    let detail = if passed {
        dt_banner
    } else if !dt_ok {
        format!("DiffTest Mismatch: {dt_banner}")
    } else if !exit_ok {
        format!(
            "Unexpected stop reason {:?} (exit={:?}), UART={:?}",
            outcome.reason, exit_opt, uart
        )
    } else {
        format!(
            "Missing expected UART banner {:?}; got {:?}",
            spec.expected_uart, uart
        )
    };

    LabVerificationReport {
        id: spec.id.to_string(),
        number: spec.number,
        title: spec.title.to_string(),
        passed,
        cycles: outcome.total_cycles,
        instret: outcome.total_instret,
        exit_code: exit_opt.map(|e| e.exit_code()),
        uart_output: uart,
        difftest_verified: dt_verified,
        detail,
    }
}

/// Maps a retired [`StepTrace`] + [`DecodedInstr`] into a [`TraceInstr`] for [`PipelineSim`],
/// also returning `Some((pc, taken))` when `dec.op` is a conditional branch.
pub fn classify_instr_to_trace(
    trace: &StepTrace,
    dec: &DecodedInstr,
    extra_mem_stall: u16,
) -> (TraceInstr, Option<(u64, bool)>) {
    let op = &dec.op;
    let mut cond_br = None;
    let class = match *op {
        Instr::Lb { .. }
        | Instr::Lh { .. }
        | Instr::Lw { .. }
        | Instr::Ld { .. }
        | Instr::Lbu { .. }
        | Instr::Lhu { .. }
        | Instr::Lwu { .. } => OpClass::Load,

        Instr::Sb { .. } | Instr::Sh { .. } | Instr::Sw { .. } | Instr::Sd { .. } => {
            OpClass::Store
        }

        Instr::Beq { offset, .. }
        | Instr::Bne { offset, .. }
        | Instr::Blt { offset, .. }
        | Instr::Bge { offset, .. }
        | Instr::Bltu { offset, .. }
        | Instr::Bgeu { offset, .. } => {
            let fallthrough = trace.pc.wrapping_add(dec.len as u64);
            let target = trace.pc.wrapping_add(offset as u64);
            let taken = if offset == 0 {
                true
            } else {
                trace.next_pc != fallthrough
            };
            cond_br = Some((trace.pc, taken));
            OpClass::CondBranch { taken, target }
        }

        Instr::Jal { .. } | Instr::Jalr { .. } => OpClass::Jump {
            is_call: trace.is_call,
            is_ret: trace.is_ret,
            target: trace.next_pc,
        },

        Instr::Mul { .. }
        | Instr::Mulh { .. }
        | Instr::Mulhsu { .. }
        | Instr::Mulhu { .. }
        | Instr::Mulw { .. } => OpClass::Mul,

        Instr::Div { .. }
        | Instr::Divu { .. }
        | Instr::Rem { .. }
        | Instr::Remu { .. }
        | Instr::Divw { .. }
        | Instr::Divuw { .. }
        | Instr::Remw { .. }
        | Instr::Remuw { .. } => OpClass::Div,

        Instr::LrW { .. }
        | Instr::ScW { .. }
        | Instr::AmoswapW { .. }
        | Instr::AmoaddW { .. }
        | Instr::AmoxorW { .. }
        | Instr::AmoandW { .. }
        | Instr::AmoorW { .. }
        | Instr::AmominW { .. }
        | Instr::AmomaxW { .. }
        | Instr::AmominuW { .. }
        | Instr::AmomaxuW { .. }
        | Instr::LrD { .. }
        | Instr::ScD { .. }
        | Instr::AmoswapD { .. }
        | Instr::AmoaddD { .. }
        | Instr::AmoxorD { .. }
        | Instr::AmoandD { .. }
        | Instr::AmoorD { .. }
        | Instr::AmominD { .. }
        | Instr::AmomaxD { .. }
        | Instr::AmominuD { .. }
        | Instr::AmomaxuD { .. } => OpClass::Atomic,

        Instr::Csrrw { .. }
        | Instr::Csrrs { .. }
        | Instr::Csrrc { .. }
        | Instr::Csrrwi { .. }
        | Instr::Csrrsi { .. }
        | Instr::Csrrci { .. } => OpClass::Csr,

        Instr::Fence
        | Instr::FenceI
        | Instr::Ecall
        | Instr::Ebreak
        | Instr::Mret
        | Instr::Sret
        | Instr::Wfi
        | Instr::SfenceVma { .. } => OpClass::FenceFlush,

        // Ratified RVA22/RVA23 B (Zba + Zbb + Zbs) and Zicond v1.0 single-cycle integer ops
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
        | Instr::Bclr { .. }
        | Instr::Bclri { .. }
        | Instr::Bext { .. }
        | Instr::Bexti { .. }
        | Instr::Binv { .. }
        | Instr::Binvi { .. }
        | Instr::Bset { .. }
        | Instr::Bseti { .. }
        | Instr::CzeroEqz { .. }
        | Instr::CzeroNez { .. } => OpClass::Alu,

        _ => OpClass::Alu,
    };

    let ti = TraceInstr {
        pc: trace.pc,
        len: dec.len,
        rd: op.rd(),
        rs1: op.rs1(),
        rs2: op.rs2(),
        class,
        extra_mem_stall,
    };
    (ti, cond_br)
}

/// Extracts an [`ArchStateFrame`] from `machine.harts[hart_id]` for lockstep `DiffTest`.
pub fn extract_arch_frame(machine: &Machine, hart_id: usize) -> ArchStateFrame {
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

fn apply_segment_to_machine(machine: &mut Machine, seg: &LoadSegment) {
    let dram_end = DRAM_BASE + machine.bus.dram.size() as u64;
    let target_pa = if seg.paddr >= DRAM_BASE && seg.paddr < dram_end {
        Some(seg.paddr)
    } else if seg.vaddr >= DRAM_BASE && seg.vaddr < dram_end {
        Some(seg.vaddr)
    } else if seg.vaddr >= 0xFFFF_FFC0_8000_0000 {
        // Sv39 canonical high-half kernel alias (VPN[2] >= 256)
        let mapped = DRAM_BASE + (seg.vaddr - 0xFFFF_FFC0_8000_0000);
        (mapped < dram_end).then_some(mapped)
    } else if seg.vaddr >= 0xFFFF_8000_8000_0000 {
        // Sv48 canonical high-half kernel alias (VA[63:48] == 0xFFFF, VPN[3] >= 256)
        let mapped = DRAM_BASE + (seg.vaddr - 0xFFFF_8000_8000_0000);
        (mapped < dram_end).then_some(mapped)
    } else {
        None
    };

    let Some(paddr) = target_pa else {
        return;
    };

    if !seg.data.is_empty() {
        let max_copy = ((dram_end - paddr) as usize).min(seg.data.len());
        let _ = machine.load_flat_binary(paddr, &seg.data[..max_copy]);
    }
    let filesz = seg.data.len() as u64;
    if seg.memsz > filesz {
        let bss_pa = paddr.saturating_add(filesz);
        if bss_pa < dram_end {
            let bss_len = ((seg.memsz - filesz) as usize).min((dram_end - bss_pa) as usize);
            let offset = (bss_pa - DRAM_BASE) as usize;
            if let Some(slice) = machine.bus.dram.slice_mut(offset, bss_len) {
                slice.fill(0);
            }
        }
    }
}

fn build_symbol_table_with_spans(symbols: &[AsmSymbol]) -> SymbolTable {
    let mut sorted: Vec<AsmSymbol> = symbols
        .iter()
        .filter(|s| !s.name.is_empty())
        .cloned()
        .collect();
    sorted.sort_by_key(|s| s.addr);

    let mut table = SymbolTable::new();
    for i in 0..sorted.len() {
        let mut size = sorted[i].size;
        if size == 0 {
            let cur_addr = sorted[i].addr;
            if let Some(next_distinct) = sorted[i + 1..].iter().find(|n| n.addr > cur_addr) {
                size = (next_distinct.addr - cur_addr).min(0x4000);
            } else {
                size = 0x400;
            }
        }
        table.add_symbol(sorted[i].addr, size, sorted[i].name.clone());
    }
    table
}

fn apply_fault_to_machine(machine: &mut Machine, action: &FaultAction) {
    match *action {
        FaultAction::FlipDramBit { paddr, xor_mask } => {
            if apply_dram_bit_flip(machine.bus.dram.as_mut_slice(), DRAM_BASE, paddr, xor_mask) {
                machine.decode_cache.notify_phys_write(paddr, 8);
            }
        }
        FaultAction::InjectSpuriousIrq { irq } => {
            machine.bus.plic.update_source(irq, true);
            let _ = machine.bus.sync_irqs();
        }
        FaultAction::CorruptVirtioSector { sector, xor_byte } => {
            let _ = apply_virtio_sector_corruption(
                machine.bus.virtio_blk.disk_mut(),
                sector,
                xor_byte,
            );
        }
        FaultAction::ForceTlbFlush => {
            machine.bus.cache.flush_tlb();
        }
        FaultAction::StallBusCycles { extra_cycles } => {
            let _ = machine.bus.tick(extra_cycles as u64);
            machine.cycles = machine.cycles.wrapping_add(extra_cycles as u64);
        }
    }
}
