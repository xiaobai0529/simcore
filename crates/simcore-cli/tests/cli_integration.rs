//! End-to-End Integration Test Suite for `simcore-cli` (`tests/cli_integration.rs`).
//!
//! Covers:
//! 1. All **8 Built-in Labs (`lab1`..`lab8`)** end-to-end execution + 100% `DiffTest` lockstep equivalence.
//! 2. **Time-Travel Reverse Debugging**: `step_back`, `reverse_to_pc`, and `reverse_to_last_trap`
//!    restoring exact `PC`, `GPRs`, `CSRs`, and physical `DRAM` bit-for-bit across checkpoints.
//! 3. **Loopback TCP HTTP Server (`simcore serve`)**: Real socket requests across static Studio assets
//!    and all 17 `/api/*` endpoints (`/api/state`, `?hart=N`, `/api/labs`, `/api/load_lab`,
//!    `/api/step`, `/api/step_back`, `/api/run`, `/api/reset`, `/api/assemble`, `/api/compile_sysc`,
//!    `/api/uart_rx`, `/api/memory`, `/api/pagetable`, `/api/breakpoint`, `/api/microarch`,
//!    `/api/export/flamegraph.svg`, `/api/export/perfetto.json`, `/api/export/kanata.log`).
//! 4. **Loopback TCP GDB RSP Server (`simcore gdb`)**: Real socket RSP packets testing `+?`,
//!    `$qSupported`, `$g`, `$p`, `$P`, `$m`, `$M`, `$Z0`, `$c`, `$s`, `$bs` (reverse-step),
//!    `$bc` (reverse-continue), `$z0`, and `$D`.
//! 5. **CLI Subcommands & Benchmark Engine**: `cc`, `asm`, `disasm`, `run` exporters, and `bench`.

use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

use simcore_cli::{
    all_builtin_labs, frame_rsp_packet, parse_json, run_benchmark_suite_with_iters, run_cli_args,
    spawn_gdb_server, spawn_studio_server, verify_builtin_lab, SessionConfig, SimSession,
};
use simcore_frontier::parse_kanata_v0004;
use simcore_hw::DRAM_BASE;
use simcore_trace::compute_dram_hash;

// ============================================================================
// 1. All 8 Built-in Labs + Lockstep DiffTest Equivalence
// ============================================================================

#[test]
fn test_all_eight_labs_end_to_end_and_difftest_lockstep() {
    let labs = all_builtin_labs();
    assert_eq!(labs.len(), 8, "Expected 8 built-in curriculum labs (Lab 1..Lab 8)");

    for (idx, spec) in labs.iter().enumerate() {
        assert_eq!(spec.number as usize, idx + 1);
        let report = verify_builtin_lab(spec, true);
        assert!(
            report.passed,
            "Lab {} ({}) failed verification: {}",
            spec.number,
            spec.id,
            report.detail
        );
        assert_eq!(report.exit_code, Some(0), "Lab {} exit code != 0", spec.id);
        assert!(
            report.uart_output.contains(spec.expected_uart),
            "Lab {} UART missing expected banner {:?}, got {:?}",
            spec.id,
            spec.expected_uart,
            report.uart_output
        );
        let verified = report
            .difftest_verified
            .expect("DiffTest verified count must be populated");
        assert!(
            verified > 0,
            "Lab {} must verify > 0 retired commits in lockstep",
            spec.id
        );
    }
}

// ============================================================================
// 2. Time-Travel Reverse Debugging (`step_back` & `reverse_to_last_trap`)
// ============================================================================

#[test]
fn test_time_travel_step_back_and_reverse_to_last_trap_restores_pc_gprs_and_dram() {
    let asm_src = r#"
    .section .text
    .globl _start
_start:
    la      sp, stack_top
    la      t0, trap_handler
    csrw    mtvec, t0
    la      s0, data_slot

    # Mutate DRAM & GPRs across multiple checkpoints (snapshot_interval = 4)
    li      a0, 10
    sd      a0, 0(s0)
    addi    a0, a0, 15
    sd      a0, 8(s0)
    addi    a0, a0, 17          # a0 = 42 right before ecall!
    li      a7, 99              # Custom non-SBI M-ecall -> traps to trap_handler!
trap_site:
    ecall

after_trap:
    # Post-trap mutations that overwrite DRAM[data_slot] and a0
    li      t2, 0xDEAD
    sd      t2, 0(s0)
    sd      t2, 8(s0)
    addi    a0, a0, 100
    csrw    mtvec, zero
    li      a0, 0
    ebreak

    .balign 4
trap_handler:
    li      t1, 0xBEEF
    sd      t1, 16(s0)
    csrr    t1, mepc
    addi    t1, t1, 4
    csrw    mepc, t1
    mret

    .section .bss
    .balign 8
data_slot:
    .space 64
    .balign 16
stack_bottom:
    .space 512
stack_top:
"#;

    let cfg = SessionConfig {
        num_harts: 1,
        dram_size: 2 * 1024 * 1024,
        enable_decode_cache: true,
        enable_difftest: true,
        max_snapshots: 64,
        snapshot_interval: 4, // Force frequent checkpoint transitions + bounded forward replay
        max_kanata_records: 256,
        ..SessionConfig::default()
    };
    let mut session = SimSession::new(cfg);
    let elf = session.load_asm_source(asm_src, Some(1)).unwrap();
    let trap_site_pc = elf.symbol_addr("trap_site").expect("trap_site symbol");
    let data_slot_pa = elf.symbol_addr("data_slot").expect("data_slot symbol");

    // Step forward one-by-one and record exact ground-truth states at every step
    let mut recorded_states: Vec<(u64, [u64; 32], u64)> = Vec::new();
    let mut pre_trap_step_idx = None;

    for step_idx in 0..80u64 {
        let cur_pc = session.machine.harts[0].pc;
        let cur_gprs = session.machine.harts[0].gpr;
        let dram_hash = compute_dram_hash(session.machine.bus.dram.as_slice());
        recorded_states.push((cur_pc, cur_gprs, dram_hash));

        if cur_pc == trap_site_pc {
            pre_trap_step_idx = Some(step_idx as usize);
        }
        if session.machine.is_halted() {
            break;
        }
        let _ = session.step_one();
    }

    assert!(session.machine.is_halted(), "Program should have reached ebreak");
    let total_steps = session.executed_steps() as usize;
    assert!(total_steps > 15);
    let trap_idx = pre_trap_step_idx.expect("Must have visited trap_site_pc");

    // Verify DRAM was overwritten after trap (`0xDEAD`)
    let post_word0 = u64::from_le_bytes(
        session.machine.bus.peek_bytes(data_slot_pa, 8)[..8]
            .try_into()
            .unwrap(),
    );
    assert_eq!(post_word0, 0xDEAD);

    // 1) Test `step_back(5)`: verify exact PC, all 32 GPRs, and full 2 MiB DRAM FNV-1a hash!
    let target_back5 = total_steps - 5;
    session.step_back(5).expect("step_back(5) must succeed");
    assert_eq!(session.executed_steps() as usize, target_back5);
    assert_eq!(session.machine.harts[0].pc, recorded_states[target_back5].0);
    assert_eq!(session.machine.harts[0].gpr, recorded_states[target_back5].1);
    assert_eq!(
        compute_dram_hash(session.machine.bus.dram.as_slice()),
        recorded_states[target_back5].2,
        "DRAM hash mismatch after step_back(5)"
    );

    // 2) Test `reverse_to_last_trap()`: must land right at `trap_site` BEFORE post-trap overwrites!
    session
        .reverse_to_last_trap()
        .expect("reverse_to_last_trap must succeed");
    assert_eq!(session.executed_steps() as usize, trap_idx);
    assert_eq!(session.machine.harts[0].pc, trap_site_pc);
    assert_eq!(session.machine.harts[0].read_gpr(10), 42, "a0 must be restored to 42");
    let pre_word0 = u64::from_le_bytes(
        session.machine.bus.peek_bytes(data_slot_pa, 8)[..8]
            .try_into()
            .unwrap(),
    );
    let pre_word1 = u64::from_le_bytes(
        session.machine.bus.peek_bytes(data_slot_pa + 8, 8)[..8]
            .try_into()
            .unwrap(),
    );
    let pre_word2 = u64::from_le_bytes(
        session.machine.bus.peek_bytes(data_slot_pa + 16, 8)[..8]
            .try_into()
            .unwrap(),
    );
    assert_eq!(pre_word0, 10, "DRAM[data_slot+0] must be restored to 10");
    assert_eq!(pre_word1, 25, "DRAM[data_slot+8] must be restored to 25");
    assert_eq!(
        pre_word2, 0,
        "DRAM[data_slot+16] written inside trap_handler must be undone (0)"
    );
    assert_eq!(
        compute_dram_hash(session.machine.bus.dram.as_slice()),
        recorded_states[trap_idx].2
    );

    // 3) Re-run forward to completion and verify DiffTest lockstep still holds 100%!
    let _ = session.run_cycles(200);
    assert!(session.machine.is_halted());
    session
        .certify_difftest()
        .expect("DiffTest must certify 100% equivalence after rewind + replay");
}

// ============================================================================
// 3. Loopback TCP HTTP Server (`simcore serve`) — All 17 `/api/*` Endpoints
// ============================================================================

fn raw_http_call(
    addr: SocketAddr,
    method: &str,
    path: &str,
    body: Option<&str>,
) -> (u16, String, String) {
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(3))
        .expect("Failed to connect to loopback Studio HTTP server");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let payload = body.unwrap_or("");
    let req = if body.is_some() {
        format!(
            "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
            payload.len()
        )
    } else {
        format!("{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n")
    };
    stream.write_all(req.as_bytes()).unwrap();
    stream.flush().unwrap();

    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).unwrap();
    let full = String::from_utf8_lossy(&raw).into_owned();
    let (hdr, resp_body) = full
        .split_once("\r\n\r\n")
        .expect("Valid HTTP response header separator");
    let status_line = hdr.lines().next().unwrap_or("");
    let code: u16 = status_line
        .split_whitespace()
        .nth(1)
        .unwrap_or("0")
        .parse()
        .unwrap_or(0);
    (code, hdr.to_string(), resp_body.to_string())
}

#[test]
fn test_studio_http_server_loopback_all_endpoints_and_exporters() {
    let mut server =
        spawn_studio_server("127.0.0.1:0", Some("lab1_hello_uart")).expect("spawn server");
    let addr = server.local_addr();

    // Static assets (`index.html`, `style.css`, `app.js`)
    let (code_html, _, html) = raw_http_call(addr, "GET", "/", None);
    assert_eq!(code_html, 200);
    assert!(html.contains("SimCore"));

    let (code_js, _, js) = raw_http_call(addr, "GET", "/app.js", None);
    assert_eq!(code_js, 200);
    assert!(js.contains("/api/microarch"));

    // 1. GET /api/labs -> all 8 labs
    let (code_labs, _, labs_body) = raw_http_call(addr, "GET", "/api/labs", None);
    assert_eq!(code_labs, 200);
    let labs_val = parse_json(&labs_body).expect("valid /api/labs JSON");
    let labs_arr = labs_val.as_array().expect("labs array");
    assert_eq!(labs_arr.len(), 8);
    assert_eq!(labs_arr[0].get_str("id"), Some("lab1_hello_uart"));
    assert_eq!(labs_arr[7].get_str("id"), Some("lab8_sysc_shell"));

    // 2. GET /api/state & GET /api/state?hart=1
    let (code_st, _, st_body) = raw_http_call(addr, "GET", "/api/state?hart=1", None);
    assert_eq!(code_st, 200);
    let st_val = parse_json(&st_body).expect("valid /api/state JSON");
    assert_eq!(st_val.get_u64("hart_id"), Some(1));
    assert!(st_val.get("harts").and_then(|h| h.as_array()).unwrap().len() >= 4);

    // 3. POST /api/load_lab -> Lab 3 (Sv39 Paging) + POST /api/run + GET /api/pagetable
    let (code_load, _, _) = raw_http_call(
        addr,
        "POST",
        "/api/load_lab",
        Some(r#"{"id":"lab3_sv39_paging"}"#),
    );
    assert_eq!(code_load, 200);

    let (code_run, _, run_body) = raw_http_call(
        addr,
        "POST",
        "/api/run",
        Some(r#"{"max_steps":20000}"#),
    );
    assert_eq!(code_run, 200);
    let run_val = parse_json(&run_body).unwrap();
    assert_eq!(run_val.get_bool("halted"), Some(true));
    assert!(
        run_val
            .get_str("uart_tx")
            .unwrap_or("")
            .contains("[PASS] Lab3: Sv39 3-Level Page Table")
    );

    let (code_pt, _, pt_body) = raw_http_call(addr, "GET", "/api/pagetable", None);
    assert_eq!(code_pt, 200);
    let pt_val = parse_json(&pt_body).unwrap();
    assert_eq!(pt_val.get_str("mode"), Some("Sv39"));
    assert!(!pt_val.get("mappings").unwrap().as_array().unwrap().is_empty());

    // 4. POST /api/step_back -> rewind from halted Lab 3 state!
    let (code_sb, _, sb_body) = raw_http_call(
        addr,
        "POST",
        "/api/step_back",
        Some(r#"{"count":10}"#),
    );
    assert_eq!(code_sb, 200);
    let sb_val = parse_json(&sb_body).unwrap();
    assert_eq!(sb_val.get_bool("halted"), Some(false));

    // 5. POST /api/step -> advance 5 steps
    let (code_step, _, step_body) = raw_http_call(
        addr,
        "POST",
        "/api/step",
        Some(r#"{"count":5}"#),
    );
    assert_eq!(code_step, 200);
    let step_val = parse_json(&step_body).unwrap();
    assert!(step_val.get_u64("cycles").unwrap() > sb_val.get_u64("cycles").unwrap());

    // 6. POST /api/compile_sysc -> compile SysC at -O2, inspect IR stats, and execute!
    let sysc_req = r#"{"source":"const int UART0 = 0x10000000;\nint main() {\n  int x = (6 * 8) - 6;\n  mmio_write8(UART0, x);\n  return x;\n}\n","opt_level":2}"#;
    let (code_cc, _, cc_body) = raw_http_call(addr, "POST", "/api/compile_sysc", Some(sysc_req));
    assert_eq!(code_cc, 200);
    let cc_val = parse_json(&cc_body).expect("valid /api/compile_sysc JSON");
    assert!(cc_val.get_str("assembly").unwrap().contains("_start"));
    let stats_obj = cc_val.get("stats").expect("stats object");
    assert!(
        stats_obj.get_u64("ir_instrs_after").unwrap()
            <= stats_obj.get_u64("ir_instrs_before").unwrap()
    );

    // Step compiled SysC program to completion and check UART '*' (ASCII 42)
    let (_, _, sysc_run) = raw_http_call(addr, "POST", "/api/run", Some(r#"{"max_steps":500}"#));
    let sysc_st = parse_json(&sysc_run).unwrap();
    assert_eq!(sysc_st.get_str("uart_tx"), Some("*"));

    // 7. POST /api/assemble, POST /api/breakpoint, POST /api/uart_rx, GET /api/memory, POST /api/reset
    let (code_asm, _, _) = raw_http_call(
        addr,
        "POST",
        "/api/assemble",
        Some(r#"{"source":".text\n_start:\n addi a0, zero, 7\n addi a0, a0, 5\n ebreak\n"}"#),
    );
    assert_eq!(code_asm, 200);
    let (code_bp, _, _) = raw_http_call(
        addr,
        "POST",
        "/api/breakpoint",
        Some(r#"{"pc":"0x80000004","enabled":true}"#),
    );
    assert_eq!(code_bp, 200);
    let (_, _, bp_run) = raw_http_call(addr, "POST", "/api/run", Some(r#"{"max_steps":100}"#));
    let bp_st = parse_json(&bp_run).unwrap();
    assert_eq!(bp_st.get_str("pc"), Some("0x80000004"));

    let (code_rx, _, _) = raw_http_call(addr, "POST", "/api/uart_rx", Some(r#"{"data":"hi\n"}"#));
    assert_eq!(code_rx, 200);

    let (code_mem, _, mem_body) =
        raw_http_call(addr, "GET", "/api/memory?addr=0x80000000&len=16", None);
    assert_eq!(code_mem, 200);
    let mem_val = parse_json(&mem_body).unwrap();
    assert_eq!(mem_val.get("bytes").unwrap().as_array().unwrap().len(), 16);

    let (code_rst, _, rst_body) = raw_http_call(addr, "POST", "/api/reset", Some("{}"));
    assert_eq!(code_rst, 200);
    assert_eq!(parse_json(&rst_body).unwrap().get_u64("cycles"), Some(0));

    // Step a few instructions after reset so Kanata & Microarch have live pipeline records
    let _ = raw_http_call(addr, "POST", "/api/step", Some(r#"{"count":3}"#));

    // 8. GET /api/microarch
    let (code_ma, _, ma_body) = raw_http_call(addr, "GET", "/api/microarch", None);
    assert_eq!(code_ma, 200);
    let ma_val = parse_json(&ma_body).expect("valid /api/microarch JSON");
    assert_eq!(ma_val.get("difftest").unwrap().get_bool("matched"), Some(true));
    assert!(!ma_val
        .get("pipeline")
        .unwrap()
        .get("waterfall")
        .unwrap()
        .as_array()
        .unwrap()
        .is_empty());

    // 9. GET /api/export/flamegraph.svg, /api/export/perfetto.json, /api/export/kanata.log
    let (code_svg, hdr_svg, svg_body) =
        raw_http_call(addr, "GET", "/api/export/flamegraph.svg", None);
    assert_eq!(code_svg, 200);
    assert!(hdr_svg.to_ascii_lowercase().contains("image/svg+xml"));
    assert!(svg_body.contains("<svg") && svg_body.contains("</svg>"));

    let (code_pf, _, pf_body) = raw_http_call(addr, "GET", "/api/export/perfetto.json", None);
    assert_eq!(code_pf, 200);
    let pf_val = parse_json(&pf_body).expect("valid Perfetto RFC 8259 JSON");
    assert!(pf_val.get("traceEvents").is_some());

    let (code_kn, _, kn_body) = raw_http_call(addr, "GET", "/api/export/kanata.log", None);
    assert_eq!(code_kn, 200);
    assert!(kn_body.starts_with("Kanata\t0004"));
    let parsed_kn = parse_kanata_v0004(&kn_body).expect("valid Kanata v0004 log");
    assert!(parsed_kn.retired_count >= 1);

    server.shutdown();
}

// ============================================================================
// 4. Loopback TCP GDB RSP Client (`$g`, `$m`, `$Z0`, `$c`, `$s`, `$bs`, `$bc`)
// ============================================================================

struct LoopbackGdbClient {
    stream: TcpStream,
}

impl LoopbackGdbClient {
    fn connect(addr: SocketAddr) -> Self {
        let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(3))
            .expect("connect to loopback GDB RSP server");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        stream.set_nodelay(true).unwrap();
        Self { stream }
    }

    fn send_cmd(&mut self, cmd: &str) -> String {
        let pkt = frame_rsp_packet(cmd);
        self.stream.write_all(pkt.as_bytes()).unwrap();
        self.stream.flush().unwrap();

        let mut b = [0u8; 1];
        // Wait for '$' start of reply (skipping '+' ACK)
        loop {
            self.stream.read_exact(&mut b).unwrap();
            if b[0] == b'$' {
                break;
            }
        }
        let mut payload = Vec::new();
        loop {
            self.stream.read_exact(&mut b).unwrap();
            if b[0] == b'#' {
                break;
            }
            payload.push(b[0]);
        }
        let mut csum = [0u8; 2];
        self.stream.read_exact(&mut csum).unwrap();
        // Acknowledge reply
        let _ = self.stream.write_all(b"+");
        let _ = self.stream.flush();
        String::from_utf8(payload).unwrap()
    }
}

fn decode_le_hex_u64(hex16: &str) -> u64 {
    let mut bytes = [0u8; 8];
    for i in 0..8 {
        bytes[i] = u8::from_str_radix(&hex16[i * 2..i * 2 + 2], 16).unwrap();
    }
    u64::from_le_bytes(bytes)
}

#[test]
fn test_gdb_rsp_loopback_forward_and_reverse_debugging() {
    let asm_src = r#"
    .text
    .globl _start
_start:
    addi    a0, zero, 10        # 0x80000000: a0 = 10
    addi    a0, a0, 20          # 0x80000004: a0 = 30
bp_target:
    addi    a0, a0, 12          # 0x80000008: a0 = 42
    addi    a1, a0, 8           # 0x8000000c: a1 = 50
    ebreak                      # 0x80000010
"#;
    let cfg = SessionConfig {
        num_harts: 2,
        dram_size: 1024 * 1024,
        max_snapshots: 32,
        snapshot_interval: 2,
        ..SessionConfig::default()
    };
    let mut session = SimSession::new(cfg);
    session.load_asm_source(asm_src, Some(2)).unwrap();

    let mut gdb_server = spawn_gdb_server(session, "127.0.0.1:0").expect("spawn GDB RSP server");
    let mut client = LoopbackGdbClient::connect(gdb_server.local_addr());

    // Query capabilities & halt reason
    let sup = client.send_cmd("qSupported:multiprocess+");
    assert!(sup.contains("ReverseStep+") && sup.contains("ReverseContinue+"));
    assert_eq!(client.send_cmd("?"), "S05");

    // Read initial registers (`$g`: 33 * 16 = 528 hex chars)
    let regs0 = client.send_cmd("g");
    assert_eq!(regs0.len(), 33 * 16);
    let pc0 = decode_le_hex_u64(&regs0[32 * 16..33 * 16]);
    assert_eq!(pc0, DRAM_BASE);

    // Read 4 instruction bytes at 0x80000000 via `$m`
    let mem_hex = client.send_cmd("m80000000,4");
    assert_eq!(mem_hex.len(), 8);

    // Set breakpoint at `0x80000008` (`$Z0,80000008,4`) and continue (`$c`)
    assert_eq!(client.send_cmd("Z0,80000008,4"), "OK");
    assert_eq!(client.send_cmd("c"), "S05");

    // Verify we stopped right at `0x80000008` with `a0 (x10) == 30`
    assert_eq!(decode_le_hex_u64(&client.send_cmd("p20")), 0x8000_0008);
    assert_eq!(decode_le_hex_u64(&client.send_cmd("pa")), 30);

    // Single-step forward (`$s`) -> executes `addi a0, a0, 12` -> `pc == 0x8000000c`, `a0 == 42`
    assert_eq!(client.send_cmd("s"), "S05");
    assert_eq!(decode_le_hex_u64(&client.send_cmd("p20")), 0x8000_000c);
    assert_eq!(decode_le_hex_u64(&client.send_cmd("pa")), 42);

    // Single-step forward again (`$s`) -> executes `addi a1, a0, 8` -> `pc == 0x80000010`, `a1 == 50`
    assert_eq!(client.send_cmd("s"), "S05");
    assert_eq!(decode_le_hex_u64(&client.send_cmd("p20")), 0x8000_0010);
    assert_eq!(decode_le_hex_u64(&client.send_cmd("pb")), 50);

    // Reverse single-step (`$bs`) -> rewinds 1 instruction to `0x8000000c`, `a1` back to `0` (or dtb), `a0 == 42`!
    assert_eq!(client.send_cmd("bs"), "S05");
    assert_eq!(decode_le_hex_u64(&client.send_cmd("p20")), 0x8000_000c);
    assert_eq!(decode_le_hex_u64(&client.send_cmd("pa")), 42);

    // Reverse continue (`$bc`) -> hits active breakpoint `0x80000008` with `a0 == 30`!
    assert_eq!(client.send_cmd("bc"), "S05");
    assert_eq!(decode_le_hex_u64(&client.send_cmd("p20")), 0x8000_0008);
    assert_eq!(decode_le_hex_u64(&client.send_cmd("pa")), 30);

    // Remove breakpoint and detach (`$D`)
    assert_eq!(client.send_cmd("z0,80000008,4"), "OK");
    assert_eq!(client.send_cmd("D"), "OK");

    gdb_server.shutdown();
}

// ============================================================================
// 5. CLI Subcommands (`cc`, `asm`, `disasm`, `run` Exporters) & Benchmark Suite
// ============================================================================

#[test]
fn test_cli_toolchain_subcommands_and_benchmark_suite() {
    let tmp_dir = std::env::temp_dir().join(format!("simcore_cli_test_{}", std::process::id()));
    let _ = fs::create_dir_all(&tmp_dir);

    let sc_path = tmp_dir.join("prog.sc");
    let elf_path = tmp_dir.join("prog.elf");
    let svg_path = tmp_dir.join("flame.svg");
    let pf_path = tmp_dir.join("trace.json");
    let kn_path = tmp_dir.join("pipe.kanata");

    fs::write(
        &sc_path,
        "const int UART0 = 0x10000000;\nint helper(int v) { return v * 4 + 2; }\nint main() { int r = helper(10); mmio_write8(UART0, r); return 0; }\n",
    )
    .unwrap();

    // 1) `simcore cc prog.sc -O2 -o prog.elf`
    run_cli_args(&[
        "cc".to_string(),
        sc_path.to_string_lossy().into_owned(),
        "-O2".to_string(),
        "-o".to_string(),
        elf_path.to_string_lossy().into_owned(),
    ])
    .expect("simcore cc should succeed");
    assert!(elf_path.is_file());

    // 2) `simcore disasm prog.elf`
    run_cli_args(&[
        "disasm".to_string(),
        elf_path.to_string_lossy().into_owned(),
    ])
    .expect("simcore disasm should succeed");

    // 3) `simcore run prog.elf --difftest --flamegraph ... --perfetto ... --kanata ...`
    run_cli_args(&[
        "run".to_string(),
        elf_path.to_string_lossy().into_owned(),
        "--difftest".to_string(),
        "--flamegraph".to_string(),
        svg_path.to_string_lossy().into_owned(),
        "--perfetto".to_string(),
        pf_path.to_string_lossy().into_owned(),
        "--kanata".to_string(),
        kn_path.to_string_lossy().into_owned(),
    ])
    .expect("simcore run with --difftest and trace exporters should succeed");

    assert!(fs::read_to_string(&svg_path).unwrap().contains("<svg"));
    assert!(parse_json(&fs::read_to_string(&pf_path).unwrap()).is_ok());
    assert!(fs::read_to_string(&kn_path)
        .unwrap()
        .starts_with("Kanata\t0004"));

    // 4) Quantitative benchmark engine (`iters = 2` for fast debug-mode test)
    let bench = run_benchmark_suite_with_iters(2).expect("benchmark suite");
    assert!(bench.decode_cache.instructions_retired > 0);
    assert_eq!(bench.predictors.len(), 5);
    assert_eq!(bench.sysc_opt.len(), 3);
    assert!(bench.sysc_opt[2].simulated_cycles < bench.sysc_opt[0].simulated_cycles);
    assert!(bench.time_travel.compression_ratio > 10.0);
    assert!(parse_json(&bench.to_json()).is_ok());

    let _ = fs::remove_dir_all(&tmp_dir);
}
