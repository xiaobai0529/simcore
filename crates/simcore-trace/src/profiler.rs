//! # 操作系统内核性能剖析器、影子调用栈、SVG 火焰图与 Perfetto 轨迹导出器
//! # (OS Kernel Profiler, Shadow Call-Stack Tracker, SVG FlameGraph & Chrome/Perfetto Exporter)
//!
//! 本模块提供非侵入式（Non-intrusive）全系统性能剖析能力：
//! - `SymbolTable`：支持 ELF 符号表与 `nm` 映射解析，将物理/虚拟地址解析为 `func+0x14` 或 `[S-mode:0x80001000]`。
//! - `ExecutionProfiler`：按 Hart 独立维护影子调用栈（Shadow Call Stack）、Trap/中断嵌套区间、系统调用直方图与周期性 IPC/Cache/TLB 硬件计数器采样。
//! - `render_flamegraph_svg`：纯 Rust 零外部依赖生成可交互式暖色系 SVG 火焰图（支持悬停详情与点击缩放）。
//! - `export_chrome_trace_json`：导出标准 Chrome `trace_event` / Perfetto UI JSON 轨迹文件。

use std::collections::{BTreeMap, HashMap};

/// 符号表项，描述单个内核或用户态函数/标签的起始地址与字节跨度。
/// Symbol table entry representing a function or code label span.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SymbolEntry {
    /// 符号起始地址 / Start virtual or physical address.
    pub start: u64,
    /// 符号字节大小（若为 `0` 则仅精确匹配 `start`） / Symbol size in bytes.
    pub size: u64,
    /// 符号名称 / Demangled or raw symbol name.
    pub name: String,
}

/// 地址符号解析表，基于有序数组二分查找实现 `O(log N)` 高速解析。
/// Sorted symbol lookup table resolving PC addresses to human-readable function offsets.
#[derive(Debug, Clone, Default)]
pub struct SymbolTable {
    entries: Vec<SymbolEntry>,
    max_end_prefix: Vec<u64>,
}

impl SymbolTable {
    #[inline]
    fn inclusive_end(entry: &SymbolEntry) -> u64 {
        if entry.size == 0 {
            entry.start
        } else {
            entry.start.saturating_add(entry.size - 1)
        }
    }

    /// 创建空符号表 / Creates an empty `SymbolTable`.
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            max_end_prefix: Vec::new(),
        }
    }

    /// 从符号列表构建并自动按起始地址排序 / Builds a sorted `SymbolTable` from entries.
    pub fn from_entries(mut entries: Vec<SymbolEntry>) -> Self {
        entries.sort_by(|a, b| a.start.cmp(&b.start).then_with(|| b.size.cmp(&a.size)));
        let mut max_end_prefix = Vec::with_capacity(entries.len());
        let mut running = 0u64;
        for (idx, entry) in entries.iter().enumerate() {
            let end = Self::inclusive_end(entry);
            running = if idx == 0 { end } else { running.max(end) };
            max_end_prefix.push(running);
        }
        Self {
            entries,
            max_end_prefix,
        }
    }

    /// 插入单个符号并保持有序 / Inserts a `SymbolEntry` maintaining sorted order.
    pub fn insert(&mut self, entry: SymbolEntry) {
        let pos = self.entries.partition_point(|e| {
            e.start < entry.start || (e.start == entry.start && e.size > entry.size)
        });
        let end = Self::inclusive_end(&entry);
        self.entries.insert(pos, entry);
        let prev_max = if pos == 0 {
            end
        } else {
            self.max_end_prefix[pos - 1].max(end)
        };
        if pos == self.max_end_prefix.len() {
            self.max_end_prefix.push(prev_max);
        } else {
            self.max_end_prefix.insert(pos, prev_max);
            for idx in (pos + 1)..self.max_end_prefix.len() {
                if self.max_end_prefix[idx] >= prev_max {
                    break;
                }
                self.max_end_prefix[idx] = prev_max;
            }
        }
    }

    /// 便捷添加符号方法 / Convenience helper to add a symbol span.
    pub fn add_symbol(&mut self, start: u64, size: u64, name: impl Into<String>) {
        self.insert(SymbolEntry {
            start,
            size,
            name: name.into(),
        });
    }

    /// 解析 GNU `nm -n` / `nm -S` 风格的文本符号映射，返回成功加载的符号数量。
    /// Parses `nm` or `.map` lines (`80000000 00000040 T _start` or `80000000 T _start`).
    pub fn load_nm_map(&mut self, text: &str) -> usize {
        let mut raw: Vec<(u64, u64, String)> = Vec::new();
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let parts: Vec<&str> = trimmed.split_whitespace().collect();
            if parts.len() >= 4 {
                if let (Some(addr), Some(size)) = (parse_hex_u64(parts[0]), parse_hex_u64(parts[1]))
                {
                    raw.push((addr, size, parts[3].to_string()));
                    continue;
                }
            }
            if parts.len() >= 3 {
                if let Some(addr) = parse_hex_u64(parts[0]) {
                    raw.push((addr, 0, parts[2].to_string()));
                }
            }
        }
        raw.sort_by_key(|item| item.0);
        let count = raw.len();
        for i in 0..count {
            let (start, mut size, ref name) = raw[i];
            if size == 0 && i + 1 < count && raw[i + 1].0 > start {
                size = (raw[i + 1].0 - start).min(0x10_000);
            }
            self.add_symbol(start, size, name.clone());
        }
        count
    }

    /// 返回符号总数 / Returns the number of registered symbols.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// 判断符号表是否为空 / Returns `true` if no symbols are loaded.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// 获取全部有序符号切片 / Returns sorted symbol entries.
    pub fn entries(&self) -> &[SymbolEntry] {
        &self.entries
    }

    /// 查找覆盖 `pc` 的符号及其内部字节偏移 `(entry, offset)`。
    /// Looks up the symbol covering `pc` and returns `(entry, pc - entry.start)`.
    pub fn lookup(&self, pc: u64) -> Option<(&SymbolEntry, u64)> {
        if self.entries.is_empty() {
            return None;
        }
        let pos = self.entries.partition_point(|e| e.start <= pc);
        if pos == 0 {
            return None;
        }
        for idx in (0..pos).rev() {
            if self.max_end_prefix[idx] < pc {
                break;
            }
            let entry = &self.entries[idx];
            if entry.size == 0 {
                if pc == entry.start {
                    return Some((entry, 0));
                }
            } else if pc >= entry.start && (pc - entry.start) < entry.size {
                return Some((entry, pc - entry.start));
            }
        }
        None
    }

    /// 将 `pc` 解析为可读位置字符串：命中符号时返回 `func` 或 `func+0x14`，未命中时按地址段推断特权级（如 `[S-mode:0x80001000]`）。
    /// Resolves `pc` to `func`, `func+0x14`, or fallback `[S-mode:0x80001000]`.
    pub fn resolve(&self, pc: u64) -> String {
        if let Some((entry, offset)) = self.lookup(pc) {
            if offset == 0 {
                entry.name.clone()
            } else {
                format!("{}+0x{:x}", entry.name, offset)
            }
        } else {
            format!("[{}:0x{:x}]", infer_priv_label_from_pc(pc), pc)
        }
    }

    /// 结合当前真实硬件特权级 `priv_mode` 解析 `pc`。
    /// Resolves `pc` using explicit RISC-V `priv_mode` (`0=U`, `1=S`, `3=M`) for unknown regions.
    pub fn resolve_with_priv(&self, pc: u64, priv_mode: u8) -> String {
        if let Some((entry, offset)) = self.lookup(pc) {
            if offset == 0 {
                entry.name.clone()
            } else {
                format!("{}+0x{:x}", entry.name, offset)
            }
        } else {
            format!("[{}:0x{:x}]", priv_mode_label(priv_mode), pc)
        }
    }

    /// 解析 `pc` 所属的基础函数名（不含 `+0x...` 指令偏移），用于火焰图与热点聚合。
    /// Resolves the base function name for `pc` (without instruction offset) for profiling aggregation.
    pub fn resolve_function_name(&self, pc: u64, priv_mode: u8) -> String {
        if let Some((entry, _)) = self.lookup(pc) {
            entry.name.clone()
        } else {
            format!("[{}:0x{:x}]", priv_mode_label(priv_mode), pc)
        }
    }
}

fn parse_hex_u64(token: &str) -> Option<u64> {
    let clean = token
        .strip_prefix("0x")
        .or_else(|| token.strip_prefix("0X"))
        .unwrap_or(token);
    u64::from_str_radix(clean, 16).ok()
}

/// 将 RISC-V 特权级编码转换为模式标签 / Converts RISC-V privilege encoding to label.
pub fn priv_mode_label(priv_mode: u8) -> &'static str {
    match priv_mode {
        0 => "U-mode",
        1 => "S-mode",
        3 => "M-mode",
        _ => "X-mode",
    }
}

fn infer_priv_label_from_pc(pc: u64) -> &'static str {
    if pc < 0x0001_0000 {
        "M-mode"
    } else if pc >= 0x8000_0000 {
        "S-mode"
    } else {
        "U-mode"
    }
}

/// 函数级热点剖析统计项（按自身周期或包含子调用总周期排序）。
/// Per-function hotspot profiling summary entry.
#[derive(Debug, Clone, PartialEq)]
pub struct HotspotEntry {
    /// 函数或特权级区域名称 / Symbol or privilege-region name.
    pub symbol: String,
    /// 函数自身消耗的时钟周期（不含子调用） / Exclusive (self) cycles.
    pub self_cycles: u64,
    /// 包含全部子函数调用在内的总时钟周期 / Inclusive cycles on stack.
    pub inclusive_cycles: u64,
    /// 自身周期占全局总周期百分比 `(0.0..=100.0)` / Exclusive cycle share percentage.
    pub self_percent: f64,
    /// 包含周期占全局总周期百分比 `(0.0..=100.0)` / Inclusive cycle share percentage.
    pub inclusive_percent: f64,
    /// 进入该函数的调用次数 / Invocation count.
    pub calls: u64,
}

/// 系统调用频次统计项 / System call frequency histogram entry.
#[derive(Debug, Clone, PartialEq)]
pub struct SyscallStat {
    /// 系统调用号 (`a7`) / Syscall number.
    pub sysno: u64,
    /// 标准 Linux / OpenEuler RISC-V 系统调用名称 / Syscall symbolic name.
    pub name: String,
    /// 触发次数 / Total invocations.
    pub count: u64,
    /// 占总系统调用次数的百分比 / Share of total syscalls (`0.0..=100.0`).
    pub percentage: f64,
}

/// 硬件性能计数器周期性采样点（用于 Perfetto Counter Tracks 导出）。
/// Periodic microarchitectural counter sample for IPC, cache hit rates, and TLB traffic.
#[derive(Debug, Clone, PartialEq)]
pub struct CounterSample {
    /// 采样所属 Hart 编号 / Sampled hart ID.
    pub hart_id: usize,
    /// 采样时的周期时间戳 / Cycle timestamp.
    pub cycle: u64,
    /// 每周期退休指令数 (Instructions Per Cycle) / Instantaneous or window IPC.
    pub ipc: f64,
    /// 指令缓存命中率 (`0.0..=1.0` 或百分比) / L1 I-Cache hit ratio.
    pub icache_hit_rate: f64,
    /// 数据缓存命中率 (`0.0..=1.0` 或百分比) / L1 D-Cache hit ratio.
    pub dcache_hit_rate: f64,
    /// TLB 命中累计或窗口计数 / TLB hit count.
    pub tlb_hits: u64,
    /// TLB 缺失累计或窗口计数 / TLB miss count.
    pub tlb_misses: u64,
}

/// 已完成的 Trap / 中断处理持续区间记录。
/// Completed trap or interrupt handling duration span.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrapSpan {
    /// 发生陷入的 Hart 编号 / Hart ID.
    pub hart_id: usize,
    /// RISC-V `mcause`/`scause` 原因编号 / Trap cause code.
    pub cause: u64,
    /// 是否为中断 / `true` if interrupt, `false` if synchronous exception.
    pub is_interrupt: bool,
    /// 可读异常/中断标签 / Human-readable trap label.
    pub label: String,
    /// 陷入发生时的 `epc` / Exception program counter.
    pub epc: u64,
    /// 陷入进入周期 / Start cycle.
    pub start_cycle: u64,
    /// `mret`/`sret` 退出周期 / End cycle.
    pub end_cycle: u64,
}

#[derive(Debug, Clone, Copy)]
struct ShadowFrame {
    sym_id: u32,
    priv_mode: u8,
    is_symbolized: bool,
    start_cycle: u64,
    is_trap_frame: bool,
}

#[derive(Debug, Clone)]
struct ActiveTrap {
    cause: u64,
    is_interrupt: bool,
    label: String,
    epc: u64,
    start_cycle: u64,
    stack_depth_before: usize,
}

#[derive(Debug, Clone, Default)]
struct HartProfileState {
    current_cycle: u64,
    instret: u64,
    pending_call: bool,
    call_stack: Vec<ShadowFrame>,
    active_traps: Vec<ActiveTrap>,
}

#[derive(Debug, Clone, Default)]
struct FuncAccum {
    self_cycles: u64,
    inclusive_cycles: u64,
    calls: u64,
}

#[derive(Debug, Clone, Copy)]
struct CompletedFuncSpan {
    hart_id: usize,
    sym_id: u32,
    priv_mode: u8,
    is_trap: bool,
    start_cycle: u64,
    end_cycle: u64,
}

#[derive(Debug, Clone)]
struct SyscallEvent {
    cycle: u64,
    hart_id: usize,
    sysno: u64,
}

#[derive(Debug, Clone, Default)]
struct FlameTrieNode {
    sym_id: u32,
    self_cycles: u64,
    inclusive_cycles: u64,
    children: BTreeMap<u32, usize>,
}

/// 默认最多保留的细粒度函数区间事件数（防止超长运行耗尽内存，火焰图与热点统计不受限）。
/// Default cap on individual Chrome trace duration spans retained in memory.
pub const DEFAULT_MAX_TRACE_SPANS: usize = 100_000;

/// 全系统执行剖析器：追踪多核调用栈、Trap 区间、系统调用直方图，并导出 SVG 火焰图与 Perfetto JSON。
/// Full-system execution profiler tracking per-hart shadow call stacks, traps, syscalls, and hardware counters.
#[derive(Debug, Clone)]
pub struct ExecutionProfiler {
    symbols: SymbolTable,
    sym_intern: HashMap<String, u32>,
    sym_names: Vec<String>,
    func_stats: Vec<FuncAccum>,
    harts: BTreeMap<usize, HartProfileState>,
    flame_arena: Vec<FlameTrieNode>,
    completed_spans: Vec<CompletedFuncSpan>,
    max_trace_spans: usize,
    trap_spans: Vec<TrapSpan>,
    syscall_counts: BTreeMap<u64, u64>,
    syscall_names: HashMap<u64, String>,
    syscall_events: Vec<SyscallEvent>,
    counter_samples: Vec<CounterSample>,
    total_cycles: u64,
    total_instructions: u64,
    last_active_hart: usize,
}

impl ExecutionProfiler {
    /// 使用给定符号表创建剖析器 / Creates a new `ExecutionProfiler` with `symbols`.
    pub fn new(symbols: SymbolTable) -> Self {
        let root = FlameTrieNode {
            sym_id: 0,
            self_cycles: 0,
            inclusive_cycles: 0,
            children: BTreeMap::new(),
        };
        let mut profiler = Self {
            symbols,
            sym_intern: HashMap::new(),
            sym_names: Vec::new(),
            func_stats: Vec::new(),
            harts: BTreeMap::new(),
            flame_arena: vec![root],
            completed_spans: Vec::new(),
            max_trace_spans: DEFAULT_MAX_TRACE_SPANS,
            trap_spans: Vec::new(),
            syscall_counts: BTreeMap::new(),
            syscall_names: HashMap::new(),
            syscall_events: Vec::new(),
            counter_samples: Vec::new(),
            total_cycles: 0,
            total_instructions: 0,
            last_active_hart: 0,
        };
        // Reserve sym_id 0 for synthetic flamegraph root "all".
        profiler.intern_symbol("all");
        profiler
    }

    /// 创建无预加载符号表的剖析器（将自动使用特权级地址区间回退命名）。
    /// Creates an `ExecutionProfiler` with an empty `SymbolTable`.
    pub fn with_empty_symbols() -> Self {
        Self::new(SymbolTable::new())
    }

    /// 获取符号表不可变引用 / Returns an immutable reference to the `SymbolTable`.
    pub fn symbols(&self) -> &SymbolTable {
        &self.symbols
    }

    /// 获取符号表可变引用 / Returns a mutable reference to the `SymbolTable`.
    pub fn symbols_mut(&mut self) -> &mut SymbolTable {
        &mut self.symbols
    }

    /// 设置保留的最大细粒度 Perfetto 函数区间数 / Sets maximum retained Chrome trace spans.
    pub fn set_max_trace_spans(&mut self, max_spans: usize) {
        self.max_trace_spans = max_spans;
    }

    /// 获取累计剖析总时钟周期 / Returns total profiled cycles across all harts.
    pub fn total_cycles(&self) -> u64 {
        self.total_cycles
    }

    /// 获取累计剖析总指令数 / Returns total profiled instructions across all harts.
    pub fn total_instructions(&self) -> u64 {
        self.total_instructions
    }

    fn intern_symbol(&mut self, name: &str) -> u32 {
        if let Some(&id) = self.sym_intern.get(name) {
            return id;
        }
        let id = self.sym_names.len() as u32;
        self.sym_names.push(name.to_string());
        self.sym_intern.insert(name.to_string(), id);
        self.func_stats.push(FuncAccum::default());
        id
    }

    fn resolve_pc_sym_id(&mut self, pc: u64, priv_mode: u8) -> (u32, bool) {
        if let Some((entry, _)) = self.symbols.lookup(pc) {
            let name = entry.name.clone();
            (self.intern_symbol(&name), true)
        } else {
            let fallback = format!("[{}:0x{:x}]", priv_mode_label(priv_mode), pc);
            (self.intern_symbol(&fallback), false)
        }
    }

    fn record_completed_span(&mut self, span: CompletedFuncSpan) {
        if self.completed_spans.len() < self.max_trace_spans && span.end_cycle >= span.start_cycle {
            self.completed_spans.push(span);
        }
    }

    /// 单步执行钩子：更新指定 `hart` 的影子调用栈、火焰图前缀树与函数热点计数。
    ///
    /// 同时兼容两种调用约定：
    /// 1. 真实指令级流（`jal` 指令所在 PC 标记 `is_call = true`，下一拍进入被调函数入口 PC）；
    /// 2. 合成测试流（直接在进入被调函数入口 PC 时传入 `is_call = true`）。
    pub fn on_step(
        &mut self,
        hart: usize,
        pc: u64,
        priv_mode: u8,
        is_call: bool,
        is_ret: bool,
        cycles: u64,
    ) {
        self.last_active_hart = hart;
        let (pc_sym_id, is_symbolized) = self.resolve_pc_sym_id(pc, priv_mode);
        let start_cycle = self.harts.entry(hart).or_default().current_cycle;

        let mut pushed_new_frame: Option<u32> = None;
        let mut early_popped_span: Option<CompletedFuncSpan> = None;
        let mut late_popped_span: Option<CompletedFuncSpan> = None;

        {
            let state = self.harts.entry(hart).or_default();
            state.instret += 1;

            if state.call_stack.is_empty() {
                state.call_stack.push(ShadowFrame {
                    sym_id: pc_sym_id,
                    priv_mode,
                    is_symbolized,
                    start_cycle,
                    is_trap_frame: false,
                });
                state.pending_call = false;
                pushed_new_frame = Some(pc_sym_id);
            } else if state.pending_call {
                state.call_stack.push(ShadowFrame {
                    sym_id: pc_sym_id,
                    priv_mode,
                    is_symbolized,
                    start_cycle,
                    is_trap_frame: false,
                });
                state.pending_call = is_call;
                pushed_new_frame = Some(pc_sym_id);
            } else if is_call {
                let top_sym = state.call_stack.last().map(|f| f.sym_id).unwrap_or(0);
                if pc_sym_id != top_sym {
                    // Direct callee PC passed on `is_call = true`
                    state.call_stack.push(ShadowFrame {
                        sym_id: pc_sym_id,
                        priv_mode,
                        is_symbolized,
                        start_cycle,
                        is_trap_frame: false,
                    });
                    pushed_new_frame = Some(pc_sym_id);
                } else {
                    // `jal`/`jalr` instruction itself inside caller; next step enters callee!
                    state.pending_call = true;
                }
            } else if state.call_stack.last().is_some_and(|f| f.is_trap_frame) {
                // Hardware trap vectoring enters `stvec`/`mtvec` without a `jal` (`is_call == false`):
                // push the handler frame above the synthetic `[Trap:...]` marker so handler self-cycles
                // are attributed to the handler symbol rather than the trap frame.
                state.call_stack.push(ShadowFrame {
                    sym_id: pc_sym_id,
                    priv_mode,
                    is_symbolized,
                    start_cycle,
                    is_trap_frame: false,
                });
                pushed_new_frame = Some(pc_sym_id);
            } else if is_ret && state.call_stack.len() >= 2 {
                let len = state.call_stack.len();
                let top_sym = state.call_stack[len - 1].sym_id;
                let caller_sym = state.call_stack[len - 2].sym_id;
                if pc_sym_id != top_sym && pc_sym_id == caller_sym && !state.call_stack[len - 1].is_trap_frame {
                    if let Some(popped) = state.call_stack.pop() {
                        early_popped_span = Some(CompletedFuncSpan {
                            hart_id: hart,
                            sym_id: popped.sym_id,
                            priv_mode: popped.priv_mode,
                            is_trap: popped.is_trap_frame,
                            start_cycle: popped.start_cycle,
                            end_cycle: start_cycle,
                        });
                    }
                }
            } else if let Some(top) = state.call_stack.last_mut() {
                // Handle tail-jump between distinct known symbols or privilege switch without explicit call/trap
                if is_symbolized && top.is_symbolized && top.sym_id != pc_sym_id && !top.is_trap_frame {
                    let prev = CompletedFuncSpan {
                        hart_id: hart,
                        sym_id: top.sym_id,
                        priv_mode: top.priv_mode,
                        is_trap: false,
                        start_cycle: top.start_cycle,
                        end_cycle: start_cycle,
                    };
                    early_popped_span = Some(prev);
                    top.sym_id = pc_sym_id;
                    top.priv_mode = priv_mode;
                    top.start_cycle = start_cycle;
                    pushed_new_frame = Some(pc_sym_id);
                }
            }
        }

        if let Some(sym_id) = pushed_new_frame {
            self.func_stats[sym_id as usize].calls += 1;
        }
        if let Some(span) = early_popped_span {
            self.record_completed_span(span);
        }

        // Attribute cycles to active shadow stack, hotspots, and FlameTrie
        self.total_cycles = self.total_cycles.saturating_add(cycles);
        self.total_instructions = self.total_instructions.saturating_add(1);

        {
            let state = self.harts.entry(hart).or_default();
            state.current_cycle = state.current_cycle.saturating_add(cycles);
            let end_cycle = state.current_cycle;

            if let Some(top) = state.call_stack.last() {
                self.func_stats[top.sym_id as usize].self_cycles = self.func_stats
                    [top.sym_id as usize]
                    .self_cycles
                    .saturating_add(cycles);
            }

            // Inclusive cycles: add `cycles` once per unique function currently on the shadow call stack
            for idx in 0..state.call_stack.len() {
                let sym_id = state.call_stack[idx].sym_id;
                let already_counted = state.call_stack[..idx].iter().any(|f| f.sym_id == sym_id);
                if !already_counted {
                    self.func_stats[sym_id as usize].inclusive_cycles = self.func_stats
                        [sym_id as usize]
                        .inclusive_cycles
                        .saturating_add(cycles);
                }
            }

            // Update FlameTrie path from root (node 0)
            self.flame_arena[0].inclusive_cycles = self.flame_arena[0]
                .inclusive_cycles
                .saturating_add(cycles);
            let mut curr_node = 0usize;
            for frame in &state.call_stack {
                let next_node = if let Some(&child_idx) =
                    self.flame_arena[curr_node].children.get(&frame.sym_id)
                {
                    child_idx
                } else {
                    let new_idx = self.flame_arena.len();
                    self.flame_arena.push(FlameTrieNode {
                        sym_id: frame.sym_id,
                        self_cycles: 0,
                        inclusive_cycles: 0,
                        children: BTreeMap::new(),
                    });
                    self.flame_arena[curr_node]
                        .children
                        .insert(frame.sym_id, new_idx);
                    new_idx
                };
                self.flame_arena[next_node].inclusive_cycles = self.flame_arena[next_node]
                    .inclusive_cycles
                    .saturating_add(cycles);
                curr_node = next_node;
            }
            self.flame_arena[curr_node].self_cycles = self.flame_arena[curr_node]
                .self_cycles
                .saturating_add(cycles);

            // Standard RISC-V `ret` pops the returning frame AFTER retiring the `ret` instruction
            if is_ret && early_popped_span.is_none() && state.call_stack.len() > 1 {
                if !state.call_stack.last().is_some_and(|f| f.is_trap_frame) {
                    if let Some(popped) = state.call_stack.pop() {
                        late_popped_span = Some(CompletedFuncSpan {
                            hart_id: hart,
                            sym_id: popped.sym_id,
                            priv_mode: popped.priv_mode,
                            is_trap: popped.is_trap_frame,
                            start_cycle: popped.start_cycle,
                            end_cycle,
                        });
                    }
                }
                state.pending_call = false;
            }
        }

        if let Some(span) = late_popped_span {
            self.record_completed_span(span);
        }
    }

    /// 记录 Trap / 异步中断进入事件，并在影子调用栈压入特殊高亮帧（如 `[IRQ:SupervisorTimer]`）。
    /// Records trap/interrupt entry on `hart` and pushes a trap frame onto its shadow stack.
    pub fn on_trap_enter(&mut self, hart: usize, cause: u64, is_interrupt: bool, epc: u64) {
        self.last_active_hart = hart;
        let label = format_trap_label(cause, is_interrupt);
        let sym_id = self.intern_symbol(&label);
        self.func_stats[sym_id as usize].calls += 1;

        let state = self.harts.entry(hart).or_default();
        let start_cycle = state.current_cycle;
        let stack_depth_before = state.call_stack.len();
        state.pending_call = false;
        state.active_traps.push(ActiveTrap {
            cause,
            is_interrupt,
            label,
            epc,
            start_cycle,
            stack_depth_before,
        });
        state.call_stack.push(ShadowFrame {
            sym_id,
            priv_mode: 1,
            is_symbolized: true,
            start_cycle,
            is_trap_frame: true,
        });
    }

    /// 记录 Trap / 异步中断退出事件（`mret` / `sret`），闭合区间并恢复中断前调用栈深度。
    /// Records trap/interrupt exit on `hart`, closing active trap and handler frames.
    pub fn on_trap_exit(&mut self, hart: usize) {
        self.last_active_hart = hart;
        let mut closed_frames = Vec::new();
        let mut closed_trap = None;
        {
            let state = self.harts.entry(hart).or_default();
            let end_cycle = state.current_cycle;
            state.pending_call = false;
            if let Some(trap) = state.active_traps.pop() {
                while state.call_stack.len() > trap.stack_depth_before {
                    if let Some(popped) = state.call_stack.pop() {
                        closed_frames.push(CompletedFuncSpan {
                            hart_id: hart,
                            sym_id: popped.sym_id,
                            priv_mode: popped.priv_mode,
                            is_trap: popped.is_trap_frame,
                            start_cycle: popped.start_cycle,
                            end_cycle,
                        });
                    }
                }
                closed_trap = Some(TrapSpan {
                    hart_id: hart,
                    cause: trap.cause,
                    is_interrupt: trap.is_interrupt,
                    label: trap.label,
                    epc: trap.epc,
                    start_cycle: trap.start_cycle,
                    end_cycle,
                });
            }
        }
        for span in closed_frames {
            self.record_completed_span(span);
        }
        if let Some(trap_span) = closed_trap {
            self.trap_spans.push(trap_span);
        }
    }

    /// 记录一次系统调用触发（按 `sysno` 聚合直方图并记录瞬时轨迹事件）。
    /// Records a system call invocation in the syscall histogram.
    pub fn on_syscall(&mut self, sysno: u64) {
        *self.syscall_counts.entry(sysno).or_insert(0) += 1;
        let hart = self.last_active_hart;
        let cycle = self
            .harts
            .get(&hart)
            .map(|h| h.current_cycle)
            .unwrap_or(self.total_cycles);
        if self.syscall_events.len() < self.max_trace_spans {
            self.syscall_events.push(SyscallEvent {
                cycle,
                hart_id: hart,
                sysno,
            });
        }
    }

    /// 为自定义教学 OS（如 SimOS）注册系统调用名称映射并记录一次系统调用。
    /// Registers a custom syscall name and records an invocation.
    pub fn on_syscall_named(&mut self, sysno: u64, name: impl Into<String>) {
        self.syscall_names.insert(sysno, name.into());
        self.on_syscall(sysno);
    }

    /// 获取按触发次数降序排列的系统调用直方图 / Returns the syscall histogram sorted by count descending.
    pub fn syscall_histogram(&self) -> Vec<SyscallStat> {
        let total: u64 = self.syscall_counts.values().sum();
        let mut stats: Vec<SyscallStat> = self
            .syscall_counts
            .iter()
            .map(|(&sysno, &count)| {
                let name = self
                    .syscall_names
                    .get(&sysno)
                    .cloned()
                    .unwrap_or_else(|| default_riscv_syscall_name(sysno).to_string());
                let percentage = if total > 0 {
                    (count as f64 / total as f64) * 100.0
                } else {
                    0.0
                };
                SyscallStat {
                    sysno,
                    name,
                    count,
                    percentage,
                }
            })
            .collect();
        stats.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.sysno.cmp(&b.sysno)));
        stats
    }

    /// 记录一次周期性微架构计数器采样点（IPC / I-Cache / D-Cache / TLB）。
    /// Records a periodic hardware performance counter sample.
    pub fn record_counter_sample(&mut self, sample: CounterSample) {
        self.counter_samples.push(sample);
    }

    /// 便捷采样方法：记录指定 Hart 的 IPC、缓存命中率与 TLB 命中/缺失指标。
    /// Convenience helper to record IPC, unified/D-cache hit rate, and TLB counters.
    pub fn sample_counters(
        &mut self,
        hart_id: usize,
        cycle: u64,
        ipc: f64,
        cache_hit_rate: f64,
        tlb_hits: u64,
        tlb_misses: u64,
    ) {
        self.record_counter_sample(CounterSample {
            hart_id,
            cycle,
            ipc,
            icache_hit_rate: cache_hit_rate,
            dcache_hit_rate: cache_hit_rate,
            tlb_hits,
            tlb_misses,
        });
    }

    /// 获取已记录的计数器采样序列 / Returns all recorded hardware counter samples.
    pub fn counter_samples(&self) -> &[CounterSample] {
        &self.counter_samples
    }

    /// 获取已完成的 Trap 区间列表 / Returns all completed trap/interrupt duration spans.
    pub fn trap_spans(&self) -> &[TrapSpan] {
        &self.trap_spans
    }

    /// 生成 Top-N 函数级热点报告（默认按 `self_cycles` 降序，相同时按 `inclusive_cycles` 降序）。
    /// Returns the top `top_n` hotspot functions ranked by self cycles and inclusive cycles.
    pub fn hotspot_report(&self, top_n: usize) -> Vec<HotspotEntry> {
        if top_n == 0 {
            return Vec::new();
        }
        let denom = self.total_cycles.max(1) as f64;
        let mut list = Vec::new();
        // Skip index 0 ("all" synthetic FlameGraph root)
        for sym_id in 1..self.sym_names.len() {
            let acc = &self.func_stats[sym_id];
            if acc.inclusive_cycles == 0 && acc.self_cycles == 0 && acc.calls == 0 {
                continue;
            }
            list.push(HotspotEntry {
                symbol: self.sym_names[sym_id].clone(),
                self_cycles: acc.self_cycles,
                inclusive_cycles: acc.inclusive_cycles,
                self_percent: (acc.self_cycles as f64 / denom) * 100.0,
                inclusive_percent: (acc.inclusive_cycles as f64 / denom) * 100.0,
                calls: acc.calls,
            });
        }
        list.sort_by(|a, b| {
            b.self_cycles
                .cmp(&a.self_cycles)
                .then_with(|| b.inclusive_cycles.cmp(&a.inclusive_cycles))
                .then_with(|| a.symbol.cmp(&b.symbol))
        });
        list.truncate(top_n);
        list
    }

    /// 纯 Rust 生成独立可交互式暖色系 SVG 火焰图 (`<svg xmlns="http://www.w3.org/2000/svg" ...>`)：
    /// - 顶部深色标题状态栏（含总周期、总指令、活跃核数及 Reset Zoom 交互按钮）；
    /// - 矩形宽度严格正比于各函数栈路径的 `inclusive_cycles`；
    /// - 内置标准 `<title>` 悬停提示（如 `func — 12,400 cycles (34.2%)`）与点击缩放脚本。
    pub fn render_flamegraph_svg(&self, title: &str) -> String {
        const SVG_WIDTH: f64 = 1200.0;
        const PAD_X: f64 = 20.0;
        const CHART_WIDTH: f64 = SVG_WIDTH - PAD_X * 2.0;
        const HEADER_HEIGHT: f64 = 72.0;
        const FOOTER_HEIGHT: f64 = 38.0;
        const FRAME_HEIGHT: f64 = 22.0;

        let max_depth = self.compute_trie_depth(0);
        let levels = (max_depth + 1).max(1);
        let svg_height = HEADER_HEIGHT + (levels as f64) * FRAME_HEIGHT + FOOTER_HEIGHT + 24.0;
        let bottom_frame_y = svg_height - FOOTER_HEIGHT - FRAME_HEIGHT - 8.0;

        let total = self.flame_arena[0].inclusive_cycles;
        let escaped_title = xml_escape(title);
        let total_str = format_u64_commas(total);
        let inst_str = format_u64_commas(self.total_instructions);
        let hart_count = self.harts.len().max(1);

        let mut svg = String::with_capacity(8192);
        svg.push_str(&format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w:.0} {h:.0}" width="{w:.0}" height="{h:.0}" font-family="ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace">"##,
            w = SVG_WIDTH,
            h = svg_height
        ));
        svg.push('\n');

        // Defs & CSS styling
        svg.push_str(
            r##"  <defs>
    <linearGradient id="simcoreHeaderGrad" x1="0" y1="0" x2="1" y2="0">
      <stop offset="0%" stop-color="#0f172a"/>
      <stop offset="100%" stop-color="#1e293b"/>
    </linearGradient>
    <linearGradient id="simcoreBgGrad" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0%" stop-color="#fffbeb"/>
      <stop offset="100%" stop-color="#fff7ed"/>
    </linearGradient>
  </defs>
  <style>
    .fg-frame { cursor: pointer; }
    .fg-frame rect { stroke: #ffffff; stroke-width: 0.75; transition: opacity 0.12s ease; }
    .fg-frame:hover rect { stroke: #0f172a; stroke-width: 1.4; opacity: 0.92; }
    .fg-label { font-size: 11.5px; fill: #1e293b; pointer-events: none; }
    .fg-btn { cursor: pointer; }
    .fg-btn:hover rect { fill: #f59e0b; }
  </style>
"##,
        );

        // Background & Header Bar
        svg.push_str(&format!(
            r##"  <rect x="0" y="0" width="{w:.0}" height="{h:.0}" fill="url(#simcoreBgGrad)"/>
  <g id="header">
    <rect x="0" y="0" width="{w:.0}" height="{hh:.0}" fill="url(#simcoreHeaderGrad)"/>
    <rect x="0" y="{amber_y:.0}" width="{w:.0}" height="3" fill="#f59e0b"/>
    <text x="20" y="30" font-size="18" font-weight="bold" fill="#f8fafc">{title}</text>
    <text x="20" y="52" font-size="12" fill="#cbd5e1">Cycles: {cycles} | Instructions: {insts} | Active Harts: {harts} | Syscalls: {syscalls}</text>
    <g class="fg-btn" onclick="resetZoom()">
      <rect x="1068" y="20" width="112" height="28" rx="5" fill="#d97706"/>
      <text x="1124" y="38" text-anchor="middle" font-size="12" font-weight="bold" fill="#ffffff">Reset Zoom</text>
    </g>
  </g>
"##,
            w = SVG_WIDTH,
            h = svg_height,
            hh = HEADER_HEIGHT,
            amber_y = HEADER_HEIGHT - 3.0,
            title = escaped_title,
            cycles = total_str,
            insts = inst_str,
            harts = hart_count,
            syscalls = self.syscall_counts.values().sum::<u64>(),
        ));

        svg.push_str("  <g id=\"frames\">\n");
        if total == 0 {
            svg.push_str(&format!(
                "    <g class=\"fg-frame\" data-name=\"all\" data-orig-x=\"{x:.2}\" data-orig-w=\"{cw:.2}\" onmouseenter=\"showInfo(this)\" onclick=\"zoomFrame(this)\">\n      <title>all — 0 cycles (0.0%)</title>\n      <rect x=\"{x:.2}\" y=\"{y:.2}\" width=\"{cw:.2}\" height=\"20\" rx=\"2\" fill=\"rgb(235,145,55)\"/>\n      <text class=\"fg-label\" x=\"{tx:.2}\" y=\"{ty:.2}\">all (no samples recorded)</text>\n    </g>\n",
                x = PAD_X,
                cw = CHART_WIDTH,
                y = bottom_frame_y,
                tx = PAD_X + 6.0,
                ty = bottom_frame_y + 14.0
            ));
        } else {
            self.emit_flame_node_svg(
                0,
                0,
                0,
                total,
                PAD_X,
                CHART_WIDTH,
                bottom_frame_y,
                FRAME_HEIGHT,
                &mut svg,
            );
        }
        svg.push_str("  </g>\n");

        // Footer bar & Interactive zoom/tooltip script
        let details_y = svg_height - 14.0;
        svg.push_str(&format!(
            r##"  <rect x="0" y="{fy:.2}" width="{w:.0}" height="{fh:.0}" fill="#f1f5f9"/>
  <text id="fg-details" x="20" y="{dy:.2}" font-size="12" fill="#334155">Ready — hover any flame box to inspect inclusive cycles, click to zoom stack subtree.</text>
  <script type="application/ecmascript"><![CDATA[
    var chartLeft = {pad_x:.1};
    var chartWidth = {cw:.1};
    function showInfo(el) {{
      var t = el.querySelector('title');
      var d = document.getElementById('fg-details');
      if (t && d) {{ d.textContent = t.textContent; }}
    }}
    function zoomFrame(el) {{
      var baseX = parseFloat(el.getAttribute('data-orig-x'));
      var baseW = parseFloat(el.getAttribute('data-orig-w'));
      if (!(baseW > 0)) return;
      var scale = chartWidth / baseW;
      var frames = document.querySelectorAll('.fg-frame');
      for (var i = 0; i < frames.length; i++) {{
        var f = frames[i];
        var fx = parseFloat(f.getAttribute('data-orig-x'));
        var fw = parseFloat(f.getAttribute('data-orig-w'));
        var rect = f.querySelector('rect');
        var txt = f.querySelector('text');
        if (fx + fw <= baseX + 0.001 || fx >= baseX + baseW - 0.001) {{
          f.style.display = 'none';
        }} else {{
          f.style.display = '';
          var nx = chartLeft + Math.max(0, fx - baseX) * scale;
          var nw = Math.min(chartWidth, fw * scale);
          rect.setAttribute('x', nx.toFixed(2));
          rect.setAttribute('width', Math.max(0.5, nw).toFixed(2));
          if (txt) {{
            txt.setAttribute('x', (nx + 4).toFixed(2));
            txt.style.display = nw >= 32 ? '' : 'none';
          }}
        }}
      }}
    }}
    function resetZoom() {{
      var frames = document.querySelectorAll('.fg-frame');
      for (var i = 0; i < frames.length; i++) {{
        var f = frames[i];
        f.style.display = '';
        var fx = parseFloat(f.getAttribute('data-orig-x'));
        var fw = parseFloat(f.getAttribute('data-orig-w'));
        var rect = f.querySelector('rect');
        var txt = f.querySelector('text');
        rect.setAttribute('x', fx.toFixed(2));
        rect.setAttribute('width', Math.max(0.5, fw).toFixed(2));
        if (txt) {{
          txt.setAttribute('x', (fx + 4).toFixed(2));
          txt.style.display = fw >= 32 ? '' : 'none';
        }}
      }}
    }}
  ]]></script>
</svg>"##,
            fy = svg_height - FOOTER_HEIGHT,
            w = SVG_WIDTH,
            fh = FOOTER_HEIGHT,
            dy = details_y,
            pad_x = PAD_X,
            cw = CHART_WIDTH,
        ));

        svg
    }

    fn compute_trie_depth(&self, node_idx: usize) -> usize {
        let node = &self.flame_arena[node_idx];
        let mut best = 0usize;
        for &child_idx in node.children.values() {
            if self.flame_arena[child_idx].inclusive_cycles > 0 {
                best = best.max(1 + self.compute_trie_depth(child_idx));
            }
        }
        best
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_flame_node_svg(
        &self,
        node_idx: usize,
        depth: usize,
        cycle_offset: u64,
        total_cycles: u64,
        pad_x: f64,
        chart_width: f64,
        bottom_y: f64,
        frame_height: f64,
        out: &mut String,
    ) {
        let node = &self.flame_arena[node_idx];
        if node.inclusive_cycles == 0 {
            return;
        }
        let raw_name = &self.sym_names[node.sym_id as usize];
        let escaped_name = xml_escape(raw_name);
        let pct = (node.inclusive_cycles as f64 / total_cycles as f64) * 100.0;
        let x = pad_x + (cycle_offset as f64 / total_cycles as f64) * chart_width;
        let w = (node.inclusive_cycles as f64 / total_cycles as f64) * chart_width;
        let y = bottom_y - (depth as f64) * frame_height;
        let (r, g, b) = warm_flame_rgb(raw_name, depth);

        let cycles_str = format_u64_commas(node.inclusive_cycles);
        out.push_str(&format!(
            "    <g class=\"fg-frame\" data-orig-x=\"{x:.2}\" data-orig-w=\"{w:.2}\" onmouseenter=\"showInfo(this)\" onclick=\"zoomFrame(this)\">\n      <title>{name} — {cycles} cycles ({pct:.1}%)</title>\n      <rect x=\"{x:.2}\" y=\"{y:.2}\" width=\"{rw:.2}\" height=\"{rh:.1}\" rx=\"2\" fill=\"rgb({r},{g},{b})\"/>\n",
            x = x,
            w = w,
            name = escaped_name,
            cycles = cycles_str,
            pct = pct,
            y = y,
            rw = w.max(0.5),
            rh = frame_height - 2.0,
            r = r,
            g = g,
            b = b,
        ));

        let max_chars = ((w - 8.0) / 6.8).floor() as usize;
        if max_chars >= 3 {
            let short_label = truncate_chars(raw_name, max_chars);
            out.push_str(&format!(
                "      <text class=\"fg-label\" x=\"{tx:.2}\" y=\"{ty:.2}\">{label}</text>\n",
                tx = x + 4.0,
                ty = y + 14.0,
                label = xml_escape(&short_label),
            ));
        }
        out.push_str("    </g>\n");

        // Sort children alphabetically by symbol name for deterministic layout
        let mut children: Vec<(&str, usize)> = node
            .children
            .iter()
            .map(|(&sym_id, &child_idx)| (self.sym_names[sym_id as usize].as_str(), child_idx))
            .collect();
        children.sort_by(|a, b| a.0.cmp(b.0));

        let mut child_offset = cycle_offset;
        for (_, child_idx) in children {
            let child_cycles = self.flame_arena[child_idx].inclusive_cycles;
            if child_cycles > 0 {
                self.emit_flame_node_svg(
                    child_idx,
                    depth + 1,
                    child_offset,
                    total_cycles,
                    pad_x,
                    chart_width,
                    bottom_y,
                    frame_height,
                    out,
                );
                child_offset = child_offset.saturating_add(child_cycles);
            }
        }
    }

    /// 导出标准 Chrome `trace_event` / Perfetto JSON 字符串 (`{"traceEvents": [...]}`)：
    /// - 每个 Hart 独立线程元数据 (`"ph":"M"`)；
    /// - 函数调用与 Trap 处理持续时间区间 (`"ph":"X"`)；
    /// - 系统调用瞬时事件 (`"ph":"i"`)；
    /// - 周期性 IPC / Cache / TLB 硬件性能计数器轨道 (`"ph":"C"`)。
    pub fn export_chrome_trace_json(&self) -> String {
        let mut out = String::with_capacity(8192);
        out.push_str("{\"displayTimeUnit\":\"ns\",\"traceEvents\":[");
        let mut first = true;

        let mut push_event = |buf: &mut String, ev: &str| {
            if !first {
                buf.push(',');
            }
            first = false;
            buf.push_str(ev);
        };

        // 1. Process metadata
        push_event(
            &mut out,
            "{\"name\":\"process_name\",\"ph\":\"M\",\"pid\":1,\"tid\":0,\"args\":{\"name\":\"SimCore RISC-V OS\"}}",
        );

        // 2. Per-hart thread metadata
        for &hart_id in self.harts.keys() {
            let ev = format!(
                "{{\"name\":\"thread_name\",\"ph\":\"M\",\"pid\":1,\"tid\":{},\"args\":{{\"name\":\"Hart {}\"}}}}",
                hart_id, hart_id
            );
            push_event(&mut out, &ev);
        }

        // 3. Completed function spans ("ph":"X")
        for span in &self.completed_spans {
            let name = json_escape(&self.sym_names[span.sym_id as usize]);
            let cat = if span.is_trap { "trap" } else { "function" };
            let dur = span.end_cycle.saturating_sub(span.start_cycle);
            let ev = format!(
                "{{\"name\":\"{}\",\"cat\":\"{}\",\"ph\":\"X\",\"pid\":1,\"tid\":{},\"ts\":{},\"dur\":{},\"args\":{{\"mode\":\"{}\"}}}}",
                name,
                cat,
                span.hart_id,
                span.start_cycle,
                dur,
                priv_mode_label(span.priv_mode)
            );
            push_event(&mut out, &ev);
        }

        // 4. Still-open frames on each hart's shadow stack (closed virtually at hart's current_cycle)
        for (&hart_id, state) in &self.harts {
            for frame in &state.call_stack {
                let name = json_escape(&self.sym_names[frame.sym_id as usize]);
                let cat = if frame.is_trap_frame {
                    "trap"
                } else {
                    "function"
                };
                let dur = state.current_cycle.saturating_sub(frame.start_cycle);
                let ev = format!(
                    "{{\"name\":\"{}\",\"cat\":\"{}\",\"ph\":\"X\",\"pid\":1,\"tid\":{},\"ts\":{},\"dur\":{},\"args\":{{\"mode\":\"{}\",\"open\":true}}}}",
                    name,
                    cat,
                    hart_id,
                    frame.start_cycle,
                    dur,
                    priv_mode_label(frame.priv_mode)
                );
                push_event(&mut out, &ev);
            }
        }

        // 5. Explicit trap spans on dedicated trap sub-tracks (tid = 1000 + hart_id) for clear timeline inspection
        for trap in &self.trap_spans {
            let name = json_escape(&trap.label);
            let dur = trap.end_cycle.saturating_sub(trap.start_cycle);
            let kind = if trap.is_interrupt {
                "interrupt"
            } else {
                "exception"
            };
            let ev = format!(
                "{{\"name\":\"{}\",\"cat\":\"trap\",\"ph\":\"X\",\"pid\":1,\"tid\":{},\"ts\":{},\"dur\":{},\"args\":{{\"cause\":{},\"kind\":\"{}\",\"epc\":\"0x{:x}\"}}}}",
                name,
                1000 + trap.hart_id,
                trap.start_cycle,
                dur,
                trap.cause,
                kind,
                trap.epc
            );
            push_event(&mut out, &ev);
        }

        // 6. Syscall instant events ("ph":"i")
        for sc in &self.syscall_events {
            let raw_name = self
                .syscall_names
                .get(&sc.sysno)
                .map(String::as_str)
                .unwrap_or_else(|| default_riscv_syscall_name(sc.sysno));
            let ev = format!(
                "{{\"name\":\"{}\",\"cat\":\"syscall\",\"ph\":\"i\",\"s\":\"t\",\"pid\":1,\"tid\":{},\"ts\":{},\"args\":{{\"sysno\":{}}}}}",
                json_escape(raw_name),
                sc.hart_id,
                sc.cycle,
                sc.sysno
            );
            push_event(&mut out, &ev);
        }

        // 7. Counter tracks ("ph":"C") for IPC, Cache hit rate, and TLB hits/misses
        for sample in &self.counter_samples {
            let ipc = sanitize_f64(sample.ipc);
            let icache = sanitize_f64(sample.icache_hit_rate);
            let dcache = sanitize_f64(sample.dcache_hit_rate);
            let ipc_ev = format!(
                "{{\"name\":\"IPC (Hart {})\",\"cat\":\"counter\",\"ph\":\"C\",\"pid\":1,\"tid\":{},\"ts\":{},\"args\":{{\"ipc\":{:.4}}}}}",
                sample.hart_id, sample.hart_id, sample.cycle, ipc
            );
            push_event(&mut out, &ipc_ev);

            let tlb_ev = format!(
                "{{\"name\":\"TLB & Cache (Hart {})\",\"cat\":\"counter\",\"ph\":\"C\",\"pid\":1,\"tid\":{},\"ts\":{},\"args\":{{\"tlb_hits\":{},\"tlb_misses\":{},\"icache_hit_rate\":{:.4},\"dcache_hit_rate\":{:.4}}}}}",
                sample.hart_id,
                sample.hart_id,
                sample.cycle,
                sample.tlb_hits,
                sample.tlb_misses,
                icache,
                dcache
            );
            push_event(&mut out, &tlb_ev);
        }

        out.push_str("]}");
        out
    }
}

impl Default for ExecutionProfiler {
    fn default() -> Self {
        Self::with_empty_symbols()
    }
}

/// 将 RISC-V `cause` 格式化为可读 Trap/IRQ 名称。
/// Formats a RISC-V `mcause`/`scause` value into a descriptive frame label.
pub fn format_trap_label(cause: u64, is_interrupt: bool) -> String {
    let clean_cause = cause & 0x7fff_ffff_ffff_ffff;
    if is_interrupt {
        let name = match clean_cause {
            1 => "SupervisorSoft",
            3 => "MachineSoft",
            5 => "SupervisorTimer",
            7 => "MachineTimer",
            9 => "SupervisorExternal",
            11 => "MachineExternal",
            _ => "UnknownIrq",
        };
        format!("[IRQ:{}(#{})]", name, clean_cause)
    } else {
        let name = match clean_cause {
            0 => "InstMisaligned",
            1 => "InstAccessFault",
            2 => "IllegalInst",
            3 => "Breakpoint",
            4 => "LoadMisaligned",
            5 => "LoadAccessFault",
            6 => "StoreMisaligned",
            7 => "StoreAccessFault",
            8 => "EcallFromU",
            9 => "EcallFromS",
            11 => "EcallFromM",
            12 => "InstPageFault",
            13 => "LoadPageFault",
            15 => "StorePageFault",
            _ => "Exception",
        };
        format!("[Trap:{}(#{})]", name, clean_cause)
    }
}

/// 标准 Linux / OpenEuler RISC-V 64 系统调用号名称映射。
/// Maps standard RISC-V Linux / OpenEuler ABI syscall numbers to names.
pub fn default_riscv_syscall_name(sysno: u64) -> &'static str {
    match sysno {
        17 => "sys_getcwd",
        23 => "sys_dup",
        24 => "sys_dup3",
        25 => "sys_fcntl",
        29 => "sys_ioctl",
        35 => "sys_unlinkat",
        37 => "sys_linkat",
        48 => "sys_faccessat",
        49 => "sys_chdir",
        56 => "sys_openat",
        57 => "sys_close",
        59 => "sys_pipe2",
        61 => "sys_getdents64",
        62 => "sys_lseek",
        63 => "sys_read",
        64 => "sys_write",
        66 => "sys_writev",
        78 => "sys_readlinkat",
        79 => "sys_fstatat",
        80 => "sys_fstat",
        93 => "sys_exit",
        94 => "sys_exit_group",
        96 => "sys_set_tid_address",
        98 => "sys_futex",
        101 => "sys_nanosleep",
        113 => "sys_clock_gettime",
        124 => "sys_sched_yield",
        129 => "sys_kill",
        134 => "sys_rt_sigaction",
        135 => "sys_rt_sigprocmask",
        139 => "sys_rt_sigreturn",
        153 => "sys_times",
        160 => "sys_uname",
        169 => "sys_gettimeofday",
        172 => "sys_getpid",
        173 => "sys_getppid",
        174 => "sys_getuid",
        178 => "sys_gettid",
        214 => "sys_brk",
        215 => "sys_munmap",
        220 => "sys_clone",
        221 => "sys_execve",
        222 => "sys_mmap",
        226 => "sys_mprotect",
        260 => "sys_wait4",
        _ => "sys_unknown",
    }
}

/// 将 64 位无符号整数格式化为带千分位逗号的字符串（如 `12400` -> `"12,400"`）。
/// Formats a `u64` integer with thousands separators (e.g., `12,400`).
pub fn format_u64_commas(n: u64) -> String {
    let raw = n.to_string();
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(raw.len() + raw.len() / 3);
    for (idx, &ch) in bytes.iter().enumerate() {
        if idx > 0 && (bytes.len() - idx) % 3 == 0 {
            out.push(',');
        }
        out.push(ch as char);
    }
    out
}

fn warm_flame_rgb(name: &str, depth: usize) -> (u8, u8, u8) {
    if name == "all" {
        return (234, 138, 46);
    }
    if name.starts_with("[IRQ:") || name.starts_with("[Trap:") {
        return (214, 58, 47);
    }
    let mut h: u32 = 2166136261;
    for b in name.bytes() {
        h ^= b as u32;
        h = h.wrapping_mul(16777619);
    }
    let r = 208 + ((h & 0xFF) * 44 / 255) as u8; // 208..=252
    let g = 82 + (((h >> 8) & 0xFF) * 108 / 255) as u8; // 82..=190
    let depth_tint = ((depth % 5) * 6) as u8;
    let b = 26 + (((h >> 16) & 0xFF) * 34 / 255) as u8 + depth_tint; // 26..=84
    (r, g, b)
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        return s.to_string();
    }
    if max_chars <= 2 {
        return "..".to_string();
    }
    let mut out: String = s.chars().take(max_chars - 2).collect();
    out.push_str("..");
    out
}

fn xml_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

pub(crate) fn json_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out
}

fn sanitize_f64(val: f64) -> f64 {
    if val.is_finite() {
        val
    } else {
        0.0
    }
}
