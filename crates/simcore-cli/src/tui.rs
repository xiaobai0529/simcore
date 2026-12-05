//! Headless openEuler Terminal Cockpit (`tui.rs`).
//!
//! Zero-dependency ANSI multi-pane terminal debugger (`simcore tui`) designed for SSH sessions
//! on openEuler 22.03/24.03 LTS servers, cloud containers, and automated batch scripts (`--cmds`).
//! Displays Registers/CSRs, Sv39-translated Disassembly, Pipeline/4-Wide-OoO/SoftTLB telemetry,
//! Sv39/Memory summaries, and UART0 console output, with full forward and Time-Travel controls.

use std::fmt::Write as FmtWrite;
use std::io::{self, BufRead, Write as IoWrite};

use simcore_isa::REG_ABI_NAMES;

use crate::json::{fmt_addr, parse_u64_auto};
use crate::session::SimSession;

const C_RESET: &str = "\x1b[0m";
const C_BOLD: &str = "\x1b[1m";
const C_CYAN: &str = "\x1b[36m";
const C_GREEN: &str = "\x1b[32m";
const C_YELLOW: &str = "\x1b[33m";
const C_MAGENTA: &str = "\x1b[35m";
const C_DIM: &str = "\x1b[2m";

/// Renders a single snapshot frame of the SimCore ANSI Terminal Cockpit.
pub fn render_tui_dashboard(
    session: &SimSession,
    active_hart: usize,
    target_label: &str,
    status_note: &str,
) -> String {
    let mut out = String::with_capacity(4096);
    let m = &session.machine;
    let num_harts = m.harts.len().max(1);
    let hid = active_hart.min(num_harts - 1);
    let hart = &m.harts[hid];

    let run_state = if let Some(ex) = m.exit {
        format!("HALTED (code={})", ex.exit_code())
    } else if hart.wfi {
        "WFI".to_string()
    } else if !hart.started {
        "STOPPED".to_string()
    } else {
        "READY".to_string()
    };

    let dt_badge = if session.ref_machine.is_some() {
        match session.certify_difftest() {
            Ok(cert) => format!("DiffTest OK ({})", cert.verified_instructions),
            Err(_) => "DiffTest MISMATCH!".to_string(),
        }
    } else {
        "DiffTest OFF".to_string()
    };

    let _ = writeln!(
        out,
        "{C_BOLD}{C_CYAN}┌──────────────────────────────────────────────────────────────────────────────────────────────────┐{C_RESET}"
    );
    let _ = writeln!(
        out,
        "{C_BOLD}{C_CYAN}│ SimCore Terminal Cockpit{C_RESET} · {target_label}"
    );
    let _ = writeln!(
        out,
        "{C_BOLD}{C_CYAN}│{C_RESET} Hart {C_YELLOW}{hid}/{}{C_RESET} │ PC {C_GREEN}{}{C_RESET} │ Priv {C_MAGENTA}{}-Mode{C_RESET} │ Cyc {} │ Inst {} │ Step {} │ {C_BOLD}{run_state}{C_RESET} │ {dt_badge}",
        num_harts - 1,
        fmt_addr(hart.pc),
        hart.priv_mode.as_str(),
        m.cycles,
        m.total_instret,
        session.executed_steps()
    );
    let _ = writeln!(
        out,
        "{C_BOLD}{C_CYAN}├──────────────────────────────────────────────────────────────────────────────────────────────────┤{C_RESET}"
    );

    // Pane 1: General-Purpose Registers (4 per row)
    let _ = writeln!(out, "{C_BOLD}[GPRs — Hart {hid}]{C_RESET}");
    for row in 0..8usize {
        out.push_str("  ");
        for col in 0..4usize {
            let idx = row * 4 + col;
            let val = hart.read_gpr(idx as u8);
            let reg_tag = format!("x{idx:<2}/{:<4}", REG_ABI_NAMES[idx]);
            if val != 0 {
                let _ = write!(out, "{C_YELLOW}{reg_tag}{C_RESET}=0x{val:016x}  ");
            } else {
                let _ = write!(out, "{C_DIM}{reg_tag}=0x{val:016x}{C_RESET}  ");
            }
        }
        out.push('\n');
    }

    // Pane 2: Key Privileged CSRs
    let irq = m.bus.irq_state_for_hart(hid);
    let mtime = m.bus.clint.mtime();
    let csrs = hart.csrs.dump_named(irq, mtime, m.config.enable_sbi);
    let find_csr = |name: &str| -> u64 {
        csrs.iter()
            .find(|&&(n, _, _)| n == name)
            .map_or(0, |&(_, _, v)| v)
    };
    let _ = writeln!(
        out,
        "{C_BOLD}[CSRs]{C_RESET} mstatus=0x{:016x}  sstatus=0x{:016x}  satp=0x{:016x}",
        find_csr("mstatus"),
        find_csr("sstatus"),
        find_csr("satp")
    );
    let _ = writeln!(
        out,
        "       mtvec=0x{:016x}    stvec=0x{:016x}    mepc=0x{:016x}    sepc=0x{:016x}",
        find_csr("mtvec"),
        find_csr("stvec"),
        find_csr("mepc"),
        find_csr("sepc")
    );
    let _ = writeln!(
        out,
        "       mcause=0x{:016x}   scause=0x{:016x}   stimecmp=0x{:016x}",
        find_csr("mcause"),
        find_csr("scause"),
        hart.csrs.stimecmp
    );

    // Pane 3: Disassembly around active PC
    let _ = writeln!(
        out,
        "{C_BOLD}{C_CYAN}├────────────────────────────────── [Disassembly @ Hart {hid} PC] ──────────────────────────────────┤{C_RESET}"
    );
    let disasm = session.disassemble_for_hart(hid, 9);
    for line in &disasm {
        let bp_mark = if line.has_bp { "●" } else { " " };
        if line.is_pc {
            let _ = writeln!(
                out,
                "  {C_GREEN}{C_BOLD}{bp_mark}▶ {:<18} {:<12} {}{C_RESET}",
                fmt_addr(line.pc),
                line.raw_hex(),
                line.text
            );
        } else {
            let _ = writeln!(
                out,
                "  {bp_mark}  {:<18} {:<12} {}",
                fmt_addr(line.pc),
                line.raw_hex(),
                line.text
            );
        }
    }

    // Pane 4: Microarchitecture, OoO, SoftTLB/DecodeCache & Sv39 Summary Bar
    let sc_ipc = session.scalar_pipeline.stats().ipc();
    let du_ipc = session.pipeline.stats().ipc();
    let ooo_st = session.ooo.stats();
    let ooo_ipc = ooo_st.ipc();
    let dc_hit = m.decode_cache.stats.hit_rate() * 100.0;
    let fused_exec = m.decode_cache.fused_pairs_executed();
    let tage_acc = session.tage.stats().accuracy() * 100.0;
    let l1i_hit = m.bus.cache.l1i.stats.hit_rate() * 100.0;
    let l1d_hit = m.bus.cache.l1d.stats.hit_rate() * 100.0;
    let tlb_hit = m.bus.cache.tlb.stats.hit_rate() * 100.0;
    let pt_rep = m.inspect_sv39_mappings(hid);

    let _ = writeln!(
        out,
        "{C_BOLD}{C_CYAN}├────────────────────────── [Pipeline · 4-Wide OoO · SoftTLB · Sv39] ───────────────────────────┤{C_RESET}"
    );
    let _ = writeln!(
        out,
        "  IPC: 5-Stage={sc_ipc:.2} │ 2-Wide={du_ipc:.2} │ {C_GREEN}4-Wide OoO={ooo_ipc:.2}{C_RESET} (WAR/WAW Renamed={}, STLF={})",
        ooo_st.war_waw_eliminated, ooo_st.stlf_hits
    );
    let _ = writeln!(
        out,
        "  DecodeCache={dc_hit:.1}% (Fused={fused_exec}) │ TAGE={tage_acc:.1}% │ L1I={l1i_hit:.1}% L1D={l1d_hit:.1}% TLB={tlb_hit:.1}% │ MMU={} ({} maps)",
        pt_rep.mode,
        pt_rep.mappings.len()
    );

    // Pane 5: UART0 Console Output (last 4 lines)
    let _ = writeln!(
        out,
        "{C_BOLD}{C_CYAN}├─────────────────────────────────── [UART0 16550A Console] ────────────────────────────────────┤{C_RESET}"
    );
    let uart_txt = m.bus.uart.tx_string();
    if uart_txt.is_empty() {
        let _ = writeln!(out, "  {C_DIM}<no serial output yet>{C_RESET}");
    } else {
        let lines: Vec<&str> = uart_txt.lines().collect();
        let skip = lines.len().saturating_sub(4);
        for ln in &lines[skip..] {
            let _ = writeln!(out, "  {C_GREEN}{ln}{C_RESET}");
        }
    }

    let _ = writeln!(
        out,
        "{C_BOLD}{C_CYAN}└──────────────────────────────────────────────────────────────────────────────────────────────────┘{C_RESET}"
    );
    if !status_note.is_empty() {
        let _ = writeln!(out, "[tui] {status_note}");
    }
    out
}

/// Executes a single TUI command against `session`, returning `(rendered_output, should_quit)`.
pub fn execute_tui_command(
    session: &mut SimSession,
    active_hart: &mut usize,
    target_label: &str,
    raw_cmd: &str,
) -> (String, bool) {
    let trimmed = raw_cmd.trim();
    if trimmed.is_empty() {
        return (String::new(), false);
    }
    let parts: Vec<&str> = trimmed.split_whitespace().collect();
    let verb = parts[0].to_ascii_lowercase();

    match verb.as_str() {
        "q" | "quit" | "exit" => ("[tui] Session closed.\n".to_string(), true),

        "h" | "help" | "?" => {
            let mut s = String::new();
            let _ = writeln!(s, "SimCore Terminal Cockpit Commands:");
            let _ = writeln!(s, "  s [N]          Step forward N cycles (default 1)");
            let _ = writeln!(s, "  b [N]          Time-Travel step-back N steps (default 1)");
            let _ = writeln!(s, "  trap           Time-Travel rewind to pre-trap state of last trap/IRQ");
            let _ = writeln!(s, "  r [N]          Run up to N cycles (default 50000) until breakpoint/exit");
            let _ = writeln!(s, "  bp <addr>      Set hardware PC breakpoint (e.g. bp 0x80000010)");
            let _ = writeln!(s, "  delbp <addr>   Remove hardware PC breakpoint (or 'delbp all')");
            let _ = writeln!(s, "  hart <N>       Select active SMP hart (0..num_harts-1)");
            let _ = writeln!(s, "  pt             Inspect active Sv39/Sv48 virtual memory mappings");
            let _ = writeln!(s, "  mem <addr> [L] Dump L physical bytes at <addr> (default 64)");
            let _ = writeln!(s, "  ooo            Render 4-Wide OoO ROB/LSQ ASCII stage timeline");
            let _ = writeln!(s, "  reset          Reset machine and Time-Travel timeline to cycle 0");
            let _ = writeln!(s, "  q              Quit SimCore TUI");
            (s, false)
        }

        "s" | "step" => {
            let count = parts
                .get(1)
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(1)
                .max(1);
            let out = session.run_cycles(count);
            let note = format!(
                "Stepped {} cycle(s) ({} retired) -> {:?}",
                out.cycles_executed, out.instructions_retired, out.reason
            );
            (
                render_tui_dashboard(session, *active_hart, target_label, &note),
                false,
            )
        }

        "b" | "back" => {
            let count = parts
                .get(1)
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(1)
                .max(1);
            let note = match session.step_back(count) {
                Ok(plan) => format!(
                    "Time-Travel rewound {} step(s) (restored snap #{}, replayed {} steps)",
                    count, plan.snapshot_index, plan.forward_steps
                ),
                Err(e) => format!("Rewind notice: {e}"),
            };
            (
                render_tui_dashboard(session, *active_hart, target_label, &note),
                false,
            )
        }

        "trap" => {
            let note = match session.reverse_to_last_trap() {
                Ok(plan) => format!(
                    "Time-Travel rewound to pre-trap state (snap #{}, +{} steps)",
                    plan.snapshot_index, plan.forward_steps
                ),
                Err(e) => format!("No prior trap to rewind to: {e}"),
            };
            (
                render_tui_dashboard(session, *active_hart, target_label, &note),
                false,
            )
        }

        "r" | "run" | "c" => {
            let max_c = parts
                .get(1)
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(50_000)
                .max(1);
            let out = session.run_cycles(max_c);
            let note = format!(
                "Executed {} cycle(s) ({} retired) -> {:?}",
                out.cycles_executed, out.instructions_retired, out.reason
            );
            (
                render_tui_dashboard(session, *active_hart, target_label, &note),
                false,
            )
        }

        "bp" => {
            let Some(addr_s) = parts.get(1) else {
                return ("[tui] Usage: bp <hex_or_dec_addr>\n".to_string(), false);
            };
            let Some(pc) = parse_u64_auto(addr_s) else {
                return (format!("[tui] Invalid address '{addr_s}'\n"), false);
            };
            session.add_breakpoint(pc);
            (
                format!(
                    "[tui] Breakpoint added at {} (total: {})\n",
                    fmt_addr(pc),
                    session.machine.breakpoints.len()
                ),
                false,
            )
        }

        "delbp" | "rmbp" => {
            let Some(arg) = parts.get(1) else {
                return ("[tui] Usage: delbp <addr|all>\n".to_string(), false);
            };
            if arg.eq_ignore_ascii_case("all") {
                session.clear_breakpoints();
                return ("[tui] All breakpoints cleared.\n".to_string(), false);
            }
            let Some(pc) = parse_u64_auto(arg) else {
                return (format!("[tui] Invalid address '{arg}'\n"), false);
            };
            let removed = session.remove_breakpoint(pc);
            (
                format!("[tui] Breakpoint {} removed={removed}\n", fmt_addr(pc)),
                false,
            )
        }

        "hart" => {
            let Some(h_s) = parts.get(1) else {
                return ("[tui] Usage: hart <0..N>\n".to_string(), false);
            };
            let Ok(h) = h_s.parse::<usize>() else {
                return (format!("[tui] Invalid hart index '{h_s}'\n"), false);
            };
            let max_h = session.machine.harts.len().saturating_sub(1);
            *active_hart = h.min(max_h);
            let note = format!("Switched active view to Hart {}", *active_hart);
            (
                render_tui_dashboard(session, *active_hart, target_label, &note),
                false,
            )
        }

        "pt" => {
            let rep = session.machine.inspect_sv39_mappings(*active_hart);
            let mmu_title = if rep.mode == "Sv48" { "Sv48" } else { "Sv39" };
            let mut s = String::with_capacity(512);
            let _ = writeln!(
                s,
                "[{mmu_title} Page Table — Hart {} | mode={} | satp=0x{:016x} | root_ppn=0x{:x} | leaves={}]",
                rep.hart_id, rep.mode, rep.satp, rep.root_ppn, rep.leaf_pte_count
            );
            if rep.mappings.is_empty() {
                let _ = writeln!(s, "  <Bare physical addressing or no active leaf PTEs>");
            } else {
                for m in &rep.mappings {
                    let _ = writeln!(
                        s,
                        "  VA 0x{:016x} -> PA 0x{:016x} | {:>6} KiB | L{} | {}",
                        m.va_start,
                        m.pa_start,
                        m.size_kb(),
                        m.level,
                        m.flags_str
                    );
                }
            }
            (s, false)
        }

        "mem" => {
            let addr = parts
                .get(1)
                .and_then(|s| parse_u64_auto(s))
                .unwrap_or(0x8000_0000);
            let len = parts
                .get(2)
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(64)
                .clamp(1, 512);
            let bytes = session.machine.bus.peek_bytes(addr, len);
            let mut s = String::with_capacity(len * 4 + 128);
            let _ = writeln!(s, "[Physical Memory @ {} ({} bytes)]", fmt_addr(addr), len);
            for (row_idx, chunk) in bytes.chunks(16).enumerate() {
                let row_pa = addr.wrapping_add((row_idx * 16) as u64);
                let _ = write!(s, "  {row_pa:08x}: ");
                for i in 0..16 {
                    if i < chunk.len() {
                        let _ = write!(s, "{:02x} ", chunk[i]);
                    } else {
                        s.push_str("   ");
                    }
                }
                s.push_str(" |");
                for &b in chunk {
                    let ch = if (0x20..=0x7E).contains(&b) {
                        b as char
                    } else {
                        '.'
                    };
                    s.push(ch);
                }
                s.push_str("|\n");
            }
            (s, false)
        }

        "ooo" => {
            let mut s = String::new();
            let _ = writeln!(s, "[4-Wide Out-of-Order ROB=64 / PRF=96 / LSQ=16 Stage Timeline]");
            s.push_str(&session.ooo.render_ascii_ooo_timeline(12));
            if !s.ends_with('\n') {
                s.push('\n');
            }
            (s, false)
        }

        "reset" => {
            session.reset();
            (
                render_tui_dashboard(
                    session,
                    *active_hart,
                    target_label,
                    "Machine & Time-Travel timeline reset to cycle 0",
                ),
                false,
            )
        }

        other => (
            format!("[tui] Unknown command '{other}'. Type 'help' for available commands.\n"),
            false,
        ),
    }
}

/// Runs a semicolon-delimited batch command script (`--cmds "s 5; b 2; pt; q"`) deterministically,
/// returning the full rendered transcript.
pub fn run_tui_batch(session: &mut SimSession, target_label: &str, cmds: &str) -> String {
    let mut active_hart = 0usize;
    let mut transcript = render_tui_dashboard(session, active_hart, target_label, "Batch TUI started");
    for raw_cmd in cmds.split(';') {
        let trimmed = raw_cmd.trim();
        if trimmed.is_empty() {
            continue;
        }
        let _ = writeln!(transcript, "simcore-tui> {trimmed}");
        let (out, quit) = execute_tui_command(session, &mut active_hart, target_label, trimmed);
        transcript.push_str(&out);
        if quit {
            break;
        }
    }
    transcript
}

/// Runs the interactive stdin REPL for `simcore tui`.
pub fn run_tui_interactive(session: &mut SimSession, target_label: &str) -> Result<(), String> {
    let mut active_hart = 0usize;
    print!(
        "{}",
        render_tui_dashboard(
            session,
            active_hart,
            target_label,
            "Interactive mode — type 's', 'b', 'trap', 'r', 'pt', 'ooo', 'help', or 'q'"
        )
    );
    let _ = io::stdout().flush();

    let stdin = io::stdin();
    let mut last_cmd = "s".to_string();

    print!("{C_BOLD}{C_CYAN}simcore-tui>{C_RESET} ");
    let _ = io::stdout().flush();

    for line_res in stdin.lock().lines() {
        let line = line_res.map_err(|e| format!("stdin read error: {e}"))?;
        let effective = if line.trim().is_empty() {
            last_cmd.clone()
        } else {
            last_cmd = line.trim().to_string();
            last_cmd.clone()
        };
        let (out, quit) = execute_tui_command(session, &mut active_hart, target_label, &effective);
        print!("{out}");
        let _ = io::stdout().flush();
        if quit {
            break;
        }
        print!("{C_BOLD}{C_CYAN}simcore-tui>{C_RESET} ");
        let _ = io::stdout().flush();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::SessionConfig;

    #[test]
    fn test_tui_commands_bp_hart_mem_and_unknown() {
        let mut session = SimSession::new(SessionConfig {
            num_harts: 2,
            dram_size: 1024 * 1024,
            enable_difftest: false,
            ..SessionConfig::default()
        });
        session.load_lab("lab1_hello_uart").unwrap();

        let mut active_hart = 0usize;
        let (out_bp, q) = execute_tui_command(&mut session, &mut active_hart, "lab1", "bp 0x80000004");
        assert!(!q);
        assert!(out_bp.contains("0x80000004"));
        assert!(session.machine.breakpoints.contains(&0x8000_0004));

        let (out_del, _) =
            execute_tui_command(&mut session, &mut active_hart, "lab1", "delbp all");
        assert!(out_del.contains("cleared"));
        assert!(session.machine.breakpoints.is_empty());

        let (out_mem, _) =
            execute_tui_command(&mut session, &mut active_hart, "lab1", "mem 0x80000000 8");
        assert!(out_mem.contains("(8 bytes)"));

        let (out_hart, _) = execute_tui_command(&mut session, &mut active_hart, "lab1", "hart 9");
        assert_eq!(active_hart, 1);
        assert!(out_hart.contains("Hart 1"));

        let (out_unk, _) = execute_tui_command(&mut session, &mut active_hart, "lab1", "foobar");
        assert!(out_unk.contains("Unknown command"));
    }
}
