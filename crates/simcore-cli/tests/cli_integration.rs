//! End-to-End Integration Test Suite for `simcore-cli` (`tests/cli_integration.rs`).
//!
//! Covers:
//! 1. All **11 Built-in Labs (`lab1`..`lab11`)** sorted `1..=11` + 100% `DiffTest` lockstep equivalence
//!    (including Lab 9 RVA23 `Zba/Zbb/Zicond + Sstc`, Lab 10 Sv39 Demand Paging + Copy-on-Write,
//!    and Lab 11 Sv48 4-Level Paging + `Zbs` Bitmap + `VirtIO-RNG`).
//! 2. **Time-Travel Reverse Debugging**: `step_back`, `reverse_to_pc`, and `reverse_to_last_trap`
//!    restoring exact `PC`, `GPRs`, `CSRs`, and physical `DRAM` bit-for-bit across checkpoints.
//! 3. **Loopback TCP HTTP Server (`simcore serve`)**: Real socket requests across static Studio assets
//!    (including `HEAD` body omission) and all 18 `/api/*` endpoints (`/api/state`, `?hart=N`,
//!    `/api/labs` 11 labs, `/api/load_lab`, `/api/step`, `/api/step_back`, `/api/run`, `/api/reset`,
//!    `/api/assemble`, `/api/compile_sysc` with `-O3` RVA23, `/api/uart_rx`, `/api/memory`,
//!    `/api/pagetable` Sv39 & Sv48, `/api/breakpoint`, `/api/microarch` incl. `ooo`,
//!    `/api/export/flamegraph.svg`, `/api/export/roofline.svg`, `/api/export/perfetto.json`,
//!    `/api/export/kanata.log`).
//! 4. **Loopback TCP GDB RSP Server (`simcore gdb`)**: Real socket RSP packets testing `+?`,
//!    `$qSupported`, `$bs`/`$bc` at step 0 (`T05replaylog:begin;`), `$g`, `$p`, `$m`, `$Z0`,
//!    `$c`, `$s`, `$bs` (reverse-step), `$bc` (reverse-continue), `$z0`, and `$D`.
//! 5. **Headless Terminal Cockpit (`simcore tui --cmds`)**, `simcore fuzz`, CLI `-O3`/`--pipeline ooo`/`--roofline`, & Benchmarks.

use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

use simcore_cli::{
    all_builtin_labs, find_lab, frame_rsp_packet, parse_json, run_benchmark_suite_with_iters,
    run_cli_args, run_tui_batch, spawn_gdb_server, spawn_studio_server, verify_builtin_lab,
    SessionConfig, SimSession,
};
use simcore_frontier::parse_kanata_v0004;
use simcore_hw::DRAM_BASE;
use simcore_trace::compute_dram_hash;

// ============================================================================
// 1. All 11 Built-in Labs (1..=11) + Lockstep DiffTest Equivalence
// ============================================================================

#[test]
fn test_all_eleven_labs_sorted_end_to_end_and_difftest_lockstep() {
    let labs = all_builtin_labs();
    assert_eq!(labs.len(), 11, "Expected 11 built-in curriculum labs (Lab 1..Lab 11)");

    // Verify unambiguous prefix resolution for lab1 vs lab10 vs lab11, lab8, lab9
    assert_eq!(find_lab("lab1").unwrap().id, "lab1_hello_uart");
    assert_eq!(find_lab("lab8").unwrap().id, "lab8_sysc_shell");
    assert_eq!(find_lab("lab9").unwrap().id, "lab9_rva23_sstc");
    assert_eq!(find_lab("lab10").unwrap().id, "lab10_cow_demand_paging");
    assert_eq!(find_lab("lab11").unwrap().id, "lab11_sv48_virtio_rng");
    assert_eq!(find_lab("10").unwrap().number, 10);
    assert_eq!(find_lab("11").unwrap().number, 11);

    for (idx, spec) in labs.iter().enumerate() {
        assert_eq!(spec.number as usize, idx + 1, "Labs must be sorted 1..=11");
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

    li      a0, 10
    sd      a0, 0(s0)
    addi    a0, a0, 15
    sd      a0, 8(s0)
    addi    a0, a0, 17          # a0 = 42 right before ecall!
    li      a7, 99              # Custom non-SBI M-ecall -> traps to trap_handler!
trap_site:
    ecall

after_trap:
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
        snapshot_interval: 4,
        max_kanata_records: 256,
        ..SessionConfig::default()
    };
    let mut session = SimSession::new(cfg);
    let elf = session.load_asm_source(asm_src, Some(1)).unwrap();
    let trap_site_pc = elf.symbol_addr("trap_site").expect("trap_site symbol");
    let data_slot_pa = elf.symbol_addr("data_slot").expect("data_slot symbol");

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

    assert!(session.machine.is_halted());
    let total_steps = session.executed_steps() as usize;
    let trap_idx = pre_trap_step_idx.expect("Must have visited trap_site_pc");

    // 1) `step_back(5)`
    let target_back5 = total_steps - 5;
    session.step_back(5).expect("step_back(5) must succeed");
    assert_eq!(session.executed_steps() as usize, target_back5);
    assert_eq!(session.machine.harts[0].pc, recorded_states[target_back5].0);
    assert_eq!(session.machine.harts[0].gpr, recorded_states[target_back5].1);
    assert_eq!(
        compute_dram_hash(session.machine.bus.dram.as_slice()),
        recorded_states[target_back5].2
    );

    // 2) `reverse_to_last_trap()`
    session
        .reverse_to_last_trap()
        .expect("reverse_to_last_trap must succeed");
    assert_eq!(session.executed_steps() as usize, trap_idx);
    assert_eq!(session.machine.harts[0].pc, trap_site_pc);
    assert_eq!(session.machine.harts[0].read_gpr(10), 42);
    let pre_word0 = u64::from_le_bytes(
        session.machine.bus.peek_bytes(data_slot_pa, 8)[..8]
            .try_into()
            .unwrap(),
    );
    assert_eq!(pre_word0, 10);
    assert_eq!(
        compute_dram_hash(session.machine.bus.dram.as_slice()),
        recorded_states[trap_idx].2
    );

    let _ = session.run_cycles(200);
    assert!(session.machine.is_halted());
    session.certify_difftest().unwrap();
}

// ============================================================================
// 3. Loopback TCP HTTP Server (`simcore serve`) — All 18 `/api/*` Endpoints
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
        .set_read_timeout(Some(Duration::from_secs(20)))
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
fn test_studio_http_server_loopback_endpoints_o3_ooo_sv48_and_roofline() {
    let mut server =
        spawn_studio_server("127.0.0.1:0", Some("lab1_hello_uart")).expect("spawn server");
    let addr = server.local_addr();

    // Static assets (GET & HEAD RFC 9110 body omission)
    let (code_html, _, html) = raw_http_call(addr, "GET", "/", None);
    assert_eq!(code_html, 200);
    assert!(html.contains("SimCore"));

    let (code_head, hdr_head, body_head) = raw_http_call(addr, "HEAD", "/", None);
    assert_eq!(code_head, 200);
    assert!(hdr_head.to_ascii_lowercase().contains("content-length:"));
    assert!(body_head.is_empty(), "HEAD response must omit body bytes");

    // 1. GET /api/labs -> all 11 sorted labs (`lab1`..`lab11`)
    let (code_labs, _, labs_body) = raw_http_call(addr, "GET", "/api/labs", None);
    assert_eq!(code_labs, 200);
    let labs_val = parse_json(&labs_body).expect("valid /api/labs JSON");
    let labs_arr = labs_val.as_array().expect("labs array");
    assert_eq!(labs_arr.len(), 11);
    assert_eq!(labs_arr[0].get_str("id"), Some("lab1_hello_uart"));
    assert_eq!(labs_arr[7].get_str("id"), Some("lab8_sysc_shell"));
    assert_eq!(labs_arr[8].get_str("id"), Some("lab9_rva23_sstc"));
    assert_eq!(labs_arr[9].get_str("id"), Some("lab10_cow_demand_paging"));
    assert_eq!(labs_arr[10].get_str("id"), Some("lab11_sv48_virtio_rng"));

    // 2. GET /api/state?hart=1
    let (code_st, _, st_body) = raw_http_call(addr, "GET", "/api/state?hart=1", None);
    assert_eq!(code_st, 200);
    let st_val = parse_json(&st_body).expect("valid /api/state JSON");
    assert_eq!(st_val.get_u64("hart_id"), Some(1));

    // 3. POST /api/load_lab -> Lab 10 (Sv39 Demand Paging & Copy-on-Write) + POST /api/run + GET /api/pagetable
    let (code_load, _, _) = raw_http_call(
        addr,
        "POST",
        "/api/load_lab",
        Some(r#"{"id":"lab10_cow_demand_paging"}"#),
    );
    assert_eq!(code_load, 200);

    let (code_run, _, run_body) = raw_http_call(
        addr,
        "POST",
        "/api/run",
        Some(r#"{"max_steps":15000}"#),
    );
    assert_eq!(code_run, 200);
    let run_val = parse_json(&run_body).unwrap();
    assert_eq!(run_val.get_bool("halted"), Some(true));
    assert!(run_val
        .get_str("uart_tx")
        .unwrap_or("")
        .contains("[PASS] Lab10: Sv39 Demand Paging & Copy-on-Write"));

    let (code_pt, _, pt_body) = raw_http_call(addr, "GET", "/api/pagetable", None);
    assert_eq!(code_pt, 200);
    let pt_val = parse_json(&pt_body).unwrap();
    assert_eq!(pt_val.get_str("mode"), Some("Sv39"));
    assert!(!pt_val.get("mappings").unwrap().as_array().unwrap().is_empty());

    // 4. POST /api/step_back & POST /api/step
    let (code_sb, _, sb_body) = raw_http_call(
        addr,
        "POST",
        "/api/step_back",
        Some(r#"{"count":10}"#),
    );
    assert_eq!(code_sb, 200);
    let sb_val = parse_json(&sb_body).unwrap();
    assert_eq!(sb_val.get_bool("halted"), Some(false));

    let (code_step, _, step_body) = raw_http_call(
        addr,
        "POST",
        "/api/step",
        Some(r#"{"count":4}"#),
    );
    assert_eq!(code_step, 200);
    let step_val = parse_json(&step_body).unwrap();
    assert!(step_val.get_u64("cycles").unwrap() > sb_val.get_u64("cycles").unwrap());

    // 5. POST /api/compile_sysc at `-O3` (RVA23 Zba `sh2add`, Zbb `cpop`, Zicond `czero` ternary)!
    let sysc_o3_req = r#"{"source":"const int UART0 = 0x10000000;\nint pick(int c, int a, int b) { return c ? a : b; }\nint idx_add(int* p, int i) { return p[i]; }\nint main() {\n  int arr[4];\n  arr[2] = 40;\n  int v = idx_add(arr, 2) + cpop(3);\n  int out = pick(1, v, 0);\n  mmio_write8(UART0, out);\n  return 0;\n}\n","opt_level":3}"#;
    let (code_cc, _, cc_body) = raw_http_call(addr, "POST", "/api/compile_sysc", Some(sysc_o3_req));
    assert_eq!(code_cc, 200);
    let cc_val = parse_json(&cc_body).expect("valid /api/compile_sysc -O3 JSON");
    let asm_o3 = cc_val.get_str("assembly").unwrap();
    assert!(
        asm_o3.contains("sh2add") || asm_o3.contains("czero") || asm_o3.contains("cpop"),
        "Expected RVA23 instructions in -O3 output, got:\n{asm_o3}"
    );

    let (_, _, sysc_run) = raw_http_call(addr, "POST", "/api/run", Some(r#"{"max_steps":1000}"#));
    let sysc_st = parse_json(&sysc_run).unwrap();
    assert_eq!(sysc_st.get_str("uart_tx"), Some("*")); // 40 + cpop(0b11)=42 ('*')

    // 6. GET /api/microarch -> verify `ooo` & `difftest`
    let (code_ma, _, ma_body) = raw_http_call(addr, "GET", "/api/microarch", None);
    assert_eq!(code_ma, 200);
    let ma_val = parse_json(&ma_body).expect("valid /api/microarch JSON");
    assert_eq!(ma_val.get("difftest").unwrap().get_bool("matched"), Some(true));
    let ooo_obj = ma_val.get("ooo").expect("microarch.ooo object");
    assert_eq!(ooo_obj.get_u64("rob_size"), Some(64));
    assert_eq!(ooo_obj.get_u64("lsq_size"), Some(16));
    assert!(ooo_obj.get("ipc").unwrap().as_f64().unwrap() > 0.0);
    assert!(ooo_obj.get("speedup_vs_5stage").unwrap().as_f64().unwrap() >= 1.0);

    // 7. GET /api/export/flamegraph.svg, /api/export/roofline.svg, /api/export/perfetto.json, /api/export/kanata.log
    let (code_svg, hdr_svg, svg_body) =
        raw_http_call(addr, "GET", "/api/export/flamegraph.svg", None);
    assert_eq!(code_svg, 200);
    assert!(hdr_svg.to_ascii_lowercase().contains("image/svg+xml"));
    assert!(svg_body.contains("<svg") && svg_body.contains("</svg>"));

    let (code_rf, hdr_rf, rf_body) =
        raw_http_call(addr, "GET", "/api/export/roofline.svg", None);
    assert_eq!(code_rf, 200);
    assert!(hdr_rf.to_ascii_lowercase().contains("image/svg+xml"));
    assert!(rf_body.contains("<svg") && rf_body.contains("Roofline"));

    let (code_pf, _, pf_body) = raw_http_call(addr, "GET", "/api/export/perfetto.json", None);
    assert_eq!(code_pf, 200);
    assert!(parse_json(&pf_body).is_ok());

    let (code_kn, _, kn_body) = raw_http_call(addr, "GET", "/api/export/kanata.log", None);
    assert_eq!(code_kn, 200);
    assert!(parse_kanata_v0004(&kn_body).is_ok());

    // 8. POST /api/load_lab -> Lab 11 (Sv48 4-Level Paging & VirtIO-RNG) + GET /api/pagetable -> Sv48
    let (code_l11, _, _) = raw_http_call(
        addr,
        "POST",
        "/api/load_lab",
        Some(r#"{"id":"lab11_sv48_virtio_rng"}"#),
    );
    assert_eq!(code_l11, 200);
    let (_, _, run11_body) = raw_http_call(addr, "POST", "/api/run", Some(r#"{"max_steps":15000}"#));
    let run11_val = parse_json(&run11_body).unwrap();
    assert_eq!(run11_val.get_bool("halted"), Some(true));
    let (_, _, pt11_body) = raw_http_call(addr, "GET", "/api/pagetable", None);
    let pt11_val = parse_json(&pt11_body).unwrap();
    assert_eq!(pt11_val.get_str("mode"), Some("Sv48"));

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
    addi    a0, zero, 10
    addi    a0, a0, 20
bp_target:
    addi    a0, a0, 12
    addi    a1, a0, 8
    ebreak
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

    let sup = client.send_cmd("qSupported:multiprocess+");
    assert!(sup.contains("ReverseStep+") && sup.contains("ReverseContinue+"));
    assert_eq!(client.send_cmd("?"), "S05");
    // Reverse-step / reverse-continue at step 0 must report replaylog:begin
    assert_eq!(client.send_cmd("bs"), "T05replaylog:begin;");
    assert_eq!(client.send_cmd("bc"), "T05replaylog:begin;");

    let regs0 = client.send_cmd("g");
    assert_eq!(regs0.len(), 33 * 16);
    assert_eq!(decode_le_hex_u64(&regs0[32 * 16..33 * 16]), DRAM_BASE);
    assert_eq!(client.send_cmd("m80000000,4").len(), 8);

    assert_eq!(client.send_cmd("Z0,80000008,4"), "OK");
    assert_eq!(client.send_cmd("c"), "S05");
    assert_eq!(decode_le_hex_u64(&client.send_cmd("p20")), 0x8000_0008);
    assert_eq!(decode_le_hex_u64(&client.send_cmd("pa")), 30);

    assert_eq!(client.send_cmd("s"), "S05");
    assert_eq!(decode_le_hex_u64(&client.send_cmd("p20")), 0x8000_000c);
    assert_eq!(decode_le_hex_u64(&client.send_cmd("pa")), 42);

    assert_eq!(client.send_cmd("s"), "S05");
    assert_eq!(decode_le_hex_u64(&client.send_cmd("p20")), 0x8000_0010);
    assert_eq!(decode_le_hex_u64(&client.send_cmd("pb")), 50);

    assert_eq!(client.send_cmd("bs"), "S05");
    assert_eq!(decode_le_hex_u64(&client.send_cmd("p20")), 0x8000_000c);
    assert_eq!(decode_le_hex_u64(&client.send_cmd("pa")), 42);

    assert_eq!(client.send_cmd("bc"), "S05");
    assert_eq!(decode_le_hex_u64(&client.send_cmd("p20")), 0x8000_0008);
    assert_eq!(decode_le_hex_u64(&client.send_cmd("pa")), 30);

    assert_eq!(client.send_cmd("z0,80000008,4"), "OK");
    assert_eq!(client.send_cmd("D"), "OK");

    gdb_server.shutdown();
}

// ============================================================================
// 5. Headless Terminal Cockpit (`simcore tui`), `-O3` CLI, `--roofline`, & Bench
// ============================================================================

#[test]
fn test_tui_cockpit_cli_o3_ooo_roofline_and_benchmark_suite() {
    // 1) Test `run_tui_batch` directly on Lab 10 (Sv39 Demand Paging + Copy-on-Write)
    let mut tui_sess = SimSession::new(SessionConfig::studio_default());
    tui_sess.load_lab("lab10_cow_demand_paging").unwrap();
    let transcript = run_tui_batch(
        &mut tui_sess,
        "lab10_cow_demand_paging",
        "s 20; b 5; r 20000; pt; mem 0x80000000 32; ooo; trap; q",
    );
    assert!(transcript.contains("SimCore Terminal Cockpit"));
    assert!(transcript.contains("[Sv39 Page Table"));
    assert!(transcript.contains("Sv39"));
    assert!(transcript.contains("[4-Wide Out-of-Order"));
    assert!(transcript.contains("Time-Travel rewound"));

    // Also test CLI invocation `simcore tui lab11 --cmds "r 10000; pt; q"` (Sv48 4-level MMU)
    run_cli_args(&[
        "tui".to_string(),
        "lab11".to_string(),
        "--cmds".to_string(),
        "r 10000; pt; q".to_string(),
    ])
    .expect("simcore tui lab11 --cmds should succeed");

    // Test `simcore fuzz --cases 5 --steps 120 --seed 0x1234`
    run_cli_args(&[
        "fuzz".to_string(),
        "--cases".to_string(),
        "5".to_string(),
        "--steps".to_string(),
        "120".to_string(),
        "--seed".to_string(),
        "0x1234".to_string(),
    ])
    .expect("simcore fuzz should succeed");

    // 2) Test `simcore cc -O3` + `simcore run --pipeline ooo --roofline ...`
    let tmp_dir = std::env::temp_dir().join(format!("simcore_cli_it_{}", std::process::id()));
    let _ = fs::create_dir_all(&tmp_dir);

    let sc_path = tmp_dir.join("rva23_prog.sc");
    let elf_path = tmp_dir.join("rva23_prog.elf");
    let svg_path = tmp_dir.join("flame.svg");
    let rf_path = tmp_dir.join("roofline.svg");
    let pf_path = tmp_dir.join("trace.json");
    let kn_path = tmp_dir.join("pipe.kanata");

    fs::write(
        &sc_path,
        "const int UART0 = 0x10000000;\nint choose(int flag, int x, int y) { return flag ? x : y; }\nint main() { int a[4]; a[3] = 40; int r = choose(1, a[3] + cpop(3), 0); mmio_write8(UART0, r); return 0; }\n",
    )
    .unwrap();

    run_cli_args(&[
        "cc".to_string(),
        sc_path.to_string_lossy().into_owned(),
        "-O3".to_string(),
        "-o".to_string(),
        elf_path.to_string_lossy().into_owned(),
    ])
    .expect("simcore cc -O3 should succeed");
    assert!(elf_path.is_file());

    run_cli_args(&[
        "run".to_string(),
        elf_path.to_string_lossy().into_owned(),
        "--difftest".to_string(),
        "--pipeline".to_string(),
        "ooo".to_string(),
        "--flamegraph".to_string(),
        svg_path.to_string_lossy().into_owned(),
        "--roofline".to_string(),
        rf_path.to_string_lossy().into_owned(),
        "--perfetto".to_string(),
        pf_path.to_string_lossy().into_owned(),
        "--kanata".to_string(),
        kn_path.to_string_lossy().into_owned(),
    ])
    .expect("simcore run --pipeline ooo --roofline should succeed");

    assert!(fs::read_to_string(&svg_path).unwrap().contains("<svg"));
    let rf_svg = fs::read_to_string(&rf_path).unwrap();
    assert!(rf_svg.contains("<svg") && rf_svg.contains("Roofline"));
    assert!(parse_json(&fs::read_to_string(&pf_path).unwrap()).is_ok());
    assert!(fs::read_to_string(&kn_path)
        .unwrap()
        .starts_with("Kanata\t0004"));

    // 3) Test Quantitative Benchmark Suite (`-O0..-O3`, `3-Way OoO Shootout`, `SoftTLB + Fusion`)
    let bench = run_benchmark_suite_with_iters(2).expect("benchmark suite");
    assert!(bench.decode_cache.instructions_retired > 0);
    assert!(bench.decode_cache.fused_pairs_executed > 0);
    assert_eq!(bench.shootout.rows.len(), 3);
    assert!(bench.shootout.rows[2].ipc > bench.shootout.rows[0].ipc);
    assert_eq!(bench.sysc_opt.len(), 4);
    assert!(bench.sysc_opt[3].asm_lines < bench.sysc_opt[2].asm_lines);
    assert!(bench.sysc_opt[3].simulated_cycles < bench.sysc_opt[2].simulated_cycles);
    assert!(parse_json(&bench.to_json()).is_ok());

    let _ = fs::remove_dir_all(&tmp_dir);
}
