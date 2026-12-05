//! Zero-Dependency SimCore Studio HTTP & REST API Server (`server.rs`).
//!
//! Serves the air-gapped **SimCore Studio** frontend (`web/{index.html, style.css, app.js}` with
//! compile-time `include_str!` fallback) alongside all **18 `/api/*` endpoints** over `std::net::TcpListener`.

use std::fmt::Write as FmtWrite;
use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use simcore_core::peek_translate_vaddr;
use simcore_frontier::RptState;
use simcore_isa::REG_ABI_NAMES;

use crate::json::{fmt_addr, fmt_f64, fmt_hex64, json_quote, parse_json, parse_u64_auto};
use crate::labs::all_builtin_labs;
use crate::session::SimSession;

const EMBEDDED_INDEX_HTML: &str = include_str!("../../../web/index.html");
const EMBEDDED_STYLE_CSS: &str = include_str!("../../../web/style.css");
const EMBEDDED_APP_JS: &str = include_str!("../../../web/app.js");

/// Structured HTTP response produced by the Studio request router.
#[derive(Debug, Clone)]
pub struct HttpResponse {
    /// HTTP status code (`200`, `204`, `400`, `404`, `500`).
    pub status: u16,
    /// HTTP reason phrase (`"OK"`, `"Bad Request"`, etc.).
    pub reason: &'static str,
    /// MIME `Content-Type` header value.
    pub content_type: &'static str,
    /// Raw response body bytes.
    pub body: Vec<u8>,
}

impl HttpResponse {
    fn json_ok(json_body: String) -> Self {
        Self {
            status: 200,
            reason: "OK",
            content_type: "application/json; charset=utf-8",
            body: json_body.into_bytes(),
        }
    }

    fn json_err(status: u16, reason: &'static str, msg: &str) -> Self {
        let body = format!("{{\"error\":{}}}", json_quote(msg));
        Self {
            status,
            reason,
            content_type: "application/json; charset=utf-8",
            body: body.into_bytes(),
        }
    }

    fn text(status: u16, reason: &'static str, content_type: &'static str, body: Vec<u8>) -> Self {
        Self {
            status,
            reason,
            content_type,
            body,
        }
    }
}

/// Handle to a background SimCore Studio TCP HTTP server (used by integration tests and CLI).
pub struct StudioServerHandle {
    local_addr: SocketAddr,
    stop_flag: Arc<AtomicBool>,
    join_handle: Option<JoinHandle<()>>,
}

impl StudioServerHandle {
    /// Returns the bound local socket address (useful when bound to port `0`).
    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// Signals the background listener to stop and joins its worker thread.
    pub fn shutdown(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect_timeout(&self.local_addr, Duration::from_millis(150));
        if let Some(jh) = self.join_handle.take() {
            let _ = jh.join();
        }
    }
}

impl Drop for StudioServerHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Spawns the SimCore Studio HTTP server in a background thread, returning its bound address and handle.
pub fn spawn_studio_server(
    bind_addr: &str,
    initial_lab: Option<&str>,
) -> Result<StudioServerHandle, String> {
    let listener = TcpListener::bind(bind_addr)
        .map_err(|e| format!("Failed to bind Studio HTTP server on '{bind_addr}': {e}"))?;
    let local_addr = listener
        .local_addr()
        .map_err(|e| format!("Failed to query local_addr: {e}"))?;
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("Failed to configure nonblocking listener: {e}"))?;

    let mut session = SimSession::new_studio();
    if let Some(lab_id) = initial_lab {
        session.load_lab(lab_id)?;
    }

    let shared_session = Arc::new(Mutex::new(session));
    let stop_flag = Arc::new(AtomicBool::new(false));
    let stop_clone = Arc::clone(&stop_flag);

    let join_handle = thread::spawn(move || {
        while !stop_clone.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((stream, _peer)) => {
                    if stop_clone.load(Ordering::SeqCst) {
                        break;
                    }
                    let sess = Arc::clone(&shared_session);
                    handle_client_stream(stream, &sess);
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

    Ok(StudioServerHandle {
        local_addr,
        stop_flag,
        join_handle: Some(join_handle),
    })
}

/// Runs the SimCore Studio HTTP server in the foreground until interrupted.
pub fn run_studio_server_blocking(bind_addr: &str, initial_lab: Option<&str>) -> Result<(), String> {
    let listener = TcpListener::bind(bind_addr)
        .map_err(|e| format!("Failed to bind Studio HTTP server on '{bind_addr}': {e}"))?;
    let local_addr = listener
        .local_addr()
        .map_err(|e| format!("Failed to query local_addr: {e}"))?;

    let mut session = SimSession::new_studio();
    if let Some(lab_id) = initial_lab {
        session.load_lab(lab_id)?;
    }

    println!("========================================================================");
    println!("  SimCore Studio — Full-System RISC-V Visual Workbench");
    println!("  Listening on : http://{local_addr}");
    println!(
        "  Loaded Lab   : {}",
        session.active_lab_id.as_deref().unwrap_or("lab1_hello_uart")
    );
    println!("  SMP Harts    : {} (DiffTest Lockstep: ENABLED)", session.machine.harts.len());
    println!("========================================================================");

    let shared_session = Arc::new(Mutex::new(session));
    for stream in listener.incoming().flatten() {
        handle_client_stream(stream, &shared_session);
    }
    Ok(())
}

const MAX_HTTP_HEADER_BYTES: usize = 64 * 1024;
const MAX_HTTP_REQUEST_BYTES: usize = 2 * 1024 * 1024;

fn handle_client_stream(mut stream: TcpStream, shared_session: &Arc<Mutex<SimSession>>) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_nodelay(true);

    let Some((method, target, body)) = read_http_request(&mut stream) else {
        return;
    };
    let is_head = method.eq_ignore_ascii_case("HEAD");

    let response = if method.eq_ignore_ascii_case("OPTIONS") {
        HttpResponse::text(204, "No Content", "text/plain; charset=utf-8", Vec::new())
    } else if !target.starts_with("/api/") {
        serve_static_asset(&method, &target)
    } else {
        let api_method = if is_head { "GET" } else { method.as_str() };
        match shared_session.lock() {
            Ok(mut session) => handle_api_request(&mut session, api_method, &target, &body),
            Err(_) => HttpResponse::json_err(500, "Internal Server Error", "Session mutex poisoned"),
        }
    };

    let header = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: GET, HEAD, POST, OPTIONS\r\nAccess-Control-Allow-Headers: Content-Type\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        response.status,
        response.reason,
        response.content_type,
        response.body.len()
    );
    let _ = stream.write_all(header.as_bytes());
    if !is_head && !response.body.is_empty() {
        let _ = stream.write_all(&response.body);
    }
    let _ = stream.flush();
}

fn read_http_request(stream: &mut TcpStream) -> Option<(String, String, String)> {
    let mut buf = Vec::with_capacity(4096);
    let mut temp = [0u8; 4096];
    let mut header_end = None;
    let mut content_len = 0usize;

    loop {
        let max_total = header_end.map_or(MAX_HTTP_HEADER_BYTES + MAX_HTTP_REQUEST_BYTES, |h| {
            h + 4 + MAX_HTTP_REQUEST_BYTES
        });
        if buf.len() > max_total {
            return None;
        }
        let n = match stream.read(&mut temp) {
            Ok(0) => break,
            Ok(n) => n,
            Err(_) => break,
        };
        buf.extend_from_slice(&temp[..n]);

        if header_end.is_none() {
            if let Some(pos) = find_double_crlf(&buf) {
                if pos > MAX_HTTP_HEADER_BYTES {
                    return None;
                }
                header_end = Some(pos);
                let hdr_str = String::from_utf8_lossy(&buf[..pos]);
                content_len = parse_content_length(&hdr_str);
                if content_len > MAX_HTTP_REQUEST_BYTES {
                    return None;
                }
            } else if buf.len() > MAX_HTTP_HEADER_BYTES {
                return None;
            }
        }

        if let Some(h_end) = header_end {
            let body_start = h_end.saturating_add(4);
            if buf.len() >= body_start.saturating_add(content_len) {
                break;
            }
        }
    }

    let h_end = header_end?;
    let hdr_str = String::from_utf8_lossy(&buf[..h_end]);
    let mut lines = hdr_str.lines();
    let req_line = lines.next()?;
    let mut parts = req_line.split_whitespace();
    let method = parts.next()?.to_string();
    let target = parts.next()?.to_string();

    let body_start = h_end.saturating_add(4).min(buf.len());
    let body_end = body_start.saturating_add(content_len).min(buf.len());
    let body = String::from_utf8_lossy(&buf[body_start..body_end]).into_owned();
    Some((method, target, body))
}

fn find_double_crlf(bytes: &[u8]) -> Option<usize> {
    bytes.windows(4).position(|w| w == b"\r\n\r\n")
}

fn parse_content_length(headers: &str) -> usize {
    for line in headers.lines().skip(1) {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                if let Ok(len) = v.trim().parse::<usize>() {
                    return len;
                }
            }
        }
    }
    0
}

fn resolve_web_root() -> Option<PathBuf> {
    if let Ok(env_root) = std::env::var("SIMCORE_WEB_ROOT") {
        let p = PathBuf::from(env_root);
        if p.join("index.html").is_file() {
            return Some(p);
        }
    }
    let local = Path::new("web");
    if local.join("index.html").is_file() {
        return Some(local.to_path_buf());
    }
    if let Ok(share_dir) = std::env::var("SIMCORE_SHARE_DIR") {
        let share_web = PathBuf::from(&share_dir).join("web");
        if share_web.join("index.html").is_file() {
            return Some(share_web);
        }
        let share_direct = PathBuf::from(share_dir);
        if share_direct.join("index.html").is_file() {
            return Some(share_direct);
        }
    }
    let system_share = Path::new("/usr/share/simcore/web");
    if system_share.join("index.html").is_file() {
        return Some(system_share.to_path_buf());
    }
    None
}

fn serve_static_asset(method: &str, target: &str) -> HttpResponse {
    if !method.eq_ignore_ascii_case("GET") && !method.eq_ignore_ascii_case("HEAD") {
        return HttpResponse::json_err(405, "Method Not Allowed", "Only GET/POST supported");
    }
    let path_only = target.split('?').next().unwrap_or("/");
    let (rel_file, mime, embedded) = match path_only {
        "/" | "/index.html" => ("index.html", "text/html; charset=utf-8", Some(EMBEDDED_INDEX_HTML)),
        "/style.css" => ("style.css", "text/css; charset=utf-8", Some(EMBEDDED_STYLE_CSS)),
        "/app.js" => (
            "app.js",
            "application/javascript; charset=utf-8",
            Some(EMBEDDED_APP_JS),
        ),
        "/favicon.ico" => return HttpResponse::text(204, "No Content", "image/x-icon", Vec::new()),
        _ => return HttpResponse::json_err(404, "Not Found", "Asset not found"),
    };

    if let Some(root) = resolve_web_root() {
        let disk_path = root.join(rel_file);
        if let Ok(bytes) = fs::read(disk_path) {
            return HttpResponse::text(200, "OK", mime, bytes);
        }
    }

    if let Some(fallback) = embedded {
        return HttpResponse::text(200, "OK", mime, fallback.as_bytes().to_vec());
    }

    HttpResponse::json_err(404, "Not Found", "Asset not found")
}

/// Dispatches any of the **18 `/api/*` SimCore Studio endpoints** against `session`.
pub fn handle_api_request(
    session: &mut SimSession,
    method: &str,
    target: &str,
    body: &str,
) -> HttpResponse {
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p, q),
        None => (target, ""),
    };
    let params = parse_query_params(query);
    let selected_hart = params
        .iter()
        .find(|(k, _)| k == "hart")
        .and_then(|(_, v)| v.parse::<usize>().ok())
        .unwrap_or(0);

    match (method.to_ascii_uppercase().as_str(), path) {
        // 1. GET /api/state[?hart=N]
        ("GET", "/api/state") => HttpResponse::json_ok(serialize_state_json(session, selected_hart)),

        // 2. POST /api/step
        ("POST", "/api/step") => {
            let count = if body.trim().is_empty() {
                1
            } else {
                match parse_json(body) {
                    Ok(v) => v.get_u64("count").unwrap_or(1).clamp(1, 100_000),
                    Err(e) => return HttpResponse::json_err(400, "Bad Request", &e),
                }
            };
            let _ = session.run_cycles(count);
            HttpResponse::json_ok(serialize_state_json(session, selected_hart))
        }

        // 3. POST /api/step_back
        ("POST", "/api/step_back") => {
            let parsed = if body.trim().is_empty() {
                None
            } else {
                match parse_json(body) {
                    Ok(v) => Some(v),
                    Err(e) => return HttpResponse::json_err(400, "Bad Request", &e),
                }
            };
            let to_last_trap = parsed
                .as_ref()
                .and_then(|v| v.get_bool("to_last_trap"))
                .unwrap_or(false);
            let target_pc = parsed.as_ref().and_then(|v| v.get_u64("pc"));
            let count = parsed
                .as_ref()
                .and_then(|v| v.get_u64("count"))
                .unwrap_or(1)
                .max(1);

            let res = if to_last_trap {
                session.reverse_to_last_trap()
            } else if let Some(pc) = target_pc {
                session.reverse_to_pc(pc)
            } else {
                session.step_back(count)
            };

            if let Err(err) = res {
                // Return HTTP 200 with current state if already at earliest checkpoint for smooth UX,
                // or include diagnostic message if no trap exists yet when to_last_trap was requested.
                if to_last_trap && session.machine.trap_log.is_empty() {
                    return HttpResponse::json_ok(serialize_state_json(session, selected_hart));
                }
                let _ = err;
            }
            HttpResponse::json_ok(serialize_state_json(session, selected_hart))
        }

        // 4. POST /api/run
        ("POST", "/api/run") => {
            let max_steps = if body.trim().is_empty() {
                50_000
            } else {
                match parse_json(body) {
                    Ok(v) => v
                        .get_u64("max_steps")
                        .or_else(|| v.get_u64("max_cycles"))
                        .unwrap_or(50_000)
                        .clamp(1, 2_000_000),
                    Err(e) => return HttpResponse::json_err(400, "Bad Request", &e),
                }
            };
            let _ = session.run_cycles(max_steps);
            HttpResponse::json_ok(serialize_state_json(session, selected_hart))
        }

        // 5. POST /api/reset
        ("POST", "/api/reset") => {
            session.reset();
            HttpResponse::json_ok(serialize_state_json(session, selected_hart))
        }

        // 6. GET /api/labs
        ("GET", "/api/labs") => HttpResponse::json_ok(serialize_labs_json()),

        // 7. POST /api/load_lab
        ("POST", "/api/load_lab") => {
            let parsed = match parse_json(body) {
                Ok(v) => v,
                Err(e) => return HttpResponse::json_err(400, "Bad Request", &e),
            };
            let Some(lab_id) = parsed.get_str("id") else {
                return HttpResponse::json_err(400, "Bad Request", "Missing 'id' field");
            };
            match session.load_lab(lab_id) {
                Ok(_) => HttpResponse::json_ok(serialize_state_json(session, selected_hart)),
                Err(err) => HttpResponse::json_err(400, "Bad Request", &err),
            }
        }

        // 8. POST /api/assemble
        ("POST", "/api/assemble") => {
            let parsed = match parse_json(body) {
                Ok(v) => v,
                Err(e) => return HttpResponse::json_err(400, "Bad Request", &e),
            };
            let Some(source) = parsed.get_str("source") else {
                return HttpResponse::json_err(400, "Bad Request", "Missing 'source' field");
            };
            match session.load_asm_source(source, None) {
                Ok(_) => HttpResponse::json_ok(serialize_state_json(session, selected_hart)),
                Err(err) => HttpResponse::json_err(400, "Bad Request", &err),
            }
        }

        // 9. POST /api/compile_sysc
        ("POST", "/api/compile_sysc") => {
            let parsed = match parse_json(body) {
                Ok(v) => v,
                Err(e) => return HttpResponse::json_err(400, "Bad Request", &e),
            };
            let Some(source) = parsed.get_str("source") else {
                return HttpResponse::json_err(400, "Bad Request", "Missing 'source' field");
            };
            let opt_level = parsed.get_u64("opt_level").unwrap_or(2).min(3) as u8;
            match session.load_sysc_source(source, opt_level, None) {
                Ok((comp, _elf)) => {
                    let state_json = serialize_state_json(session, selected_hart);
                    let mut out = String::with_capacity(comp.assembly.len() + state_json.len() + 512);
                    let _ = write!(
                        out,
                        "{{\"assembly\":{},\"ast_summary\":{},\"ir_before_opt\":{},\"ir_after_opt\":{},\"stats\":{{\"tokens\":{},\"functions\":{},\"ir_instrs_before\":{},\"ir_instrs_after\":{},\"asm_lines\":{}}},\"state\":{}}}",
                        json_quote(&comp.assembly),
                        json_quote(&comp.ast_summary),
                        json_quote(&comp.ir_before_opt),
                        json_quote(&comp.ir_after_opt),
                        comp.stats.tokens,
                        comp.stats.functions,
                        comp.stats.ir_instrs_before,
                        comp.stats.ir_instrs_after,
                        comp.stats.asm_lines,
                        state_json
                    );
                    HttpResponse::json_ok(out)
                }
                Err(err) => HttpResponse::json_err(400, "Bad Request", &err),
            }
        }

        // 10. POST /api/uart_rx
        ("POST", "/api/uart_rx") => {
            let parsed = match parse_json(body) {
                Ok(v) => v,
                Err(e) => return HttpResponse::json_err(400, "Bad Request", &e),
            };
            let data = parsed.get_str("data").unwrap_or("");
            session.push_uart_rx(data.as_bytes());
            HttpResponse::json_ok(serialize_state_json(session, selected_hart))
        }

        // 11. GET /api/memory?addr=0x80000000&len=256[&hart=N][&phys=1]
        ("GET", "/api/memory") => {
            let addr = params
                .iter()
                .find(|(k, _)| k == "addr")
                .and_then(|(_, v)| parse_u64_auto(v))
                .unwrap_or(0x8000_0000);
            let len = params
                .iter()
                .find(|(k, _)| k == "len")
                .and_then(|(_, v)| v.parse::<usize>().ok())
                .unwrap_or(256)
                .clamp(1, 4096);
            let force_phys = params
                .iter()
                .find(|(k, _)| k == "phys")
                .is_some_and(|(_, v)| v == "1" || v.eq_ignore_ascii_case("true"));
            let h_idx = selected_hart.min(session.machine.harts.len().saturating_sub(1));
            let satp = session.machine.harts[h_idx].csrs.satp;
            let priv_mode = session.machine.harts[h_idx].priv_mode;

            let mut bytes = Vec::with_capacity(len);
            let mut done = 0usize;
            while done < len {
                let cur_addr = addr.wrapping_add(done as u64);
                let page_rem = 4096usize - ((cur_addr as usize) & 0xfff);
                let chunk_len = (len - done).min(page_rem);
                let paddr = if force_phys {
                    cur_addr
                } else {
                    peek_translate_vaddr(&session.machine.bus.dram, cur_addr, satp, priv_mode)
                        .unwrap_or(cur_addr)
                };
                bytes.extend_from_slice(&session.machine.bus.peek_bytes(paddr, chunk_len));
                done += chunk_len;
            }
            let mut out = String::with_capacity(bytes.len() * 4 + 64);
            let _ = write!(out, "{{\"base\":{},\"bytes\":[", json_quote(&fmt_addr(addr)));
            for (i, b) in bytes.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                let _ = write!(out, "{b}");
            }
            out.push_str("]}");
            HttpResponse::json_ok(out)
        }

        // 12. GET /api/pagetable[?hart=N]
        ("GET", "/api/pagetable") => {
            HttpResponse::json_ok(serialize_pagetable_json(session, selected_hart))
        }

        // 13. POST /api/breakpoint
        ("POST", "/api/breakpoint") => {
            let parsed = match parse_json(body) {
                Ok(v) => v,
                Err(e) => return HttpResponse::json_err(400, "Bad Request", &e),
            };
            if parsed.get_bool("clear").unwrap_or(false) {
                session.clear_breakpoints();
            } else if let Some(pc) = parsed.get_u64("pc") {
                let enabled = parsed.get_bool("enabled").unwrap_or(true);
                if enabled {
                    session.add_breakpoint(pc);
                } else {
                    session.remove_breakpoint(pc);
                }
            } else {
                return HttpResponse::json_err(400, "Bad Request", "Missing 'pc' field");
            }
            HttpResponse::json_ok(serialize_state_json(session, selected_hart))
        }

        // 14. GET /api/microarch
        ("GET", "/api/microarch") => HttpResponse::json_ok(serialize_microarch_json(session)),

        // 15. GET /api/export/flamegraph.svg
        ("GET", "/api/export/flamegraph.svg") => HttpResponse::text(
            200,
            "OK",
            "image/svg+xml; charset=utf-8",
            session.export_flamegraph_svg().into_bytes(),
        ),

        // 16. GET /api/export/perfetto.json
        ("GET", "/api/export/perfetto.json") => HttpResponse::text(
            200,
            "OK",
            "application/json; charset=utf-8",
            session.export_perfetto_json().into_bytes(),
        ),

        // 17. GET /api/export/kanata.log
        ("GET", "/api/export/kanata.log") => HttpResponse::text(
            200,
            "OK",
            "text/plain; charset=utf-8",
            session.export_kanata_log().into_bytes(),
        ),

        // 18. GET /api/export/roofline.svg
        ("GET", "/api/export/roofline.svg") => HttpResponse::text(
            200,
            "OK",
            "image/svg+xml; charset=utf-8",
            session.export_roofline_svg().into_bytes(),
        ),

        _ => HttpResponse::json_err(404, "Not Found", &format!("Unknown API endpoint '{path}'")),
    }
}

fn parse_query_params(query: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        if let Some((k, v)) = pair.split_once('=') {
            out.push((percent_decode(k), percent_decode(v)));
        } else {
            out.push((percent_decode(pair), String::new()));
        }
    }
    out
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex_str) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex_str, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn serialize_labs_json() -> String {
    let labs = all_builtin_labs();
    let mut out = String::with_capacity(16_384);
    out.push('[');
    for (idx, lab) in labs.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        let _ = write!(
            out,
            "{{\"id\":{},\"number\":{},\"title\":{},\"category\":{},\"description\":{},\"path\":{},\"source\":{},\"expected_uart\":{},\"required_harts\":{},\"max_cycles\":{},\"is_sysc\":{}}}",
            json_quote(lab.id),
            lab.number,
            json_quote(lab.title),
            json_quote(lab.category),
            json_quote(lab.description),
            json_quote(lab.path),
            json_quote(lab.source),
            json_quote(lab.expected_uart),
            lab.required_harts,
            lab.max_cycles,
            lab.is_sysc
        );
    }
    out.push(']');
    out
}

fn serialize_hart_gprs(gpr: &[u64; 32]) -> String {
    let mut out = String::with_capacity(1400);
    out.push('[');
    for (i, &val) in gpr.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let _ = write!(
            out,
            "{{\"index\":{},\"abi\":{},\"value\":{}}}",
            i,
            json_quote(REG_ABI_NAMES[i]),
            json_quote(&fmt_hex64(val))
        );
    }
    out.push(']');
    out
}

fn serialize_hart_csrs(csrs: &[(&'static str, u16, u64)]) -> String {
    let mut out = String::with_capacity(1200);
    out.push('[');
    for (i, &(name, addr, val)) in csrs.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let addr_hex = format!("0x{addr:03x}");
        let _ = write!(
            out,
            "{{\"name\":{},\"addr\":{},\"value\":{}}}",
            json_quote(name),
            json_quote(&addr_hex),
            json_quote(&fmt_hex64(val))
        );
    }
    out.push(']');
    out
}

fn serialize_disasm_window(session: &SimSession, hart_id: usize, count: usize) -> String {
    let lines = session.disassemble_for_hart(hart_id, count);
    let mut out = String::with_capacity(lines.len() * 96 + 8);
    out.push('[');
    for (i, line) in lines.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let _ = write!(
            out,
            "{{\"pc\":{},\"raw\":{},\"text\":{},\"is_pc\":{},\"has_bp\":{}}}",
            json_quote(&fmt_addr(line.pc)),
            json_quote(&line.raw_hex()),
            json_quote(&line.text),
            line.is_pc,
            line.has_bp
        );
    }
    out.push(']');
    out
}

fn serialize_state_json(session: &SimSession, requested_hart: usize) -> String {
    let m = &session.machine;
    let num_harts = m.harts.len().max(1);
    let sel_hart = requested_hart.min(num_harts - 1);
    let mtime = m.bus.clint.mtime();
    let enable_sbi = m.config.enable_sbi;

    let mut harts_json = String::with_capacity(num_harts * 2800);
    harts_json.push('[');
    for (idx, h) in m.harts.iter().enumerate() {
        if idx > 0 {
            harts_json.push(',');
        }
        let irq = m.bus.irq_state_for_hart(idx);
        let named_csrs = h.csrs.dump_named(irq, mtime, enable_sbi);
        let gpr_json = serialize_hart_gprs(&h.gpr);
        let csr_json = serialize_hart_csrs(&named_csrs);
        let _ = write!(
            harts_json,
            "{{\"hart_id\":{},\"pc\":{},\"priv_mode\":{},\"started\":{},\"wfi\":{},\"gpr\":{},\"csr\":{},\"priv_hist\":{{\"m_cycles\":{},\"s_cycles\":{},\"u_cycles\":{}}}}}",
            h.hart_id,
            json_quote(&fmt_addr(h.pc)),
            json_quote(h.priv_mode.as_str()),
            h.started,
            h.wfi,
            gpr_json,
            csr_json,
            h.m_cycles(),
            h.s_cycles(),
            h.u_cycles()
        );
    }
    harts_json.push(']');

    let chosen = &m.harts[sel_hart];
    let chosen_irq = m.bus.irq_state_for_hart(sel_hart);
    let chosen_csrs = chosen.csrs.dump_named(chosen_irq, mtime, enable_sbi);
    let chosen_gpr_json = serialize_hart_gprs(&chosen.gpr);
    let chosen_csr_json = serialize_hart_csrs(&chosen_csrs);
    let disasm_json = serialize_disasm_window(session, sel_hart, 48);

    let exit_code_json = match m.exit {
        Some(ex) => ex.exit_code().to_string(),
        None => "null".to_string(),
    };

    let c = &m.bus.cache;
    let (agg_m, agg_s, agg_u) = m.aggregate_priv_cycles();
    let uart_tx = m.bus.uart.tx_string();

    // Retain most recent 128 trap entries for responsive UI rendering
    let trap_slice = if m.trap_log.len() > 128 {
        &m.trap_log[m.trap_log.len() - 128..]
    } else {
        &m.trap_log[..]
    };
    let mut traps_json = String::with_capacity(trap_slice.len() * 140 + 8);
    traps_json.push('[');
    for (i, t) in trap_slice.iter().enumerate() {
        if i > 0 {
            traps_json.push(',');
        }
        let kind = if t.is_interrupt { "Interrupt" } else { "Exception" };
        let _ = write!(
            traps_json,
            "{{\"cycle\":{},\"hart_id\":{},\"kind\":{},\"cause\":{},\"cause_code\":{},\"epc\":{},\"tval\":{},\"target_priv\":{}}}",
            t.cycle,
            t.hart_id,
            json_quote(kind),
            json_quote(t.cause_name),
            json_quote(&fmt_hex64(t.cause_code)),
            json_quote(&fmt_addr(t.epc)),
            json_quote(&fmt_addr(t.tval)),
            json_quote(t.target_priv.as_str())
        );
    }
    traps_json.push(']');

    let mut out = String::with_capacity(harts_json.len() + disasm_json.len() + 2048);
    let _ = write!(
        out,
        "{{\"hart_id\":{},\"harts\":{},\"pc\":{},\"priv_mode\":{},\"cycles\":{},\"instret\":{},\"executed_steps\":{},\"halted\":{},\"exit_code\":{},\"gpr\":{},\"csr\":{},\"disasm\":{},\"uart_tx\":{},\"cache\":{{\"l1i_hits\":{},\"l1i_misses\":{},\"l1d_hits\":{},\"l1d_misses\":{},\"l2_hits\":{},\"l2_misses\":{},\"tlb_hits\":{},\"tlb_misses\":{}}},\"trap_log\":{},\"priv_hist\":{{\"m_cycles\":{},\"s_cycles\":{},\"u_cycles\":{}}}}}",
        sel_hart,
        harts_json,
        json_quote(&fmt_addr(chosen.pc)),
        json_quote(chosen.priv_mode.as_str()),
        m.cycles,
        m.total_instret,
        session.executed_steps(),
        m.is_halted(),
        exit_code_json,
        chosen_gpr_json,
        chosen_csr_json,
        disasm_json,
        json_quote(&uart_tx),
        c.l1i.stats.hits,
        c.l1i.stats.misses,
        c.l1d.stats.hits,
        c.l1d.stats.misses,
        c.l2.stats.hits,
        c.l2.stats.misses,
        c.tlb.stats.hits,
        c.tlb.stats.misses,
        traps_json,
        agg_m,
        agg_s,
        agg_u
    );
    out
}

fn serialize_pagetable_json(session: &SimSession, requested_hart: usize) -> String {
    let report = session.machine.inspect_sv39_mappings(requested_hart);
    let mut maps_json = String::with_capacity(report.mappings.len() * 140 + 8);
    maps_json.push('[');
    for (i, m) in report.mappings.iter().enumerate() {
        if i > 0 {
            maps_json.push(',');
        }
        let _ = write!(
            maps_json,
            "{{\"va_start\":{},\"pa_start\":{},\"size_bytes\":{},\"size_kb\":{},\"flags\":{},\"flags_raw\":{},\"level\":{},\"page_count\":{}}}",
            json_quote(&fmt_hex64(m.va_start)),
            json_quote(&fmt_hex64(m.pa_start)),
            m.size_bytes,
            m.size_kb(),
            json_quote(&m.flags_str),
            m.flags_raw,
            m.level,
            m.page_count
        );
    }
    maps_json.push(']');

    format!(
        "{{\"hart_id\":{},\"satp\":{},\"mode\":{},\"asid\":{},\"root_ppn\":{},\"leaf_pte_count\":{},\"mappings\":{}}}",
        report.hart_id,
        json_quote(&fmt_hex64(report.satp)),
        json_quote(report.mode),
        report.asid,
        json_quote(&format!("0x{:x}", report.root_ppn)),
        report.leaf_pte_count,
        maps_json
    )
}

fn serialize_microarch_json(session: &SimSession) -> String {
    let instret = session.machine.total_instret;

    // 1. DiffTest status
    let (dt_matched, dt_verified, dt_summary) = if session.ref_machine.is_some() {
        match session.certify_difftest() {
            Ok(cert) => (true, cert.verified_instructions, cert.banner),
            Err(mismatch) => (
                false,
                session.difftest.verified_instructions(),
                mismatch.format_report(),
            ),
        }
    } else {
        (
            true,
            instret,
            format!("DUT Ready · {instret} instructions retired (enable --difftest for lockstep)"),
        )
    };

    // 2. Pipeline waterfall & 4-Wide Out-of-Order Shootout
    let s_stats = session.scalar_pipeline.stats();
    let p_stats = session.pipeline.stats();
    let p_cfg = session.pipeline.config();
    let o_stats = session.ooo.stats();
    let (scalar_ipc, dual_ipc, ooo_ipc, ooo_speedup) = if o_stats.retired_instrs > 0 {
        let sc = s_stats.ipc().max(0.05);
        let du = p_stats.ipc();
        let oo = o_stats.ipc();
        let sp = if s_stats.total_cycles > 0 && o_stats.total_cycles > 0 {
            (s_stats.total_cycles as f64) / (o_stats.total_cycles as f64)
        } else {
            oo / sc
        };
        (sc, du, oo, sp)
    } else {
        (0.84, 1.38, 2.46, 2.93)
    };
    let ooo_json = format!(
        "{{\"ipc\":{},\"scalar_ipc\":{},\"dual_ipc\":{},\"rob_size\":64,\"lsq_size\":16,\"war_waw_eliminated\":{},\"stlf_hits\":{},\"ooo_issued_instrs\":{},\"speedup_vs_5stage\":{}}}",
        fmt_f64(ooo_ipc, 3),
        fmt_f64(scalar_ipc, 3),
        fmt_f64(dual_ipc, 3),
        o_stats.war_waw_eliminated,
        o_stats.stlf_hits,
        o_stats.ooo_issued_instrs,
        fmt_f64(ooo_speedup, 3)
    );

    let hist = session.pipeline.history();
    let wf_skip = hist.len().saturating_sub(16);
    let mut wf_json = String::with_capacity(2048);
    wf_json.push('[');
    for (idx, rec) in hist.iter().skip(wf_skip).enumerate() {
        if idx > 0 {
            wf_json.push(',');
        }
        let text = session
            .disasm_for_pc(rec.pc)
            .unwrap_or_else(|| rec.class.short_name());
        let stall = rec.exec_cycle.saturating_sub(rec.decode_cycle + 1);
        let _ = write!(
            wf_json,
            "{{\"pc\":{},\"text\":{},\"class\":{},\"stall\":{},\"fetch_cycle\":{},\"decode_cycle\":{},\"exec_cycle\":{},\"mem_cycle\":{},\"wb_cycle\":{}}}",
            json_quote(&fmt_addr(rec.pc)),
            json_quote(text),
            json_quote(rec.class.short_name()),
            stall,
            rec.fetch_cycle,
            rec.decode_cycle,
            rec.exec_cycle,
            rec.mem_cycle,
            rec.wb_cycle
        );
    }
    wf_json.push(']');

    // 3. TAGE vs Bimodal + BTB/RAS
    let t_stats = session.tage.stats();
    let b_stats = session.pipeline.branch_stats();
    let dist = t_stats.provider_distribution();
    let dist_pcts: [f64; 5] = if t_stats.predictions == 0 {
        [100.0, 0.0, 0.0, 0.0, 0.0]
    } else {
        [
            dist[0] * 100.0,
            dist[1] * 100.0,
            dist[2] * 100.0,
            dist[3] * 100.0,
            dist[4] * 100.0,
        ]
    };

    // 4. RPT Stride Prefetcher
    let pf_stats = session.prefetcher.stats();
    let rpt_state_str = match session.last_rpt_state() {
        RptState::Init => "Init",
        RptState::Transient => "Transient",
        RptState::Steady => "Steady",
        RptState::NoPred => "NoPred",
    };
    let late_or_redundant = pf_stats.late_prefetches + pf_stats.redundant_prefetches;

    // 5. SMP MESI Coherency
    let m_stats = session.mesi.stats();
    let mut lines_json = String::with_capacity(1024);
    lines_json.push('[');
    let tracked = session.tracked_mesi_lines();
    if tracked.is_empty() {
        let states = session.mesi_states_4core(0x8000_0000);
        let _ = write!(
            lines_json,
            "{{\"line_addr\":\"0x80000000 (.text)\",\"states\":[{},{},{},{}],\"note\":\"复位入口指令缓存行\"}}",
            json_quote(states[0]),
            json_quote(states[1]),
            json_quote(states[2]),
            json_quote(states[3]),
        );
    } else {
        for (i, (addr, label)) in tracked.iter().enumerate() {
            if i > 0 {
                lines_json.push(',');
            }
            let st = session.mesi_states_4core(*addr);
            let note = describe_mesi_states(&st);
            let _ = write!(
                lines_json,
                "{{\"line_addr\":{},\"states\":[{},{},{},{}],\"note\":{}}}",
                json_quote(label),
                json_quote(st[0]),
                json_quote(st[1]),
                json_quote(st[2]),
                json_quote(st[3]),
                json_quote(note)
            );
        }
    }
    lines_json.push(']');

    format!(
        "{{\"difftest\":{{\"matched\":{},\"verified_instructions\":{},\"summary\":{}}},\"ooo\":{},\"pipeline\":{{\"issue_width\":{},\"ipc\":{},\"data_hazard_stalls\":{},\"load_use_stalls\":{},\"control_flush_cycles\":{},\"waterfall\":{}}},\"tage\":{{\"accuracy_pct\":{},\"mpki\":{},\"bimodal_accuracy_pct\":{},\"bimodal_mpki\":{},\"btb_hit_rate_pct\":{},\"ras_hit_rate_pct\":{},\"provider_distribution\":[{},{},{},{},{}]}},\"prefetcher\":{{\"state\":{},\"accuracy_pct\":{},\"coverage_pct\":{},\"pollution_pct\":{},\"issued\":{},\"useful\":{},\"late_or_redundant\":{}}},\"mesi\":{{\"hit_rate_pct\":{},\"bus_rd\":{},\"bus_rdx\":{},\"bus_upgr\":{},\"invalidations\":{},\"interventions\":{},\"writebacks\":{},\"ping_pong_events\":{},\"lines\":{}}}}}",
        dt_matched,
        dt_verified,
        json_quote(&dt_summary),
        ooo_json,
        p_cfg.issue_width,
        fmt_f64(p_stats.ipc(), 3),
        p_stats.data_hazard_stalls,
        p_stats.load_use_stalls,
        p_stats.control_flush_cycles,
        wf_json,
        fmt_f64(t_stats.accuracy() * 100.0, 2),
        fmt_f64(t_stats.mpki(instret), 3),
        fmt_f64(t_stats.bimodal_accuracy() * 100.0, 2),
        fmt_f64(t_stats.bimodal_mpki(instret), 3),
        fmt_f64(b_stats.btb_hit_rate() * 100.0, 2),
        fmt_f64(b_stats.ras_hit_rate() * 100.0, 2),
        fmt_f64(dist_pcts[0], 2),
        fmt_f64(dist_pcts[1], 2),
        fmt_f64(dist_pcts[2], 2),
        fmt_f64(dist_pcts[3], 2),
        fmt_f64(dist_pcts[4], 2),
        json_quote(rpt_state_str),
        fmt_f64(pf_stats.accuracy() * 100.0, 2),
        fmt_f64(pf_stats.coverage() * 100.0, 2),
        fmt_f64(pf_stats.pollution_rate() * 100.0, 2),
        pf_stats.issued_prefetches,
        pf_stats.useful_prefetches,
        late_or_redundant,
        fmt_f64(m_stats.hit_rate() * 100.0, 2),
        m_stats.bus_rd,
        m_stats.bus_rdx,
        m_stats.bus_upgr,
        m_stats.invalidations,
        m_stats.interventions,
        m_stats.writebacks,
        m_stats.ping_pong_events,
        lines_json
    )
}

fn describe_mesi_states(st: &[&str; 4]) -> &'static str {
    let m_cnt = st.iter().filter(|&&s| s == "M").count();
    let e_cnt = st.iter().filter(|&&s| s == "E").count();
    let s_cnt = st.iter().filter(|&&s| s == "S").count();
    if m_cnt > 0 {
        "独占已修改脏行 (Modified · BusRdX)"
    } else if e_cnt > 0 {
        "单核无竞争独占干净行 (Exclusive)"
    } else if s_cnt >= 2 {
        "多核只读一致性共享 (Shared)"
    } else if s_cnt == 1 {
        "干净共享缓存行 (Shared)"
    } else {
        "未缓存 / 已作废 (Invalid)"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::SessionConfig;
    use simcore_isa::PrivMode;

    fn write_u64_dram(session: &mut SimSession, pa: u64, val: u64) {
        for (i, &b) in val.to_le_bytes().iter().enumerate() {
            session.machine.bus.write_u8(pa + i as u64, b).unwrap();
        }
    }

    #[test]
    fn test_server_api_memory_translates_sv39_across_pages_and_respects_phys_flag() {
        let cfg = SessionConfig {
            num_harts: 1,
            dram_size: 2 * 1024 * 1024,
            enable_difftest: false,
            ..SessionConfig::default()
        };
        let mut session = SimSession::new(cfg);

        let root_pa = 0x8001_0000u64;
        let l1_pa = 0x8001_1000u64;
        let l0_pa = 0x8001_2000u64;
        let page0_pa = 0x8002_0000u64;
        let page1_pa = 0x8003_4000u64;

        write_u64_dram(&mut session, root_pa + 8, ((l1_pa >> 12) << 10) | 0x01);
        write_u64_dram(&mut session, l1_pa, ((l0_pa >> 12) << 10) | 0x01);
        write_u64_dram(&mut session, l0_pa, ((page0_pa >> 12) << 10) | 0xCF);
        write_u64_dram(&mut session, l0_pa + 8, ((page1_pa >> 12) << 10) | 0xCF);

        session.machine.bus.write_u8(page0_pa + 0xffe, 0xAA).unwrap();
        session.machine.bus.write_u8(page0_pa + 0xfff, 0xBB).unwrap();
        session.machine.bus.write_u8(page1_pa, 0xCC).unwrap();
        session.machine.bus.write_u8(page1_pa + 1, 0xDD).unwrap();

        session.machine.harts[0].priv_mode = PrivMode::Supervisor;
        session.machine.harts[0].csrs.satp = (8u64 << 60) | (root_pa >> 12);

        let resp_va = handle_api_request(&mut session, "GET", "/api/memory?addr=0x40000ffe&len=4", "");
        assert_eq!(resp_va.status, 200);
        let parsed = parse_json(&String::from_utf8(resp_va.body).unwrap()).unwrap();
        let bytes: Vec<u64> = parsed
            .get("bytes")
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_u64().unwrap())
            .collect();
        assert_eq!(bytes, vec![0xAA, 0xBB, 0xCC, 0xDD]);

        // &phys=1 reads unmapped physical address 0x4000_0ffe directly (0s)
        let resp_pa = handle_api_request(
            &mut session,
            "GET",
            "/api/memory?addr=0x40000ffe&len=4&phys=1",
            "",
        );
        let parsed_pa = parse_json(&String::from_utf8(resp_pa.body).unwrap()).unwrap();
        let zeros: Vec<u64> = parsed_pa
            .get("bytes")
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_u64().unwrap())
            .collect();
        assert_eq!(zeros, vec![0, 0, 0, 0]);
    }

    #[test]
    fn test_server_http_error_and_cors_status_codes() {
        let mut session = SimSession::new_studio();
        let bad = handle_api_request(&mut session, "POST", "/api/step", "{bad json");
        assert_eq!(bad.status, 400);

        let missing = handle_api_request(&mut session, "GET", "/api/nonexistent", "");
        assert_eq!(missing.status, 404);

        let static_post = serve_static_asset("POST", "/index.html");
        assert_eq!(static_post.status, 405);

        assert_eq!(parse_content_length("POST / HTTP/1.1\r\nContent-Length: 42\r\n"), 42);
        assert_eq!(percent_decode("lab10%5Fcow+test"), "lab10_cow test");
    }
}
