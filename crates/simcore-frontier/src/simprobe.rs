//! eBPF-Inspired Safe Non-Intrusive Kernel Probe VM (`SimProbe`).
//!
//! Provides zero-guest-modification dynamic instrumentation modeled after Linux eBPF and
//! `bpftrace`. Every probe program passes a static bytecode validator checking instruction
//! count bounds, register indices, and abstract operand-stack depth (`0..=MAX_PROBE_STACK`)
//! with zero backward jumps — guaranteeing deterministic termination in bounded steps.

use std::collections::BTreeMap;
use std::fmt::Write as _;

/// Maximum instructions permitted in a single verified [`SimProbeProgram`].
pub const MAX_PROBE_INSNS: usize = 64;

/// Maximum operand stack depth permitted in [`SimProbeVm`].
pub const MAX_PROBE_STACK: usize = 32;

/// Number of 64-bit scratch registers per probe invocation.
pub const NUM_SCRATCH_SLOTS: usize = 4;

/// Non-intrusive simulator events to which a [`SimProbeProgram`] can attach.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeAttachPoint {
    /// Fires when architectural `pc` equals the specified address.
    OnPc(u64),
    /// Fires when execution enters the resolved address of a kernel symbol.
    OnSymbol(String),
    /// Fires upon synchronous exception or asynchronous interrupt delivery (`arg = cause`).
    OnTrap,
    /// Fires upon `ecall` system call invocation (`arg = syscall_id / a7`).
    OnSyscall,
    /// Fires upon Sv39 SoftTLB lookup miss (`arg = faulting_vaddr`).
    OnTlbMiss,
}

/// Safe, loop-free register/stack bytecode instruction set for [`SimProbeVm`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeOp {
    /// Pushes guest architectural register `gpr[idx]` (`0..32`, `x0` reads `0`).
    LoadGpr(u8),
    /// Pushes current host-simulated machine cycle counter (`ctx.cycle`).
    LoadCycle,
    /// Pushes attach-point-specific argument (`cause`, `syscall_no`, or `vaddr`).
    LoadArg,
    /// Pushes a 64-bit immediate constant onto the operand stack.
    Const(u64),
    /// Pops top-of-stack into VM scratch register `slot` (`0..4`).
    StoreSlot(u8),
    /// Pushes VM scratch register `slot` (`0..4`) onto the operand stack.
    LoadSlot(u8),
    /// Pops `b`, pops `a`, pushes `a.wrapping_add(b)`.
    Add,
    /// Pops `b`, pops `a`, pushes `a.wrapping_sub(b)`.
    Sub,
    /// Pops `b`, pops `a`, pushes `a & b`.
    And,
    /// Pops `b`, pops `a`, pushes `1` if `a == b` else `0`.
    CmpEq,
    /// Predicate filter: pops `cond`; if `cond == 0`, aborts probe cleanly with zero side effects.
    AbortIfZero,
    /// Pops `key` and increments `CounterMap[key] += 1`.
    MapInc,
    /// Pops `sample` and records `sample` into the 64-bucket `Log2LatencyHistogram`.
    HistRecordLog2,
    /// Pops `flow_key` and records `timers[flow_key] = ctx.cycle`.
    TimerStart,
    /// Pops `flow_key`; if `timers[flow_key]` is active, records `ctx.cycle - start` into `Log2LatencyHistogram`.
    TimerStopRecord,
}

/// Static verification errors caught before a probe is permitted to attach.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeVerifyError {
    /// Probe bytecode cannot be empty.
    EmptyProgram,
    /// Program length exceeds [`MAX_PROBE_INSNS`].
    ProgramTooLong {
        /// Actual instruction count.
        len: usize,
        /// Maximum allowed instructions.
        max: usize,
    },
    /// Invalid guest GPR index (`>= 32`).
    InvalidGprIndex {
        /// Instruction index in program.
        pc_idx: usize,
        /// Offending GPR number.
        reg: u8,
    },
    /// Invalid VM scratch slot index (`>= NUM_SCRATCH_SLOTS`).
    InvalidScratchSlot {
        /// Instruction index in program.
        pc_idx: usize,
        /// Offending scratch slot.
        slot: u8,
    },
    /// Instruction would pop more values than currently present on the operand stack.
    StackUnderflow {
        /// Instruction index in program.
        pc_idx: usize,
        /// Required stack items.
        required: usize,
        /// Available stack items.
        available: usize,
    },
    /// Instruction would push beyond [`MAX_PROBE_STACK`].
    StackOverflow {
        /// Instruction index in program.
        pc_idx: usize,
    },
}

/// Read-only snapshot of guest architectural state exposed to non-intrusive probes.
#[derive(Debug, Clone, Copy)]
pub struct ProbeContext {
    /// Current hardware thread ID.
    pub hart_id: usize,
    /// Current instruction PC.
    pub pc: u64,
    /// Current simulated cycle count.
    pub cycle: u64,
    /// Attach-point argument (`trap_cause`, `syscall_id`, or `faulting_vaddr`).
    pub arg: u64,
    /// Read-only copy of guest architectural general-purpose registers `x0..x31`.
    pub gpr: [u64; 32],
}

impl Default for ProbeContext {
    fn default() -> Self {
        Self {
            hart_id: 0,
            pc: 0x8000_0000,
            cycle: 0,
            arg: 0,
            gpr: [0; 32],
        }
    }
}

/// Verified, immutable non-intrusive probe definition bound to a named aggregation channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SimProbeProgram {
    /// Probe identifier name.
    pub name: String,
    /// Target simulator event hook.
    pub attach: ProbeAttachPoint,
    /// Name of the aggregation map/histogram/timer namespace updated by this probe.
    pub channel: String,
    /// Statically verified loop-free bytecode.
    ops: Vec<ProbeOp>,
}

impl SimProbeProgram {
    /// Statically verifies `ops` (bounds, registers, stack safety) and constructs a [`SimProbeProgram`].
    pub fn compile(
        name: impl Into<String>,
        attach: ProbeAttachPoint,
        channel: impl Into<String>,
        ops: Vec<ProbeOp>,
    ) -> Result<Self, ProbeVerifyError> {
        verify_bytecode(&ops)?;
        Ok(Self {
            name: name.into(),
            attach,
            channel: channel.into(),
            ops,
        })
    }

    /// Verified bytecode slice.
    pub fn ops(&self) -> &[ProbeOp] {
        &self.ops
    }
}

/// eBPF-style static abstract validator proving memory/register safety and bounded termination.
pub fn verify_bytecode(ops: &[ProbeOp]) -> Result<(), ProbeVerifyError> {
    if ops.is_empty() {
        return Err(ProbeVerifyError::EmptyProgram);
    }
    if ops.len() > MAX_PROBE_INSNS {
        return Err(ProbeVerifyError::ProgramTooLong {
            len: ops.len(),
            max: MAX_PROBE_INSNS,
        });
    }

    let mut depth: usize = 0;
    for (pc_idx, &op) in ops.iter().enumerate() {
        let (pops, pushes) = match op {
            ProbeOp::LoadGpr(r) => {
                if r >= 32 {
                    return Err(ProbeVerifyError::InvalidGprIndex { pc_idx, reg: r });
                }
                (0, 1)
            }
            ProbeOp::LoadCycle | ProbeOp::LoadArg | ProbeOp::Const(_) => (0, 1),
            ProbeOp::StoreSlot(s) => {
                if (s as usize) >= NUM_SCRATCH_SLOTS {
                    return Err(ProbeVerifyError::InvalidScratchSlot { pc_idx, slot: s });
                }
                (1, 0)
            }
            ProbeOp::LoadSlot(s) => {
                if (s as usize) >= NUM_SCRATCH_SLOTS {
                    return Err(ProbeVerifyError::InvalidScratchSlot { pc_idx, slot: s });
                }
                (0, 1)
            }
            ProbeOp::Add | ProbeOp::Sub | ProbeOp::And | ProbeOp::CmpEq => (2, 1),
            ProbeOp::AbortIfZero
            | ProbeOp::MapInc
            | ProbeOp::HistRecordLog2
            | ProbeOp::TimerStart
            | ProbeOp::TimerStopRecord => (1, 0),
        };

        if depth < pops {
            return Err(ProbeVerifyError::StackUnderflow {
                pc_idx,
                required: pops,
                available: depth,
            });
        }
        depth = depth - pops + pushes;
        if depth > MAX_PROBE_STACK {
            return Err(ProbeVerifyError::StackOverflow { pc_idx });
        }
    }
    Ok(())
}

/// Deterministic ordered key-value frequency map (`@counts[key] = count()`) for [`SimProbeVm`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CounterMap {
    counts: BTreeMap<u64, u64>,
    total: u64,
}

impl CounterMap {
    /// Creates an empty [`CounterMap`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Increments the counter associated with `key` by `1`.
    pub fn increment(&mut self, key: u64) {
        *self.counts.entry(key).or_insert(0) += 1;
        self.total += 1;
    }

    /// Queries the count recorded for `key` (`0` if absent).
    pub fn get(&self, key: u64) -> u64 {
        self.counts.get(&key).copied().unwrap_or(0)
    }

    /// Sum of counts across all keys.
    pub fn total(&self) -> u64 {
        self.total
    }

    /// Number of distinct keys observed.
    pub fn len(&self) -> usize {
        self.counts.len()
    }

    /// Returns `true` if no counts have been recorded.
    pub fn is_empty(&self) -> bool {
        self.counts.is_empty()
    }

    /// Returns up to `k` entries sorted by descending count (ties broken by ascending key).
    pub fn top_k(&self, k: usize) -> Vec<(u64, u64)> {
        let mut items: Vec<(u64, u64)> = self.counts.iter().map(|(&key, &val)| (key, val)).collect();
        items.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        items.truncate(k);
        items
    }

    /// Renders a `bpftrace`-style sorted counter summary (`@name[key]: count`).
    pub fn render_ascii(&self, map_name: &str) -> String {
        let mut out = String::new();
        let mut items: Vec<(u64, u64)> = self.counts.iter().map(|(&k, &v)| (k, v)).collect();
        items.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
        for (k, v) in items {
            let _ = writeln!(out, "@{map_name}[0x{k:x}]: {v}");
        }
        out
    }
}

/// 64-bucket power-of-two latency/value histogram (`hist(val)` in `bpftrace`).
///
/// Bucket mapping covering all `u64` values:
/// - Bucket `0`: `[0]` (`value == 0`)
/// - Bucket `1`: `[1]` (`value == 1`)
/// - Bucket `b` (`2..=63`): `[2^(b-1), 2^b)` (`2^(b-1) <= value < 2^b`)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Log2LatencyHistogram {
    buckets: [u64; 64],
    count: u64,
    sum: u128,
    min: Option<u64>,
    max: Option<u64>,
}

impl Default for Log2LatencyHistogram {
    fn default() -> Self {
        Self::new()
    }
}

impl Log2LatencyHistogram {
    /// Creates an empty 64-bucket log2 histogram.
    pub fn new() -> Self {
        Self {
            buckets: [0; 64],
            count: 0,
            sum: 0,
            min: None,
            max: None,
        }
    }

    /// Computes the bucket index `0..64` for `value`.
    #[inline]
    pub fn bucket_index(value: u64) -> usize {
        if value == 0 {
            0
        } else {
            ((64 - value.leading_zeros()) as usize).min(63)
        }
    }

    /// Records a single sample `value` into the corresponding power-of-two bucket.
    pub fn record(&mut self, value: u64) {
        let idx = Self::bucket_index(value);
        self.buckets[idx] += 1;
        self.count += 1;
        self.sum += value as u128;
        self.min = Some(self.min.map_or(value, |m| m.min(value)));
        self.max = Some(self.max.map_or(value, |m| m.max(value)));
    }

    /// Total number of recorded samples.
    pub fn count(&self) -> u64 {
        self.count
    }

    /// Arithmetic mean of recorded samples (`0.0` if empty).
    pub fn mean(&self) -> f64 {
        if self.count == 0 {
            0.0
        } else {
            (self.sum as f64) / (self.count as f64)
        }
    }

    /// Minimum recorded value, if non-empty.
    pub fn min(&self) -> Option<u64> {
        self.min
    }

    /// Maximum recorded value, if non-empty.
    pub fn max(&self) -> Option<u64> {
        self.max
    }

    /// Raw 64-element bucket array.
    pub fn buckets(&self) -> &[u64; 64] {
        &self.buckets
    }

    /// Formats the human-readable interval label (`[0]`, `[1]`, `[2, 4)`, `[4, 8)`, ...) for `bucket`.
    pub fn bucket_label(bucket: usize) -> String {
        match bucket {
            0 => String::from("[0]"),
            1 => String::from("[1]"),
            63.. => format!("[{}, inf)", Self::compact_pow2(1u64 << 62)),
            b => {
                let lo = 1u64 << (b - 1);
                let hi = 1u64 << b;
                format!("[{}, {})", Self::compact_pow2(lo), Self::compact_pow2(hi))
            }
        }
    }

    fn compact_pow2(v: u64) -> String {
        if v >= (1u64 << 60) && (v & ((1u64 << 60) - 1)) == 0 {
            format!("{}E", v >> 60)
        } else if v >= (1u64 << 50) && (v & ((1u64 << 50) - 1)) == 0 {
            format!("{}P", v >> 50)
        } else if v >= (1u64 << 40) && (v & ((1u64 << 40) - 1)) == 0 {
            format!("{}T", v >> 40)
        } else if v >= (1u64 << 30) && (v & ((1u64 << 30) - 1)) == 0 {
            format!("{}G", v >> 30)
        } else if v >= (1u64 << 20) && (v & ((1u64 << 20) - 1)) == 0 {
            format!("{}M", v >> 20)
        } else if v >= (1u64 << 10) && (v & ((1u64 << 10) - 1)) == 0 {
            format!("{}K", v >> 10)
        } else {
            format!("{v}")
        }
    }

    /// Renders a `bpftrace`-style ASCII bar histogram (`|@@@@...    |`).
    pub fn render_ascii(&self, name: &str, bar_width: usize) -> String {
        let width = bar_width.clamp(8, 80);
        let mut out = String::new();
        let _ = writeln!(out, "@{name}:");

        let first_non_zero = self.buckets.iter().position(|&c| c > 0);
        let last_non_zero = self.buckets.iter().rposition(|&c| c > 0);
        let (Some(lo_b), Some(hi_b)) = (first_non_zero, last_non_zero) else {
            let _ = writeln!(out, "(empty)");
            return out;
        };

        let max_bucket = self.buckets[lo_b..=hi_b].iter().copied().max().unwrap_or(1);
        for (b, &cnt) in self.buckets.iter().enumerate().take(hi_b + 1).skip(lo_b) {
            let filled = if cnt == 0 {
                0
            } else {
                (((cnt as u128 * width as u128) + (max_bucket as u128 / 2)) / max_bucket as u128)
                    .clamp(1, width as u128) as usize
            };
            let label = Self::bucket_label(b);
            let bars = "@".repeat(filled);
            let pad = " ".repeat(width - filled);
            let _ = writeln!(out, "{label:<16} {cnt:>8} |{bars}{pad}|");
        }
        out
    }
}

/// Non-intrusive kernel probe runtime managing attached [`SimProbeProgram`]s, symbol hooks,
/// active cycle timers, [`CounterMap`]s, and [`Log2LatencyHistogram`]s.
#[derive(Debug, Clone, Default)]
pub struct SimProbeVm {
    probes: Vec<SimProbeProgram>,
    symbol_addrs: BTreeMap<String, u64>,
    counter_maps: BTreeMap<String, CounterMap>,
    histograms: BTreeMap<String, Log2LatencyHistogram>,
    active_timers: BTreeMap<(String, u64), u64>,
    total_firings: u64,
    total_aborted_by_filter: u64,
    total_insns_executed: u64,
}

impl SimProbeVm {
    /// Creates an empty [`SimProbeVm`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a kernel symbol address so `ProbeAttachPoint::OnSymbol` resolves automatically
    /// during [`SimProbeVm::on_pc`] execution without modifying guest ELF memory.
    pub fn register_symbol(&mut self, symbol: impl Into<String>, addr: u64) {
        self.symbol_addrs.insert(symbol.into(), addr);
    }

    /// Attaches a pre-verified [`SimProbeProgram`] and returns its probe slot index.
    pub fn attach_probe(&mut self, program: SimProbeProgram) -> usize {
        self.counter_maps.entry(program.channel.clone()).or_default();
        self.histograms.entry(program.channel.clone()).or_default();
        let id = self.probes.len();
        self.probes.push(program);
        id
    }

    /// Compiles (verifying termination & stack safety) and attaches a probe in one step.
    pub fn compile_and_attach(
        &mut self,
        name: impl Into<String>,
        attach: ProbeAttachPoint,
        channel: impl Into<String>,
        ops: Vec<ProbeOp>,
    ) -> Result<usize, ProbeVerifyError> {
        let prog = SimProbeProgram::compile(name, attach, channel, ops)?;
        Ok(self.attach_probe(prog))
    }

    /// Dispatches all `OnPc(ctx.pc)` probes and any `OnSymbol(sym)` probes whose registered
    /// symbol address matches `ctx.pc`.
    pub fn on_pc(&mut self, ctx: &ProbeContext) {
        let matching_indices: Vec<usize> = self
            .probes
            .iter()
            .enumerate()
            .filter_map(|(idx, p)| match &p.attach {
                ProbeAttachPoint::OnPc(addr) if *addr == ctx.pc => Some(idx),
                ProbeAttachPoint::OnSymbol(sym)
                    if self.symbol_addrs.get(sym).copied() == Some(ctx.pc) =>
                {
                    Some(idx)
                }
                _ => None,
            })
            .collect();
        for idx in matching_indices {
            self.run_probe_at(idx, ctx);
        }
    }

    /// Dispatches all probes attached explicitly to `OnSymbol(symbol)`.
    pub fn on_symbol(&mut self, symbol: &str, ctx: &ProbeContext) {
        let matching_indices: Vec<usize> = self
            .probes
            .iter()
            .enumerate()
            .filter_map(|(idx, p)| match &p.attach {
                ProbeAttachPoint::OnSymbol(s) if s == symbol => Some(idx),
                _ => None,
            })
            .collect();
        for idx in matching_indices {
            self.run_probe_at(idx, ctx);
        }
    }

    /// Dispatches all `OnTrap` probes (`ctx.arg` carries architectural trap `cause`).
    pub fn on_trap(&mut self, ctx: &ProbeContext) {
        self.dispatch_simple(|a| matches!(a, ProbeAttachPoint::OnTrap), ctx);
    }

    /// Dispatches all `OnSyscall` probes (`ctx.arg` carries syscall ID).
    pub fn on_syscall(&mut self, ctx: &ProbeContext) {
        self.dispatch_simple(|a| matches!(a, ProbeAttachPoint::OnSyscall), ctx);
    }

    /// Dispatches all `OnTlbMiss` probes (`ctx.arg` carries faulting virtual address).
    pub fn on_tlb_miss(&mut self, ctx: &ProbeContext) {
        self.dispatch_simple(|a| matches!(a, ProbeAttachPoint::OnTlbMiss), ctx);
    }

    fn dispatch_simple<F>(&mut self, pred: F, ctx: &ProbeContext)
    where
        F: Fn(&ProbeAttachPoint) -> bool,
    {
        let matching_indices: Vec<usize> = self
            .probes
            .iter()
            .enumerate()
            .filter_map(|(idx, p)| if pred(&p.attach) { Some(idx) } else { None })
            .collect();
        for idx in matching_indices {
            self.run_probe_at(idx, ctx);
        }
    }

    /// Executes a verified probe with hard fuel bound `<= MAX_PROBE_INSNS`.
    fn run_probe_at(&mut self, probe_idx: usize, ctx: &ProbeContext) {
        self.total_firings += 1;
        let ops = self.probes[probe_idx].ops.clone();
        let channel = self.probes[probe_idx].channel.clone();

        let mut stack = [0u64; MAX_PROBE_STACK];
        let mut sp: usize = 0;
        let mut slots = [0u64; NUM_SCRATCH_SLOTS];

        for op in ops.into_iter().take(MAX_PROBE_INSNS) {
            self.total_insns_executed += 1;
            match op {
                ProbeOp::LoadGpr(r) => {
                    let val = if r == 0 { 0 } else { ctx.gpr[(r as usize) & 31] };
                    stack[sp] = val;
                    sp += 1;
                }
                ProbeOp::LoadCycle => {
                    stack[sp] = ctx.cycle;
                    sp += 1;
                }
                ProbeOp::LoadArg => {
                    stack[sp] = ctx.arg;
                    sp += 1;
                }
                ProbeOp::Const(imm) => {
                    stack[sp] = imm;
                    sp += 1;
                }
                ProbeOp::StoreSlot(s) => {
                    sp -= 1;
                    slots[(s as usize) & (NUM_SCRATCH_SLOTS - 1)] = stack[sp];
                }
                ProbeOp::LoadSlot(s) => {
                    stack[sp] = slots[(s as usize) & (NUM_SCRATCH_SLOTS - 1)];
                    sp += 1;
                }
                ProbeOp::Add => {
                    let b = stack[sp - 1];
                    let a = stack[sp - 2];
                    sp -= 1;
                    stack[sp - 1] = a.wrapping_add(b);
                }
                ProbeOp::Sub => {
                    let b = stack[sp - 1];
                    let a = stack[sp - 2];
                    sp -= 1;
                    stack[sp - 1] = a.wrapping_sub(b);
                }
                ProbeOp::And => {
                    let b = stack[sp - 1];
                    let a = stack[sp - 2];
                    sp -= 1;
                    stack[sp - 1] = a & b;
                }
                ProbeOp::CmpEq => {
                    let b = stack[sp - 1];
                    let a = stack[sp - 2];
                    sp -= 1;
                    stack[sp - 1] = u64::from(a == b);
                }
                ProbeOp::AbortIfZero => {
                    sp -= 1;
                    if stack[sp] == 0 {
                        self.total_aborted_by_filter += 1;
                        return;
                    }
                }
                ProbeOp::MapInc => {
                    sp -= 1;
                    let key = stack[sp];
                    self.counter_maps
                        .entry(channel.clone())
                        .or_default()
                        .increment(key);
                }
                ProbeOp::HistRecordLog2 => {
                    sp -= 1;
                    let val = stack[sp];
                    self.histograms
                        .entry(channel.clone())
                        .or_default()
                        .record(val);
                }
                ProbeOp::TimerStart => {
                    sp -= 1;
                    let flow_key = stack[sp];
                    self.active_timers
                        .insert((channel.clone(), flow_key), ctx.cycle);
                }
                ProbeOp::TimerStopRecord => {
                    sp -= 1;
                    let flow_key = stack[sp];
                    if let Some(start_cycle) = self.active_timers.remove(&(channel.clone(), flow_key))
                    {
                        let elapsed = ctx.cycle.saturating_sub(start_cycle);
                        self.histograms
                            .entry(channel.clone())
                            .or_default()
                            .record(elapsed);
                    }
                }
            }
        }
    }

    /// Retrieves the [`CounterMap`] for `channel`.
    pub fn counter_map(&self, channel: &str) -> Option<&CounterMap> {
        self.counter_maps.get(channel)
    }

    /// Retrieves the 64-bucket [`Log2LatencyHistogram`] for `channel`.
    pub fn histogram(&self, channel: &str) -> Option<&Log2LatencyHistogram> {
        self.histograms.get(channel)
    }

    /// Total probe invocations fired.
    pub fn total_firings(&self) -> u64 {
        self.total_firings
    }

    /// Number of probe runs cleanly short-circuited by [`ProbeOp::AbortIfZero`].
    pub fn total_aborted_by_filter(&self) -> u64 {
        self.total_aborted_by_filter
    }

    /// Total VM bytecode instructions executed across all probe invocations.
    pub fn total_insns_executed(&self) -> u64 {
        self.total_insns_executed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validator_rejects_underflow_overflow_bad_gpr_and_oversized_programs() {
        assert_eq!(verify_bytecode(&[]), Err(ProbeVerifyError::EmptyProgram));
        assert_eq!(
            verify_bytecode(&[ProbeOp::LoadGpr(32)]),
            Err(ProbeVerifyError::InvalidGprIndex { pc_idx: 0, reg: 32 })
        );
        assert_eq!(
            verify_bytecode(&[ProbeOp::Add]),
            Err(ProbeVerifyError::StackUnderflow {
                pc_idx: 0,
                required: 2,
                available: 0
            })
        );
        let too_many_pushes = vec![ProbeOp::Const(1); MAX_PROBE_STACK + 1];
        assert_eq!(
            verify_bytecode(&too_many_pushes),
            Err(ProbeVerifyError::StackOverflow {
                pc_idx: MAX_PROBE_STACK
            })
        );
        let too_long = [ProbeOp::Const(1), ProbeOp::MapInc].repeat(MAX_PROBE_INSNS);
        assert!(matches!(
            verify_bytecode(&too_long),
            Err(ProbeVerifyError::ProgramTooLong { .. })
        ));
    }

    #[test]
    fn simprobe_tracks_filtered_syscall_counts_and_tlb_miss_pages() {
        let mut vm = SimProbeVm::new();

        // Count syscalls keyed by a7 (x17), ignoring sysno == 0 via AbortIfZero!
        vm.compile_and_attach(
            "syscall_freq",
            ProbeAttachPoint::OnSyscall,
            "syscalls",
            vec![
                ProbeOp::LoadGpr(17),
                ProbeOp::StoreSlot(0),
                ProbeOp::LoadSlot(0),
                ProbeOp::AbortIfZero,
                ProbeOp::LoadSlot(0),
                ProbeOp::MapInc,
            ],
        )
        .unwrap();

        // Count Sv39 4KiB virtual page bases causing TLB misses (`vaddr & !0xfff`).
        vm.compile_and_attach(
            "tlb_page_hotspots",
            ProbeAttachPoint::OnTlbMiss,
            "tlb_pages",
            vec![
                ProbeOp::LoadArg,
                ProbeOp::Const(!0xfffu64),
                ProbeOp::And,
                ProbeOp::MapInc,
            ],
        )
        .unwrap();

        let mut ctx = ProbeContext::default();
        for sysno in [64u64, 64, 63, 0, 64, 93] {
            ctx.gpr[17] = sysno;
            ctx.arg = sysno;
            vm.on_syscall(&ctx);
        }
        assert_eq!(vm.total_aborted_by_filter(), 1);
        let sys_map = vm.counter_map("syscalls").unwrap();
        assert_eq!(sys_map.get(64), 3);
        assert_eq!(sys_map.get(63), 1);
        assert_eq!(sys_map.get(93), 1);
        assert_eq!(sys_map.get(0), 0);

        for vaddr in [0xffff_ffc0_0000_1234u64, 0xffff_ffc0_0000_1ff0, 0x0000_0000_0040_0008] {
            ctx.arg = vaddr;
            vm.on_tlb_miss(&ctx);
        }
        let tlb_map = vm.counter_map("tlb_pages").unwrap();
        assert_eq!(tlb_map.get(0xffff_ffc0_0000_1000), 2);
        assert_eq!(tlb_map.get(0x0000_0000_0040_0000), 1);
    }

    #[test]
    fn simprobe_measures_trap_latency_and_renders_bpftrace_ascii_histogram() {
        let mut vm = SimProbeVm::new();
        vm.register_symbol("trap_exit_sret", 0x8000_2080);

        // Start timer on U-mode ecall trap (cause == 8), keyed by hart_id (0):
        vm.compile_and_attach(
            "ecall_enter",
            ProbeAttachPoint::OnTrap,
            "ecall_lat",
            vec![
                ProbeOp::LoadArg,
                ProbeOp::Const(8),
                ProbeOp::CmpEq,
                ProbeOp::AbortIfZero,
                ProbeOp::Const(0),
                ProbeOp::TimerStart,
            ],
        )
        .unwrap();

        // Stop timer and record log2 latency when reaching symbol `trap_exit_sret`!
        vm.compile_and_attach(
            "ecall_exit",
            ProbeAttachPoint::OnSymbol(String::from("trap_exit_sret")),
            "ecall_lat",
            vec![ProbeOp::Const(0), ProbeOp::TimerStopRecord],
        )
        .unwrap();

        let latencies = [5u64, 6, 7, 6, 12, 14, 9, 130, 140]; // Bimodal fast path + slow page fault tail!
        let mut cycle = 1000u64;
        for &lat in &latencies {
            let enter_ctx = ProbeContext {
                cycle,
                arg: 8,
                ..ProbeContext::default()
            };
            vm.on_trap(&enter_ctx);

            cycle += lat;
            let exit_ctx = ProbeContext {
                pc: 0x8000_2080,
                cycle,
                ..ProbeContext::default()
            };
            vm.on_pc(&exit_ctx);
            cycle += 20;
        }

        let hist = vm.histogram("ecall_lat").unwrap();
        assert_eq!(hist.count(), latencies.len() as u64);
        assert_eq!(hist.min(), Some(5));
        assert_eq!(hist.max(), Some(140));

        let ascii = hist.render_ascii("ecall_lat", 32);
        assert!(ascii.contains("@ecall_lat:"));
        assert!(ascii.contains("[4, 8)"));
        assert!(ascii.contains("[8, 16)"));
        assert!(ascii.contains("[128, 256)"));
        assert!(ascii.contains("|@@@@"));
    }

    #[test]
    fn log2_histogram_covers_zero_one_and_64bit_extremes() {
        let mut h = Log2LatencyHistogram::new();
        h.record(0);
        h.record(1);
        h.record(u64::MAX);
        assert_eq!(h.buckets()[0], 1);
        assert_eq!(h.buckets()[1], 1);
        assert_eq!(h.buckets()[63], 1);
        let rendered = h.render_ascii("extremes", 16);
        assert!(rendered.contains("[0]"));
        assert!(rendered.contains("[1]"));
    }

    #[test]
    fn simprobe_arithmetic_pc_hook_and_counter_top_k_work_end_to_end() {
        let mut vm = SimProbeVm::new();
        // At PC 0x8000_0100: compute `(x10 + x11) - Const(4)` and record in both CounterMap & Histogram!
        vm.compile_and_attach(
            "alu_probe",
            ProbeAttachPoint::OnPc(0x8000_0100),
            "sizes",
            vec![
                ProbeOp::LoadGpr(10),
                ProbeOp::LoadGpr(11),
                ProbeOp::Add,
                ProbeOp::Const(4),
                ProbeOp::Sub,
                ProbeOp::StoreSlot(1),
                ProbeOp::LoadSlot(1),
                ProbeOp::MapInc,
                ProbeOp::LoadSlot(1),
                ProbeOp::HistRecordLog2,
            ],
        )
        .unwrap();

        for &(a0, a1) in &[(60u64, 8u64), (60, 8), (124, 8), (60, 8)] {
            let mut ctx = ProbeContext {
                pc: 0x8000_0100,
                ..ProbeContext::default()
            };
            ctx.gpr[10] = a0;
            ctx.gpr[11] = a1;
            vm.on_pc(&ctx);
        }

        let cmap = vm.counter_map("sizes").unwrap();
        assert_eq!(cmap.top_k(2), vec![(64, 3), (128, 1)]);
        assert!(cmap.render_ascii("sizes").contains("@sizes[0x40]: 3"));
        let hist = vm.histogram("sizes").unwrap();
        assert_eq!(hist.count(), 4);
        assert!((hist.mean() - 80.0).abs() < 1e-9);
    }

    #[test]
    fn simprobe_enforces_x0_hardwired_zero_and_slot_validator_bounds() {
        assert_eq!(
            verify_bytecode(&[ProbeOp::Const(1), ProbeOp::StoreSlot(4)]),
            Err(ProbeVerifyError::InvalidScratchSlot { pc_idx: 1, slot: 4 })
        );

        let mut vm = SimProbeVm::new();
        vm.compile_and_attach(
            "x0_check",
            ProbeAttachPoint::OnSymbol(String::from("sys_fork")),
            "x0_map",
            vec![ProbeOp::LoadGpr(0), ProbeOp::LoadCycle, ProbeOp::Add, ProbeOp::MapInc],
        )
        .unwrap();

        let mut ctx = ProbeContext {
            cycle: 777,
            ..ProbeContext::default()
        };
        ctx.gpr[0] = 0xdead_beef_cafe_babe; // Even if caller passes non-zero in gpr[0], x0 reads 0!
        vm.on_symbol("sys_fork", &ctx);
        assert_eq!(vm.counter_map("x0_map").unwrap().get(777), 1);
    }

    #[test]
    fn bucket_label_handles_63_and_out_of_range_buckets_without_overflow_or_wide_labels() {
        for b in 0..=63 {
            let lbl = Log2LatencyHistogram::bucket_label(b);
            assert!(
                lbl.len() <= 16,
                "Bucket {b} label `{lbl}` exceeded 16-char column width"
            );
        }
        assert_eq!(Log2LatencyHistogram::bucket_label(63), "[4E, inf)");
        assert_eq!(Log2LatencyHistogram::bucket_label(64), "[4E, inf)");
        assert_eq!(Log2LatencyHistogram::bucket_label(usize::MAX), "[4E, inf)");
    }
}
