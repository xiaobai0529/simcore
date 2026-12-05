//! Berkeley Roofline Performance & Bottleneck Analyzer + Standalone `<svg>` Log-Log Plotter.
//!
//! Implements Samuel Williams, Andrew Waterman, and David Patterson's **Roofline Model**
//! adapted for cycle-accurate instruction/microarchitectural simulation:
//! - Multi-level memory hierarchy bandwidth ceilings (`L1`, `L2`, `DRAM` in `bytes/cycle`)
//!   intersecting a flat **Peak Compute Ceiling** (`peak_ops_per_cycle`).
//! - Exact **Operational Intensity** (`ops/byte`), **Attained Performance** (`ops/cycle`),
//!   **Ridge Points** (`peak_ops_per_cycle / bw_bytes_per_cycle`), ceiling utilization `%`,
//!   and automated bottleneck classification (`MemoryBoundL1`, `MemoryBoundL2`,
//!   `MemoryBoundDRAM`, `ComputeBound`, `ControlStallBound`).
//! - Pure-Rust zero-dependency dark/warm-styled standalone `<svg>` Log-Log Roofline chart
//!   generator ([`render_roofline_svg`]) with hover tooltips and ceiling drop-lines.

use std::fmt;
use std::fmt::Write as _;

/// Hardware compute and multi-level cache/memory bandwidth ceilings for [`RooflineModel`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RooflineCeilings {
    /// Peak theoretical instruction/operation throughput (`ops/cycle`, or normalized peak GOPS/GHz).
    pub peak_mips_or_gops: f64,
    /// Peak L1 data cache bandwidth in `bytes/cycle`.
    pub l1_bw_bytes_per_cycle: f64,
    /// Peak L2 unified cache bandwidth in `bytes/cycle`.
    pub l2_bw_bytes_per_cycle: f64,
    /// Peak off-chip DRAM main-memory bandwidth in `bytes/cycle`.
    pub dram_bw_bytes_per_cycle: f64,
}

impl RooflineCeilings {
    /// Constructs custom hardware ceilings (clamping non-positive inputs to safe minimums).
    pub fn new(
        peak_ops_per_cycle: f64,
        l1_bw_bytes_per_cycle: f64,
        l2_bw_bytes_per_cycle: f64,
        dram_bw_bytes_per_cycle: f64,
    ) -> Self {
        let dram = dram_bw_bytes_per_cycle.max(0.125);
        let l2 = l2_bw_bytes_per_cycle.max(dram);
        let l1 = l1_bw_bytes_per_cycle.max(l2);
        Self {
            peak_mips_or_gops: peak_ops_per_cycle.max(0.25),
            l1_bw_bytes_per_cycle: l1,
            l2_bw_bytes_per_cycle: l2,
            dram_bw_bytes_per_cycle: dram,
        }
    }

    /// Preset ceilings for a classic 1-wide 5-stage in-order RISC-V scalar pipeline.
    pub fn scalar_5stage() -> Self {
        Self::new(1.0, 8.0, 4.0, 1.0)
    }

    /// Preset ceilings for a 2-wide in-order superscalar RISC-V pipeline.
    pub fn dual_issue() -> Self {
        Self::new(2.0, 16.0, 8.0, 2.0)
    }

    /// Preset ceilings for a 4-wide out-of-order (OoO) superscalar RISC-V core (BOOM / XiangShan class).
    pub fn ooo_4wide() -> Self {
        Self::new(4.0, 32.0, 16.0, 4.0)
    }

    /// Peak compute ceiling in `ops/cycle`.
    #[inline]
    pub fn peak_ops_per_cycle(&self) -> f64 {
        self.peak_mips_or_gops
    }

    /// Ridge point `I_ridge = peak / dram_bw` (`ops/byte`) where DRAM-bound meets compute-bound.
    #[inline]
    pub fn dram_ridge_point(&self) -> f64 {
        self.peak_mips_or_gops / self.dram_bw_bytes_per_cycle
    }

    /// Ridge point `I_ridge = peak / l2_bw` (`ops/byte`) for L2-resident workloads.
    #[inline]
    pub fn l2_ridge_point(&self) -> f64 {
        self.peak_mips_or_gops / self.l2_bw_bytes_per_cycle
    }

    /// Ridge point `I_ridge = peak / l1_bw` (`ops/byte`) for L1-resident workloads.
    #[inline]
    pub fn l1_ridge_point(&self) -> f64 {
        self.peak_mips_or_gops / self.l1_bw_bytes_per_cycle
    }

    /// Evaluates `min(peak, bw * intensity)` for an arbitrary bandwidth slope `bw`.
    #[inline]
    pub fn bound_at(&self, bw_bytes_per_cycle: f64, operational_intensity: f64) -> f64 {
        (bw_bytes_per_cycle * operational_intensity).min(self.peak_mips_or_gops)
    }
}

impl Default for RooflineCeilings {
    fn default() -> Self {
        Self::ooo_4wide()
    }
}

/// Measured execution profile of a kernel, loop, or benchmark workload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkloadPoint {
    /// Human-readable kernel or benchmark label (e.g. `"GEMM 64x64"`, `"Sv39 Page Walk"`).
    pub name: String,
    /// Total dynamic instructions / arithmetic operations retired (`ops`).
    pub total_ops: u64,
    /// Total memory traffic bytes transferred (`bytes`).
    pub total_bytes: u64,
    /// Total elapsed core clock cycles (`cycles`).
    pub cycles: u64,
}

impl WorkloadPoint {
    /// Constructs a new [`WorkloadPoint`].
    pub fn new(name: impl Into<String>, total_ops: u64, total_bytes: u64, cycles: u64) -> Self {
        Self {
            name: name.into(),
            total_ops,
            total_bytes,
            cycles,
        }
    }
}

/// Primary microarchitectural bottleneck classification on the Hierarchical Roofline plane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BottleneckKind {
    /// Low operational intensity, working set cached in L1/L2, throughput capped by L1 port bandwidth.
    MemoryBoundL1,
    /// Low operational intensity, working set exceeds L1, throughput capped by L2 bandwidth.
    MemoryBoundL2,
    /// Low operational intensity (`I < dram_ridge`), throughput capped by off-chip DRAM bandwidth.
    MemoryBoundDRAM,
    /// High operational intensity (`I >= dram_ridge`) achieving substantial compute roof utilization.
    ComputeBound,
    /// High operational intensity (`I >= dram_ridge`) but severely under-utilizing compute roof
    /// due to branch mispredictions, control flushes, or dependency serialization stalls.
    ControlStallBound,
}

impl BottleneckKind {
    /// Short identifier label for reports and SVG legends.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::MemoryBoundL1 => "MemoryBoundL1",
            Self::MemoryBoundL2 => "MemoryBoundL2",
            Self::MemoryBoundDRAM => "MemoryBoundDRAM",
            Self::ComputeBound => "ComputeBound",
            Self::ControlStallBound => "ControlStallBound",
        }
    }
}

impl fmt::Display for BottleneckKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Evaluated Roofline coordinates, ceiling percentages, and bottleneck diagnosis for one workload.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkloadAnalysis {
    /// Workload name.
    pub name: String,
    /// Operational intensity `total_ops / max(1, total_bytes)` in `ops/byte`.
    pub operational_intensity: f64,
    /// Attained performance `total_ops / max(1, cycles)` in `ops/cycle`.
    pub attained_ops_per_cycle: f64,
    /// Classic DRAM Roofline ceiling `min(peak, dram_bw * I)` at this intensity.
    pub dram_ceiling_ops_per_cycle: f64,
    /// L2 Roofline ceiling `min(peak, l2_bw * I)` at this intensity.
    pub l2_ceiling_ops_per_cycle: f64,
    /// Uppermost L1/Compute hardware ceiling `min(peak, l1_bw * I)` at this intensity.
    pub l1_ceiling_ops_per_cycle: f64,
    /// Percentage (`0.0..=100.0`) of the uppermost hardware Roofline (`l1_ceiling`) achieved.
    pub pct_of_l1_roofline: f64,
    /// Percentage (`0.0..=100.0+`) relative to the DRAM Roofline (`>100%` indicates cache residency gain!).
    pub pct_of_dram_roofline: f64,
    /// Diagnosed dominant performance bottleneck.
    pub bottleneck: BottleneckKind,
    /// Actionable architectural/compiler optimization hint derived from the diagnosis.
    pub recommendation: &'static str,
}

/// Berkeley Roofline analyzer holding hardware ceilings and evaluated workload points.
#[derive(Debug, Clone)]
pub struct RooflineModel {
    ceilings: RooflineCeilings,
    workloads: Vec<WorkloadPoint>,
}

impl RooflineModel {
    /// Creates a new [`RooflineModel`] with the specified hardware [`RooflineCeilings`].
    pub fn new(ceilings: RooflineCeilings) -> Self {
        Self {
            ceilings,
            workloads: Vec::new(),
        }
    }

    /// Returns the configured hardware ceilings.
    pub fn ceilings(&self) -> &RooflineCeilings {
        &self.ceilings
    }

    /// Adds a [`WorkloadPoint`] to the model and returns its immediate [`WorkloadAnalysis`].
    pub fn add_workload(&mut self, point: WorkloadPoint) -> WorkloadAnalysis {
        let analysis = self.analyze_point(&point);
        self.workloads.push(point);
        analysis
    }

    /// Evaluates a single [`WorkloadPoint`] against the model's ceilings without mutating `self`.
    pub fn analyze_point(&self, point: &WorkloadPoint) -> WorkloadAnalysis {
        // Pure register workloads (`total_bytes == 0`) are assigned a high finite intensity (`64.0`)
        // so they plot cleanly in the far compute-bound region on log-log axes.
        let intensity = if point.total_bytes == 0 {
            64.0
        } else {
            (point.total_ops as f64) / (point.total_bytes as f64)
        };

        let cycles = point.cycles.max(1) as f64;
        let attained = (point.total_ops as f64) / cycles;

        let dram_ceil = self
            .ceilings
            .bound_at(self.ceilings.dram_bw_bytes_per_cycle, intensity);
        let l2_ceil = self
            .ceilings
            .bound_at(self.ceilings.l2_bw_bytes_per_cycle, intensity);
        let l1_ceil = self
            .ceilings
            .bound_at(self.ceilings.l1_bw_bytes_per_cycle, intensity);

        let pct_l1 = if l1_ceil > 0.0 {
            ((attained / l1_ceil) * 100.0).clamp(0.0, 100.0)
        } else {
            0.0
        };
        let pct_dram = if dram_ceil > 0.0 {
            (attained / dram_ceil) * 100.0
        } else {
            0.0
        };

        let dram_ridge = self.ceilings.dram_ridge_point();
        let l2_ridge = self.ceilings.l2_ridge_point();
        let l1_ridge = self.ceilings.l1_ridge_point();
        let peak = self.ceilings.peak_ops_per_cycle();

        let (bottleneck, recommendation) = if intensity < dram_ridge {
            // Left of the primary DRAM Ridge Point: classify by which hierarchical roof caps `attained`.
            if attained >= peak * 0.85 {
                (
                    BottleneckKind::ComputeBound,
                    "L1-resident stream already saturates issue width; consider wider OoO or Zba fusion.",
                )
            } else if attained <= dram_ceil * 1.15 {
                (
                    BottleneckKind::MemoryBoundDRAM,
                    "Capped by DRAM bandwidth; enable RPT stride prefetcher, blocking, or data compression.",
                )
            } else if intensity < l2_ridge && attained <= l2_ceil * 1.10 {
                (
                    BottleneckKind::MemoryBoundL2,
                    "Working set spills L1 into L2; apply loop tiling or RPT degree-2 stride prefetching.",
                )
            } else if intensity < l1_ridge {
                (
                    BottleneckKind::MemoryBoundL1,
                    "Capped by L1 load/store port bandwidth; fuse address math via RVA23 Zba sh2add/sh3add.",
                )
            } else if attained >= peak * 0.45 {
                (
                    BottleneckKind::ComputeBound,
                    "Compute/issue-width bound inside cache; exploit 4-wide OoO renaming, CSE, and Zbb bitmanip intrinsics.",
                )
            } else {
                (
                    BottleneckKind::ControlStallBound,
                    "Cache-resident throughput stalled below compute roof; apply Seznec TAGE & Zicond czero.",
                )
            }
        } else {
            // Right of DRAM Ridge Point (`intensity >= dram_ridge`): memory bandwidth is sufficient!
            if attained >= peak * 0.45 {
                (
                    BottleneckKind::ComputeBound,
                    "Compute/issue-width bound; exploit 4-wide OoO renaming, CSE, and Zbb bitmanip intrinsics.",
                )
            } else {
                (
                    BottleneckKind::ControlStallBound,
                    "High intensity but low IPC due to branch/pipeline stalls; apply Seznec TAGE & Zicond czero.",
                )
            }
        };

        WorkloadAnalysis {
            name: point.name.clone(),
            operational_intensity: intensity,
            attained_ops_per_cycle: attained,
            dram_ceiling_ops_per_cycle: dram_ceil,
            l2_ceiling_ops_per_cycle: l2_ceil,
            l1_ceiling_ops_per_cycle: l1_ceil,
            pct_of_l1_roofline: pct_l1,
            pct_of_dram_roofline: pct_dram,
            bottleneck,
            recommendation,
        }
    }

    /// Analyzes all registered workloads in insertion order.
    pub fn analyze_all(&self) -> Vec<WorkloadAnalysis> {
        self.workloads.iter().map(|w| self.analyze_point(w)).collect()
    }

    /// Renders a standalone dark/warm-styled Log-Log `<svg>` Roofline chart for this model.
    pub fn render_svg(&self, title: &str) -> String {
        render_roofline_svg(self, title)
    }
}

impl Default for RooflineModel {
    fn default() -> Self {
        Self::new(RooflineCeilings::default())
    }
}

/// Renders an interactive, standalone `<svg>` Log-Log Berkeley Roofline chart in a dark/warm
/// academic cockpit palette with L1/L2/DRAM bandwidth roofs, ridge-point markers, and hover tooltips.
pub fn render_roofline_svg(model: &RooflineModel, title: &str) -> String {
    const W: f64 = 920.0;
    const H: f64 = 560.0;
    const PAD_L: f64 = 88.0;
    const PAD_R: f64 = 44.0;
    const PAD_T: f64 = 68.0;
    const PAD_B: f64 = 76.0;
    let plot_w = W - PAD_L - PAD_R;
    let plot_h = H - PAD_T - PAD_B;

    // Logarithmic base-2 domain: X in [2^-5 (1/32), 2^6 (64)], Y in [2^-4 (1/16), 2^4 (16)]
    let x_log2_min = -5.0f64;
    let x_log2_max = 6.0f64;
    let peak_log2 = model.ceilings.peak_ops_per_cycle().log2().ceil().max(3.0);
    let y_log2_min = -4.0f64;
    let y_log2_max = peak_log2 + 1.0;

    let map_x = |intensity: f64| -> f64 {
        let lx = intensity.clamp(1.0 / 32.0, 64.0).log2();
        PAD_L + ((lx - x_log2_min) / (x_log2_max - x_log2_min)) * plot_w
    };
    let map_y = |perf: f64| -> f64 {
        let ly = perf
            .clamp(2f64.powf(y_log2_min), 2f64.powf(y_log2_max))
            .log2();
        PAD_T + plot_h - ((ly - y_log2_min) / (y_log2_max - y_log2_min)) * plot_h
    };

    let mut svg = String::with_capacity(8192);
    let safe_title = escape_xml(title);
    let _ = writeln!(
        svg,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {W:.0} {H:.0}\" width=\"{W:.0}\" height=\"{H:.0}\" role=\"img\" aria-label=\"{safe_title}\">"
    );
    let _ = writeln!(
        svg,
        "  <defs>\n    <linearGradient id=\"bgGrad\" x1=\"0\" y1=\"0\" x2=\"0\" y2=\"1\">\n      <stop offset=\"0%\" stop-color=\"#0d1117\"/>\n      <stop offset=\"100%\" stop-color=\"#161b22\"/>\n    </linearGradient>\n    <linearGradient id=\"roofGlow\" x1=\"0\" y1=\"0\" x2=\"1\" y2=\"0\">\n      <stop offset=\"0%\" stop-color=\"#f97316\" stop-opacity=\"0.22\"/>\n      <stop offset=\"100%\" stop-color=\"#fb7185\" stop-opacity=\"0.10\"/>\n    </linearGradient>\n  </defs>"
    );

    // Canvas background & title header
    let _ = writeln!(
        svg,
        "  <rect x=\"0\" y=\"0\" width=\"{W:.0}\" height=\"{H:.0}\" rx=\"12\" fill=\"url(#bgGrad)\" stroke=\"#30363d\" stroke-width=\"1.5\"/>"
    );
    let _ = writeln!(
        svg,
        "  <text x=\"{PAD_L:.0}\" y=\"34\" fill=\"#f0f6fc\" font-family=\"monospace, sans-serif\" font-size=\"17\" font-weight=\"bold\">{safe_title}</text>"
    );
    let _ = writeln!(
        svg,
        "  <text x=\"{PAD_L:.0}\" y=\"53\" fill=\"#8b949e\" font-family=\"monospace, sans-serif\" font-size=\"11.5\">Peak={:.2} ops/cyc | L1={:.1} B/cyc | L2={:.1} B/cyc | DRAM={:.1} B/cyc | DRAM Ridge={:.2} ops/B</text>",
        model.ceilings.peak_ops_per_cycle(),
        model.ceilings.l1_bw_bytes_per_cycle,
        model.ceilings.l2_bw_bytes_per_cycle,
        model.ceilings.dram_bw_bytes_per_cycle,
        model.ceilings.dram_ridge_point()
    );

    // Log2 vertical grid lines (Operational Intensity ticks)
    let mut kx = x_log2_min as i32;
    while (kx as f64) <= x_log2_max {
        let val = 2f64.powi(kx);
        let px = map_x(val);
        let _ = writeln!(
            svg,
            "  <line x1=\"{px:.1}\" y1=\"{PAD_T:.1}\" x2=\"{px:.1}\" y2=\"{:.1}\" stroke=\"#21262d\" stroke-width=\"1\"/>",
            PAD_T + plot_h
        );
        let tick_lbl = format_pow2_tick(kx);
        let _ = writeln!(
            svg,
            "  <text x=\"{px:.1}\" y=\"{:.1}\" fill=\"#8b949e\" font-family=\"monospace\" font-size=\"11\" text-anchor=\"middle\">{tick_lbl}</text>",
            PAD_T + plot_h + 20.0
        );
        kx += 1;
    }

    // Log2 horizontal grid lines (Performance Ops/Cycle ticks)
    let mut ky = y_log2_min as i32;
    while (ky as f64) <= y_log2_max {
        let val = 2f64.powi(ky);
        let py = map_y(val);
        let _ = writeln!(
            svg,
            "  <line x1=\"{PAD_L:.1}\" y1=\"{py:.1}\" x2=\"{:.1}\" y2=\"{py:.1}\" stroke=\"#21262d\" stroke-width=\"1\"/>",
            PAD_L + plot_w
        );
        let tick_lbl = format_pow2_tick(ky);
        let _ = writeln!(
            svg,
            "  <text x=\"{:.1}\" y=\"{:.1}\" fill=\"#8b949e\" font-family=\"monospace\" font-size=\"11\" text-anchor=\"end\">{tick_lbl}</text>",
            PAD_L - 10.0,
            py + 4.0
        );
        ky += 1;
    }

    // Axis titles
    let _ = writeln!(
        svg,
        "  <text x=\"{:.1}\" y=\"{:.1}\" fill=\"#c9d1d9\" font-family=\"monospace, sans-serif\" font-size=\"12.5\" font-weight=\"bold\" text-anchor=\"middle\">Operational Intensity [Ops / Byte] (log2 scale)</text>",
        PAD_L + plot_w * 0.5,
        H - 18.0
    );
    let mid_y = PAD_T + plot_h * 0.5;
    let _ = writeln!(
        svg,
        "  <text x=\"24\" y=\"{mid_y:.1}\" fill=\"#c9d1d9\" font-family=\"monospace, sans-serif\" font-size=\"12.5\" font-weight=\"bold\" text-anchor=\"middle\" transform=\"rotate(-90 24 {mid_y:.1})\">Attained Performance [Ops / Cycle] (log2)</text>"
    );

    // Helper closure emitting a two-segment Roofline polyline (`x_min -> ridge -> x_max`).
    let x_min_val = 2f64.powf(x_log2_min);
    let x_max_val = 2f64.powf(x_log2_max);
    let peak = model.ceilings.peak_ops_per_cycle();
    let y_peak = map_y(peak);

    // Shaded area under DRAM primary Roofline
    let dram_ridge = model.ceilings.dram_ridge_point();
    let dram_ridge_clamped = dram_ridge.clamp(x_min_val, x_max_val);
    let x_dram_ridge = map_x(dram_ridge_clamped);
    let y_dram_ridge = map_y(
        model
            .ceilings
            .bound_at(model.ceilings.dram_bw_bytes_per_cycle, dram_ridge_clamped),
    );
    let y_dram_right = map_y(
        model
            .ceilings
            .bound_at(model.ceilings.dram_bw_bytes_per_cycle, x_max_val),
    );
    let y_dram_left = map_y(model.ceilings.bound_at(model.ceilings.dram_bw_bytes_per_cycle, x_min_val));
    let bottom_y = PAD_T + plot_h;
    let _ = writeln!(
        svg,
        "  <polygon points=\"{:.1},{bottom_y:.1} {:.1},{y_dram_left:.1} {x_dram_ridge:.1},{y_dram_ridge:.1} {:.1},{y_dram_right:.1} {:.1},{bottom_y:.1}\" fill=\"url(#roofGlow)\"/>",
        map_x(x_min_val),
        map_x(x_min_val),
        map_x(x_max_val),
        map_x(x_max_val)
    );

    // Vertical dashed Ridge Point indicator for DRAM
    if dram_ridge >= x_min_val && dram_ridge <= x_max_val {
        let _ = writeln!(
            svg,
            "  <line x1=\"{x_dram_ridge:.1}\" y1=\"{y_peak:.1}\" x2=\"{x_dram_ridge:.1}\" y2=\"{bottom_y:.1}\" stroke=\"#f97316\" stroke-width=\"1.3\" stroke-dasharray=\"5,4\" opacity=\"0.8\"/>"
        );
        let _ = writeln!(
            svg,
            "  <text x=\"{:.1}\" y=\"{:.1}\" fill=\"#f97316\" font-family=\"monospace\" font-size=\"10.5\">Ridge ({dram_ridge:.2} ops/B)</text>",
            x_dram_ridge + 5.0,
            bottom_y - 8.0
        );
    }

    // Draw L1, L2, and DRAM bandwidth ceilings + Peak Compute ceiling
    let ceilings_spec = [
        (
            model.ceilings.l1_bw_bytes_per_cycle,
            "#38bdf8",
            "4,3",
            1.8,
            "L1 BW Roof",
        ),
        (
            model.ceilings.l2_bw_bytes_per_cycle,
            "#fbbf24",
            "6,3",
            2.0,
            "L2 BW Roof",
        ),
        (
            model.ceilings.dram_bw_bytes_per_cycle,
            "#f97316",
            "none",
            2.8,
            "DRAM BW Roof",
        ),
    ];

    for (bw, color, dash, width, label) in ceilings_spec {
        let ridge = peak / bw;
        let ridge_x = ridge.clamp(x_min_val, x_max_val);
        let x0 = map_x(x_min_val);
        let y0 = map_y((bw * x_min_val).min(peak));
        let xr = map_x(ridge_x);
        let yr = map_y((bw * ridge_x).min(peak));
        let x1 = map_x(x_max_val);
        let y1 = map_y((bw * x_max_val).min(peak));
        let dash_attr = if dash == "none" {
            String::new()
        } else {
            format!(" stroke-dasharray=\"{dash}\"")
        };
        let _ = writeln!(
            svg,
            "  <polyline points=\"{x0:.1},{y0:.1} {xr:.1},{yr:.1} {x1:.1},{y1:.1}\" fill=\"none\" stroke=\"{color}\" stroke-width=\"{width}\"{dash_attr}/>"
        );
        let lbl_x = (x0 + xr) * 0.5;
        let lbl_y = (y0 + yr) * 0.5 - 6.0;
        let _ = writeln!(
            svg,
            "  <text x=\"{lbl_x:.1}\" y=\"{lbl_y:.1}\" fill=\"{color}\" font-family=\"monospace\" font-size=\"10.5\" font-weight=\"bold\">{label}</text>"
        );
    }

    // Flat Peak Compute label
    let _ = writeln!(
        svg,
        "  <line x1=\"{x_dram_ridge:.1}\" y1=\"{y_peak:.1}\" x2=\"{:.1}\" y2=\"{y_peak:.1}\" stroke=\"#fb7185\" stroke-width=\"3.0\"/>",
        map_x(x_max_val)
    );
    let _ = writeln!(
        svg,
        "  <text x=\"{:.1}\" y=\"{:.1}\" fill=\"#fb7185\" font-family=\"monospace\" font-size=\"11\" font-weight=\"bold\" text-anchor=\"end\">Peak Compute ({peak:.2} ops/cyc)</text>",
        map_x(x_max_val) - 6.0,
        y_peak - 8.0
    );

    // Plot workload scatter points with drop-lines and tooltips
    for analysis in model.analyze_all() {
        let wx = map_x(analysis.operational_intensity);
        let wy = map_y(analysis.attained_ops_per_cycle);
        let ceil_y = map_y(analysis.l1_ceiling_ops_per_cycle);
        let pt_color = match analysis.bottleneck {
            BottleneckKind::ComputeBound => "#4ade80",
            BottleneckKind::MemoryBoundL1 => "#38bdf8",
            BottleneckKind::MemoryBoundL2 => "#fbbf24",
            BottleneckKind::MemoryBoundDRAM => "#fb923c",
            BottleneckKind::ControlStallBound => "#f43f5e",
        };
        let safe_name = escape_xml(&analysis.name);
        let _ = writeln!(svg, "  <g class=\"workload-point\">");
        let _ = writeln!(
            svg,
            "    <line x1=\"{wx:.1}\" y1=\"{wy:.1}\" x2=\"{wx:.1}\" y2=\"{ceil_y:.1}\" stroke=\"{pt_color}\" stroke-width=\"1.2\" stroke-dasharray=\"2,2\" opacity=\"0.75\"/>"
        );
        let _ = writeln!(
            svg,
            "    <circle cx=\"{wx:.1}\" cy=\"{wy:.1}\" r=\"6.5\" fill=\"{pt_color}\" stroke=\"#0d1117\" stroke-width=\"2\">"
        );
        let _ = writeln!(
            svg,
            "      <title>{safe_name} — I={:.3} ops/B, P={:.3} ops/cyc ({:.1}% of L1 Roof, {})</title>",
            analysis.operational_intensity,
            analysis.attained_ops_per_cycle,
            analysis.pct_of_l1_roofline,
            analysis.bottleneck.as_str()
        );
        let _ = writeln!(svg, "    </circle>");
        let _ = writeln!(
            svg,
            "    <text x=\"{:.1}\" y=\"{:.1}\" fill=\"#f0f6fc\" font-family=\"monospace\" font-size=\"10.5\">{safe_name} ({})</text>",
            wx + 9.0,
            wy + 4.0,
            analysis.bottleneck.as_str()
        );
        let _ = writeln!(svg, "  </g>");
    }

    // Plot border frame
    let _ = writeln!(
        svg,
        "  <rect x=\"{PAD_L:.1}\" y=\"{PAD_T:.1}\" width=\"{plot_w:.1}\" height=\"{plot_h:.1}\" fill=\"none\" stroke=\"#484f58\" stroke-width=\"1.2\"/>"
    );
    let _ = writeln!(svg, "</svg>");
    svg
}

fn format_pow2_tick(exp: i32) -> String {
    if exp >= 0 {
        format!("{}", 1u64 << exp)
    } else {
        format!("1/{}", 1u64 << (-exp))
    }
}

fn escape_xml(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roofline_computes_exact_intensity_performance_and_ridge_points() {
        let ceilings = RooflineCeilings::new(4.0, 32.0, 16.0, 4.0);
        assert!((ceilings.dram_ridge_point() - 1.0).abs() < 1e-9);
        assert!((ceilings.l2_ridge_point() - 0.25).abs() < 1e-9);
        assert!((ceilings.l1_ridge_point() - 0.125).abs() < 1e-9);

        let model = RooflineModel::new(ceilings);
        let pt = WorkloadPoint::new("Triad", 1000, 4000, 1100);
        let a = model.analyze_point(&pt);
        assert!((a.operational_intensity - 0.25).abs() < 1e-9);
        assert!((a.attained_ops_per_cycle - (1000.0 / 1100.0)).abs() < 1e-9);
        assert!((a.dram_ceiling_ops_per_cycle - 1.0).abs() < 1e-9);
        assert_eq!(a.bottleneck, BottleneckKind::MemoryBoundDRAM);
    }

    #[test]
    fn roofline_classifies_dram_l1_compute_and_control_stall_regimes_accurately() {
        let mut model = RooflineModel::new(RooflineCeilings::new(4.0, 32.0, 8.0, 2.0));
        // dram_ridge = 2.0, l2_ridge = 0.5, l1_ridge = 0.125

        // 1. Streaming DRAM-bound memcpy (`I = 0.125`, `P = 0.22 <= dram_ceil 0.25`)
        let dram_w = model.add_workload(WorkloadPoint::new("DRAMPageCopy", 220, 1760, 1000));
        assert_eq!(dram_w.bottleneck, BottleneckKind::MemoryBoundDRAM);

        // 2. L2-resident working set (`I = 0.125`, `dram_ceil = 0.25`, `l2_ceil = 1.0`, `P = 0.90`)
        let l2_w = model.add_workload(WorkloadPoint::new("L2HashProbe", 900, 7200, 1000));
        assert_eq!(l2_w.bottleneck, BottleneckKind::MemoryBoundL2);
        assert!(l2_w.pct_of_dram_roofline > 300.0);

        // 3. Hot L1-cached byte scan (`I = 0.0625 < l1_ridge`, `P = 1.80` >> `l2_ceil 0.50`)
        let l1_w = model.add_workload(WorkloadPoint::new("L1RingScan", 1800, 28_800, 1000));
        assert_eq!(l1_w.bottleneck, BottleneckKind::MemoryBoundL1);

        // 3. High-intensity dense GEMM (`I = 8.0 >= dram_ridge`, `P = 3.50` = 87.5% of peak!)
        let comp_w = model.add_workload(WorkloadPoint::new("Int64GEMM", 3500, 437, 1000));
        assert_eq!(comp_w.bottleneck, BottleneckKind::ComputeBound);
        assert!(comp_w.pct_of_l1_roofline > 85.0);

        // 4. High-intensity branchy parser stalled on mispredictions (`I = 10.0`, `P = 0.75 < 45% peak`)
        let ctrl_w = model.add_workload(WorkloadPoint::new("BranchyTreeFSM", 750, 75, 1000));
        assert_eq!(ctrl_w.bottleneck, BottleneckKind::ControlStallBound);
    }

    #[test]
    fn render_roofline_svg_emits_valid_standalone_xml_with_escaped_tooltips() {
        let mut model = RooflineModel::new(RooflineCeilings::ooo_4wide());
        model.add_workload(WorkloadPoint::new("Sv39 <PageWalk> & TLB", 400, 1600, 800));
        model.add_workload(WorkloadPoint::new("SysC -O3 Zba/Zicond Kernel", 3200, 200, 1000));
        model.add_workload(WorkloadPoint::new("PureRegCRC", 2000, 0, 600));

        let svg = model.render_svg("SimCore Roofline <RVA23 & OoO>");
        assert!(svg.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\""));
        assert!(svg.trim_end().ends_with("</svg>"));
        assert!(svg.contains("SimCore Roofline &lt;RVA23 &amp; OoO&gt;"));
        assert!(svg.contains("Sv39 &lt;PageWalk&gt; &amp; TLB"));
        assert!(svg.contains("L1 BW Roof"));
        assert!(svg.contains("L2 BW Roof"));
        assert!(svg.contains("DRAM BW Roof"));
        assert!(svg.contains("Peak Compute"));
        assert!(svg.contains("Ridge ("));
    }

    #[test]
    fn preset_ceilings_order_scalar_dual_issue_and_ooo_4wide_monotonically() {
        let c1 = RooflineCeilings::scalar_5stage();
        let c2 = RooflineCeilings::dual_issue();
        let c4 = RooflineCeilings::ooo_4wide();
        assert!(c1.peak_ops_per_cycle() < c2.peak_ops_per_cycle());
        assert!(c2.peak_ops_per_cycle() < c4.peak_ops_per_cycle());
        assert!(c1.l1_bw_bytes_per_cycle < c4.l1_bw_bytes_per_cycle);
    }

    #[test]
    fn render_roofline_svg_clamps_extreme_ridge_beyond_x_max_preserving_slope() {
        // Peak = 32.0, DRAM BW = 0.25 -> DRAM ridge = 128.0 (> x_max 64.0).
        // At x_max = 64.0, DRAM bound is `0.25 * 64.0 = 16.0 < 32.0`, so the DRAM polyline's
        // middle and right endpoints at the right border must match in Y without jumping to `y_peak`!
        let model = RooflineModel::new(RooflineCeilings::new(32.0, 64.0, 16.0, 0.25));
        let svg = model.render_svg("Extreme Ridge > 64 Test");
        assert!(svg.starts_with("<svg") && svg.trim_end().ends_with("</svg>"));
        // Since dram_ridge (128) > 64, the vertical Ridge dashed line is omitted cleanly
        // and the DRAM polyline ends at `(x_max, map_y(16.0))` with identical last two points!
        assert!(!svg.contains("Ridge (128.00 ops/B)"));
        let dram_poly = svg
            .lines()
            .find(|l| l.contains("stroke=\"#f97316\" stroke-width=\"2.8\""))
            .expect("DRAM polyline must exist");
        let pts_attr = dram_poly
            .split("points=\"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap();
        let pts: Vec<&str> = pts_attr.split_whitespace().collect();
        assert_eq!(pts.len(), 3);
        assert_eq!(pts[1], pts[2], "Clamped ridge > x_max must end smoothly at right border");
    }

    #[test]
    fn roofline_classifies_cache_resident_compute_and_control_stall_plateaus() {
        let mut model = RooflineModel::new(RooflineCeilings::new(4.0, 32.0, 8.0, 2.0));
        // dram_ridge = 2.0, l2_ridge = 0.5, l1_ridge = 0.125

        // At I = 0.6 (l2_ridge <= I < dram_ridge): dram_ceil = 1.2, dram_ceil*1.15 = 1.38.
        let compute_cache = model.add_workload(WorkloadPoint::new("CacheCompute", 2600, 4333, 1000));
        assert_eq!(compute_cache.bottleneck, BottleneckKind::ComputeBound);

        let stall_cache = model.add_workload(WorkloadPoint::new("CacheControlStall", 1500, 2500, 1000));
        assert_eq!(stall_cache.bottleneck, BottleneckKind::ControlStallBound);

        // At I = 0.25 (l1_ridge <= I < l2_ridge): l2_ceil = 2.0, l2_ceil*1.10 = 2.20, attained = 2.8.
        let l1_plateau = model.add_workload(WorkloadPoint::new("L1ComputePlateau", 2800, 11_200, 1000));
        assert_eq!(l1_plateau.bottleneck, BottleneckKind::ComputeBound);
    }
}
