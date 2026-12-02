//! Top-Level Full-System Multi-Hart RISC-V Machine (`machine.rs`).
//!
//! Integrates `1..=8` SMP [`HartState`] cores, [`SystemBus`] (`DRAM`, `CLINT`, `PLIC`, `UART0`,
//! `VirtIO-Blk`, `CacheProfiler`), Sv39 MMU & non-intrusive page-table inspector, `SimSBI`
//! firmware, [`DecodeCache`], hardware PC breakpoints, side-effect-free disassembly windowing,
//! and deterministic Time-Travel snapshot export/restore hooks.

use crate::csr_file::{DEFAULT_SMODE_MEDELEG, DEFAULT_SMODE_MIDELEG};
use crate::decode_cache::DecodeCache;
use crate::exec::{step_hart_once, try_exec_cached_block, BurstOutcome, HartStepOutcome};
use crate::hart::HartState;
use crate::mmu::{inspect_sv39_page_table, peek_translate_vaddr, PageTableReport};
use crate::sbi::MachineExit;
use simcore_hw::{
    build_virt_dtb_smp, CacheProfiler, Clint, GoldfishRtc, Plic, SystemBus, Uart16550, VirtioBlk,
    VirtioRng, DEFAULT_DRAM_SIZE, DRAM_BASE, MAX_HARTS,
};
use simcore_isa::{decode, disassemble, DecodedInstr, Instr, PrivMode};
use std::collections::BTreeSet;

/// Maximum number of trap records retained in `Machine::trap_log` before oldest entries roll off.
pub const MAX_TRAP_LOG_ENTRIES: usize = 4096;

/// Architectural configuration for instantiating a [`Machine`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MachineConfig {
    /// Enable built-in `SimSBI` v0.2/v1.0 firmware interception for S-mode / bare-metal SBI calls.
    pub enable_sbi: bool,
    /// Reset privilege mode for Hart 0 (`PrivMode::Machine` or `PrivMode::Supervisor`).
    pub boot_mode: PrivMode,
    /// Number of SMP hardware threads (`1..=8`).
    pub num_harts: usize,
    /// Main physical DRAM size in bytes at `0x8000_0000` (default `16 MiB`).
    pub dram_size: usize,
    /// Enable the direct-mapped Basic-Block Decode Cache.
    pub enable_decode_cache: bool,
    /// Cleanly exit with [`MachineExit::Ebreak`] when `ebreak` traps to an unconfigured (`0x0`) `tvec`.
    pub halt_on_unhandled_ebreak: bool,
    /// Unconditionally exit with [`MachineExit::Ebreak`] on any `ebreak` regardless of `tvec`.
    pub halt_on_ebreak: bool,
    /// Start all secondary harts `1..num_harts` immediately at reset instead of waiting for SBI HSM `hart_start`.
    pub start_all_harts: bool,
    /// Kernel command-line `bootargs` embedded into `/chosen` when `boot_with_dtb` is invoked.
    pub bootargs: String,
}

impl Default for MachineConfig {
    fn default() -> Self {
        Self {
            enable_sbi: true,
            boot_mode: PrivMode::Machine,
            num_harts: 1,
            dram_size: DEFAULT_DRAM_SIZE,
            enable_decode_cache: true,
            halt_on_unhandled_ebreak: true,
            halt_on_ebreak: false,
            start_all_harts: false,
            bootargs: "console=ttyS0 earlycon=sbi".to_string(),
        }
    }
}

impl MachineConfig {
    /// Creates a default single-hart 16 MiB RV64IMAC machine configuration.
    pub fn new() -> Self {
        Self::default()
    }

    /// Builder: sets SMP hart count (`clamped` to `1..=MAX_HARTS`).
    pub fn with_num_harts(mut self, num_harts: usize) -> Self {
        self.num_harts = num_harts.clamp(1, MAX_HARTS);
        self
    }

    /// Builder: sets boot privilege mode (`Machine` or `Supervisor`).
    pub fn with_boot_mode(mut self, boot_mode: PrivMode) -> Self {
        self.boot_mode = boot_mode;
        self
    }

    /// Builder: sets physical DRAM size in bytes.
    pub fn with_dram_size(mut self, dram_size: usize) -> Self {
        self.dram_size = dram_size.max(4096);
        self
    }

    /// Builder: enables or disables the Basic-Block Decode Cache.
    pub fn with_decode_cache(mut self, enabled: bool) -> Self {
        self.enable_decode_cache = enabled;
        self
    }

    /// Builder: enables or disables `SimSBI`.
    pub fn with_sbi(mut self, enabled: bool) -> Self {
        self.enable_sbi = enabled;
        self
    }

    /// Builder: sets unconditional `halt_on_ebreak`.
    pub fn with_halt_on_ebreak(mut self, halt: bool) -> Self {
        self.halt_on_ebreak = halt;
        self
    }

    /// Builder: starts all SMP harts immediately at reset.
    pub fn with_start_all_harts(mut self, start_all: bool) -> Self {
        self.start_all_harts = start_all;
        self
    }
}

/// Telemetry record captured whenever a synchronous exception or asynchronous interrupt is taken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrapRecord {
    /// Global machine cycle when the trap occurred.
    pub cycle: u64,
    /// Hart ID that took the trap.
    pub hart_id: usize,
    /// `true` for asynchronous hardware/software interrupts; `false` for synchronous exceptions.
    pub is_interrupt: bool,
    /// Architectural cause identifier (e.g. `"EnvCallFromU"`, `"SupervisorTimer"`, `"LoadPageFault"`).
    pub cause_name: &'static str,
    /// Raw 64-bit `mcause`/`scause` value (including bit 63 for interrupts).
    pub cause_code: u64,
    /// Saved exception program counter (`mepc` or `sepc`).
    pub epc: u64,
    /// Saved trap value (`mtval` or `stval`: faulting VA, illegal opcode, or `0`).
    pub tval: u64,
    /// Target privilege mode handling the trap (`Machine` or `Supervisor`).
    pub target_priv: PrivMode,
}

/// Rich per-instruction / per-trap execution telemetry emitted on each hart step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepTrace {
    /// Executing SMP Hart ID.
    pub hart_id: usize,
    /// Program Counter before this step.
    pub pc: u64,
    /// Architectural `pc` after this step (branch target, sequential `pc + len`, or trap `tvec`).
    pub next_pc: u64,
    /// Privilege mode when instruction fetch / interrupt check began.
    pub priv_mode: PrivMode,
    /// Decoded canonical RV64IMAC instruction (`None` on async interrupt or fetch fault).
    pub decoded: Option<DecodedInstr>,
    /// Translated physical address of any load/store/AMO memory access (`None` for non-memory ops).
    pub mem_paddr: Option<u64>,
    /// `true` if the memory access modified physical memory (`Store`, successful `SC`, or `AMO`).
    pub mem_is_write: bool,
    /// Trap telemetry if an exception or interrupt was taken on this step.
    pub trap: Option<TrapRecord>,
    /// `true` if this instruction is a function call (`jal`/`jalr` linking to `ra` or `t0`).
    pub is_call: bool,
    /// `true` if this instruction is a function return (`jalr` jumping via `ra`/`t0` without linking).
    pub is_ret: bool,
    /// System call / SBI extension ID (`a7`) when an `ecall` was executed.
    pub syscall_no: Option<u64>,
}

/// Result of advancing the [`Machine`] by one cycle via [`Machine::step_cycle`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepResult {
    /// Global cycle counter after this step.
    pub cycle: u64,
    /// Traces produced by active harts during this cycle (in execution order).
    pub traces: Vec<StepTrace>,
    /// Set to `Some((hart_id, pc))` if execution paused prior to stepping due to a PC breakpoint.
    pub breakpoint_hit: Option<(usize, u64)>,
    /// Set to `Some(exit)` if the machine is halted or exited during this cycle.
    pub exit: Option<MachineExit>,
    /// `true` if all started harts were idle in `WFI` during this cycle.
    pub all_wfi: bool,
}

impl StepResult {
    /// Returns the first [`StepTrace`] produced in this cycle (convenient for single-hart callers).
    #[inline]
    pub fn primary_trace(&self) -> Option<&StepTrace> {
        self.traces.first()
    }

    /// Returns `true` if the machine has halted/exited.
    #[inline]
    pub const fn is_halted(&self) -> bool {
        self.exit.is_some()
    }

    /// Returns `true` if a hardware PC breakpoint paused this step.
    #[inline]
    pub const fn hit_breakpoint(&self) -> bool {
        self.breakpoint_hit.is_some()
    }
}

/// Termination reason for [`Machine::run_steps`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    /// Executed the requested `max_cycles` budget without hitting a breakpoint or exit.
    MaxCyclesReached,
    /// Paused at a registered PC breakpoint `(hart_id, pc)`.
    Breakpoint { hart_id: usize, pc: u64 },
    /// Machine cleanly exited (`Shutdown`, `Ebreak`, `FinisherPass`, or `FinisherFail`).
    Exited(MachineExit),
}

/// Summary returned by [`Machine::run_steps`] and [`Machine::run_steps_with_hook`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunOutcome {
    /// Number of machine cycles elapsed during this `run_steps` invocation.
    pub cycles_executed: u64,
    /// Number of instructions retired across all harts during this invocation.
    pub instructions_retired: u64,
    /// Cumulative machine `cycles` since reset.
    pub total_cycles: u64,
    /// Cumulative retired instructions across all harts since reset.
    pub total_instret: u64,
    /// Reason execution stopped.
    pub reason: StopReason,
    /// Most recent [`StepTrace`] retired or trapped before stopping.
    pub last_trace: Option<StepTrace>,
}

/// Single disassembled instruction row returned by [`Machine::disassemble_window`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisasmLine {
    /// Virtual (or physical) instruction address.
    pub pc: u64,
    /// Translated physical address (`None` if unmapped in Sv39).
    pub paddr: Option<u64>,
    /// Raw 16-bit (for `len == 2`) or 32-bit (for `len == 4`) machine word.
    pub raw: u32,
    /// Instruction byte length (`2` for RVC compressed, `4` for standard 32-bit).
    pub len: u8,
    /// Human-readable assembly mnemonic & operands.
    pub text: String,
    /// `true` if `pc` matches `center_pc` (current active PC).
    pub is_pc: bool,
    /// `true` if `Machine::breakpoints` contains `pc`.
    pub has_bp: bool,
}

impl DisasmLine {
    /// Formats `raw` as `"0xXXXX"` for 16-bit RVC instructions or `"0xXXXXXXXX"` for 32-bit instructions.
    pub fn raw_hex(&self) -> String {
        if self.len == 2 {
            format!("0x{:04x}", self.raw & 0xFFFF)
        } else {
            format!("0x{:08x}", self.raw)
        }
    }
}

/// Deterministic architectural & peripheral checkpoint for Time-Travel debugging integration.
#[derive(Debug, Clone)]
pub struct CoreStateSnapshot {
    /// Global machine cycle counter.
    pub cycles: u64,
    /// Global retired instruction counter.
    pub total_instret: u64,
    /// Round-robin SMP hart scheduling cursor.
    pub rr_cursor: usize,
    /// Halted/exited state if any.
    pub exit: Option<MachineExit>,
    /// Physical address of loaded `.dtb` if booted via `boot_with_dtb`.
    pub dtb_paddr: Option<u64>,
    /// Full architectural state of all SMP harts.
    pub harts: Vec<HartState>,
    /// CLINT timer & software interrupt state.
    pub clint: Clint,
    /// PLIC external interrupt controller state.
    pub plic: Plic,
    /// NS16550A UART serial console state.
    pub uart: Uart16550,
    /// Goldfish Real-Time Clock MMIO peripheral state.
    pub rtc: GoldfishRtc,
    /// VirtIO-MMIO block controller state.
    pub virtio_blk: VirtioBlk,
    /// VirtIO-MMIO hardware entropy / RNG device state.
    pub virtio_rng: VirtioRng,
    /// L1-I / L1-D / L2 / TLB cache hierarchy state.
    pub cache: CacheProfiler,
    /// Optional full DRAM copy (`Some` in [`Machine::export_core_snapshot`], `None` in
    /// [`Machine::export_lightweight_snapshot`] when paired with `simcore-trace` 4 KiB dirty pages).
    pub dram_bytes: Option<Vec<u8>>,
}

/// Full-system SMP RISC-V 64-bit Virtual Machine.
#[derive(Debug, Clone)]
pub struct Machine {
    /// Machine configuration.
    pub config: MachineConfig,
    /// SMP hardware threads (`1..=8`).
    pub harts: Vec<HartState>,
    /// Physical memory & MMIO system bus.
    pub bus: SystemBus,
    /// Basic-Block Decode Cache.
    pub decode_cache: DecodeCache,
    /// Registered hardware PC breakpoints.
    pub breakpoints: BTreeSet<u64>,
    /// Chronological trap/interrupt lifecycle log.
    pub trap_log: Vec<TrapRecord>,
    /// Total elapsed machine cycles.
    pub cycles: u64,
    /// Total retired instructions across all harts.
    pub total_instret: u64,
    /// Machine exit status (`Some` once halted/shutdown).
    pub exit: Option<MachineExit>,
    rr_cursor: usize,
    bp_just_hit: Option<(usize, u64)>,
    dtb_paddr: Option<u64>,
}

impl Default for Machine {
    fn default() -> Self {
        Self::new(MachineConfig::default())
    }
}

impl Machine {
    /// Creates a new [`Machine`] initialized at reset vector `0x8000_0000` (`DRAM_BASE`).
    pub fn new(mut config: MachineConfig) -> Self {
        config.num_harts = config.num_harts.clamp(1, MAX_HARTS);
        config.dram_size = config.dram_size.max(4096);

        let bus = SystemBus::with_dram_size(config.dram_size);
        Self::from_config_and_bus(config, bus)
    }

    /// Creates a new [`Machine`] with an initial VirtIO block `disk_image`.
    pub fn with_disk_image(mut config: MachineConfig, disk_image: Vec<u8>) -> Self {
        config.num_harts = config.num_harts.clamp(1, MAX_HARTS);
        config.dram_size = config.dram_size.max(4096);

        let bus = SystemBus::with_dram_and_disk(config.dram_size, disk_image);
        Self::from_config_and_bus(config, bus)
    }

    fn from_config_and_bus(config: MachineConfig, bus: SystemBus) -> Self {
        let mut harts = Vec::with_capacity(config.num_harts);
        for hart_id in 0..config.num_harts {
            let started = hart_id == 0 || config.start_all_harts;
            harts.push(HartState::new(
                hart_id,
                DRAM_BASE,
                config.boot_mode,
                started,
                config.enable_sbi,
            ));
        }

        let decode_cache = DecodeCache::new(config.enable_decode_cache);
        Self {
            config,
            harts,
            bus,
            decode_cache,
            breakpoints: BTreeSet::new(),
            trap_log: Vec::new(),
            cycles: 0,
            total_instret: 0,
            exit: None,
            rr_cursor: 0,
            bp_just_hit: None,
            dtb_paddr: None,
        }
    }

    /// Resets all harts, DRAM, peripherals (preserving VirtIO disk image), caches, and counters.
    pub fn reset(&mut self) {
        self.bus.reset();
        self.decode_cache.reset();
        for (id, hart) in self.harts.iter_mut().enumerate() {
            let started = id == 0 || self.config.start_all_harts;
            hart.reset(
                DRAM_BASE,
                self.config.boot_mode,
                started,
                self.config.enable_sbi,
            );
        }
        self.trap_log.clear();
        self.cycles = 0;
        self.total_instret = 0;
        self.exit = None;
        self.rr_cursor = 0;
        self.bp_just_hit = None;
        self.dtb_paddr = None;
    }

    /// Loads a flat binary slice into physical DRAM at `paddr` (`>= DRAM_BASE`), invalidating
    /// any stale [`DecodeCache`] and `L1-I` entries.
    pub fn load_flat_binary(&mut self, paddr: u64, bytes: &[u8]) -> Result<(), String> {
        if paddr < DRAM_BASE {
            return Err(format!(
                "load_flat_binary address 0x{paddr:016x} is below DRAM_BASE (0x{DRAM_BASE:016x})"
            ));
        }
        let offset = (paddr - DRAM_BASE) as usize;
        self.bus.dram.load_image(offset, bytes)?;
        self.bus.cache.flush_icache();
        self.decode_cache.invalidate_all();
        for hart in &mut self.harts {
            hart.flush_soft_tlb();
        }
        Ok(())
    }

    /// Builds a valid QEMU-`virt` FDT v17 Devicetree Blob (`.dtb`) for `config.num_harts`,
    /// places it at a 4 KiB-aligned high physical DRAM address, configures Hart 0 (`pc = entry`,
    /// `a0 = 0`, `a1 = dtb_paddr`) and secondary harts `1..N`, and returns `dtb_paddr`.
    pub fn boot_with_dtb(&mut self, entry: u64) -> u64 {
        let dram_size = self.bus.dram.size() as u64;
        let dtb = build_virt_dtb_smp(
            DRAM_BASE,
            dram_size,
            self.config.num_harts,
            &self.config.bootargs,
        );
        let reserved = ((dtb.len() as u64) + 0xFFF) & !0xFFF;
        let dtb_off = dram_size.saturating_sub(reserved.max(0x1000)) & !0x7;
        let dtb_pa = DRAM_BASE + dtb_off;

        if (dtb_off as usize) + dtb.len() <= self.bus.dram.size() {
            let _ = self.bus.dram.load_image(dtb_off as usize, &dtb);
        }

        for (id, hart) in self.harts.iter_mut().enumerate() {
            let started = id == 0 || self.config.start_all_harts;
            hart.reset(
                entry & !1,
                self.config.boot_mode,
                started,
                self.config.enable_sbi,
            );
            if self.config.boot_mode == PrivMode::Supervisor && self.config.enable_sbi {
                hart.csrs.medeleg = DEFAULT_SMODE_MEDELEG;
                hart.csrs.mideleg = DEFAULT_SMODE_MIDELEG;
            }
            hart.write_gpr(10, id as u64);
            hart.write_gpr(11, dtb_pa);
        }

        self.decode_cache.invalidate_all();
        self.exit = None;
        self.bp_just_hit = None;
        self.dtb_paddr = Some(dtb_pa);
        dtb_pa
    }

    /// Returns the physical address where `boot_with_dtb` placed the FDT blob, if any.
    #[inline]
    pub const fn dtb_addr(&self) -> Option<u64> {
        self.dtb_paddr
    }

    /// Returns an immutable reference to `HartState` `hart_id`.
    #[inline]
    pub fn hart(&self, hart_id: usize) -> Option<&HartState> {
        self.harts.get(hart_id)
    }

    /// Returns a mutable reference to `HartState` `hart_id`.
    #[inline]
    pub fn hart_mut(&mut self, hart_id: usize) -> Option<&mut HartState> {
        self.harts.get_mut(hart_id)
    }

    /// Returns `true` if the machine has exited or halted.
    #[inline]
    pub const fn is_halted(&self) -> bool {
        self.exit.is_some()
    }

    /// Sums `(m_cycles, s_cycles, u_cycles)` across all SMP harts.
    pub fn aggregate_priv_cycles(&self) -> (u64, u64, u64) {
        let mut m = 0u64;
        let mut s = 0u64;
        let mut u = 0u64;
        for h in &self.harts {
            m = m.wrapping_add(h.m_cycles());
            s = s.wrapping_add(h.s_cycles());
            u = u.wrapping_add(h.u_cycles());
        }
        (m, s, u)
    }

    /// Registers a hardware PC breakpoint.
    pub fn add_breakpoint(&mut self, pc: u64) {
        self.breakpoints.insert(pc);
    }

    /// Removes a hardware PC breakpoint.
    pub fn remove_breakpoint(&mut self, pc: u64) -> bool {
        self.breakpoints.remove(&pc)
    }

    /// Clears all registered PC breakpoints.
    pub fn clear_breakpoints(&mut self) {
        self.breakpoints.clear();
        self.bp_just_hit = None;
    }

    /// Non-intrusively inspects the active Sv39 page table of `hart_id` (`0` if out of range),
    /// returning coalesced virtual-to-physical mappings without mutating TLB/Cache stats or PTE flags.
    pub fn inspect_sv39_mappings(&self, hart_id: usize) -> PageTableReport {
        let idx = hart_id.min(self.harts.len().saturating_sub(1));
        let satp = self.harts[idx].csrs.satp;
        inspect_sv39_page_table(&self.bus.dram, idx, satp)
    }

    /// Steps all active (`started`) harts for one machine cycle in rotating round-robin order,
    /// checks PC breakpoints (`self.breakpoints`), and advances `SystemBus` (`CLINT` & `PLIC`) by 1 tick.
    pub fn step_cycle(&mut self) -> StepResult {
        if let Some(exit) = self.exit {
            return StepResult {
                cycle: self.cycles,
                traces: Vec::new(),
                breakpoint_hit: None,
                exit: Some(exit),
                all_wfi: false,
            };
        }

        // Synchronize external interrupt lines (e.g. host-injected UART RX bytes) prior to stepping.
        let _ = self.bus.sync_irqs();

        let num_harts = self.harts.len();

        // Check PC breakpoints on active non-WFI harts before executing this cycle.
        if !self.breakpoints.is_empty() {
            for offset in 0..num_harts {
                let hid = (self.rr_cursor + offset) % num_harts;
                if !self.harts[hid].started || self.harts[hid].wfi {
                    continue;
                }
                let pc = self.harts[hid].pc;
                if self.breakpoints.contains(&pc) {
                    if self.bp_just_hit == Some((hid, pc)) {
                        // Step past the breakpoint we just paused on.
                        self.bp_just_hit = None;
                    } else {
                        self.bp_just_hit = Some((hid, pc));
                        return StepResult {
                            cycle: self.cycles,
                            traces: Vec::new(),
                            breakpoint_hit: Some((hid, pc)),
                            exit: None,
                            all_wfi: false,
                        };
                    }
                }
            }
        } else {
            self.bp_just_hit = None;
        }

        let mut traces = Vec::with_capacity(num_harts);
        let mut any_started = false;
        let mut any_active_step = false;
        let current_cycle = self.cycles;

        for offset in 0..num_harts {
            let hid = (self.rr_cursor + offset) % num_harts;
            if !self.harts[hid].started {
                continue;
            }
            any_started = true;

            match step_hart_once(
                current_cycle,
                hid,
                &mut self.harts,
                &mut self.bus,
                &mut self.decode_cache,
                &self.config,
            ) {
                HartStepOutcome::Stepped { trace, exit } => {
                    any_active_step = true;
                    if trace.trap.is_none() && trace.decoded.is_some() {
                        self.total_instret = self.total_instret.wrapping_add(1);
                    }
                    if let Some(ref trap_rec) = trace.trap {
                        if self.trap_log.len() >= MAX_TRAP_LOG_ENTRIES {
                            self.trap_log.remove(0);
                        }
                        self.trap_log.push(trap_rec.clone());
                    }
                    traces.push(trace);
                    if let Some(ex) = exit {
                        self.exit = Some(ex);
                        break;
                    }
                }
                HartStepOutcome::IdleWfi => {}
            }
        }

        self.rr_cursor = (self.rr_cursor + 1) % num_harts;
        let _ = self.bus.tick(1);
        self.cycles = self.cycles.wrapping_add(1);

        StepResult {
            cycle: self.cycles,
            traces,
            breakpoint_hit: None,
            exit: self.exit,
            all_wfi: any_started && !any_active_step,
        }
    }

    /// Runs the machine for up to `max_cycles` cycles until a breakpoint, clean exit, or cycle limit.
    ///
    /// Uses a zero-heap-allocation inner loop and, when `enable_decode_cache` is active with no
    /// breakpoints and a single running hart, engages the coupled `uITLB` + `uDTLB` + `DecodedBlock`
    /// burst fast-path while keeping architectural state and cache/TLB profiler counters 100% exact.
    pub fn run_steps(&mut self, max_cycles: u64) -> RunOutcome {
        if let Some(exit) = self.exit {
            return RunOutcome {
                cycles_executed: 0,
                instructions_retired: 0,
                total_cycles: self.cycles,
                total_instret: self.total_instret,
                reason: StopReason::Exited(exit),
                last_trace: None,
            };
        }
        if !self.breakpoints.is_empty() {
            return self.run_steps_with_hook(max_cycles, |_, _| true);
        }

        let _ = self.bus.sync_irqs();
        self.decode_cache.sync_host_boundary();
        for h in &mut self.harts {
            h.flush_soft_tlb();
        }

        let start_cycles = self.cycles;
        let start_instret = self.total_instret;
        let num_harts = self.harts.len();
        type BurstTail = (usize, u64, u64, PrivMode, DecodedInstr, Option<(u64, bool)>);
        let mut last_trace: Option<StepTrace> = None;
        let mut last_burst: Option<BurstTail> = None;

        let mut cycles_done = 0u64;
        while cycles_done < max_cycles {
            // Check if coupled single-hart basic-block burst can run
            if self.decode_cache.is_enabled() {
                let mut active_hid: Option<usize> = None;
                let mut multi = false;
                for (i, h) in self.harts.iter().enumerate() {
                    if h.started {
                        if active_hid.is_some() {
                            multi = true;
                            break;
                        }
                        active_hid = Some(i);
                    }
                }

                if !multi {
                    if let Some(hid) = active_hid {
                        let rem = max_cycles - cycles_done;
                        if let BurstOutcome::Retired {
                            count,
                            last_pc,
                            next_pc,
                            priv_mode,
                            last_decoded,
                            last_mem,
                        } = try_exec_cached_block(
                            hid,
                            rem,
                            self.config.enable_sbi,
                            &mut self.harts,
                            &mut self.bus,
                            &mut self.decode_cache,
                        ) {
                            self.cycles = self.cycles.wrapping_add(count);
                            self.total_instret = self.total_instret.wrapping_add(count);
                            self.bus.clint.tick(count);
                            if self.bus.rtc.alarm_running() {
                                let _ = self.bus.sync_irqs();
                            }
                            if num_harts > 1 {
                                self.rr_cursor = ((self.rr_cursor as u64 + count)
                                    % (num_harts as u64))
                                    as usize;
                            }
                            cycles_done += count;
                            last_trace = None;
                            last_burst =
                                Some((hid, last_pc, next_pc, priv_mode, last_decoded, last_mem));
                            continue;
                        }
                    }
                }
            }

            // Zero-allocation single-cycle fallback across all started harts
            let current_cycle = self.cycles;
            for offset in 0..num_harts {
                let hid = (self.rr_cursor + offset) % num_harts;
                if !self.harts[hid].started {
                    continue;
                }
                match step_hart_once(
                    current_cycle,
                    hid,
                    &mut self.harts,
                    &mut self.bus,
                    &mut self.decode_cache,
                    &self.config,
                ) {
                    HartStepOutcome::Stepped { trace, exit } => {
                        if trace.trap.is_none() && trace.decoded.is_some() {
                            self.total_instret = self.total_instret.wrapping_add(1);
                        }
                        if let Some(ref trap_rec) = trace.trap {
                            if self.trap_log.len() >= MAX_TRAP_LOG_ENTRIES {
                                self.trap_log.remove(0);
                            }
                            self.trap_log.push(trap_rec.clone());
                        }
                        last_burst = None;
                        last_trace = Some(trace);
                        if let Some(ex) = exit {
                            self.exit = Some(ex);
                            break;
                        }
                    }
                    HartStepOutcome::IdleWfi => {}
                }
            }

            self.rr_cursor = (self.rr_cursor + 1) % num_harts;
            self.bus.clint.tick(1);
            if self.bus.rtc.alarm_running() {
                let _ = self.bus.sync_irqs();
            }
            self.cycles = self.cycles.wrapping_add(1);
            cycles_done += 1;

            if let Some(exit) = self.exit {
                let _ = self.bus.sync_irqs();
                return RunOutcome {
                    cycles_executed: self.cycles - start_cycles,
                    instructions_retired: self.total_instret - start_instret,
                    total_cycles: self.cycles,
                    total_instret: self.total_instret,
                    reason: StopReason::Exited(exit),
                    last_trace,
                };
            }
        }

        let _ = self.bus.sync_irqs();
        if last_trace.is_none() {
            if let Some((hid, pc, next_pc, priv_mode, dec, mem)) = last_burst {
                let (is_call, is_ret) = match dec.op {
                    Instr::Jal { rd, .. } => (rd == 1 || rd == 5, false),
                    Instr::Jalr { rd, rs1, .. } => {
                        let rl = rd == 1 || rd == 5;
                        let sl = rs1 == 1 || rs1 == 5;
                        (rl, (!rl && sl) || (rl && sl && rd != rs1))
                    }
                    _ => (false, false),
                };
                last_trace = Some(StepTrace {
                    hart_id: hid,
                    pc,
                    next_pc,
                    priv_mode,
                    decoded: Some(dec),
                    mem_paddr: mem.map(|(pa, _)| pa),
                    mem_is_write: mem.is_some_and(|(_, w)| w),
                    trap: None,
                    is_call,
                    is_ret,
                    syscall_no: None,
                });
            }
        }

        RunOutcome {
            cycles_executed: self.cycles - start_cycles,
            instructions_retired: self.total_instret - start_instret,
            total_cycles: self.cycles,
            total_instret: self.total_instret,
            reason: StopReason::MaxCyclesReached,
            last_trace,
        }
    }

    /// Runs the machine for up to `max_cycles` cycles, invoking `on_step(&self, &step_result)`
    /// after each cycle (returning `false` from `on_step` stops early).
    pub fn run_steps_with_hook<F>(&mut self, max_cycles: u64, mut on_step: F) -> RunOutcome
    where
        F: FnMut(&Self, &StepResult) -> bool,
    {
        if let Some(exit) = self.exit {
            return RunOutcome {
                cycles_executed: 0,
                instructions_retired: 0,
                total_cycles: self.cycles,
                total_instret: self.total_instret,
                reason: StopReason::Exited(exit),
                last_trace: None,
            };
        }

        let start_cycles = self.cycles;
        let start_instret = self.total_instret;
        let mut last_trace: Option<StepTrace> = None;

        for _ in 0..max_cycles {
            let step = self.step_cycle();
            if let Some(t) = step.traces.last() {
                last_trace = Some(t.clone());
            }

            if let Some((hart_id, pc)) = step.breakpoint_hit {
                return RunOutcome {
                    cycles_executed: self.cycles - start_cycles,
                    instructions_retired: self.total_instret - start_instret,
                    total_cycles: self.cycles,
                    total_instret: self.total_instret,
                    reason: StopReason::Breakpoint { hart_id, pc },
                    last_trace,
                };
            }

            let keep_running = on_step(self, &step);

            if let Some(exit) = step.exit {
                return RunOutcome {
                    cycles_executed: self.cycles - start_cycles,
                    instructions_retired: self.total_instret - start_instret,
                    total_cycles: self.cycles,
                    total_instret: self.total_instret,
                    reason: StopReason::Exited(exit),
                    last_trace,
                };
            }

            if !keep_running {
                break;
            }
        }

        RunOutcome {
            cycles_executed: self.cycles - start_cycles,
            instructions_retired: self.total_instret - start_instret,
            total_cycles: self.cycles,
            total_instret: self.total_instret,
            reason: StopReason::MaxCyclesReached,
            last_trace,
        }
    }

    /// Disassembles `count` instructions centered around `center_pc` without side effects,
    /// translating virtual addresses via Hart 0's active `satp` when Sv39 is enabled and
    /// resynchronizing on `center_pc` across mixed 2-byte RVC / 4-byte instruction streams.
    pub fn disassemble_window(&self, center_pc: u64, count: usize) -> Vec<DisasmLine> {
        if count == 0 {
            return Vec::new();
        }
        let aligned_center = center_pc & !1;
        let satp = self.harts[0].csrs.satp;
        let priv_mode = self.harts[0].priv_mode;

        let lead_instrs = count / 3;
        let lead_bytes = (lead_instrs as u64) * 4;
        let mut cur_pc = if aligned_center >= DRAM_BASE && aligned_center < DRAM_BASE + lead_bytes {
            DRAM_BASE
        } else {
            aligned_center.saturating_sub(lead_bytes) & !1
        };

        let mut lines = Vec::with_capacity(count);
        for _ in 0..count {
            // Ensure `aligned_center` is never skipped by a preceding mis-phased 4-byte decode
            if cur_pc > aligned_center
                && cur_pc.wrapping_sub(aligned_center) == 2
                && lines.last().map_or(true, |l: &DisasmLine| l.pc != aligned_center)
            {
                cur_pc = aligned_center;
            }

            let paddr_opt = peek_translate_vaddr(&self.bus.dram, cur_pc, satp, priv_mode);
            let (raw, len, text) = if let Some(pa) = paddr_opt {
                let b01 = self.bus.peek_bytes(pa, 2);
                let lo16 = u16::from_le_bytes([b01[0], b01[1]]);
                if (lo16 & 0b11) != 0b11 {
                    match decode(&b01) {
                        Ok(dec) => (lo16 as u32, 2u8, disassemble(cur_pc, &dec)),
                        Err(_) => (lo16 as u32, 2u8, format!(".half 0x{lo16:04x}")),
                    }
                } else {
                    let hi_pa_opt =
                        peek_translate_vaddr(&self.bus.dram, cur_pc.wrapping_add(2), satp, priv_mode);
                    if let Some(hi_pa) = hi_pa_opt {
                        let b23 = self.bus.peek_bytes(hi_pa, 2);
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
                has_bp: self.breakpoints.contains(&cur_pc),
            });

            cur_pc = cur_pc.wrapping_add(len as u64);
        }

        lines
    }

    /// Exports a full deterministic snapshot (including SMP harts, CSRs, peripherals, and DRAM).
    pub fn export_core_snapshot(&self) -> CoreStateSnapshot {
        CoreStateSnapshot {
            cycles: self.cycles,
            total_instret: self.total_instret,
            rr_cursor: self.rr_cursor,
            exit: self.exit,
            dtb_paddr: self.dtb_paddr,
            harts: self.harts.clone(),
            clint: self.bus.clint.clone(),
            plic: self.bus.plic.clone(),
            uart: self.bus.uart.clone(),
            rtc: self.bus.rtc.clone(),
            virtio_blk: self.bus.virtio_blk.clone(),
            virtio_rng: self.bus.virtio_rng.clone(),
            cache: self.bus.cache.clone(),
            dram_bytes: Some(self.bus.dram.as_slice().to_vec()),
        }
    }

    /// Exports a lightweight snapshot of SMP harts and peripherals WITHOUT copying DRAM
    /// (designed to pair with `simcore-trace`'s 4 KiB dirty-page incremental checkpoints).
    pub fn export_lightweight_snapshot(&self) -> CoreStateSnapshot {
        CoreStateSnapshot {
            cycles: self.cycles,
            total_instret: self.total_instret,
            rr_cursor: self.rr_cursor,
            exit: self.exit,
            dtb_paddr: self.dtb_paddr,
            harts: self.harts.clone(),
            clint: self.bus.clint.clone(),
            plic: self.bus.plic.clone(),
            uart: self.bus.uart.clone(),
            rtc: self.bus.rtc.clone(),
            virtio_blk: self.bus.virtio_blk.clone(),
            virtio_rng: self.bus.virtio_rng.clone(),
            cache: self.bus.cache.clone(),
            dram_bytes: None,
        }
    }

    /// Restores machine CPU, CSR, peripheral, and (if present in `snap`) DRAM state bit-for-bit,
    /// flushing transient decode cache cursors for deterministic Time-Travel replay.
    pub fn restore_core_snapshot(&mut self, snap: &CoreStateSnapshot) {
        self.cycles = snap.cycles;
        self.total_instret = snap.total_instret;
        self.rr_cursor = snap.rr_cursor;
        self.exit = snap.exit;
        self.dtb_paddr = snap.dtb_paddr;
        self.harts = snap.harts.clone();
        for hart in &mut self.harts {
            hart.flush_soft_tlb();
        }
        self.bus.clint = snap.clint.clone();
        self.bus.plic = snap.plic.clone();
        self.bus.uart = snap.uart.clone();
        self.bus.rtc = snap.rtc.clone();
        self.bus.virtio_blk = snap.virtio_blk.clone();
        self.bus.virtio_rng = snap.virtio_rng.clone();
        self.bus.cache = snap.cache.clone();
        if let Some(ref dram) = snap.dram_bytes {
            let dst = self.bus.dram.as_mut_slice();
            let copy_len = dst.len().min(dram.len());
            dst[..copy_len].copy_from_slice(&dram[..copy_len]);
        }
        self.decode_cache.invalidate_all();
        self.bp_just_hit = None;
    }
}
