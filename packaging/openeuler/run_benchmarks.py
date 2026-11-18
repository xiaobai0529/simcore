#!/usr/bin/env python3
"""
SimCore — Cross-Platform Automated 10-Lab Verification & Quantitative Benchmark Runner
Designed for openEuler 22.03/24.03 LTS (x86_64 / Kunpeng aarch64 / riscv64), Linux, and Windows.

Usage:
    python3 packaging/openeuler/run_benchmarks.py [--json target/bench.json] [--markdown target/bench.md]
"""

from __future__ import annotations

import argparse
import json
import os
import platform
import subprocess
import sys
from pathlib import Path


def resolve_project_root() -> Path:
    return Path(__file__).resolve().parents[2]


def simcore_binary_path(root: Path) -> Path:
    exe_name = "simcore.exe" if os.name == "nt" else "simcore"
    return root / "target" / "release" / exe_name


def run_checked(cmd: list[str], cwd: Path, env: dict[str, str]) -> subprocess.CompletedProcess[str]:
    print(f"[SimCore] $ {' '.join(cmd)}", flush=True)
    proc = subprocess.run(
        cmd,
        cwd=str(cwd),
        env=env,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    if proc.returncode != 0:
        raise RuntimeError(f"Command failed with exit code {proc.returncode}: {' '.join(cmd)}")
    return proc


def build_clean_env() -> dict[str, str]:
    env = os.environ.copy()
    if platform.system().lower() == "windows" and "RUSTFLAGS" not in env:
        env["RUSTFLAGS"] = "-C link-self-contained=yes"
    return env


def print_json_highlights(json_path: Path) -> None:
    if not json_path.is_file():
        return
    data = json.loads(json_path.read_text(encoding="utf-8"))
    dc = data.get("decode_cache", {})
    sh = data.get("microarch_shootout", {})
    tt = data.get("time_travel", {})
    pm = data.get("prefetch_and_mesi", {})
    sysc = data.get("sysc_compiler", [])

    print("\n================================================================================")
    print("  SimCore Wave 4 Key Quantitative Highlights (Parsed from JSON Artifact)")
    print("================================================================================")
    print(
        f"  1. SoftTLB + Macro-Op Loop : Sv39 {dc.get('mips_on', 0):.2f} vs {dc.get('mips_off', 0):.2f} MIPS "
        f"({dc.get('speedup', 1):.2f}x) | Bare {dc.get('bare_mips_on', 0):.2f} MIPS ({dc.get('bare_speedup', 1):.2f}x) | "
        f"Fused={dc.get('fused_pairs_executed', 0)}"
    )
    sh_rows = sh.get("rows", [])
    if len(sh_rows) >= 3:
        r0, r2 = sh_rows[0], sh_rows[2]
        print(
            f"  2. 4-Wide OoO Shootout     : IPC {r0.get('ipc', 0):.3f} (5-Stage) -> "
            f"{r2.get('ipc', 0):.3f} (4-Wide OoO, {r2.get('speedup_vs_5stage', 1):.2f}x) | "
            f"WAR/WAW={sh.get('war_waw_eliminated', 0)} | STLF={sh.get('stlf_hits', 0)}"
        )
    if len(sysc) >= 4:
        o0, o3 = sysc[0], sysc[3]
        print(
            f"  3. SysC -O0 -> -O3 (RVA23) : TAC IR {o0.get('ir_instrs_after')} -> {o3.get('ir_instrs_after')} | "
            f"Asm {o0.get('asm_lines')} -> {o3.get('asm_lines')} lines | "
            f"Cycles {o0.get('simulated_cycles')} -> {o3.get('simulated_cycles')}"
        )
    print(
        f"  4. RPT Stride Prefetcher   : Accuracy = {pm.get('pf_accuracy_pct', 0):.2f}% | "
        f"Coverage = {pm.get('pf_coverage_pct', 0):.2f}% | Pollution = {pm.get('pf_pollution_pct', 0):.2f}%"
    )
    print(
        f"  5. Time-Travel Dirty Pages : {tt.get('snapshot_count', 0)} checkpoints | "
        f"Compression = {tt.get('compression_ratio', 1):.1f}x | "
        f"Memory Saved = {tt.get('space_saving_pct', 0):.2f}%"
    )
    print("================================================================================")


def main() -> int:
    parser = argparse.ArgumentParser(
        description="Build SimCore release binary, verify all 10 OS/SMP/RVA23/Compiler labs in DiffTest lockstep, and run quantitative benchmarks."
    )
    parser.add_argument(
        "--skip-build",
        action="store_true",
        help="Skip 'cargo build --release' if target/release/simcore already exists.",
    )
    parser.add_argument(
        "--json",
        default="target/simcore-bench-report.json",
        help="Path to write JSON benchmark metrics (default: target/simcore-bench-report.json).",
    )
    parser.add_argument(
        "--markdown",
        default="target/simcore-bench-report.md",
        help="Path to write Markdown benchmark tables (default: target/simcore-bench-report.md).",
    )
    args = parser.parse_args()

    root = resolve_project_root()
    env = build_clean_env()

    print("================================================================================")
    print("  SimCore Reproducible 10-Lab Verification & Benchmark Suite")
    print(f"  Host Platform : {platform.platform()} ({platform.machine()})")
    print(f"  Workspace     : {root}")
    print("================================================================================")

    binary = simcore_binary_path(root)
    if not (args.skip_build and binary.is_file()):
        run_checked(
            ["cargo", "build", "--release", "-p", "simcore-cli", "--bin", "simcore"],
            cwd=root,
            env=env,
        )

    if not binary.is_file():
        print(f"[SimCore][ERROR] Binary not found at {binary}", file=sys.stderr)
        return 1

    # Step 1: Verify all 10 progressive OS, SMP, RVA23, CoW Paging & SysC labs with 100% DiffTest lockstep
    run_checked(
        [str(binary), "lab", "--verify-all", "--difftest"],
        cwd=root,
        env=env,
    )

    # Step 2: Run quantitative benchmark suite and emit JSON + Markdown reports
    json_out = (root / args.json).resolve()
    md_out = (root / args.markdown).resolve()
    json_out.parent.mkdir(parents=True, exist_ok=True)
    md_out.parent.mkdir(parents=True, exist_ok=True)

    run_checked(
        [
            str(binary),
            "bench",
            "--json",
            str(json_out),
            "--markdown",
            str(md_out),
        ],
        cwd=root,
        env=env,
    )

    print_json_highlights(json_out)
    return 0


if __name__ == "__main__":
    sys.exit(main())
