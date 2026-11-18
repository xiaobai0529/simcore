//! GDB Remote Serial Protocol (RSP) Server with Time-Travel Reverse Debugging (`gdb.rs`).
//!
//! Implements a zero-dependency TCP GDB RSP stub compatible with `riscv64-unknown-elf-gdb` and
//! `gdb-multiarch`, supporting architectural register/CSR inspection (`g`, `G`, `p`, `P`),
//! Sv39-aware memory access (`m`, `M`), hardware PC breakpoints (`Z0`/`z0`, `Z1`/`z1`),
//! multi-hart thread selection (`Hg`, `Hc`, `qfThreadInfo`), forward execution (`c`, `s`),
//! AND **Time-Travel Reverse Execution** (`bs` reverse-step & `bc` reverse-continue) powered by
//! [`simcore_trace::TimeTravelLog`].

use std::fmt::Write as FmtWrite;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use simcore_core::peek_translate_vaddr;

use crate::session::SimSession;

/// Stateful GDB RSP protocol engine bound to a [`SimSession`].
pub struct GdbStub {
    /// Underlying co-simulation session.
    pub session: SimSession,
    /// Currently selected GDB thread / RISC-V hart (`0..num_harts`).
    pub active_hart: usize,
    /// Whether `QStartNoAckMode` has been negotiated.
    pub no_ack_mode: bool,
}

/// Result of handling a single decoded GDB RSP command payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GdbReply {
    /// Unframed RSP payload (will be wrapped as `$<payload>#<checksum>`).
    pub payload: String,
    /// Whether the connection should close after sending `payload` (`D` detach or `k` kill).
    pub close_connection: bool,
}

impl GdbStub {
    /// Wraps `session` in a new [`GdbStub`].
    pub fn new(session: SimSession) -> Self {
        Self {
            session,
            active_hart: 0,
            no_ack_mode: false,
        }
    }

    /// Processes a single RSP command payload (without leading `$` or trailing `#XX`).
    pub fn handle_command(&mut self, cmd: &str) -> GdbReply {
        let mut close_connection = false;
        let payload = if cmd == "?" {
            "S05".to_string()
        } else if cmd.starts_with("qSupported") {
            "PacketSize=4096;swbreak+;hwbreak+;ReverseStep+;ReverseContinue+;QStartNoAckMode+"
                .to_string()
        } else if cmd == "QStartNoAckMode" {
            self.no_ack_mode = true;
            "OK".to_string()
        } else if cmd == "qAttached" {
            "1".to_string()
        } else if cmd == "qC" {
            format!("QC{:02x}", self.active_hart + 1)
        } else if cmd == "qfThreadInfo" {
            let mut s = String::from("m");
            for idx in 0..self.session.machine.harts.len().max(1) {
                if idx > 0 {
                    s.push(',');
                }
                let _ = write!(s, "{:x}", idx + 1);
            }
            s
        } else if cmd == "qsThreadInfo" {
            "l".to_string()
        } else if let Some(rest) = cmd.strip_prefix('T') {
            match parse_tid(rest) {
                Some(h) if h < self.session.machine.harts.len() => "OK".to_string(),
                _ => "E01".to_string(),
            }
        } else if let Some(rest) = cmd.strip_prefix("Hg").or_else(|| cmd.strip_prefix("Hc")) {
            if let Some(h) = parse_tid(rest) {
                let max_idx = self.session.machine.harts.len().saturating_sub(1);
                self.active_hart = h.min(max_idx);
            }
            "OK".to_string()
        } else if cmd == "vCont?" {
            "vCont;c;C;s;S".to_string()
        } else if cmd.starts_with("vCont;s") || cmd.starts_with("vCont;S") {
            self.exec_single_step();
            "S05".to_string()
        } else if cmd.starts_with("vCont;c") || cmd.starts_with("vCont;C") {
            let _ = self.session.run_cycles(2_000_000);
            "S05".to_string()
        } else if cmd == "g" {
            self.read_all_gprs_hex()
        } else if let Some(hex_data) = cmd.strip_prefix('G') {
            self.write_all_gprs_hex(hex_data)
        } else if let Some(reg_hex) = cmd.strip_prefix('p') {
            self.read_single_reg_hex(reg_hex)
        } else if let Some(rest) = cmd.strip_prefix('P') {
            self.write_single_reg_hex(rest)
        } else if let Some(rest) = cmd.strip_prefix('m') {
            self.read_memory_hex(rest)
        } else if let Some(rest) = cmd.strip_prefix('M') {
            self.write_memory_hex(rest)
        } else if let Some(rest) = cmd.strip_prefix("Z0,").or_else(|| cmd.strip_prefix("Z1,")) {
            match parse_bp_addr(rest) {
                Some(addr) => {
                    self.session.add_breakpoint(addr);
                    "OK".to_string()
                }
                None => "E02".to_string(),
            }
        } else if let Some(rest) = cmd.strip_prefix("z0,").or_else(|| cmd.strip_prefix("z1,")) {
            match parse_bp_addr(rest) {
                Some(addr) => {
                    self.session.remove_breakpoint(addr);
                    "OK".to_string()
                }
                None => "E02".to_string(),
            }
        } else if cmd == "bs" {
            if self.session.executed_steps() == 0 {
                "T05replaylog:begin;".to_string()
            } else {
                let _ = self.session.step_back(1);
                "S05".to_string()
            }
        } else if cmd == "bc" {
            if self.session.executed_steps() == 0 {
                "T05replaylog:begin;".to_string()
            } else {
                self.exec_reverse_continue();
                "S05".to_string()
            }
        } else if let Some(rest) = cmd.strip_prefix('s') {
            if !rest.is_empty() {
                if let Ok(new_pc) = u64::from_str_radix(rest, 16) {
                    self.set_active_pc(new_pc);
                }
            }
            self.exec_single_step();
            "S05".to_string()
        } else if let Some(rest) = cmd.strip_prefix('c') {
            if !rest.is_empty() {
                if let Ok(new_pc) = u64::from_str_radix(rest, 16) {
                    self.set_active_pc(new_pc);
                }
            }
            let _ = self.session.run_cycles(2_000_000);
            "S05".to_string()
        } else if cmd == "D" {
            close_connection = true;
            "OK".to_string()
        } else if cmd == "k" {
            close_connection = true;
            String::new()
        } else {
            // Standard GDB RSP empty response for unsupported optional queries
            String::new()
        };

        GdbReply {
            payload,
            close_connection,
        }
    }

    fn set_active_pc(&mut self, new_pc: u64) {
        let h = self.active_hart.min(self.session.machine.harts.len() - 1);
        self.session.machine.harts[h].pc = new_pc & !1;
        self.session.machine.harts[h].block_cursor = None;
        if let Some(ref mut rm) = self.session.ref_machine {
            rm.harts[h].pc = new_pc & !1;
            rm.harts[h].block_cursor = None;
        }
    }

    fn exec_single_step(&mut self) {
        let first = self.session.step_one();
        if first.breakpoint_hit.is_some() {
            // Step past a breakpoint sitting on the current PC
            let _ = self.session.step_one();
        }
    }

    fn exec_reverse_continue(&mut self) {
        let mut best_plan = None;
        let mut best_target = 0u64;
        let bps: Vec<u64> = self.session.machine.breakpoints.iter().copied().collect();
        for bp in bps {
            if let Some(plan) = self.session.time_travel.reverse_to_pc(bp) {
                let target = plan.snapshot_instret + plan.forward_steps;
                if best_plan.is_none() || target > best_target {
                    best_target = target;
                    best_plan = Some(plan);
                }
            }
        }
        if let Some(plan) = best_plan {
            let _ = self.session.execute_rewind_plan(plan);
        } else if self.session.reverse_to_last_trap().is_err() {
            let cur = self.session.executed_steps();
            if cur > 0 {
                let _ = self.session.step_back(cur);
            }
        }
    }

    fn read_all_gprs_hex(&self) -> String {
        let h_idx = self.active_hart.min(self.session.machine.harts.len() - 1);
        let hart = &self.session.machine.harts[h_idx];
        let mut out = String::with_capacity(33 * 16);
        for i in 0..32u8 {
            encode_u64_le_hex(hart.read_gpr(i), &mut out);
        }
        encode_u64_le_hex(hart.pc, &mut out);
        out
    }

    fn write_all_gprs_hex(&mut self, hex_data: &str) -> String {
        let Some(bytes) = decode_hex_bytes(hex_data) else {
            return "E01".to_string();
        };
        if bytes.len() < 32 * 8 {
            return "E01".to_string();
        }
        let h_idx = self.active_hart.min(self.session.machine.harts.len() - 1);
        for i in 0..32usize {
            let val = read_le_u64(&bytes[i * 8..i * 8 + 8]);
            self.session.machine.harts[h_idx].write_gpr(i as u8, val);
            if let Some(ref mut rm) = self.session.ref_machine {
                rm.harts[h_idx].write_gpr(i as u8, val);
            }
        }
        if bytes.len() >= 33 * 8 {
            let pc = read_le_u64(&bytes[32 * 8..33 * 8]);
            self.set_active_pc(pc);
        }
        "OK".to_string()
    }

    fn read_single_reg_hex(&self, reg_hex: &str) -> String {
        let Ok(reg_num) = usize::from_str_radix(reg_hex.trim(), 16) else {
            return "E01".to_string();
        };
        let h_idx = self.active_hart.min(self.session.machine.harts.len() - 1);
        let hart = &self.session.machine.harts[h_idx];
        let val = if reg_num < 32 {
            hart.read_gpr(reg_num as u8)
        } else if reg_num == 32 {
            hart.pc
        } else if reg_num == 33 {
            hart.priv_mode.as_u8() as u64
        } else if reg_num >= 0x41 && reg_num < 0x41 + 0x1000 {
            let csr_addr = (reg_num - 0x41) as u16;
            let irq = self.session.machine.bus.irq_state_for_hart(h_idx);
            let mtime = self.session.machine.bus.clint.mtime();
            let sbi = self.session.machine.config.enable_sbi;
            match hart.csrs.peek(csr_addr, irq, mtime, sbi) {
                Some(v) => v,
                None => return "E02".to_string(),
            }
        } else {
            return "E02".to_string();
        };

        let mut out = String::with_capacity(16);
        encode_u64_le_hex(val, &mut out);
        out
    }

    fn write_single_reg_hex(&mut self, rest: &str) -> String {
        let Some((reg_hex, val_hex)) = rest.split_once('=') else {
            return "E01".to_string();
        };
        let Ok(reg_num) = usize::from_str_radix(reg_hex.trim(), 16) else {
            return "E01".to_string();
        };
        let Some(bytes) = decode_hex_bytes(val_hex.trim()) else {
            return "E01".to_string();
        };
        let mut padded = [0u8; 8];
        let copy_len = bytes.len().min(8);
        padded[..copy_len].copy_from_slice(&bytes[..copy_len]);
        let val = u64::from_le_bytes(padded);

        let h_idx = self.active_hart.min(self.session.machine.harts.len() - 1);
        if reg_num < 32 {
            self.session.machine.harts[h_idx].write_gpr(reg_num as u8, val);
            if let Some(ref mut rm) = self.session.ref_machine {
                rm.harts[h_idx].write_gpr(reg_num as u8, val);
            }
            "OK".to_string()
        } else if reg_num == 32 {
            self.set_active_pc(val);
            "OK".to_string()
        } else if reg_num >= 0x41 && reg_num < 0x41 + 0x1000 {
            let csr_addr = (reg_num - 0x41) as u16;
            let mtime = self.session.machine.bus.clint.mtime();
            let _ = self.session.machine.harts[h_idx]
                .csrs
                .write_unchecked(csr_addr, val, mtime);
            if let Some(ref mut rm) = self.session.ref_machine {
                let _ = rm.harts[h_idx].csrs.write_unchecked(csr_addr, val, mtime);
            }
            "OK".to_string()
        } else {
            "E02".to_string()
        }
    }

    fn translate_debug_addr(&self, vaddr: u64) -> u64 {
        let h_idx = self.active_hart.min(self.session.machine.harts.len() - 1);
        let hart = &self.session.machine.harts[h_idx];
        peek_translate_vaddr(
            &self.session.machine.bus.dram,
            vaddr,
            hart.csrs.satp,
            hart.priv_mode,
        )
        .unwrap_or(vaddr)
    }

    fn read_memory_hex(&self, rest: &str) -> String {
        let Some((addr_s, len_s)) = rest.split_once(',') else {
            return "E01".to_string();
        };
        let Ok(vaddr) = u64::from_str_radix(addr_s.trim(), 16) else {
            return "E01".to_string();
        };
        let Ok(len) = usize::from_str_radix(len_s.trim(), 16) else {
            return "E01".to_string();
        };
        let capped = len.min(4096);
        let paddr = self.translate_debug_addr(vaddr);
        let bytes = self.session.machine.bus.peek_bytes(paddr, capped);
        let mut out = String::with_capacity(bytes.len() * 2);
        for b in bytes {
            let _ = write!(out, "{b:02x}");
        }
        out
    }

    fn write_memory_hex(&mut self, rest: &str) -> String {
        let Some((addr_len, data_hex)) = rest.split_once(':') else {
            return "E01".to_string();
        };
        let Some((addr_s, len_s)) = addr_len.split_once(',') else {
            return "E01".to_string();
        };
        let Ok(vaddr) = u64::from_str_radix(addr_s.trim(), 16) else {
            return "E01".to_string();
        };
        let Ok(len) = usize::from_str_radix(len_s.trim(), 16) else {
            return "E01".to_string();
        };
        let Some(bytes) = decode_hex_bytes(data_hex.trim()) else {
            return "E01".to_string();
        };
        if bytes.len() != len {
            return "E01".to_string();
        }
        let paddr = self.translate_debug_addr(vaddr);
        for (i, &b) in bytes.iter().enumerate() {
            let cur = paddr.wrapping_add(i as u64);
            if self.session.machine.bus.write_u8(cur, b).is_err() {
                return "E14".to_string();
            }
            self.session.machine.decode_cache.notify_phys_write(cur, 1);
            if let Some(ref mut rm) = self.session.ref_machine {
                let _ = rm.bus.write_u8(cur, b);
                rm.decode_cache.notify_phys_write(cur, 1);
            }
        }
        "OK".to_string()
    }
}

/// Computes the 8-bit modulo-256 GDB RSP checksum and formats `$<payload>#<xx>`.
pub fn frame_rsp_packet(payload: &str) -> String {
    let sum: u8 = payload.bytes().fold(0u8, |acc, b| acc.wrapping_add(b));
    format!("${payload}#{sum:02x}")
}

/// Serves one connected GDB TCP client stream until detach (`D`), kill (`k`), or EOF.
pub fn serve_gdb_stream(stream: &mut TcpStream, stub: &mut GdbStub) -> Result<(), String> {
    let _ = stream.set_nodelay(true);
    let mut last_reply = frame_rsp_packet("S05");
    let mut byte = [0u8; 1];

    loop {
        match stream.read(&mut byte) {
            Ok(0) => break,
            Ok(_) => {}
            Err(ref e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut =>
            {
                continue;
            }
            Err(e) => return Err(format!("GDB socket read error: {e}")),
        }

        match byte[0] {
            b'+' => continue,
            b'-' => {
                if !stub.no_ack_mode {
                    stream
                        .write_all(last_reply.as_bytes())
                        .map_err(|e| e.to_string())?;
                    let _ = stream.flush();
                }
            }
            0x03 => {
                let pkt = frame_rsp_packet("S05");
                last_reply = pkt.clone();
                stream
                    .write_all(pkt.as_bytes())
                    .map_err(|e| e.to_string())?;
                let _ = stream.flush();
            }
            b'$' => {
                let Some((payload, csum_ok)) = read_packet_body(stream) else {
                    break;
                };
                if !stub.no_ack_mode {
                    let ack = if csum_ok { b"+" } else { b"-" };
                    stream.write_all(ack).map_err(|e| e.to_string())?;
                    let _ = stream.flush();
                    if !csum_ok {
                        continue;
                    }
                }
                let reply = stub.handle_command(&payload);
                if !(reply.close_connection && payload == "k") {
                    let framed = frame_rsp_packet(&reply.payload);
                    last_reply = framed.clone();
                    stream
                        .write_all(framed.as_bytes())
                        .map_err(|e| e.to_string())?;
                    let _ = stream.flush();
                }
                if reply.close_connection {
                    break;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn read_packet_body(stream: &mut TcpStream) -> Option<(String, bool)> {
    let mut raw_bytes = Vec::with_capacity(128);
    let mut unescaped = Vec::with_capacity(128);
    let mut escaped = false;
    let mut b = [0u8; 1];

    loop {
        if raw_bytes.len() > 65_536 {
            return None;
        }
        stream.read_exact(&mut b).ok()?;
        let ch = b[0];
        if ch == b'#' {
            break;
        }
        raw_bytes.push(ch);
        if escaped {
            unescaped.push(ch ^ 0x20);
            escaped = false;
        } else if ch == b'}' {
            escaped = true;
        } else {
            unescaped.push(ch);
        }
    }

    let mut csum_buf = [0u8; 2];
    stream.read_exact(&mut csum_buf).ok()?;
    let csum_str = std::str::from_utf8(&csum_buf).ok()?;
    let expected = u8::from_str_radix(csum_str, 16).ok()?;
    let actual = raw_bytes.iter().fold(0u8, |acc, &x| acc.wrapping_add(x));
    let payload = String::from_utf8_lossy(&unescaped).into_owned();
    Some((payload, expected == actual))
}

/// Background handle for an ephemeral GDB RSP server (used in automated loopback tests).
pub struct GdbServerHandle {
    local_addr: SocketAddr,
    stop_flag: Arc<AtomicBool>,
    join_handle: Option<JoinHandle<()>>,
}

impl GdbServerHandle {
    /// Returns the bound local TCP socket address.
    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// Stops the GDB server and joins its background thread.
    pub fn shutdown(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect_timeout(&self.local_addr, Duration::from_millis(150));
        if let Some(jh) = self.join_handle.take() {
            let _ = jh.join();
        }
    }
}

impl Drop for GdbServerHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Spawns a background GDB RSP server on `bind_addr` (e.g. `"127.0.0.1:0"` for tests).
pub fn spawn_gdb_server(session: SimSession, bind_addr: &str) -> Result<GdbServerHandle, String> {
    let listener = TcpListener::bind(bind_addr)
        .map_err(|e| format!("Failed to bind GDB RSP server on '{bind_addr}': {e}"))?;
    let local_addr = listener
        .local_addr()
        .map_err(|e| format!("Failed to query local_addr: {e}"))?;
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("Failed to set nonblocking GDB listener: {e}"))?;

    let stub = Arc::new(Mutex::new(GdbStub::new(session)));
    let stop_flag = Arc::new(AtomicBool::new(false));
    let stop_clone = Arc::clone(&stop_flag);

    let join_handle = thread::spawn(move || {
        while !stop_clone.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((mut stream, _peer)) => {
                    if stop_clone.load(Ordering::SeqCst) {
                        break;
                    }
                    let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
                    if let Ok(mut guard) = stub.lock() {
                        let _ = serve_gdb_stream(&mut stream, &mut guard);
                    }
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(5));
                }
                Err(_) => {
                    thread::sleep(Duration::from_millis(10));
                }
            }
        }
    });

    Ok(GdbServerHandle {
        local_addr,
        stop_flag,
        join_handle: Some(join_handle),
    })
}

/// Runs the GDB RSP server in the foreground on `bind_addr` (`127.0.0.1:1234` default).
pub fn run_gdb_server_blocking(
    session: SimSession,
    bind_addr: &str,
    target_desc: &str,
) -> Result<(), String> {
    let listener = TcpListener::bind(bind_addr)
        .map_err(|e| format!("Failed to bind GDB RSP server on '{bind_addr}': {e}"))?;
    let local_addr = listener
        .local_addr()
        .map_err(|e| format!("Failed to query local_addr: {e}"))?;

    println!("========================================================================");
    println!("  SimCore GDB Remote Serial Protocol (RSP) Server (Time-Travel Enabled)");
    println!("  Target Image : {target_desc}");
    println!("  Listening on : {local_addr}");
    println!("  Connect via  : riscv64-unknown-elf-gdb -ex \"target remote {local_addr}\"");
    println!("  Reverse Cmds : reverse-stepi ($bs) | reverse-continue ($bc)");
    println!("========================================================================");

    let mut stub = GdbStub::new(session);
    for incoming in listener.incoming() {
        match incoming {
            Ok(mut stream) => {
                println!("[gdb] Client connected from {:?}", stream.peer_addr().ok());
                stub.no_ack_mode = false;
                let _ = serve_gdb_stream(&mut stream, &mut stub);
                println!("[gdb] Client disconnected; awaiting next connection or Ctrl-C.");
            }
            Err(e) => return Err(format!("GDB accept error: {e}")),
        }
    }
    Ok(())
}

fn encode_u64_le_hex(val: u64, out: &mut String) {
    for b in val.to_le_bytes() {
        let _ = write!(out, "{b:02x}");
    }
}

fn read_le_u64(bytes: &[u8]) -> u64 {
    let mut arr = [0u8; 8];
    arr.copy_from_slice(&bytes[..8]);
    u64::from_le_bytes(arr)
}

fn decode_hex_bytes(hex: &str) -> Option<Vec<u8>> {
    if hex.len() % 2 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(hex.len() / 2);
    let bytes = hex.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let s = std::str::from_utf8(&bytes[i..i + 2]).ok()?;
        out.push(u8::from_str_radix(s, 16).ok()?);
        i += 2;
    }
    Some(out)
}

fn parse_bp_addr(rest: &str) -> Option<u64> {
    let addr_part = rest.split(',').next()?.trim();
    u64::from_str_radix(addr_part, 16).ok()
}

fn parse_tid(raw: &str) -> Option<usize> {
    let clean = raw.trim();
    let tid_part = clean.split('.').next().unwrap_or(clean);
    if tid_part == "-1" || tid_part == "0" {
        return Some(0);
    }
    let tid = usize::from_str_radix(tid_part, 16).ok()?;
    Some(tid.saturating_sub(1))
}
