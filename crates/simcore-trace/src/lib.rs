//! # `simcore-trace` — SimCore 时间旅行反向调试、火焰图/Perfetto 剖析与硬件故障注入引擎
//! # (Time-Travel Reverse Debugging, Interactive SVG FlameGraph / Perfetto Profiler & Fault Injection)
//!
//! `simcore-trace` 是 **SimCore** 教学与系统剖析全系统模拟器的核心可观测性与可靠性子系统，
//! 采用 **零外部依赖纯标准库 Rust (`std` only, `#![forbid(unsafe_code)]`)** 构建，包含三大核心模块：
//!
//! 1. **时间旅行确定性检查点与反向调试 (`timetravel`)**：
//!    - 基于 4KB 稀疏脏页差分（Dirty-Page Diffing）的全系统轻量级快照（将数十 MB 内存压缩至数 KB）；
//!    - `O(1)` 检查点恢复 + 有界确定性重放（`RewindPlan`），原生支撑 `step_back(n)`、`reverse_to_pc(pc)` 与 `reverse_to_last_trap()`。
//! 2. **非侵入式内核剖析器、SVG 火焰图与 Perfetto 导出器 (`profiler`)**：
//!    - 多核 Hart 影子调用栈追踪、Trap/中断嵌套耗时统计、系统调用直方图与 IPC/Cache/TLB 硬件计数器采样；
//!    - 纯 Rust 生成独立交互式暖色系 `<svg>` 火焰图与 Chrome `trace_event` / Perfetto JSON。
//! 3. **硬件故障注入与 OS 韧性压力引擎 (`fault`)**：
//!    - 支持 DRAM 单粒子位翻转、虚假外部中断、VirtIO 扇区损坏、强制 TLB 冲刷与总线周期停顿的单次/周期注入及 Markdown/JSON 评估报告。

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod fault;
pub mod profiler;
pub mod timetravel;

pub use fault::*;
pub use profiler::*;
pub use timetravel::*;

#[cfg(test)]
mod tests {
    use super::*;

    // =========================================================================
    // Strict RFC 8259 JSON Validator for verifying Perfetto & Fault JSON output
    // =========================================================================
    struct SimpleJsonValidator<'a> {
        bytes: &'a [u8],
        pos: usize,
    }

    impl<'a> SimpleJsonValidator<'a> {
        fn validate(src: &'a str) -> Result<(), String> {
            let mut v = Self {
                bytes: src.as_bytes(),
                pos: 0,
            };
            v.skip_ws();
            v.parse_value()?;
            v.skip_ws();
            if v.pos != v.bytes.len() {
                return Err(format!("Trailing characters at byte {}", v.pos));
            }
            Ok(())
        }

        fn skip_ws(&mut self) {
            while self.pos < self.bytes.len() {
                match self.bytes[self.pos] {
                    b' ' | b'\t' | b'\r' | b'\n' => self.pos += 1,
                    _ => break,
                }
            }
        }

        fn peek(&self) -> Option<u8> {
            self.bytes.get(self.pos).copied()
        }

        fn parse_value(&mut self) -> Result<(), String> {
            self.skip_ws();
            match self.peek() {
                Some(b'{') => self.parse_object(),
                Some(b'[') => self.parse_array(),
                Some(b'"') => self.parse_string(),
                Some(b't') => self.expect_literal(b"true"),
                Some(b'f') => self.expect_literal(b"false"),
                Some(b'n') => self.expect_literal(b"null"),
                Some(b'-') | Some(b'0'..=b'9') => self.parse_number(),
                other => Err(format!("Unexpected token {:?} at {}", other, self.pos)),
            }
        }

        fn expect_literal(&mut self, lit: &[u8]) -> Result<(), String> {
            if self.bytes.get(self.pos..self.pos + lit.len()) == Some(lit) {
                self.pos += lit.len();
                Ok(())
            } else {
                Err(format!("Invalid literal at {}", self.pos))
            }
        }

        fn parse_string(&mut self) -> Result<(), String> {
            if self.peek() != Some(b'"') {
                return Err(format!("Expected '\"' at {}", self.pos));
            }
            self.pos += 1;
            while self.pos < self.bytes.len() {
                let b = self.bytes[self.pos];
                self.pos += 1;
                if b == b'"' {
                    return Ok(());
                }
                if b == b'\\' {
                    if self.pos >= self.bytes.len() {
                        return Err("Unterminated escape".to_string());
                    }
                    let esc = self.bytes[self.pos];
                    self.pos += 1;
                    match esc {
                        b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => {}
                        b'u' => {
                            for _ in 0..4 {
                                let Some(h) = self.peek() else {
                                    return Err("Short \\u escape".to_string());
                                };
                                if !h.is_ascii_hexdigit() {
                                    return Err("Bad hex in \\u escape".to_string());
                                }
                                self.pos += 1;
                            }
                        }
                        _ => return Err(format!("Invalid escape \\{}", esc as char)),
                    }
                } else if b < 0x20 {
                    return Err(format!("Unescaped control byte 0x{:02x}", b));
                }
            }
            Err("Unterminated string".to_string())
        }

        fn parse_number(&mut self) -> Result<(), String> {
            if self.peek() == Some(b'-') {
                self.pos += 1;
            }
            match self.peek() {
                Some(b'0') => self.pos += 1,
                Some(b'1'..=b'9') => {
                    while matches!(self.peek(), Some(b'0'..=b'9')) {
                        self.pos += 1;
                    }
                }
                _ => return Err(format!("Invalid number at {}", self.pos)),
            }
            if self.peek() == Some(b'.') {
                self.pos += 1;
                if !matches!(self.peek(), Some(b'0'..=b'9')) {
                    return Err("Expected fraction digits".to_string());
                }
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            if matches!(self.peek(), Some(b'e' | b'E')) {
                self.pos += 1;
                if matches!(self.peek(), Some(b'+' | b'-')) {
                    self.pos += 1;
                }
                if !matches!(self.peek(), Some(b'0'..=b'9')) {
                    return Err("Expected exponent digits".to_string());
                }
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            Ok(())
        }

        fn parse_array(&mut self) -> Result<(), String> {
            self.pos += 1; // '['
            self.skip_ws();
            if self.peek() == Some(b']') {
                self.pos += 1;
                return Ok(());
            }
            loop {
                self.parse_value()?;
                self.skip_ws();
                match self.peek() {
                    Some(b',') => {
                        self.pos += 1;
                        self.skip_ws();
                    }
                    Some(b']') => {
                        self.pos += 1;
                        return Ok(());
                    }
                    other => return Err(format!("Expected ',' or ']' got {:?} at {}", other, self.pos)),
                }
            }
        }

        fn parse_object(&mut self) -> Result<(), String> {
            self.pos += 1; // '{'
            self.skip_ws();
            if self.peek() == Some(b'}') {
                self.pos += 1;
                return Ok(());
            }
            loop {
                self.skip_ws();
                self.parse_string()?;
                self.skip_ws();
                if self.peek() != Some(b':') {
                    return Err(format!("Expected ':' at {}", self.pos));
                }
                self.pos += 1;
                self.parse_value()?;
                self.skip_ws();
                match self.peek() {
                    Some(b',') => {
                        self.pos += 1;
                    }
                    Some(b'}') => {
                        self.pos += 1;
                        return Ok(());
                    }
                    other => return Err(format!("Expected ',' or '}}' got {:?} at {}", other, self.pos)),
                }
            }
        }
    }

    // =========================================================================
    // 1. Time-Travel Engine Unit Tests
    // =========================================================================

    #[test]
    fn test_dirty_page_diff_and_bit_exact_restore() {
        // 1 MiB simulated DRAM (256 pages of 4 KiB)
        let dram_size = 256 * DRAM_PAGE_SIZE;
        let mut baseline = vec![0u8; dram_size];
        // Populate kernel .text on page 0 and .data on page 4
        baseline[0..8].copy_from_slice(&0xdead_beef_cafe_babeu64.to_le_bytes());
        baseline[4 * DRAM_PAGE_SIZE + 16] = 0x7F;

        let mut log = TimeTravelLog::with_baseline(16, 1000, &baseline);
        assert_eq!(log.baseline_nonzero_pages(), 2);
        assert_eq!(log.baseline_size(), dram_size);

        // Snapshot #0: identical to baseline -> 0 dirty pages!
        let mut working = baseline.clone();
        log.record_snapshot(0, 0, vec![HartSnapshot::new(0, 0x8000_0000, 3)], vec![1, 2], &working);
        assert_eq!(log.get_snapshot(0).unwrap().dirty_page_count(), 0);

        // Snapshot #1: modify stack page 255 AND zero out baseline page 4!
        working[255 * DRAM_PAGE_SIZE + 4095] = 0xA5;
        working[4 * DRAM_PAGE_SIZE + 16] = 0x00; // zeroed out a formerly non-zero baseline page!
        let mut hart = HartSnapshot::new(0, 0x8000_0100, 1);
        hart.gpr[2] = 0x8010_0000;
        hart.csr_blob.push((0x180, 0x8000_0000_0008_0001)); // satp
        log.record_snapshot(1200, 1000, vec![hart], vec![9, 9, 9], &working);

        let snap1 = log.get_snapshot(1).unwrap();
        assert_eq!(snap1.dirty_page_count(), 2);

        // Restore Snapshot #1 into a dirty buffer and verify 100% bit-exact match
        let mut restored = vec![0xFFu8; dram_size];
        assert!(log.restore_dram(1, &mut restored));
        assert_eq!(restored, working);

        // Restore Snapshot #0 and verify baseline is 100% intact
        assert!(log.restore_dram(0, &mut restored));
        assert_eq!(restored, baseline);
    }

    #[test]
    fn test_snapshot_compression_ratio_savings() {
        // 16 MiB DRAM (4096 pages), only 2 pages dirtied per snapshot across 4 snapshots
        let dram_size = 16 * 1024 * 1024;
        let baseline = vec![0u8; dram_size];
        let mut log = TimeTravelLog::with_baseline(8, 500, &baseline);

        let mut current = vec![0u8; dram_size];
        for i in 0..4u64 {
            current[(i as usize) * DRAM_PAGE_SIZE] = (i as u8) + 1;
            log.record_snapshot(i * 600, i * 500, vec![HartSnapshot::default()], Vec::new(), &current);
        }

        let used = log.memory_usage_bytes();
        // 4 snapshots with 1..4 dirty pages total < 64 KiB vs 64 MiB uncompressed (> 1000x compression!)
        assert!(used < 64 * 1024, "Expected compact snapshot memory, got {} bytes", used);
        let ratio = log.compression_ratio(dram_size);
        assert!(ratio > 500.0, "Expected compression ratio > 500x, got {:.1}x", ratio);
        assert!(log.space_saving_ratio(dram_size) > 0.99);
    }

    #[test]
    fn test_plan_rewind_exact_and_interpolated_edge_cases() {
        let mut log = TimeTravelLog::new(4, 100);
        assert_eq!(log.plan_rewind(0), None);

        let dram = [0u8; DRAM_PAGE_SIZE];
        // Record at instret = 100, 200, 300 (simulating eviction where 0 is absent)
        log.record_snapshot(100, 100, vec![HartSnapshot::default()], vec![], &dram);
        log.record_snapshot(200, 200, vec![HartSnapshot::default()], vec![], &dram);
        log.record_snapshot(300, 300, vec![HartSnapshot::default()], vec![], &dram);

        // Target strictly before earliest retained checkpoint -> None
        assert_eq!(log.plan_rewind(99), None);

        // Exact hit on checkpoint #0
        assert_eq!(
            log.plan_rewind(100),
            Some(RewindPlan {
                snapshot_index: 0,
                snapshot_instret: 100,
                forward_steps: 0,
            })
        );

        // Mid-interval replay between 200 and 300
        assert_eq!(
            log.plan_rewind(273),
            Some(RewindPlan {
                snapshot_index: 1,
                snapshot_instret: 200,
                forward_steps: 73,
            })
        );

        // Target past latest checkpoint replays from latest checkpoint #2
        assert_eq!(
            log.plan_rewind(345),
            Some(RewindPlan {
                snapshot_index: 2,
                snapshot_instret: 300,
                forward_steps: 45,
            })
        );
    }

    #[test]
    fn test_snapshot_fifo_eviction_and_should_snapshot() {
        let mut log = TimeTravelLog::new(3, 50);
        let dram = [0u8; DRAM_PAGE_SIZE];
        assert!(log.should_snapshot(0));

        for step in [0u64, 50, 100, 150] {
            assert!(log.should_snapshot(step));
            log.record_snapshot(step, step, vec![], vec![], &dram);
            assert!(!log.should_snapshot(step + 49));
        }

        // Max snapshots = 3 -> snapshot at instret 0 was evicted; remaining are 50, 100, 150
        assert_eq!(log.len(), 3);
        assert_eq!(log.get_snapshot(0).unwrap().instret, 50);
        assert_eq!(log.plan_rewind(25), None);
        assert_eq!(
            log.plan_rewind(65),
            Some(RewindPlan {
                snapshot_index: 0,
                snapshot_instret: 50,
                forward_steps: 15,
            })
        );
    }

    #[test]
    fn test_step_back_reverse_to_pc_and_reverse_to_last_trap() {
        let mut log = TimeTravelLog::new(8, 100);
        let dram = [0u8; DRAM_PAGE_SIZE];

        log.record_snapshot(0, 0, vec![HartSnapshot::new(0, 0x8000_0000, 3)], vec![], &dram);
        for i in 1..=250u64 {
            let pc = if i == 137 {
                0x8000_2048 // target breakpoint PC
            } else {
                0x8000_1000 + (i % 16) * 4
            };
            log.record_step(i, 0, pc);
            if i == 188 {
                log.record_trap(i, 0, pc, 13, false); // LoadPageFault at instret 188
            }
            if log.should_snapshot(i) {
                log.record_snapshot(i, i, vec![HartSnapshot::new(0, pc, 1)], vec![], &dram);
            }
        }

        // Current instret is 250; snapshots exist at 0, 100, 200.
        // 1) step_back(15) -> target 235 -> snapshot #2 (200) + 35 steps
        assert_eq!(
            log.step_back(15),
            Some(RewindPlan {
                snapshot_index: 2,
                snapshot_instret: 200,
                forward_steps: 35,
            })
        );
        // Underflow step_back beyond instret 0 -> None
        assert_eq!(log.step_back(251), None);
        assert_eq!(log.step_back(250).unwrap().snapshot_instret, 0);

        // 2) reverse_to_pc(0x8000_2048) -> hit at 137 -> snapshot #1 (100) + 37 steps
        assert_eq!(
            log.reverse_to_pc(0x8000_2048),
            Some(RewindPlan {
                snapshot_index: 1,
                snapshot_instret: 100,
                forward_steps: 37,
            })
        );
        assert_eq!(log.reverse_to_pc(0xdead_beef), None);

        // 3) reverse_to_last_trap() -> trap at 188 -> snapshot #1 (100) + 88 steps
        assert_eq!(
            log.reverse_to_last_trap(),
            Some(RewindPlan {
                snapshot_index: 1,
                snapshot_instret: 100,
                forward_steps: 88,
            })
        );

        // 4) Rewind & truncate future timeline at 150 -> trap at 188 and snapshot at 200 pruned!
        log.truncate_after(150);
        assert_eq!(log.len(), 2);
        assert_eq!(log.reverse_to_last_trap(), None);
    }

    // =========================================================================
    // 2. SymbolTable, Shadow Call Stack, FlameGraph SVG & Perfetto JSON Tests
    // =========================================================================

    #[test]
    fn test_symbol_table_resolve_and_privilege_fallbacks() {
        let mut symtab = SymbolTable::new();
        symtab.add_symbol(0x8000_2000, 0x40, "func");
        symtab.add_symbol(0x8000_3000, 0x80, "sys_write");

        assert_eq!(symtab.resolve(0x8000_2000), "func");
        assert_eq!(symtab.resolve(0x8000_2014), "func+0x14");
        assert_eq!(symtab.resolve(0x8000_1000), "[S-mode:0x80001000]");
        assert_eq!(symtab.resolve(0x0000_1000), "[M-mode:0x1000]");
        assert_eq!(symtab.resolve(0x0001_2000), "[U-mode:0x12000]");
        assert_eq!(symtab.resolve_with_priv(0x8000_0200, 3), "[M-mode:0x80000200]");
    }

    #[test]
    fn test_symbol_table_nm_map_loader() {
        let nm = "\
            80000000 00000020 T _start\n\
            80000020 00000060 T kernel_main\n\
            80000080 T trap_vector\n\
            800000c0 T idle_loop\n";
        let mut symtab = SymbolTable::new();
        assert_eq!(symtab.load_nm_map(nm), 4);
        assert_eq!(symtab.resolve(0x8000_0000), "_start");
        assert_eq!(symtab.resolve(0x8000_0038), "kernel_main+0x18");
        assert_eq!(symtab.resolve(0x8000_0090), "trap_vector+0x10");
    }

    #[test]
    fn test_shadow_call_stack_instruction_stream_and_hotspots() {
        let mut symtab = SymbolTable::new();
        symtab.add_symbol(0x8000_0000, 0x100, "_start");
        symtab.add_symbol(0x8000_1000, 0x100, "kmain");
        symtab.add_symbol(0x8000_2000, 0x100, "kalloc");

        let mut prof = ExecutionProfiler::new(symtab);

        // Instruction-level call/ret sequence (jal inside caller, next PC in callee)
        prof.on_step(0, 0x8000_0000, 3, false, false, 10); // _start setup
        prof.on_step(0, 0x8000_0004, 3, true, false, 5); // jal kmain (in _start)
        prof.on_step(0, 0x8000_1000, 1, false, false, 20); // kmain body
        prof.on_step(0, 0x8000_1008, 1, true, false, 5); // jal kalloc (in kmain)
        prof.on_step(0, 0x8000_2000, 1, false, false, 50); // kalloc body
        prof.on_step(0, 0x8000_200c, 1, false, true, 10); // ret (in kalloc)
        prof.on_step(0, 0x8000_100c, 1, false, true, 10); // ret (in kmain)
        prof.on_step(0, 0x8000_0008, 3, false, false, 5); // back in _start

        assert_eq!(prof.total_cycles(), 115);
        let hotspots = prof.hotspot_report(10);
        assert_eq!(hotspots.len(), 3);

        // Top self-cycles hotspot is kalloc (50 + 10 = 60 self, 60 inclusive)
        assert_eq!(hotspots[0].symbol, "kalloc");
        assert_eq!(hotspots[0].self_cycles, 60);
        assert_eq!(hotspots[0].inclusive_cycles, 60);

        // Second is kmain (20 + 5 + 10 = 35 self, 35 + 60 = 95 inclusive)
        assert_eq!(hotspots[1].symbol, "kmain");
        assert_eq!(hotspots[1].self_cycles, 35);
        assert_eq!(hotspots[1].inclusive_cycles, 95);

        // Third is _start (10 + 5 + 5 = 20 self, 115 inclusive = 100%)
        assert_eq!(hotspots[2].symbol, "_start");
        assert_eq!(hotspots[2].self_cycles, 20);
        assert_eq!(hotspots[2].inclusive_cycles, 115);
        assert!((hotspots[2].inclusive_percent - 100.0).abs() < 1e-6);
    }

    #[test]
    fn test_recursive_function_inclusive_cycles_not_double_counted() {
        let mut symtab = SymbolTable::new();
        symtab.add_symbol(0x8000_0000, 0x100, "boot");
        symtab.add_symbol(0x8000_1000, 0x100, "fib");

        let mut prof = ExecutionProfiler::new(symtab);
        prof.on_step(0, 0x8000_0000, 1, false, false, 10); // boot
        prof.on_step(0, 0x8000_1000, 1, true, false, 20); // fib depth 1
        prof.on_step(0, 0x8000_1008, 1, true, false, 5); // jal fib (recursive)
        prof.on_step(0, 0x8000_1000, 1, false, false, 30); // fib depth 2
        prof.on_step(0, 0x8000_1010, 1, false, true, 5); // ret depth 2 -> depth 1
        prof.on_step(0, 0x8000_1010, 1, false, true, 10); // ret depth 1 -> boot

        let report = prof.hotspot_report(5);
        let fib = report.iter().find(|e| e.symbol == "fib").unwrap();
        assert_eq!(fib.self_cycles, 70);
        // Inclusive cycles of fib must be 70 (never > total 80 despite recursion!)
        assert_eq!(fib.inclusive_cycles, 70);
        assert_eq!(fib.calls, 2);
    }

    #[test]
    fn test_trap_spans_and_syscall_histogram() {
        let mut symtab = SymbolTable::new();
        symtab.add_symbol(0x0001_0000, 0x100, "user_shell");
        symtab.add_symbol(0x8000_4000, 0x100, "stvec_handler");

        let mut prof = ExecutionProfiler::new(symtab);
        prof.on_step(0, 0x0001_0000, 0, false, false, 40);

        // Enter EcallFromU trap
        prof.on_trap_enter(0, 8, false, 0x0001_0004);
        prof.on_syscall(64); // sys_write
        prof.on_syscall(64); // sys_write
        prof.on_syscall(63); // sys_read
        prof.on_step(0, 0x8000_4000, 1, true, false, 25);
        prof.on_trap_exit(0);

        // Resume user_shell seamlessly
        prof.on_step(0, 0x0001_0008, 0, false, false, 35);

        assert_eq!(prof.trap_spans().len(), 1);
        assert_eq!(prof.trap_spans()[0].start_cycle, 40);
        assert_eq!(prof.trap_spans()[0].end_cycle, 65);

        let hist = prof.syscall_histogram();
        assert_eq!(hist.len(), 2);
        assert_eq!(hist[0].sysno, 64);
        assert_eq!(hist[0].name, "sys_write");
        assert_eq!(hist[0].count, 2);
        assert_eq!(hist[1].sysno, 63);
        assert_eq!(hist[1].name, "sys_read");
        assert_eq!(hist[1].count, 1);
    }

    #[test]
    fn test_flamegraph_svg_multi_depth_and_tooltip_format() {
        let mut symtab = SymbolTable::new();
        symtab.add_symbol(0x8000_0000, 0x100, "kernel_entry");
        symtab.add_symbol(0x8000_1000, 0x100, "vfs_write");
        symtab.add_symbol(0x8000_2000, 0x100, "virtio_blk_rw");

        let mut prof = ExecutionProfiler::new(symtab);
        prof.on_step(0, 0x8000_0000, 1, false, false, 7_600);
        prof.on_step(0, 0x8000_1000, 1, true, false, 4_000);
        prof.on_step(0, 0x8000_2000, 1, true, false, 8_400);

        // Total = 20,000 cycles; vfs_write inclusive = 12,400 cycles (62.0%)
        let svg = prof.render_flamegraph_svg("SimCore OS <Kernel & VFS> FlameGraph");
        assert!(svg.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\""));
        assert!(svg.ends_with("</svg>"));
        assert!(svg.contains("SimCore OS &lt;Kernel &amp; VFS&gt; FlameGraph"));
        assert!(svg.contains("<title>all — 20,000 cycles (100.0%)</title>"));
        assert!(svg.contains("<title>kernel_entry — 20,000 cycles (100.0%)</title>"));
        assert!(svg.contains("<title>vfs_write — 12,400 cycles (62.0%)</title>"));
        assert!(svg.contains("<title>virtio_blk_rw — 8,400 cycles (42.0%)</title>"));
        assert!(svg.contains("Reset Zoom"));
        assert!(svg.contains("fill=\"rgb("));
    }

    #[test]
    fn test_empty_profiler_flamegraph_svg_is_valid() {
        let prof = ExecutionProfiler::with_empty_symbols();
        let svg = prof.render_flamegraph_svg("Empty Boot");
        assert!(svg.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\""));
        assert!(svg.contains("<title>all — 0 cycles (0.0%)</title>"));
        assert!(svg.contains("data-orig-x=\"20.00\" data-orig-w=\"1160.00\""));
        assert!(!svg.contains("data-x="));
        assert!(svg.ends_with("</svg>"));
    }

    #[test]
    fn test_chrome_perfetto_trace_json_is_strict_rfc8259() {
        let mut symtab = SymbolTable::new();
        symtab.add_symbol(0x8000_0000, 0x100, "hart_boot");
        symtab.add_symbol(0x8000_1000, 0x100, "sched_tick");

        let mut prof = ExecutionProfiler::new(symtab);
        // Multi-hart activity on Hart 0 and Hart 1
        prof.on_step(0, 0x8000_0000, 1, false, false, 50);
        prof.on_step(1, 0x8000_0000, 1, false, false, 40);
        prof.on_trap_enter(0, 5, true, 0x8000_0010);
        prof.on_step(0, 0x8000_1000, 1, true, false, 30);
        prof.on_step(0, 0x8000_1010, 1, false, true, 5);
        prof.on_trap_exit(0);
        prof.on_syscall(172); // sys_getpid
        prof.sample_counters(0, 85, 1.42, 0.965, 1200, 18);
        prof.sample_counters(1, 40, f64::NAN, 0.910, 640, 4); // NaN must sanitize cleanly!

        let json = prof.export_chrome_trace_json();
        SimpleJsonValidator::validate(&json).expect("Perfetto trace JSON must be strictly valid RFC 8259");
        assert!(json.contains("\"traceEvents\":["));
        assert!(json.contains("\"Hart 0\""));
        assert!(json.contains("\"Hart 1\""));
        assert!(json.contains("\"ph\":\"X\""));
        assert!(json.contains("\"ph\":\"C\""));
        assert!(json.contains("\"tlb_hits\":1200"));
        assert!(json.contains("\"ipc\":1.4200"));
    }

    // =========================================================================
    // 3. Hardware Fault Injection & Resilience Engine Tests
    // =========================================================================

    #[test]
    fn test_fault_injector_one_shot_trigger_and_event_log() {
        let mut inj = FaultInjector::new();
        let id = inj.add_one_shot(
            "seu_page_table_root",
            500,
            FaultAction::FlipDramBit {
                paddr: 0x8000_4000,
                xor_mask: 1 << 7,
            },
        );

        assert!(inj.poll(0).is_empty());
        assert!(inj.poll(499).is_empty());

        let fired = inj.poll(500);
        assert_eq!(
            fired,
            vec![FaultAction::FlipDramBit {
                paddr: 0x8000_4000,
                xor_mask: 1 << 7,
            }]
        );
        // Must never fire a second time
        assert!(inj.poll(500).is_empty());
        assert!(inj.poll(1000).is_empty());
        assert_eq!(inj.fires_for_rule(id), Some(1));
        assert_eq!(inj.event_log().len(), 1);
        assert_eq!(inj.event_log()[0].fired_at_instret, 500);
    }

    #[test]
    fn test_fault_injector_periodic_schedule_and_max_fires() {
        let mut inj = FaultInjector::new();
        let id = inj.add_periodic(
            "spurious_uart_irq",
            100,
            50,
            3,
            FaultAction::InjectSpuriousIrq { irq: 10 },
        );

        assert!(inj.poll(99).is_empty());
        assert_eq!(inj.poll(100).len(), 1); // #1 (next = 150)
        assert!(inj.poll(149).is_empty());
        assert_eq!(inj.poll(152).len(), 1); // #2 stepped at 152, non-drifting next = 200!
        assert!(inj.poll(199).is_empty());
        assert_eq!(inj.poll(200).len(), 1); // #3 (max_fires = 3 reached!)
        assert!(inj.poll(250).is_empty());
        assert!(inj.poll(500).is_empty());

        assert_eq!(inj.fires_for_rule(id), Some(3));
        let fired_instrets: Vec<u64> = inj.event_log().iter().map(|e| e.fired_at_instret).collect();
        assert_eq!(fired_instrets, vec![100, 152, 200]);
    }

    #[test]
    fn test_fault_injector_zero_max_fires_and_suspend_resume() {
        let mut inj = FaultInjector::with_rules(vec![
            FaultRule {
                id: 10,
                name: "disabled_rule".to_string(),
                trigger_instret: 10,
                repeat_every: Some(10),
                max_fires: 0,
                action: FaultAction::ForceTlbFlush,
            },
            FaultRule {
                id: 11,
                name: "bus_congestion".to_string(),
                trigger_instret: 20,
                repeat_every: None,
                max_fires: 1,
                action: FaultAction::StallBusCycles { extra_cycles: 12 },
            },
        ]);

        // Rule #10 has max_fires = 0 -> never fires
        assert!(inj.poll(15).is_empty());

        // Suspend injector at instret 20 -> rule #11 deferred while disabled
        inj.set_enabled(false);
        assert!(inj.poll(25).is_empty());

        // Re-enable at instret 30 -> rule #11 fires immediately!
        inj.set_enabled(true);
        assert_eq!(
            inj.poll(30),
            vec![FaultAction::StallBusCycles { extra_cycles: 12 }]
        );
    }

    #[test]
    fn test_fault_injector_reset_and_remove_rule() {
        let mut inj = FaultInjector::new();
        let r1 = inj.add_one_shot("tlb_flush", 10, FaultAction::ForceTlbFlush);
        let r2 = inj.add_one_shot(
            "virtio_corrupt",
            20,
            FaultAction::CorruptVirtioSector {
                sector: 3,
                xor_byte: 0xFF,
            },
        );

        assert_eq!(inj.poll(25).len(), 2);
        assert_eq!(inj.total_fires(), 2);

        inj.reset();
        assert_eq!(inj.total_fires(), 0);
        assert!(inj.remove_rule(r1));
        assert_eq!(inj.rule_count(), 1);
        let actions = inj.poll(25);
        assert_eq!(actions.len(), 1);
        assert_eq!(inj.fires_for_rule(r2), Some(1));
    }

    #[test]
    fn test_dram_bit_flip_and_virtio_sector_corruption_helpers() {
        let mut dram = vec![0u8; 64];
        assert!(apply_dram_bit_flip(
            &mut dram,
            0x8000_0000,
            0x8000_0008,
            0x0102_0304_0506_0708
        ));
        assert_eq!(
            u64::from_le_bytes(dram[8..16].try_into().unwrap()),
            0x0102_0304_0506_0708
        );
        // Out-of-range physical address returns false safely
        assert!(!apply_dram_bit_flip(&mut dram, 0x8000_0000, 0x7000_0000, 1));

        let mut disk = vec![0u8; 4 * VIRTIO_SECTOR_BYTES];
        let touched = apply_virtio_sector_corruption(&mut disk, 2, 0x5A);
        assert_eq!(touched, 8); // 512 / 64 = 8 corrupted stripe bytes
        assert_eq!(disk[2 * VIRTIO_SECTOR_BYTES], 0x5A);
        assert_eq!(disk[0], 0x00);
    }

    #[test]
    fn test_fault_resilience_markdown_and_json_reports() {
        let mut inj = FaultInjector::new();
        let r1 = inj.add_one_shot(
            "dram_ecc_test",
            100,
            FaultAction::FlipDramBit {
                paddr: 0x8020_0000,
                xor_mask: 1,
            },
        );
        let _ = inj.add_periodic(
            "tlb_shootdown_stress",
            200,
            100,
            2,
            FaultAction::ForceTlbFlush,
        );

        inj.poll(100);
        inj.record_recovery(112, Some(r1), "Kernel scrub handler corrected single-bit flip");
        inj.poll(200);
        inj.poll(300);

        let md = inj.export_markdown_report();
        assert!(md.contains("# SimCore Hardware Fault Injection & OS Resilience Report"));
        assert!(md.contains("dram_ecc_test"));
        assert!(md.contains("Kernel scrub handler corrected single-bit flip"));

        let json = inj.export_json_report();
        SimpleJsonValidator::validate(&json)
            .expect("Fault resilience JSON report must be strictly valid RFC 8259");
        assert!(json.contains("\"totalFires\":3"));
        assert!(json.contains("\"FlipDramBit\""));
    }

    #[test]
    fn test_thousand_comma_formatter() {
        assert_eq!(format_u64_commas(0), "0");
        assert_eq!(format_u64_commas(999), "999");
        assert_eq!(format_u64_commas(12_400), "12,400");
        assert_eq!(format_u64_commas(1_234_567_890), "1,234,567,890");
    }

    #[test]
    fn test_multi_hart_concurrent_shadow_stacks() {
        let mut symtab = SymbolTable::new();
        symtab.add_symbol(0x8000_0000, 0x100, "smp_boot");
        symtab.add_symbol(0x8000_1000, 0x100, "hart0_sched");
        symtab.add_symbol(0x8000_2000, 0x100, "hart1_worker");

        let mut prof = ExecutionProfiler::new(symtab);
        prof.on_step(0, 0x8000_0000, 1, false, false, 10);
        prof.on_step(1, 0x8000_0000, 1, false, false, 10);
        prof.on_step(0, 0x8000_1000, 1, true, false, 40);
        prof.on_step(1, 0x8000_2000, 1, true, false, 50);

        assert_eq!(prof.total_cycles(), 110);
        let top = prof.hotspot_report(5);
        assert_eq!(top[0].symbol, "hart1_worker");
        assert_eq!(top[0].self_cycles, 50);
        assert_eq!(top[1].symbol, "hart0_sched");
        assert_eq!(top[1].self_cycles, 40);
    }

    #[test]
    fn test_unsymbolized_sequential_steps_stay_in_single_frame() {
        let mut prof = ExecutionProfiler::with_empty_symbols();
        prof.on_step(0, 0x8000_1000, 1, false, false, 5);
        prof.on_step(0, 0x8000_1004, 1, false, false, 5);
        prof.on_step(0, 0x8000_1008, 1, false, false, 5);

        let top = prof.hotspot_report(10);
        assert_eq!(top.len(), 1);
        assert_eq!(top[0].symbol, "[S-mode:0x80001000]");
        assert_eq!(top[0].self_cycles, 15);
    }

    #[test]
    fn test_partial_tail_page_diff_and_restore() {
        let odd_size = DRAM_PAGE_SIZE * 2 + 333;
        let mut baseline = vec![0u8; odd_size];
        baseline[DRAM_PAGE_SIZE * 2 + 10] = 0x42;

        let mut log = TimeTravelLog::with_baseline(4, 10, &baseline);
        let mut modified = baseline.clone();
        modified[DRAM_PAGE_SIZE * 2 + 332] = 0x99;
        log.record_snapshot(10, 10, vec![], vec![], &modified);

        let mut out = vec![0xAAu8; odd_size];
        assert!(log.restore_dram(0, &mut out));
        assert_eq!(out, modified);
    }

    #[test]
    fn test_push_prebuilt_snapshot_and_duplicate_instret_rewind() {
        let mut log = TimeTravelLog::new(8, 100);
        log.push_snapshot(MachineSnapshot {
            id: 0,
            cycle: 50,
            instret: 100,
            harts: vec![HartSnapshot::new(0, 0x8000_0010, 1)],
            device_blob: vec![1],
            dirty_pages: vec![],
        });
        log.push_snapshot(MachineSnapshot {
            id: 0,
            cycle: 55,
            instret: 100,
            harts: vec![HartSnapshot::new(0, 0x8000_0014, 1)],
            device_blob: vec![2],
            dirty_pages: vec![],
        });

        // Should select the latest snapshot (#1) when instret ties at 100
        let plan = log.plan_rewind(100).unwrap();
        assert_eq!(plan.snapshot_index, 1);
        assert_eq!(plan.forward_steps, 0);
    }

    #[test]
    fn test_custom_named_syscalls_and_direct_callee_convention() {
        let mut symtab = SymbolTable::new();
        symtab.add_symbol(0x8000_0000, 0x80, "simos_init");
        symtab.add_symbol(0x8000_1000, 0x80, "simos_task_spawn");

        let mut prof = ExecutionProfiler::new(symtab);
        prof.on_step(0, 0x8000_0000, 1, false, false, 15);
        // Direct callee convention: `is_call = true` already at callee entry PC
        prof.on_step(0, 0x8000_1000, 1, true, false, 25);
        // Caller-PC return convention: `is_ret = true` already back at caller PC
        prof.on_step(0, 0x8000_0010, 1, false, true, 10);
        prof.on_syscall_named(500, "simos_debug_print");

        let hist = prof.syscall_histogram();
        assert_eq!(hist[0].name, "simos_debug_print");

        let hotspots = prof.hotspot_report(5);
        let init_entry = hotspots.iter().find(|h| h.symbol == "simos_init").unwrap();
        let spawn_entry = hotspots
            .iter()
            .find(|h| h.symbol == "simos_task_spawn")
            .unwrap();
        assert_eq!(init_entry.self_cycles, 25);
        assert_eq!(init_entry.inclusive_cycles, 50);
        assert_eq!(spawn_entry.self_cycles, 25);
    }

    #[test]
    fn test_fault_periodic_zero_period_and_json_escaping() {
        let mut inj = FaultInjector::new();
        let id = inj.add_periodic(
            "quote\"slash\\test\nrule",
            10,
            0, // zero period must never infinite-loop!
            2,
            FaultAction::ForceTlbFlush,
        );
        assert_eq!(inj.poll(10).len(), 1);
        assert!(inj.poll(10).is_empty()); // advances to 11
        assert_eq!(inj.poll(11).len(), 1);
        assert!(inj.poll(12).is_empty()); // exhausted at max_fires = 2
        assert_eq!(inj.fires_for_rule(id), Some(2));

        inj.record_recovery(12, Some(id), "Recovered from \"quoted\" &\nmultiline log");
        let json = inj.export_json_report();
        SimpleJsonValidator::validate(&json).expect("Escaped characters must produce valid JSON");
    }

    #[test]
    fn test_frameless_thunk_first_instruction_call_stack() {
        let mut symtab = SymbolTable::new();
        symtab.add_symbol(0x8000_0000, 0x40, "main");
        symtab.add_symbol(0x8000_1000, 0x20, "thunk_wrapper");
        symtab.add_symbol(0x8000_2000, 0x40, "leaf_worker");

        let mut prof = ExecutionProfiler::new(symtab);
        prof.on_step(0, 0x8000_0000, 1, false, false, 10); // main prologue
        prof.on_step(0, 0x8000_0004, 1, true, false, 4); // jal thunk_wrapper
        // Frameless wrapper whose VERY FIRST instruction at 0x8000_1000 is `jal leaf_worker`!
        prof.on_step(0, 0x8000_1000, 1, true, false, 4);
        prof.on_step(0, 0x8000_2000, 1, false, false, 20); // leaf_worker body
        prof.on_step(0, 0x8000_2004, 1, false, true, 4); // ret from leaf_worker -> thunk_wrapper
        prof.on_step(0, 0x8000_1004, 1, false, true, 4); // ret from thunk_wrapper -> main
        prof.on_step(0, 0x8000_0008, 1, false, false, 6); // back in main!

        assert_eq!(prof.total_cycles(), 52);
        let hotspots = prof.hotspot_report(10);
        let main_h = hotspots.iter().find(|h| h.symbol == "main").unwrap();
        let thunk_h = hotspots
            .iter()
            .find(|h| h.symbol == "thunk_wrapper")
            .unwrap();
        let leaf_h = hotspots
            .iter()
            .find(|h| h.symbol == "leaf_worker")
            .unwrap();

        assert_eq!(leaf_h.self_cycles, 24);
        assert_eq!(leaf_h.inclusive_cycles, 24);
        assert_eq!(thunk_h.self_cycles, 8);
        assert_eq!(thunk_h.inclusive_cycles, 32);
        assert_eq!(main_h.self_cycles, 20);
        assert_eq!(main_h.inclusive_cycles, 52);

        let svg = prof.render_flamegraph_svg("Thunk Test");
        assert!(svg.contains("<title>thunk_wrapper — 32 cycles (61.5%)</title>"));
        assert!(svg.contains("<title>leaf_worker — 24 cycles (46.2%)</title>"));
    }

    #[test]
    fn test_symbol_table_many_local_zero_size_labels() {
        let mut symtab = SymbolTable::new();
        symtab.add_symbol(0x8000_4000, 0x400, "big_dispatch_loop");
        for i in 1..=64u64 {
            symtab.add_symbol(0x8000_4000 + i * 4, 0, format!(".LBB0_{}", i));
        }
        // PC after 64 zero-size local labels still resolves to enclosing `big_dispatch_loop`!
        assert_eq!(
            symtab.resolve(0x8000_4202),
            "big_dispatch_loop+0x202"
        );
    }

    #[test]
    fn test_post_rewind_snapshot_prunes_stale_steps_and_traps() {
        let mut log = TimeTravelLog::new(8, 100);
        let dram = [0u8; DRAM_PAGE_SIZE];

        log.record_snapshot(100, 100, vec![HartSnapshot::new(0, 0x8000_0000, 1)], vec![], &dram);
        log.record_step(150, 0, 0x8000_dead);
        log.record_trap(170, 0, 0x8000_beef, 15, false);
        assert_eq!(log.current_instret(), 170);

        // Rewind to 120 (which is >= last snapshot 100, but < current_instret 170) and take a snapshot
        log.record_snapshot(120, 120, vec![HartSnapshot::new(0, 0x8000_0020, 1)], vec![], &dram);

        assert_eq!(log.current_instret(), 120);
        assert!(log.trap_history().is_empty());
        assert_eq!(log.reverse_to_pc_before(0x8000_dead, 200), None);
    }

    #[test]
    fn test_symbol_table_200_local_zero_size_labels_and_u64_max_boundary() {
        let mut symtab = SymbolTable::new();
        symtab.add_symbol(0x8000_0000, 0x1000, "big_kernel_fn");
        for i in 1..=200u64 {
            symtab.add_symbol(0x8000_0000 + i * 4, 0, format!(".L_local_{}", i));
        }

        // Lookup past 200 zero-size local labels must still find the enclosing span.
        let (entry, off) = symtab.lookup(0x8000_0f00).unwrap();
        assert_eq!(entry.name, "big_kernel_fn");
        assert_eq!(off, 0xf00);

        // Exact hit on a zero-size local label resolves cleanly with offset 0.
        let (lbl, lbl_off) = symtab.lookup(0x8000_0320).unwrap();
        assert_eq!(lbl.name, ".L_local_200");
        assert_eq!(lbl_off, 0);

        // Unmapped hole terminates cleanly.
        assert_eq!(symtab.lookup(0x8000_2000), None);

        // Out-of-order insertion overlapping earlier spans updates prefix maxima properly.
        symtab.add_symbol(0x8000_3000, 0x20, "inner_short");
        symtab.add_symbol(0x8000_2800, 0x1000, "outer_spanning");
        let (outer, outer_off) = symtab.lookup(0x8000_3400).unwrap();
        assert_eq!(outer.name, "outer_spanning");
        assert_eq!(outer_off, 0xc00);

        // Span extending up to u64::MAX must match u64::MAX exactly.
        symtab.add_symbol(u64::MAX - 3, 4, "high_vec");
        let (high, high_off) = symtab.lookup(u64::MAX).unwrap();
        assert_eq!(high.name, "high_vec");
        assert_eq!(high_off, 3);

        // Zero-size symbol located directly at u64::MAX.
        let mut max_zero = SymbolTable::new();
        max_zero.add_symbol(u64::MAX, 0, "top_zero");
        assert_eq!(max_zero.lookup(u64::MAX).unwrap().0.name, "top_zero");
        assert_eq!(max_zero.lookup(u64::MAX - 1), None);
    }

    #[test]
    fn test_profiler_hardware_trap_vector_without_is_call_and_nested_irq() {
        let mut symtab = SymbolTable::new();
        symtab.add_symbol(0x0001_0000, 0x100, "user_app");
        symtab.add_symbol(0x8000_4000, 0x100, "stvec_handler");
        symtab.add_symbol(0x8000_5000, 0x100, "ext_irq_handler");

        let mut prof = ExecutionProfiler::new(symtab);
        prof.on_step(0, 0x0001_0000, 0, false, false, 20);

        // Hardware trap vectoring enters `stvec_handler` with `is_call = false`.
        prof.on_trap_enter(0, 5, true, 0x0001_0004);
        prof.on_step(0, 0x8000_4000, 1, false, false, 15);
        prof.on_step(0, 0x8000_4004, 1, false, false, 10);

        // Nested external interrupt handled inside `ext_irq_handler` with `is_call = false`.
        prof.on_trap_enter(0, 9, true, 0x8000_4008);
        prof.on_step(0, 0x8000_5000, 1, false, false, 12);
        prof.on_trap_exit(0);

        // Back in outer `stvec_handler`, then `sret` to `user_app`.
        prof.on_step(0, 0x8000_4008, 1, false, false, 5);
        prof.on_trap_exit(0);
        prof.on_step(0, 0x0001_0004, 0, false, false, 10);

        assert_eq!(prof.total_cycles(), 72);
        assert_eq!(prof.trap_spans().len(), 2);

        let report = prof.hotspot_report(20);
        let stvec = report.iter().find(|h| h.symbol == "stvec_handler").unwrap();
        let ext = report.iter().find(|h| h.symbol == "ext_irq_handler").unwrap();
        let timer_trap = report
            .iter()
            .find(|h| h.symbol == "[IRQ:SupervisorTimer(#5)]")
            .unwrap();
        let user = report.iter().find(|h| h.symbol == "user_app").unwrap();

        assert_eq!(stvec.self_cycles, 30);
        assert_eq!(stvec.inclusive_cycles, 42);
        assert_eq!(stvec.calls, 1);

        assert_eq!(ext.self_cycles, 12);
        assert_eq!(ext.inclusive_cycles, 12);
        assert_eq!(ext.calls, 1);

        assert_eq!(timer_trap.self_cycles, 0);
        assert_eq!(timer_trap.inclusive_cycles, 42);

        assert_eq!(user.self_cycles, 30);
        assert_eq!(user.inclusive_cycles, 72);
    }

    #[test]
    fn test_timetravel_set_current_instret_then_step_prunes_stale_future_history() {
        let mut log = TimeTravelLog::new(8, 100);
        let dram = [0u8; DRAM_PAGE_SIZE];

        log.record_step(10, 0, 0x8000_0010);
        log.record_step(20, 0, 0x8000_0020);
        log.record_step(30, 0, 0x8000_0030);
        log.record_trap(35, 0, 0x8000_0034, 5, true);
        log.record_step(40, 0, 0x8000_0040);
        log.record_snapshot(40, 40, vec![HartSnapshot::new(0, 0x8000_0040, 1)], vec![], &dram);

        // Move cursor back to 20 explicitly, then take a divergent step at 21 (> 20).
        log.set_current_instret(20);
        log.record_step(21, 0, 0x8000_0099);

        let recorded_instrets: Vec<u64> = log.step_history().iter().map(|e| e.instret).collect();
        assert_eq!(recorded_instrets, vec![10, 20, 21]);
        assert!(log.trap_history().is_empty());
        assert!(log.snapshots().iter().all(|s| s.instret <= 21));
        assert_eq!(log.reverse_to_pc_before(0x8000_0030, 100), None);
        assert_eq!(log.reverse_to_pc_before(0x8000_0040, 100), None);
    }
}
