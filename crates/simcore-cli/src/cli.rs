//! Command-Line Interface Dispatcher for `simcore` (`cli.rs`).
//!
//! Parses arguments without external dependencies and executes all `simcore` subcommands:
//! `run`, `cc`, `asm`, `disasm`, `lab` (`grade`), `fuzz`, `bench`, `gdb`, `tui`, and `serve`.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use simcore_asm::{assemble, parse_elf64, ELF_MAGIC};
use simcore_compiler::{compile, CompileOptions};
use simcore_fuzz::{run_differential_fuzz, FuzzConfig};
use simcore_hw::{DEFAULT_DRAM_SIZE, DRAM_BASE};
use simcore_isa::{decode, disassemble};

use crate::bench::run_benchmark_suite;
use crate::gdb::run_gdb_server_blocking;
use crate::json::parse_u64_auto;
use crate::labs::{all_builtin_labs, find_lab};
use crate::server::run_studio_server_blocking;
use crate::session::{verify_builtin_lab, SessionConfig, SimSession};
use crate::tui::{run_tui_batch, run_tui_interactive};

/// CLI version banner.
pub const SIMCORE_VERSION: &str =
    "simcore 0.2.0 (RV64IMACSU + RVA23 B/Zicond/Sstc · Sv39/Sv48 · SoftTLB · 4-Wide OoO · SysC -O3 · Time-Travel)";

/// Prints top-level `simcore` usage help.
pub fn print_usage() {
    println!("{SIMCORE_VERSION}");
    println!();
    println!("USAGE:");
    println!("  simcore <SUBCOMMAND> [OPTIONS]");
    println!();
    println!("SUBCOMMANDS:");
    println!("  run <path_or_lab> [--harts N] [--opt 0|1|2|3] [--max-cycles M] [--difftest]");
    println!("                    [--pipeline 5stage|dual|ooo] [--no-decode-cache]");
    println!("                    [--flamegraph <svg>] [--roofline <svg>] [--perfetto <json>] [--kanata <log>]");
    println!("  cc <file.sc>      [-O0|-O1|-O2|-O3] [-o <out.elf>] [--emit-asm] [--emit-ir]");
    println!("  asm <file.S>      [-o <out.elf>]");
    println!("  disasm <file.elf>");
    println!("  lab               [--list | --verify-all | <lab_id>] [--difftest]");
    println!("  fuzz              [--cases 20] [--steps 300] [--seed <hex|dec>]");
    println!("  bench             [--json <path>] [--markdown <path>]");
    println!("  gdb <path_or_lab> [--port 1234] [--addr 127.0.0.1:1234]");
    println!("  tui [path_or_lab] [--cmds \"s 5; b 2; pt; q\"] [--harts N] [--difftest]");
    println!("  serve             [--addr 127.0.0.1:8080] [--lab <id>]");
    println!("  help              Print this usage guide");
}

/// Executes the `simcore` CLI given raw command-line arguments (excluding `argv[0]`).
pub fn run_cli_args(args: &[String]) -> Result<(), String> {
    if args.is_empty() {
        print_usage();
        return Ok(());
    }

    let sub = args[0].as_str();
    let rest = &args[1..];

    match sub {
        "-h" | "--help" | "help" => {
            print_usage();
            Ok(())
        }
        "-V" | "--version" | "version" => {
            println!("{SIMCORE_VERSION}");
            Ok(())
        }
        "run" => cmd_run(rest),
        "cc" => cmd_cc(rest),
        "asm" => cmd_asm(rest),
        "disasm" => cmd_disasm(rest),
        "lab" | "grade" => cmd_lab(rest),
        "fuzz" => cmd_fuzz(rest),
        "bench" => cmd_bench(rest),
        "gdb" => cmd_gdb(rest),
        "tui" => cmd_tui(rest),
        "serve" => cmd_serve(rest),
        other => Err(format!(
            "Unknown subcommand '{other}'. Run 'simcore --help' for usage."
        )),
    }
}

fn cmd_run(args: &[String]) -> Result<(), String> {
    let mut target: Option<String> = None;
    let mut harts: Option<usize> = None;
    let mut opt_level: u8 = 3;
    let mut max_cycles: u64 = 5_000_000;
    let mut difftest = false;
    let mut decode_cache = true;
    let mut pipeline_mode = "dual".to_string();
    let mut flamegraph_out: Option<String> = None;
    let mut roofline_out: Option<String> = None;
    let mut perfetto_out: Option<String> = None;
    let mut kanata_out: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                print_usage();
                return Ok(());
            }
            "--harts" => {
                i += 1;
                let v = args.get(i).ok_or("--harts requires a number")?;
                harts = Some(
                    v.parse::<usize>()
                        .map_err(|_| format!("Invalid --harts '{v}'"))?
                        .clamp(1, 8),
                );
            }
            "--opt" => {
                i += 1;
                let v = args.get(i).ok_or("--opt requires 0, 1, 2, or 3")?;
                opt_level = v
                    .parse::<u8>()
                    .map_err(|_| format!("Invalid --opt '{v}'"))?
                    .min(3);
            }
            "-O0" => opt_level = 0,
            "-O1" => opt_level = 1,
            "-O2" => opt_level = 2,
            "-O3" => opt_level = 3,
            "--pipeline" => {
                i += 1;
                pipeline_mode = args
                    .get(i)
                    .ok_or("--pipeline requires 5stage, dual, or ooo")?
                    .to_ascii_lowercase();
            }
            "--max-cycles" => {
                i += 1;
                let v = args.get(i).ok_or("--max-cycles requires a cycle count")?;
                max_cycles = v
                    .parse::<u64>()
                    .map_err(|_| format!("Invalid --max-cycles '{v}'"))?;
            }
            "--difftest" => difftest = true,
            "--no-decode-cache" => decode_cache = false,
            "--flamegraph" => {
                i += 1;
                flamegraph_out = Some(
                    args.get(i)
                        .ok_or("--flamegraph requires an output SVG path")?
                        .clone(),
                );
            }
            "--roofline" => {
                i += 1;
                roofline_out = Some(
                    args.get(i)
                        .ok_or("--roofline requires an output SVG path")?
                        .clone(),
                );
            }
            "--perfetto" => {
                i += 1;
                perfetto_out = Some(
                    args.get(i)
                        .ok_or("--perfetto requires an output JSON path")?
                        .clone(),
                );
            }
            "--kanata" => {
                i += 1;
                kanata_out = Some(
                    args.get(i)
                        .ok_or("--kanata requires an output .log/.kanata path")?
                        .clone(),
                );
            }
            flag if flag.starts_with('-') => {
                return Err(format!("Unknown flag '{flag}' for 'simcore run'"));
            }
            pos => {
                if target.is_none() {
                    target = Some(pos.to_string());
                } else {
                    return Err(format!("Unexpected positional argument '{pos}'"));
                }
            }
        }
        i += 1;
    }

    let path = target.ok_or("Missing <path_or_lab> for 'simcore run'")?;
    let issue_width = if pipeline_mode == "5stage" || pipeline_mode == "scalar" {
        1
    } else {
        2
    };
    let cfg = SessionConfig {
        num_harts: harts.unwrap_or(1),
        dram_size: DEFAULT_DRAM_SIZE,
        enable_decode_cache: decode_cache,
        enable_difftest: difftest,
        issue_width,
        max_kanata_records: if kanata_out.is_some() { 16_384 } else { 2048 },
        ..SessionConfig::default()
    };
    let mut session = SimSession::new(cfg);
    let desc = session.load_path(&path, opt_level, harts)?;
    let outcome = session.run_cycles(max_cycles);

    let uart = session.machine.bus.uart.tx_string();
    if !uart.is_empty() {
        print!("{uart}");
        if !uart.ends_with('\n') {
            println!();
        }
    }

    let (m_cyc, s_cyc, u_cyc) = session.machine.aggregate_priv_cycles();
    let ipc = if outcome.total_cycles > 0 {
        outcome.total_instret as f64 / outcome.total_cycles as f64
    } else {
        0.0
    };
    println!("------------------------------------------------------------------------");
    println!("[SimCore Run Summary] {desc}");
    println!(
        "  Cycles     : {}  |  Instret : {}  |  IPC : {:.3}  |  Stop : {:?}",
        outcome.total_cycles, outcome.total_instret, ipc, outcome.reason
    );
    println!(
        "  Priv Modes : M={} cyc, S={} cyc, U={} cyc  |  DecodeCache Hit : {:.2}%",
        m_cyc,
        s_cyc,
        u_cyc,
        session.machine.decode_cache.stats.hit_rate() * 100.0
    );

    if pipeline_mode == "ooo" {
        let sc = session.scalar_pipeline.stats();
        let oo = session.ooo.stats();
        let sp = if oo.total_cycles > 0 {
            sc.total_cycles as f64 / oo.total_cycles as f64
        } else {
            1.0
        };
        println!(
            "  4-Wide OoO : IPC={:.3} ({:.2}x vs 5-Stage {:.3}) | ROB=64 LSQ=16 | WAR/WAW Renamed={} | STLF Hits={}",
            oo.ipc(),
            sp,
            sc.ipc(),
            oo.war_waw_eliminated,
            oo.stlf_hits
        );
    }

    if let Some(svg_path) = flamegraph_out {
        fs::write(&svg_path, session.export_flamegraph_svg())
            .map_err(|e| format!("Failed to write FlameGraph SVG '{svg_path}': {e}"))?;
        println!("  FlameGraph : wrote '{svg_path}'");
    }
    if let Some(rf_path) = roofline_out {
        fs::write(&rf_path, session.export_roofline_svg())
            .map_err(|e| format!("Failed to write Roofline SVG '{rf_path}': {e}"))?;
        println!("  Roofline   : wrote '{rf_path}'");
    }
    if let Some(json_path) = perfetto_out {
        fs::write(&json_path, session.export_perfetto_json())
            .map_err(|e| format!("Failed to write Perfetto JSON '{json_path}': {e}"))?;
        println!("  Perfetto   : wrote '{json_path}'");
    }
    if let Some(kanata_path) = kanata_out {
        fs::write(&kanata_path, session.export_kanata_log())
            .map_err(|e| format!("Failed to write Kanata trace '{kanata_path}': {e}"))?;
        println!("  Kanata     : wrote '{kanata_path}'");
    }

    if difftest {
        match session.certify_difftest() {
            Ok(cert) => println!("  DiffTest   : [PASS] {}", cert.banner),
            Err(mismatch) => {
                return Err(format!(
                    "DiffTest lockstep mismatch:\n{}",
                    mismatch.format_report()
                ));
            }
        }
    }

    if let Some(exit) = session.machine.exit {
        if !exit.is_success() {
            return Err(format!(
                "Guest exited with non-zero status code {}",
                exit.exit_code()
            ));
        }
    }
    Ok(())
}

fn cmd_cc(args: &[String]) -> Result<(), String> {
    let mut input: Option<String> = None;
    let mut output: Option<String> = None;
    let mut opt_level: u8 = 2;
    let mut emit_asm = false;
    let mut emit_ir = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                println!(
                    "USAGE: simcore cc <file.sc> [-O0|-O1|-O2|-O3] [-o <out.elf>] [--emit-asm] [--emit-ir]"
                );
                return Ok(());
            }
            "-O0" => opt_level = 0,
            "-O1" => opt_level = 1,
            "-O2" => opt_level = 2,
            "-O3" => opt_level = 3,
            "--opt" => {
                i += 1;
                let v = args.get(i).ok_or("--opt requires 0, 1, 2, or 3")?;
                opt_level = v
                    .parse::<u8>()
                    .map_err(|_| format!("Invalid --opt '{v}'"))?
                    .min(3);
            }
            "-o" | "--output" => {
                i += 1;
                output = Some(args.get(i).ok_or("-o requires an output file path")?.clone());
            }
            "--emit-asm" => emit_asm = true,
            "--emit-ir" => emit_ir = true,
            flag if flag.starts_with('-') => {
                return Err(format!("Unknown flag '{flag}' for 'simcore cc'"));
            }
            pos => {
                if input.is_none() {
                    input = Some(pos.to_string());
                } else {
                    return Err(format!("Unexpected positional argument '{pos}'"));
                }
            }
        }
        i += 1;
    }

    let in_path = input.ok_or("Missing <file.sc> for 'simcore cc'")?;
    let source = fs::read_to_string(&in_path)
        .map_err(|e| format!("Failed to read SysC source '{in_path}': {e}"))?;

    let comp = compile(&source, &CompileOptions::bare_metal(opt_level))
        .map_err(|e| format!("SysC compile error in '{in_path}': {e}"))?;

    if emit_ir {
        println!(
            "=== TAC IR (Before Optimization: {} instrs) ===",
            comp.stats.ir_instrs_before
        );
        println!("{}", comp.ir_before_opt);
        println!(
            "=== TAC IR (After -O{opt_level} Optimization: {} instrs) ===",
            comp.stats.ir_instrs_after
        );
        println!("{}", comp.ir_after_opt);
    }

    if emit_asm {
        println!("{}", comp.assembly);
    }

    let prog = assemble(&comp.assembly)
        .map_err(|e| format!("Failed to assemble generated RV64/RVA23 assembly: {e}"))?;

    if let Some(out_path) = output {
        let lower = out_path.to_ascii_lowercase();
        if lower.ends_with(".s") || lower.ends_with(".asm") {
            fs::write(&out_path, &comp.assembly)
                .map_err(|e| format!("Failed to write assembly '{out_path}': {e}"))?;
            println!(
                "[simcore cc] Wrote RV64/RVA23 assembly ({} lines) -> {out_path}",
                comp.stats.asm_lines
            );
        } else {
            fs::write(&out_path, &prog.elf_bytes)
                .map_err(|e| format!("Failed to write ELF64 '{out_path}': {e}"))?;
            println!(
                "[simcore cc] Compiled '{in_path}' (-O{opt_level}: TAC {}->{}, {} asm lines) -> ELF64 '{out_path}' ({} bytes)",
                comp.stats.ir_instrs_before,
                comp.stats.ir_instrs_after,
                comp.stats.asm_lines,
                prog.elf_bytes.len()
            );
        }
    } else if !emit_asm && !emit_ir {
        let default_elf = default_elf_output_path(&in_path);
        fs::write(&default_elf, &prog.elf_bytes)
            .map_err(|e| format!("Failed to write ELF64 '{default_elf}': {e}"))?;
        println!(
            "[simcore cc] Compiled '{in_path}' (-O{opt_level}: TAC {}->{}, {} asm lines) -> ELF64 '{default_elf}' ({} bytes)",
            comp.stats.ir_instrs_before,
            comp.stats.ir_instrs_after,
            comp.stats.asm_lines,
            prog.elf_bytes.len()
        );
    }

    Ok(())
}

fn cmd_asm(args: &[String]) -> Result<(), String> {
    let mut input: Option<String> = None;
    let mut output: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                println!("USAGE: simcore asm <file.S> [-o <out.elf>]");
                return Ok(());
            }
            "-o" | "--output" => {
                i += 1;
                output = Some(args.get(i).ok_or("-o requires an output ELF path")?.clone());
            }
            flag if flag.starts_with('-') => {
                return Err(format!("Unknown flag '{flag}' for 'simcore asm'"));
            }
            pos => {
                if input.is_none() {
                    input = Some(pos.to_string());
                } else {
                    return Err(format!("Unexpected positional argument '{pos}'"));
                }
            }
        }
        i += 1;
    }

    let in_path = input.ok_or("Missing <file.S> for 'simcore asm'")?;
    let source = fs::read_to_string(&in_path)
        .map_err(|e| format!("Failed to read assembly source '{in_path}': {e}"))?;
    let prog = assemble(&source).map_err(|e| format!("Assembly error in '{in_path}': {e}"))?;

    let out_path = output.unwrap_or_else(|| default_elf_output_path(&in_path));
    fs::write(&out_path, &prog.elf_bytes)
        .map_err(|e| format!("Failed to write ELF64 '{out_path}': {e}"))?;
    println!(
        "[simcore asm] Assembled '{in_path}' -> '{out_path}' (entry=0x{:x}, segments={}, symbols={}, {} bytes)",
        prog.entry,
        prog.segments.len(),
        prog.symbols.len(),
        prog.elf_bytes.len()
    );
    Ok(())
}

fn cmd_disasm(args: &[String]) -> Result<(), String> {
    if args.iter().any(|a| a == "-h" || a == "--help") {
        println!("USAGE: simcore disasm <file.elf>");
        return Ok(());
    }
    let in_path = args
        .iter()
        .find(|a| !a.starts_with('-'))
        .ok_or("USAGE: simcore disasm <file.elf>")?;
    let bytes = fs::read(in_path).map_err(|e| format!("Failed to read '{in_path}': {e}"))?;

    if bytes.starts_with(&ELF_MAGIC) {
        let elf = parse_elf64(&bytes).map_err(|e| format!("ELF64 parse error: {e}"))?;
        println!(
            "# ELF64 Disassembly of '{}' (entry = 0x{:08x}, {} segments, {} symbols)",
            in_path,
            elf.entry,
            elf.segments.len(),
            elf.symbols.len()
        );
        let mut sym_by_addr: BTreeMap<u64, Vec<&str>> = BTreeMap::new();
        for sym in &elf.symbols {
            if !sym.name.is_empty() {
                sym_by_addr.entry(sym.addr).or_default().push(&sym.name);
            }
        }

        for (seg_idx, seg) in elf.segments.iter().enumerate() {
            if !seg.is_exec() && seg_idx > 0 {
                continue;
            }
            println!(
                "\n# Segment #{} (vaddr=0x{:08x}, paddr=0x{:08x}, filesz={} B)",
                seg_idx,
                seg.vaddr,
                seg.paddr,
                seg.data.len()
            );
            disasm_byte_slice(seg.vaddr, &seg.data, &sym_by_addr);
        }
    } else {
        println!(
            "# Raw Binary Disassembly of '{}' (base = 0x{:08x})",
            in_path, DRAM_BASE
        );
        let empty = BTreeMap::new();
        disasm_byte_slice(DRAM_BASE, &bytes, &empty);
    }
    Ok(())
}

fn disasm_byte_slice(base_pc: u64, data: &[u8], sym_by_addr: &BTreeMap<u64, Vec<&str>>) {
    let mut off = 0usize;
    while off + 2 <= data.len() {
        let pc = base_pc.wrapping_add(off as u64);
        if let Some(names) = sym_by_addr.get(&pc) {
            for name in names {
                println!("\n{pc:016x} <{name}>:");
            }
        }
        let lo16 = u16::from_le_bytes([data[off], data[off + 1]]);
        if (lo16 & 0b11) != 0b11 {
            match decode(&data[off..off + 2]) {
                Ok(dec) => {
                    println!(
                        "  {pc:08x}:  {:04x}          {}",
                        lo16,
                        disassemble(pc, &dec)
                    );
                }
                Err(_) => {
                    println!("  {pc:08x}:  {:04x}          .half 0x{lo16:04x}", lo16);
                }
            }
            off += 2;
        } else if off + 4 <= data.len() {
            let word = u32::from_le_bytes([data[off], data[off + 1], data[off + 2], data[off + 3]]);
            match decode(&data[off..off + 4]) {
                Ok(dec) => {
                    println!(
                        "  {pc:08x}:  {:08x}      {}",
                        word,
                        disassemble(pc, &dec)
                    );
                }
                Err(_) => {
                    println!("  {pc:08x}:  {:08x}      .word 0x{word:08x}", word);
                }
            }
            off += 4;
        } else {
            println!("  {pc:08x}:  {:04x}          .half 0x{lo16:04x}", lo16);
            break;
        }
    }
}

fn cmd_lab(args: &[String]) -> Result<(), String> {
    let mut list_only = false;
    let mut verify_all = false;
    let mut difftest = false;
    let mut lab_query: Option<String> = None;

    for arg in args {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("USAGE: simcore lab [--list | --verify-all | <lab_id>] [--difftest]");
                return Ok(());
            }
            "--list" | "-l" => list_only = true,
            "--verify-all" | "--all" => verify_all = true,
            "--difftest" => difftest = true,
            flag if flag.starts_with('-') => {
                return Err(format!("Unknown flag '{flag}' for 'simcore lab'"));
            }
            pos => lab_query = Some(pos.to_string()),
        }
    }

    if list_only || (!verify_all && lab_query.is_none()) {
        println!("SimCore Built-in 11-Stage Progressive OS, Architecture, RVA23 & Compiler Labs:");
        println!("------------------------------------------------------------------------------------------");
        println!(
            " {:<3} {:<26} {:<6} {:<8} {:<22} TITLE",
            "#", "LAB ID", "HARTS", "LANG", "CATEGORY"
        );
        println!("------------------------------------------------------------------------------------------");
        for lab in all_builtin_labs() {
            let lang = if lab.is_sysc { "SysC" } else { "RV64.S" };
            println!(
                " {:<3} {:<26} {:<6} {:<8} {:<22} {}",
                lab.number, lab.id, lab.required_harts, lang, lab.category, lab.title
            );
        }
        return Ok(());
    }

    if verify_all {
        let labs = all_builtin_labs();
        let mode_label = if difftest {
            "End-to-End + Lockstep DiffTest (DUT SoftTLB+Superloop == Golden Ref)"
        } else {
            "End-to-End Functional & UART Verification"
        };
        println!("==========================================================================================");
        println!("  SimCore 11-Lab Automated Verification Suite — {mode_label}");
        println!("==========================================================================================");

        let mut passed_count = 0usize;
        let mut total_cycles = 0u64;
        let mut total_instret = 0u64;
        let mut total_difftest = 0u64;

        for spec in &labs {
            let rep = verify_builtin_lab(spec, difftest);
            total_cycles += rep.cycles;
            total_instret += rep.instret;
            if let Some(v) = rep.difftest_verified {
                total_difftest += v;
            }
            if rep.passed {
                passed_count += 1;
                if let Some(dt_v) = rep.difftest_verified {
                    println!(
                        "  [PASS] Lab {:>2} ({:<24}) | {:>6} cyc | {:>6} instret | DiffTest: {} instrs OK",
                        rep.number, rep.id, rep.cycles, rep.instret, dt_v
                    );
                } else {
                    println!(
                        "  [PASS] Lab {:>2} ({:<24}) | {:>6} cyc | {:>6} instret | {}",
                        rep.number, rep.id, rep.cycles, rep.instret, spec.expected_uart
                    );
                }
            } else {
                println!(
                    "  [FAIL] Lab {:>2} ({:<24}) | {}",
                    rep.number, rep.id, rep.detail
                );
            }
        }

        println!("------------------------------------------------------------------------------------------");
        if difftest {
            println!(
                "  Summary: {passed_count}/{} Labs PASSED | Total Cycles: {total_cycles} | Total Instret: {total_instret} | Lockstep Verified: {total_difftest} commits",
                labs.len()
            );
        } else {
            println!(
                "  Summary: {passed_count}/{} Labs PASSED | Total Cycles: {total_cycles} | Total Instret: {total_instret}",
                labs.len()
            );
        }
        println!("==========================================================================================");

        if passed_count != labs.len() {
            return Err(format!(
                "{} of {} labs failed verification",
                labs.len() - passed_count,
                labs.len()
            ));
        }
        return Ok(());
    }

    if let Some(query) = lab_query {
        let spec = find_lab(&query).ok_or_else(|| format!("Unknown lab '{query}'"))?;
        let rep = verify_builtin_lab(&spec, difftest);
        print!("{}", rep.uart_output);
        if !rep.uart_output.ends_with('\n') {
            println!();
        }
        println!("------------------------------------------------------------------------");
        println!(
            "[{}] {} ({}) | cycles={} | instret={} | {}",
            if rep.passed { "PASS" } else { "FAIL" },
            rep.id,
            rep.title,
            rep.cycles,
            rep.instret,
            rep.detail
        );
        if !rep.passed {
            return Err(rep.detail);
        }
    }

    Ok(())
}

fn cmd_fuzz(args: &[String]) -> Result<(), String> {
    let mut cfg = FuzzConfig::default();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                println!("USAGE: simcore fuzz [--cases 20] [--steps 300] [--seed <hex|dec>]");
                return Ok(());
            }
            "--cases" | "-n" => {
                i += 1;
                let v = args.get(i).ok_or("--cases requires a positive integer")?;
                cfg.cases = v
                    .parse::<usize>()
                    .map_err(|_| format!("Invalid --cases '{v}'"))?
                    .max(1);
            }
            "--steps" | "-s" => {
                i += 1;
                let v = args.get(i).ok_or("--steps requires a positive integer")?;
                cfg.steps_per_case = v
                    .parse::<usize>()
                    .map_err(|_| format!("Invalid --steps '{v}'"))?
                    .max(1);
            }
            "--seed" => {
                i += 1;
                let v = args.get(i).ok_or("--seed requires a hex or decimal u64")?;
                cfg.seed = parse_u64_auto(v).ok_or_else(|| format!("Invalid --seed '{v}'"))?;
            }
            other => return Err(format!("Unknown flag '{other}' for 'simcore fuzz'")),
        }
        i += 1;
    }

    let report = run_differential_fuzz(&cfg)?;
    println!("==========================================================================================");
    println!("  SimCore Constrained-Random Differential Fuzzer (DUT Superloop == Golden Ref)");
    println!("==========================================================================================");
    println!(
        "  Seed       : 0x{:016x}  |  Cases Passed : {}/{}  |  Divergences : 0",
        report.seed, report.cases_passed, cfg.cases
    );
    println!(
        "  Verified   : {} retired instructions in {} ms",
        report.total_instructions_verified, report.elapsed_ms
    );
    println!(
        "  Instruction Mix : RVA23 (B/Zicond)={} | RVC (16-bit)={} | Mem/AMO={} | Branches={}",
        report.rva23_ops_executed,
        report.rvc_ops_executed,
        report.mem_ops_executed,
        report.branches_executed
    );
    println!("==========================================================================================");
    Ok(())
}

fn cmd_bench(args: &[String]) -> Result<(), String> {
    let mut json_out: Option<String> = None;
    let mut md_out: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                println!("USAGE: simcore bench [--json <path>] [--markdown <path>]");
                return Ok(());
            }
            "--json" => {
                i += 1;
                json_out = Some(args.get(i).ok_or("--json requires a file path")?.clone());
            }
            "--markdown" | "--md" => {
                i += 1;
                md_out = Some(args.get(i).ok_or("--markdown requires a file path")?.clone());
            }
            other => return Err(format!("Unknown flag '{other}' for 'simcore bench'")),
        }
        i += 1;
    }

    let report = run_benchmark_suite()?;
    let md = report.to_markdown();
    println!("{md}");

    if let Some(jp) = json_out {
        fs::write(&jp, report.to_json())
            .map_err(|e| format!("Failed to write benchmark JSON '{jp}': {e}"))?;
        println!("[simcore bench] Wrote JSON benchmark report -> {jp}");
    }
    if let Some(mp) = md_out {
        fs::write(&mp, &md)
            .map_err(|e| format!("Failed to write benchmark Markdown '{mp}': {e}"))?;
        println!("[simcore bench] Wrote Markdown benchmark report -> {mp}");
    }
    Ok(())
}

fn cmd_gdb(args: &[String]) -> Result<(), String> {
    let mut target: Option<String> = None;
    let mut port: u16 = 1234;
    let mut explicit_addr: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                println!("USAGE: simcore gdb <path_or_lab> [--port 1234]");
                return Ok(());
            }
            "--port" | "-p" => {
                i += 1;
                let v = args.get(i).ok_or("--port requires a TCP port")?;
                port = v
                    .parse::<u16>()
                    .map_err(|_| format!("Invalid --port '{v}'"))?;
            }
            "--addr" => {
                i += 1;
                explicit_addr = Some(args.get(i).ok_or("--addr requires host:port")?.clone());
            }
            flag if flag.starts_with('-') => {
                return Err(format!("Unknown flag '{flag}' for 'simcore gdb'"));
            }
            pos => {
                if target.is_none() {
                    target = Some(pos.to_string());
                } else {
                    return Err(format!("Unexpected positional argument '{pos}'"));
                }
            }
        }
        i += 1;
    }

    let path_or_lab = target.unwrap_or_else(|| "lab1_hello_uart".to_string());
    let cfg = SessionConfig {
        num_harts: 4,
        max_snapshots: 256,
        snapshot_interval: 64,
        ..SessionConfig::default()
    };
    let mut session = SimSession::new(cfg);
    let desc = session.load_path(&path_or_lab, 3, None)?;
    let bind = explicit_addr.unwrap_or_else(|| format!("127.0.0.1:{port}"));
    run_gdb_server_blocking(session, &bind, &desc)
}

fn cmd_tui(args: &[String]) -> Result<(), String> {
    let mut target: Option<String> = None;
    let mut cmds: Option<String> = None;
    let mut harts: Option<usize> = None;
    let mut difftest = true;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                println!(
                    "USAGE: simcore tui [<path_or_lab>] [--cmds \"s 5; b 2; pt; q\"] [--harts N] [--difftest|--no-difftest]"
                );
                return Ok(());
            }
            "--cmds" | "-c" => {
                i += 1;
                cmds = Some(
                    args.get(i)
                        .ok_or("--cmds requires a semicolon-separated command string")?
                        .clone(),
                );
            }
            "--harts" => {
                i += 1;
                let v = args.get(i).ok_or("--harts requires a number")?;
                harts = Some(
                    v.parse::<usize>()
                        .map_err(|_| format!("Invalid --harts '{v}'"))?
                        .clamp(1, 8),
                );
            }
            "--difftest" => difftest = true,
            "--no-difftest" => difftest = false,
            flag if flag.starts_with('-') => {
                return Err(format!("Unknown flag '{flag}' for 'simcore tui'"));
            }
            pos => {
                if target.is_none() {
                    target = Some(pos.to_string());
                } else {
                    return Err(format!("Unexpected positional argument '{pos}'"));
                }
            }
        }
        i += 1;
    }

    let path_or_lab = target.unwrap_or_else(|| "lab10_cow_demand_paging".to_string());
    let cfg = SessionConfig {
        num_harts: harts.unwrap_or(4),
        dram_size: DEFAULT_DRAM_SIZE,
        enable_decode_cache: true,
        enable_difftest: difftest,
        max_snapshots: 256,
        snapshot_interval: 64,
        ..SessionConfig::default()
    };
    let mut session = SimSession::new(cfg);
    let desc = session.load_path(&path_or_lab, 3, harts)?;

    if let Some(batch_cmds) = cmds {
        let transcript = run_tui_batch(&mut session, &desc, &batch_cmds);
        print!("{transcript}");
        Ok(())
    } else {
        run_tui_interactive(&mut session, &desc)
    }
}

fn cmd_serve(args: &[String]) -> Result<(), String> {
    let mut addr = "127.0.0.1:8080".to_string();
    let mut lab: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                println!("USAGE: simcore serve [--addr 127.0.0.1:8080] [--lab <id>]");
                return Ok(());
            }
            "--addr" => {
                i += 1;
                addr = args.get(i).ok_or("--addr requires host:port")?.clone();
            }
            "--port" | "-p" => {
                i += 1;
                let p = args.get(i).ok_or("--port requires a TCP port")?;
                addr = format!("127.0.0.1:{p}");
            }
            "--lab" => {
                i += 1;
                lab = Some(args.get(i).ok_or("--lab requires a lab ID")?.clone());
            }
            other => return Err(format!("Unknown flag '{other}' for 'simcore serve'")),
        }
        i += 1;
    }

    run_studio_server_blocking(&addr, lab.as_deref())
}

fn default_elf_output_path(in_path: &str) -> String {
    let p = Path::new(in_path);
    let stem = p
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("a.out");
    match p.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => {
            parent.join(format!("{stem}.elf")).to_string_lossy().into_owned()
        }
        _ => format!("{stem}.elf"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_cli_help_flags_and_error_handling() {
        for sub in [
            "run", "cc", "asm", "disasm", "lab", "fuzz", "bench", "gdb", "tui", "serve",
        ] {
            assert!(
                run_cli_args(&[sub.to_string(), "--help".to_string()]).is_ok(),
                "'simcore {sub} --help' should return Ok"
            );
        }
        assert!(run_cli_args(&["--version".to_string()]).is_ok());
        assert!(run_cli_args(&["no_such_subcmd".to_string()]).is_err());
        assert_eq!(default_elf_output_path("dir/foo.sc"), "dir/foo.elf");
        assert_eq!(default_elf_output_path("bar.S"), "bar.elf");
    }
}
