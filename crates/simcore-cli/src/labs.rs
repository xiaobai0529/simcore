//! Unified Eleven-Stage Progressive OS, Architecture, RVA23 & Compiler Labs Catalog (`labs.rs`).
//!
//! Combines `labs/lab1..lab7`, `labs/lab9_rva23_sstc`, `labs/lab10_cow_demand_paging`, and
//! `labs/lab11_sv48_virtio_rng` (RV64IMAC + RVA23 assembly microkernels from [`simcore_asm::builtin_asm_labs`])
//! with `labs/lab8_sysc_shell` (the `SysC` optimizing compiler diagnostic kernel shell),
//! sorted in strict curriculum order (`1..=11`) for automated grading and `DiffTest` certification.

use simcore_asm::{builtin_asm_labs, LabSpec};

/// Compile-time embedded source of `labs/lab8_sysc_shell/kernel.sc`.
pub const LAB8_SYSC_SOURCE: &str = include_str!("../../../labs/lab8_sysc_shell/kernel.sc");

/// Unified specification for any of the 11 built-in SimCore teaching labs (`lab1`..`lab11`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnifiedLabSpec {
    /// Unique lab identifier (e.g. `"lab1_hello_uart"` .. `"lab11_sv48_virtio_rng"`).
    pub id: &'static str,
    /// Sequential lab number (`1..=11`).
    pub number: u8,
    /// Display title.
    pub title: &'static str,
    /// Curriculum category tag.
    pub category: &'static str,
    /// Pedagogical summary and pass criteria.
    pub description: &'static str,
    /// Repository-relative source path.
    pub path: &'static str,
    /// Embedded source text (`.S` for Labs 1–7 & 9–11, `.sc` for Lab 8).
    pub source: &'static str,
    /// Substring required in NS16550A UART TX output to pass automated verification.
    pub expected_uart: &'static str,
    /// Minimum SMP hardware threads required (`2` for Lab 6, `1` for others).
    pub required_harts: usize,
    /// Maximum cycle budget for automated verification.
    pub max_cycles: u64,
    /// `true` if `source` is `SysC` C-subset source requiring compilation via `simcore-compiler`.
    pub is_sysc: bool,
}

impl From<LabSpec> for UnifiedLabSpec {
    fn from(spec: LabSpec) -> Self {
        Self {
            id: spec.id,
            number: spec.number,
            title: spec.title,
            category: spec.category,
            description: spec.description,
            path: spec.path,
            source: spec.source,
            expected_uart: spec.expected_uart,
            required_harts: spec.required_harts,
            max_cycles: spec.max_cycles,
            is_sysc: false,
        }
    }
}

/// Returns the built-in specification for **Lab 8 (`lab8_sysc_shell`)**.
pub fn lab8_sysc_spec() -> UnifiedLabSpec {
    UnifiedLabSpec {
        id: "lab8_sysc_shell",
        number: 8,
        title: "Lab 8: SysC 优化编译器内核诊断终端与交叉编译剖析",
        category: "编译技术 / 内核诊断",
        description: "使用内置 SysC 优化编译器将高级系统源码 kernel.sc 编译为 RV64 汇编与机器码，从 0x80000000 裸机启动，完成硬件 CSR 探针、结构体日志表、指针缩放内存自检与校验和计算，通过 NS16550A 串口完整输出通关横幅并正常停机（exit_code = 0）。",
        path: "labs/lab8_sysc_shell/kernel.sc",
        source: LAB8_SYSC_SOURCE,
        expected_uart: "[PASS] Lab8: SysC Optimizing Compiler Kernel Shell & Diagnostics Verified!",
        required_harts: 1,
        max_cycles: 120_000,
        is_sysc: true,
    }
}

/// Returns all **11 Built-in Labs** (`lab1_hello_uart` through `lab11_sv48_virtio_rng`)
/// sorted strictly by `lab.number` (`1..=11`).
pub fn all_builtin_labs() -> Vec<UnifiedLabSpec> {
    let mut labs: Vec<UnifiedLabSpec> = builtin_asm_labs()
        .into_iter()
        .map(UnifiedLabSpec::from)
        .collect();
    labs.push(lab8_sysc_spec());
    labs.sort_by_key(|l| l.number);
    labs
}

/// Looks up a built-in lab by exact ID (`"lab11_sv48_virtio_rng"`), unambiguous prefix (`"lab1"` vs `"lab10"`/`"lab11"`), or number (`"1"`..`"11"`).
pub fn find_lab(query: &str) -> Option<UnifiedLabSpec> {
    let q = query.trim();
    if q.is_empty() {
        return None;
    }
    let labs = all_builtin_labs();
    if let Some(exact) = labs.iter().find(|l| l.id.eq_ignore_ascii_case(q)) {
        return Some(exact.clone());
    }
    if let Ok(num) = q.parse::<u8>() {
        if let Some(by_num) = labs.iter().find(|l| l.number == num) {
            return Some(by_num.clone());
        }
    }
    let q_lower = q.to_ascii_lowercase();
    if q_lower.starts_with("lab") {
        let prefix_with_sep = format!("{q_lower}_");
        if let Some(found) = labs
            .into_iter()
            .find(|l| l.id.starts_with(&prefix_with_sep) || l.id == q_lower)
        {
            return Some(found);
        }
    }
    None
}

/// Quantitative verification outcome for a single built-in lab run.
#[derive(Debug, Clone)]
pub struct LabVerificationReport {
    /// Lab identifier (`lab1_hello_uart` .. `lab11_sv48_virtio_rng`).
    pub id: String,
    /// Lab number (`1..=11`).
    pub number: u8,
    /// Display title.
    pub title: String,
    /// Whether the lab exited cleanly and emitted `expected_uart` (and passed `DiffTest` if enabled).
    pub passed: bool,
    /// Elapsed simulated cycles.
    pub cycles: u64,
    /// Total retired instructions across all harts.
    pub instret: u64,
    /// Guest exit code (`0` on pass).
    pub exit_code: Option<u64>,
    /// Captured NS16550A UART TX text.
    pub uart_output: String,
    /// Number of instructions verified in lockstep if `--difftest` was enabled.
    pub difftest_verified: Option<u64>,
    /// Certification banner or failure diagnostics.
    pub detail: String,
}
