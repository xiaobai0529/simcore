//! `simcore-cli` — Unified CLI, Co-Simulation Session Engine, GDB RSP Server,
//! Headless openEuler Terminal Cockpit (`tui`), Quantitative Benchmark Suite, and Studio HTTP Server.
//!
//! Built in safe, zero-external-dependency Rust (`#![forbid(unsafe_code)]`), uniting the
//! SimCore workspace crates (`simcore-isa`, `simcore-hw`, `simcore-asm`, `simcore-core`,
//! `simcore-pipeline`, `simcore-compiler`, `simcore-trace`, `simcore-frontier`, and `simcore-fuzz`).

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod bench;
pub mod cli;
pub mod gdb;
pub mod json;
pub mod labs;
pub mod server;
pub mod session;
pub mod tui;

pub use bench::{
    run_benchmark_suite, run_benchmark_suite_with_iters, BenchmarkSuiteReport,
    BranchPredictorBenchRow, DecodeCacheBench, MicroarchShootoutBench, MicroarchShootoutRow,
    PrefetchAndMesiBench, SysCOptBenchRow, TimeTravelBench,
};
pub use cli::{print_usage, run_cli_args, SIMCORE_VERSION};
pub use gdb::{
    frame_rsp_packet, run_gdb_server_blocking, serve_gdb_stream, spawn_gdb_server, GdbReply,
    GdbServerHandle, GdbStub,
};
pub use json::{fmt_addr, fmt_f64, fmt_hex64, json_escape, json_quote, parse_json, JsonValue};
pub use labs::{
    all_builtin_labs, find_lab, lab8_sysc_spec, LabVerificationReport, UnifiedLabSpec,
    LAB8_SYSC_SOURCE,
};
pub use server::{
    handle_api_request, run_studio_server_blocking, spawn_studio_server, HttpResponse,
    StudioServerHandle,
};
pub use session::{
    classify_instr_to_trace, extract_arch_frame, verify_builtin_lab, SessionConfig, SimSession,
};
pub use tui::{execute_tui_command, render_tui_dashboard, run_tui_batch, run_tui_interactive};
