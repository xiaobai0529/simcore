//! Integration test verifying `labs/lab8_sysc_shell/kernel.sc` compiles cleanly at `-O0`, `-O1`,
//! and `-O2` (`emit_boot_header: true`) and executes deterministically to print the exact
//! `[PASS] Lab8: SysC Optimizing Compiler Kernel Shell & Diagnostics Verified!` banner.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use simcore_compiler::{compile, CompileOptions};

fn lab8_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("labs")
        .join("lab8_sysc_shell")
}

struct Lab8Vm {
    regs: [u64; 32],
    mem: Vec<u8>,
    dram_base: u64,
    uart_tx: Vec<u8>,
    cycles: u64,
    halted: bool,
}

impl Lab8Vm {
    fn execute(asm: &str) -> Self {
        let dram_base = 0x8000_0000u64;
        let mem_size = 0x0010_0000usize;
        let mut mem = vec![0u8; mem_size];
        let mut labels: HashMap<String, u64> = HashMap::new();
        let mut text_insns: Vec<String> = Vec::new();
        let mut in_data = false;
        let mut data_cursor: usize = 0x0004_0000;
        let mut pending_relocs: Vec<(usize, String)> = Vec::new();

        for raw in asm.lines() {
            let line = Self::strip_comment_quote_aware(raw).trim();
            if line.is_empty() {
                continue;
            }
            if line == ".data" {
                in_data = true;
                continue;
            }
            if line == ".text" || line == ".section .text" {
                in_data = false;
                continue;
            }
            if line.starts_with(".globl ") {
                continue;
            }
            if let Some(rest) = line.strip_prefix(".align ") {
                if in_data {
                    let p2: u32 = rest.trim().parse().unwrap_or(0);
                    let align = 1usize << p2;
                    data_cursor = (data_cursor + align - 1) & !(align - 1);
                }
                continue;
            }
            if let Some(lbl) = line.strip_suffix(':') {
                let addr = if in_data {
                    dram_base + data_cursor as u64
                } else {
                    dram_base + (text_insns.len() as u64) * 4
                };
                labels.insert(lbl.trim().to_string(), addr);
                continue;
            }

            if in_data {
                if let Some(rest) = line.strip_prefix(".byte ") {
                    let v = Self::parse_num(rest.trim()).unwrap();
                    mem[data_cursor] = v as u8;
                    data_cursor += 1;
                } else if let Some(rest) = line.strip_prefix(".word ") {
                    let v = Self::parse_num(rest.trim()).unwrap();
                    mem[data_cursor..data_cursor + 4].copy_from_slice(&(v as i32).to_le_bytes());
                    data_cursor += 4;
                } else if let Some(rest) = line.strip_prefix(".quad ") {
                    let tok = rest.trim();
                    if let Some(v) = Self::parse_num(tok) {
                        mem[data_cursor..data_cursor + 8]
                            .copy_from_slice(&(v as u64).to_le_bytes());
                    } else {
                        pending_relocs.push((data_cursor, tok.to_string()));
                    }
                    data_cursor += 8;
                } else if let Some(rest) = line.strip_prefix(".asciz ") {
                    let s = Self::unescape_asciz(rest.trim());
                    for b in s.bytes() {
                        mem[data_cursor] = b;
                        data_cursor += 1;
                    }
                    mem[data_cursor] = 0;
                    data_cursor += 1;
                }
            } else {
                text_insns.push(line.to_string());
            }
        }

        for (off, sym) in pending_relocs {
            let addr = *labels.get(&sym).expect("relocated symbol");
            mem[off..off + 8].copy_from_slice(&addr.to_le_bytes());
        }

        let mut vm = Self {
            regs: [0u64; 32],
            mem,
            dram_base,
            uart_tx: Vec::new(),
            cycles: 0,
            halted: false,
        };

        let mut pc = *labels.get("_start").expect("_start boot entry");
        for _ in 0..100_000 {
            let idx = ((pc - dram_base) / 4) as usize;
            let insn = &text_insns[idx];
            vm.regs[0] = 0;
            vm.cycles += 1;
            if insn == "ebreak" {
                vm.halted = true;
                break;
            }
            let mut next_pc = pc + 4;
            vm.exec_insn(insn, pc, &labels, &mut next_pc);
            vm.regs[0] = 0;
            pc = next_pc;
        }
        vm
    }

    fn reg_idx(name: &str) -> usize {
        match name.trim() {
            "zero" | "x0" => 0,
            "ra" | "x1" => 1,
            "sp" | "x2" => 2,
            "gp" | "x3" => 3,
            "tp" | "x4" => 4,
            "t0" | "x5" => 5,
            "t1" | "x6" => 6,
            "t2" | "x7" => 7,
            "s0" | "fp" | "x8" => 8,
            "s1" | "x9" => 9,
            "a0" | "x10" => 10,
            "a1" | "x11" => 11,
            "a2" | "x12" => 12,
            "a3" | "x13" => 13,
            "a4" | "x14" => 14,
            "a5" | "x15" => 15,
            "a6" | "x16" => 16,
            "a7" | "x17" => 17,
            "t3" | "x28" => 28,
            "t4" | "x29" => 29,
            "t5" | "x30" => 30,
            "t6" | "x31" => 31,
            other => panic!("unsupported register `{other}`"),
        }
    }

    fn strip_comment_quote_aware(s: &str) -> &str {
        let mut in_quotes = false;
        let mut escaped = false;
        for (idx, ch) in s.char_indices() {
            if escaped {
                escaped = false;
                continue;
            }
            if ch == '\\' && in_quotes {
                escaped = true;
                continue;
            }
            if ch == '"' {
                in_quotes = !in_quotes;
                continue;
            }
            if ch == '#' && !in_quotes {
                return &s[..idx];
            }
        }
        s
    }

    fn parse_num(s: &str) -> Option<i64> {
        let t = s.trim();
        if let Some(h) = t.strip_prefix("-0x") {
            u64::from_str_radix(h, 16)
                .ok()
                .map(|v| (v as i64).wrapping_neg())
        } else if let Some(h) = t.strip_prefix("0x") {
            u64::from_str_radix(h, 16).ok().map(|v| v as i64)
        } else {
            t.parse::<i64>().ok()
        }
    }

    fn unescape_asciz(quoted: &str) -> String {
        let inner = quoted.strip_prefix('"').unwrap().strip_suffix('"').unwrap();
        let mut out = String::new();
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                match chars.next().unwrap() {
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    '0' => out.push('\0'),
                    '\\' => out.push('\\'),
                    '"' => out.push('"'),
                    other => out.push(other),
                }
            } else {
                out.push(c);
            }
        }
        out
    }

    fn parse_mem_op(op: &str) -> (i64, usize) {
        let open = op.find('(').unwrap();
        let close = op.find(')').unwrap();
        let off: i64 = op[..open].trim().parse().unwrap();
        let base = Self::reg_idx(&op[open + 1..close]);
        (off, base)
    }

    fn read_bytes(&self, addr: u64, n: usize) -> u64 {
        if (0x1000_0000..0x1000_0100).contains(&addr) {
            return if addr == 0x1000_0005 { 0x60 } else { 0 };
        }
        let off = (addr - self.dram_base) as usize;
        let mut buf = [0u8; 8];
        buf[..n].copy_from_slice(&self.mem[off..off + n]);
        u64::from_le_bytes(buf)
    }

    fn write_bytes(&mut self, addr: u64, n: usize, val: u64) {
        if (0x1000_0000..0x1000_0100).contains(&addr) {
            if addr == 0x1000_0000 && n == 1 {
                self.uart_tx.push(val as u8);
            }
            return;
        }
        let off = (addr - self.dram_base) as usize;
        let bytes = val.to_le_bytes();
        self.mem[off..off + n].copy_from_slice(&bytes[..n]);
    }

    fn read_csr(&self, csr: u16) -> u64 {
        match csr {
            0x300 => 0x0000_000a_0000_1800, // mstatus (MPP=M, SXL=64, UXL=64)
            0x301 => 0x8000_0000_0014_1105, // misa (RV64IMACSU)
            0xB00 | 0xC00 => self.cycles,   // mcycle / cycle
            0xF14 => 0,                     // mhartid = 0
            _ => 0,
        }
    }

    fn exec_insn(
        &mut self,
        insn: &str,
        pc: u64,
        labels: &HashMap<String, u64>,
        next_pc: &mut u64,
    ) {
        if insn == "ret" {
            *next_pc = self.regs[1];
            return;
        }
        let (mnem, rest) = insn.split_once(' ').unwrap();
        let ops: Vec<&str> = rest.split(',').map(str::trim).collect();
        match mnem {
            "li" => self.regs[Self::reg_idx(ops[0])] = Self::parse_num(ops[1]).unwrap() as u64,
            "la" => self.regs[Self::reg_idx(ops[0])] = *labels.get(ops[1]).expect("la label"),
            "mv" => self.regs[Self::reg_idx(ops[0])] = self.regs[Self::reg_idx(ops[1])],
            "addi" => {
                let (rd, rs) = (Self::reg_idx(ops[0]), Self::reg_idx(ops[1]));
                self.regs[rd] = self.regs[rs].wrapping_add(Self::parse_num(ops[2]).unwrap() as u64);
            }
            "addiw" => {
                let (rd, rs) = (Self::reg_idx(ops[0]), Self::reg_idx(ops[1]));
                let imm = Self::parse_num(ops[2]).unwrap() as i32;
                self.regs[rd] = (self.regs[rs] as i32).wrapping_add(imm) as i64 as u64;
            }
            "add" => {
                let (rd, r1, r2) = (
                    Self::reg_idx(ops[0]),
                    Self::reg_idx(ops[1]),
                    Self::reg_idx(ops[2]),
                );
                self.regs[rd] = self.regs[r1].wrapping_add(self.regs[r2]);
            }
            "sub" => {
                let (rd, r1, r2) = (
                    Self::reg_idx(ops[0]),
                    Self::reg_idx(ops[1]),
                    Self::reg_idx(ops[2]),
                );
                self.regs[rd] = self.regs[r1].wrapping_sub(self.regs[r2]);
            }
            "mul" => {
                let (rd, r1, r2) = (
                    Self::reg_idx(ops[0]),
                    Self::reg_idx(ops[1]),
                    Self::reg_idx(ops[2]),
                );
                self.regs[rd] = self.regs[r1].wrapping_mul(self.regs[r2]);
            }
            "div" => {
                let (rd, r1, r2) = (
                    Self::reg_idx(ops[0]),
                    Self::reg_idx(ops[1]),
                    Self::reg_idx(ops[2]),
                );
                self.regs[rd] =
                    (self.regs[r1] as i64).wrapping_div(self.regs[r2] as i64) as u64;
            }
            "divu" => {
                let (rd, r1, r2) = (
                    Self::reg_idx(ops[0]),
                    Self::reg_idx(ops[1]),
                    Self::reg_idx(ops[2]),
                );
                self.regs[rd] = self.regs[r1].wrapping_div(self.regs[r2]);
            }
            "rem" => {
                let (rd, r1, r2) = (
                    Self::reg_idx(ops[0]),
                    Self::reg_idx(ops[1]),
                    Self::reg_idx(ops[2]),
                );
                self.regs[rd] =
                    (self.regs[r1] as i64).wrapping_rem(self.regs[r2] as i64) as u64;
            }
            "remu" => {
                let (rd, r1, r2) = (
                    Self::reg_idx(ops[0]),
                    Self::reg_idx(ops[1]),
                    Self::reg_idx(ops[2]),
                );
                self.regs[rd] = self.regs[r1].wrapping_rem(self.regs[r2]);
            }
            "and" => {
                let (rd, r1, r2) = (
                    Self::reg_idx(ops[0]),
                    Self::reg_idx(ops[1]),
                    Self::reg_idx(ops[2]),
                );
                self.regs[rd] = self.regs[r1] & self.regs[r2];
            }
            "andi" => {
                let (rd, rs) = (Self::reg_idx(ops[0]), Self::reg_idx(ops[1]));
                self.regs[rd] = self.regs[rs] & (Self::parse_num(ops[2]).unwrap() as u64);
            }
            "or" => {
                let (rd, r1, r2) = (
                    Self::reg_idx(ops[0]),
                    Self::reg_idx(ops[1]),
                    Self::reg_idx(ops[2]),
                );
                self.regs[rd] = self.regs[r1] | self.regs[r2];
            }
            "ori" => {
                let (rd, rs) = (Self::reg_idx(ops[0]), Self::reg_idx(ops[1]));
                self.regs[rd] = self.regs[rs] | (Self::parse_num(ops[2]).unwrap() as u64);
            }
            "xor" => {
                let (rd, r1, r2) = (
                    Self::reg_idx(ops[0]),
                    Self::reg_idx(ops[1]),
                    Self::reg_idx(ops[2]),
                );
                self.regs[rd] = self.regs[r1] ^ self.regs[r2];
            }
            "xori" => {
                let (rd, rs) = (Self::reg_idx(ops[0]), Self::reg_idx(ops[1]));
                self.regs[rd] = self.regs[rs] ^ (Self::parse_num(ops[2]).unwrap() as u64);
            }
            "sll" => {
                let (rd, r1, r2) = (
                    Self::reg_idx(ops[0]),
                    Self::reg_idx(ops[1]),
                    Self::reg_idx(ops[2]),
                );
                self.regs[rd] = self.regs[r1].wrapping_shl((self.regs[r2] & 63) as u32);
            }
            "slli" => {
                let (rd, rs) = (Self::reg_idx(ops[0]), Self::reg_idx(ops[1]));
                let sh = (Self::parse_num(ops[2]).unwrap() & 63) as u32;
                self.regs[rd] = self.regs[rs].wrapping_shl(sh);
            }
            "srl" => {
                let (rd, r1, r2) = (
                    Self::reg_idx(ops[0]),
                    Self::reg_idx(ops[1]),
                    Self::reg_idx(ops[2]),
                );
                self.regs[rd] = self.regs[r1].wrapping_shr((self.regs[r2] & 63) as u32);
            }
            "srli" => {
                let (rd, rs) = (Self::reg_idx(ops[0]), Self::reg_idx(ops[1]));
                let sh = (Self::parse_num(ops[2]).unwrap() & 63) as u32;
                self.regs[rd] = self.regs[rs].wrapping_shr(sh);
            }
            "sra" => {
                let (rd, r1, r2) = (
                    Self::reg_idx(ops[0]),
                    Self::reg_idx(ops[1]),
                    Self::reg_idx(ops[2]),
                );
                self.regs[rd] =
                    ((self.regs[r1] as i64).wrapping_shr((self.regs[r2] & 63) as u32)) as u64;
            }
            "srai" => {
                let (rd, rs) = (Self::reg_idx(ops[0]), Self::reg_idx(ops[1]));
                let sh = (Self::parse_num(ops[2]).unwrap() & 63) as u32;
                self.regs[rd] = ((self.regs[rs] as i64).wrapping_shr(sh)) as u64;
            }
            "slt" => {
                let (rd, r1, r2) = (
                    Self::reg_idx(ops[0]),
                    Self::reg_idx(ops[1]),
                    Self::reg_idx(ops[2]),
                );
                self.regs[rd] = u64::from((self.regs[r1] as i64) < (self.regs[r2] as i64));
            }
            "slti" => {
                let (rd, rs) = (Self::reg_idx(ops[0]), Self::reg_idx(ops[1]));
                self.regs[rd] = u64::from((self.regs[rs] as i64) < Self::parse_num(ops[2]).unwrap());
            }
            "sltu" => {
                let (rd, r1, r2) = (
                    Self::reg_idx(ops[0]),
                    Self::reg_idx(ops[1]),
                    Self::reg_idx(ops[2]),
                );
                self.regs[rd] = u64::from(self.regs[r1] < self.regs[r2]);
            }
            "sltiu" => {
                let (rd, rs) = (Self::reg_idx(ops[0]), Self::reg_idx(ops[1]));
                self.regs[rd] =
                    u64::from(self.regs[rs] < (Self::parse_num(ops[2]).unwrap() as u64));
            }
            "lb" | "lbu" | "lh" | "lhu" | "lw" | "lwu" | "ld" => {
                let rd = Self::reg_idx(ops[0]);
                let (off, base) = Self::parse_mem_op(ops[1]);
                let addr = self.regs[base].wrapping_add(off as u64);
                self.regs[rd] = match mnem {
                    "lb" => (self.read_bytes(addr, 1) as u8 as i8) as i64 as u64,
                    "lbu" => self.read_bytes(addr, 1) & 0xFF,
                    "lh" => (self.read_bytes(addr, 2) as u16 as i16) as i64 as u64,
                    "lhu" => self.read_bytes(addr, 2) & 0xFFFF,
                    "lw" => (self.read_bytes(addr, 4) as u32 as i32) as i64 as u64,
                    "lwu" => self.read_bytes(addr, 4) & 0xFFFF_FFFF,
                    "ld" => self.read_bytes(addr, 8),
                    _ => unreachable!(),
                };
            }
            "sb" | "sh" | "sw" | "sd" => {
                let rs = Self::reg_idx(ops[0]);
                let (off, base) = Self::parse_mem_op(ops[1]);
                let addr = self.regs[base].wrapping_add(off as u64);
                let n = match mnem {
                    "sb" => 1,
                    "sh" => 2,
                    "sw" => 4,
                    _ => 8,
                };
                self.write_bytes(addr, n, self.regs[rs]);
            }
            "beq" => {
                if self.regs[Self::reg_idx(ops[0])] == self.regs[Self::reg_idx(ops[1])] {
                    *next_pc = *labels.get(ops[2]).expect("beq label");
                }
            }
            "bne" => {
                if self.regs[Self::reg_idx(ops[0])] != self.regs[Self::reg_idx(ops[1])] {
                    *next_pc = *labels.get(ops[2]).expect("bne label");
                }
            }
            "j" => *next_pc = *labels.get(ops[0]).expect("j label"),
            "jal" => {
                self.regs[Self::reg_idx(ops[0])] = pc + 4;
                *next_pc = *labels.get(ops[1]).expect("jal label");
            }
            "csrrs" | "csrrw" | "csrrc" => {
                let rd = Self::reg_idx(ops[0]);
                let csr = Self::parse_num(ops[1]).unwrap() as u16;
                self.regs[rd] = self.read_csr(csr);
            }
            "sh1add" | "sh2add" | "sh3add" => {
                let (rd, r1, r2) = (
                    Self::reg_idx(ops[0]),
                    Self::reg_idx(ops[1]),
                    Self::reg_idx(ops[2]),
                );
                let sh = match mnem {
                    "sh1add" => 1,
                    "sh2add" => 2,
                    _ => 3,
                };
                self.regs[rd] = self.regs[r2].wrapping_add(self.regs[r1].wrapping_shl(sh));
            }
            "czero.eqz" => {
                let (rd, r1, r2) = (
                    Self::reg_idx(ops[0]),
                    Self::reg_idx(ops[1]),
                    Self::reg_idx(ops[2]),
                );
                self.regs[rd] = if self.regs[r2] == 0 { 0 } else { self.regs[r1] };
            }
            "czero.nez" => {
                let (rd, r1, r2) = (
                    Self::reg_idx(ops[0]),
                    Self::reg_idx(ops[1]),
                    Self::reg_idx(ops[2]),
                );
                self.regs[rd] = if self.regs[r2] != 0 { 0 } else { self.regs[r1] };
            }
            other => panic!("unsupported instruction `{other}` in Lab8 VM"),
        }
    }
}

#[test]
fn test_lab8_sysc_shell_compiles_and_runs_o0_o1_o2_o3() {
    let dir = lab8_dir();
    let kernel_path = dir.join("kernel.sc");
    let toml_path = dir.join("lab.toml");
    let readme_path = dir.join("README.md");

    let source = fs::read_to_string(&kernel_path).expect("read labs/lab8_sysc_shell/kernel.sc");
    let lab_toml = fs::read_to_string(&toml_path).expect("read labs/lab8_sysc_shell/lab.toml");
    let readme = fs::read_to_string(&readme_path).expect("read labs/lab8_sysc_shell/README.md");

    let expected_banner = "[PASS] Lab8: SysC Optimizing Compiler Kernel Shell & Diagnostics Verified!";
    assert!(lab_toml.contains(expected_banner));
    assert!(readme.contains(expected_banner));

    let o0 = compile(&source, &CompileOptions::bare_metal(0)).expect("Lab8 -O0 compile");
    let o1 = compile(&source, &CompileOptions::bare_metal(1)).expect("Lab8 -O1 compile");
    let o2 = compile(&source, &CompileOptions::bare_metal(2)).expect("Lab8 -O2 compile");
    let o3 = compile(&source, &CompileOptions::bare_metal(3)).expect("Lab8 -O3 compile");

    // 验证多级优化流水线单调递减精简 TAC 指令数与生成的 RV64/RVA23 汇编行数
    assert!(
        o3.stats.ir_instrs_after < o2.stats.ir_instrs_after
            && o2.stats.ir_instrs_after < o1.stats.ir_instrs_after
            && o1.stats.ir_instrs_after < o0.stats.ir_instrs_after,
        "expected strict IR reduction O3 ({}) < O2 ({}) < O1 ({}) < O0 ({})",
        o3.stats.ir_instrs_after,
        o2.stats.ir_instrs_after,
        o1.stats.ir_instrs_after,
        o0.stats.ir_instrs_after
    );
    assert!(o3.stats.asm_lines < o2.stats.asm_lines && o2.stats.asm_lines < o0.stats.asm_lines);
    assert!(o3.assembly.contains("sh2add ") && o3.assembly.contains("sh3add "));
    assert!(o3.assembly.contains("czero.eqz ") && o3.assembly.contains("czero.nez "));
    assert!(o2.ast_summary.contains("struct DiagRecord (size=16B, align=8B)"));
    assert!(o2.ast_summary.contains("struct ShellContext (size=32B, align=8B)"));

    // 端到端执行 -O0, -O1, -O2, -O3 机器指令流，验证全部以 exit_code = 0 停机并输出完全一致的通关横幅
    for (level, out) in [(0, &o0), (1, &o1), (2, &o2), (3, &o3)] {
        assert!(out.assembly.contains("_start:"));
        let vm = Lab8Vm::execute(&out.assembly);
        assert!(vm.halted, "Lab8 -O{level} did not reach ebreak within budget");
        assert_eq!(vm.regs[10], 0, "Lab8 -O{level} exited with non-zero a0");
        let tx = String::from_utf8(vm.uart_tx).expect("valid UTF-8 UART output");
        assert!(
            tx.contains(expected_banner),
            "Lab8 -O{level} missing expected PASS banner; actual UART TX:\n{tx}"
        );
        assert!(tx.contains("arena_score=583"));
        assert!(tx.contains("hart_id=0"));
    }
}
