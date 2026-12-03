//! 双遍 RV64IMAC + Zicsr + Privileged 汇编器模块 / Two-Pass RV64IMAC Assembler
//!
//! 本模块实现纯 Rust、零外部依赖的完整 RISC-V 64 位双遍汇编器（Two-Pass Assembler）：
//! - **多节内存布局**：支持 `.text`、`.rodata`、`.data`、`.bss` 与 `.section`，以及 `.globl`/`.global`、
//!   `.equ`/`.set`、`.align`/`.balign`/`.p2align`、`.byte`/`.half`/`.word`/`.long`/`.quad`/`.dword`、
//!   `.ascii`/`.asciz`/`.string`、`.space`/`.zero`、`.org` 等伪操作指令。
//! - **符号、局部标签与重定位表达式**：支持全局/文件级符号、`.L*` 局部标签、`1:`/`1b`/`1f` 方向型数字局部标签、
//!   当前地址 `.`，以及 `%hi(sym)`、`%lo(sym)`、`%pcrel_hi(sym)`、`%pcrel_lo(label)` 重定位修饰符与完整算术位运算表达式。
//! - **全量指令与伪指令展开**：覆盖 RV64I/M/A/C + Zicsr + Zifencei + M/S 特权系统指令，内置任意 64 位立即数 `li`
//!   最优移位累加序列展开、`la`/`call`/`tail` PC 相对寻址展开以及全套分支与 CSR 伪指令，完美兼容手写 OS 内核与
//!   `simcore-compiler`（SysC）后端生成的汇编代码。

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;

use simcore_isa::{encode_u32, parse_csr, parse_reg, Instr};

use crate::elf::{build_elf64, flatten_segments, AsmSymbol, LoadSegment, PF_R, PF_W, PF_X};

/// SimCore 裸机与操作系统内核默认物理加载基址（QEMU `virt` DRAM 起始地址 `0x8000_0000`）。
pub const DEFAULT_BASE_ADDR: u64 = 0x8000_0000;

const MAX_PADDING_BYTES: u64 = 64 * 1024 * 1024;

/// 汇编器语法、操作数范围或符号重定位错误（精确到 1-based 行列号）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AsmError {
    /// 1-based 源码行号
    pub line: usize,
    /// 1-based 源码列号
    pub col: usize,
    /// 可读的诊断错误描述
    pub message: String,
}

impl AsmError {
    /// 构造带行列定位的汇编错误。
    pub fn new(line: usize, col: usize, message: impl Into<String>) -> Self {
        Self {
            line: line.max(1),
            col: col.max(1),
            message: message.into(),
        }
    }
}

impl fmt::Display for AsmError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}:{} - {}", self.line, self.col, self.message)
    }
}

impl std::error::Error for AsmError {}

/// 双遍汇编完成后的完整可执行程序产物。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssembledProgram {
    /// 程序入口地址（优先取 `_start`，否则取首个全局代码符号或加载基址）
    pub entry: u64,
    /// 按段组织的内存加载单元（`.text`、`.rodata`、`.data`、`.bss`）
    pub segments: Vec<LoadSegment>,
    /// 导出的全局与函数/数据符号表（含自动计算的符号跨度 `size`）
    pub symbols: Vec<AsmSymbol>,
    /// 指令地址到源码行号与原始汇编文本的映射表 `(pc, line, source_text)`
    pub source_map: Vec<(u64, usize, String)>,
    /// 标准 RV64 `ET_EXEC` ELF64 二进制文件字节流（含 `PT_LOAD` 与 `.symtab`/`.strtab`）
    pub elf_bytes: Vec<u8>,
}

impl AssembledProgram {
    /// 按名称查询导出符号的 64 位地址。
    pub fn symbol_addr(&self, name: &str) -> Option<u64> {
        self.symbols.iter().find(|s| s.name == name).map(|s| s.addr)
    }

    /// 将所有段从 `base_addr` 起拍平为连续物理内存镜像（可供 `Machine::load_flat_binary` 直接加载）。
    pub fn flat_binary(&self, base_addr: u64) -> Vec<u8> {
        flatten_segments(&self.segments, base_addr)
    }

    /// 返回首个可执行代码段（`.text`）的原始字节切片。
    pub fn text_bytes(&self) -> &[u8] {
        self.segments
            .iter()
            .find(|s| s.is_exec())
            .map(|s| s.data.as_slice())
            .unwrap_or(&[])
    }
}

/// 可配置加载基址的 RV64IMAC 双遍汇编器。
#[derive(Debug, Clone, Copy)]
pub struct Assembler {
    base_addr: u64,
}

impl Default for Assembler {
    fn default() -> Self {
        Self::new()
    }
}

impl Assembler {
    /// 创建使用默认基址 [`DEFAULT_BASE_ADDR`]（`0x8000_0000`）的汇编器实例。
    pub const fn new() -> Self {
        Self {
            base_addr: DEFAULT_BASE_ADDR,
        }
    }

    /// 创建指定起始加载基址的汇编器实例。
    pub const fn with_base_addr(base_addr: u64) -> Self {
        Self { base_addr }
    }

    /// 返回当前配置的起始加载基址。
    pub const fn base_addr(&self) -> u64 {
        self.base_addr
    }

    /// 对输入汇编源码执行完整双遍汇编并生成 ELF64 镜像。
    pub fn assemble(&self, source: &str) -> Result<AssembledProgram, AsmError> {
        assemble_impl(source, self.base_addr)
    }
}

/// 使用默认物理基址 `0x8000_0000` 汇编 RV64 源码。
///
/// # Examples
/// ```
/// use simcore_asm::{assemble, parse_elf64, DEFAULT_BASE_ADDR};
///
/// let prog = assemble(".text\n.globl _start\n_start:\n    li a0, 42\n    ebreak\n").unwrap();
/// assert_eq!(prog.entry, DEFAULT_BASE_ADDR);
/// let elf = parse_elf64(&prog.elf_bytes).unwrap();
/// assert_eq!(elf.entry, DEFAULT_BASE_ADDR);
/// ```
pub fn assemble(source: &str) -> Result<AssembledProgram, AsmError> {
    Assembler::new().assemble(source)
}

/// 使用自定义基址 `base_addr` 汇编 RV64 源码。
pub fn assemble_at(source: &str, base_addr: u64) -> Result<AssembledProgram, AsmError> {
    Assembler::with_base_addr(base_addr).assemble(source)
}

/// 将任意 64 位有符号/无符号立即数展开为最少条数的规范化 RV64I 指令序列（`li rd, imm64`）。
///
/// - 12 位有符号范围 `[-2048, 2047]`：单条 `addi rd, zero, imm`
/// - 32 位有符号范围 `[i32::MIN, i32::MAX]`：`lui` 或 `lui + addiw`
/// - 任意 64 位常量：利用尾随零合并（`slli`）与低 12 位累加（`addi`）递归生成最优无临时寄存器序列
pub fn expand_li(rd: u8, imm: i64) -> Vec<Instr> {
    if rd == 0 {
        return vec![Instr::Addi {
            rd: 0,
            rs1: 0,
            imm: 0,
        }];
    }
    let mut out = Vec::with_capacity(6);
    expand_li_into(rd, imm, &mut out);
    out
}

fn expand_li_into(rd: u8, imm: i64, out: &mut Vec<Instr>) {
    if (-2048..=2047).contains(&imm) {
        out.push(Instr::Addi { rd, rs1: 0, imm });
        return;
    }

    if (i32::MIN as i64..=i32::MAX as i64).contains(&imm) {
        let val32 = imm as i32;
        let hi_shifted = (val32.wrapping_add(0x800) & !0xFFF) as i64;
        let lo12 = (val32.wrapping_sub(hi_shifted as i32)) as i64;
        if hi_shifted == 0 {
            out.push(Instr::Addi { rd, rs1: 0, imm: lo12 });
        } else {
            out.push(Instr::Lui {
                rd,
                imm: hi_shifted,
            });
            if lo12 != 0 {
                out.push(Instr::Addiw {
                    rd,
                    rs1: rd,
                    imm: lo12,
                });
            }
        }
        return;
    }

    // Outside signed 32-bit range: peel low 12 bits + trailing zero shift
    let lo12 = (imm << 52) >> 52;
    let rem = imm.wrapping_sub(lo12);
    let tz = (rem as u64).trailing_zeros().min(63);
    let shifted = rem >> tz;
    expand_li_into(rd, shifted, out);
    if tz > 0 {
        out.push(Instr::Slli {
            rd,
            rs1: rd,
            shamt: tz as u8,
        });
    }
    if lo12 != 0 {
        out.push(Instr::Addi {
            rd,
            rs1: rd,
            imm: lo12,
        });
    }
}

// ============================================================================
// Internal Section & Statement Representation
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum SecId {
    Text = 0,
    Rodata = 1,
    Data = 2,
    Bss = 3,
}

impl SecId {
    const ALL: [SecId; 4] = [SecId::Text, SecId::Rodata, SecId::Data, SecId::Bss];

    const fn flags(self) -> u32 {
        match self {
            SecId::Text => PF_R | PF_X,
            SecId::Rodata => PF_R,
            SecId::Data | SecId::Bss => PF_R | PF_W,
        }
    }

    const fn default_align(self) -> u64 {
        match self {
            SecId::Text => 4,
            SecId::Rodata | SecId::Data | SecId::Bss => 8,
        }
    }

    const fn is_nobits(self) -> bool {
        matches!(self, SecId::Bss)
    }
}

#[derive(Debug, Clone)]
struct RawStmt {
    line: usize,
    col: usize,
    text: String,
}

#[derive(Debug, Clone)]
enum StmtKind {
    Section(SecId),
    Globl(Vec<String>),
    Equ {
        name: String,
        expr: String,
    },
    Size {
        name: String,
        expr: String,
    },
    IgnoredDirective,
    Align {
        align_bytes: u64,
        fill: Option<u8>,
    },
    Org {
        target_expr: String,
        fill: Option<u8>,
    },
    DataInts {
        width: usize,
        exprs: Vec<String>,
    },
    DataBytes(Vec<u8>),
    Space {
        count_expr: String,
        fill_expr: Option<String>,
    },
    Instruction {
        mnemonic: String,
        operands: Vec<String>,
    },
}

#[derive(Debug, Clone)]
struct PlacedItem {
    order: usize,
    sec: SecId,
    local_offset: u64,
    byte_len: u64,
    line: usize,
    col: usize,
    raw_text: String,
    kind: PlacedKind,
}

#[derive(Debug, Clone)]
enum PlacedKind {
    AlignPad { fill: Option<u8> },
    OrgPad { fill: Option<u8> },
    DataInts { width: usize, exprs: Vec<String> },
    DataBytes(Vec<u8>),
    Space { fill_expr: Option<String> },
    Instruction {
        mnemonic: String,
        operands: Vec<String>,
        fixed_li_slots: Option<usize>,
    },
}

#[derive(Debug, Clone)]
struct LabelDef {
    name: String,
    sec: SecId,
    local_offset: u64,
    line: usize,
    col: usize,
}

#[derive(Debug, Clone)]
struct NumericLabelDef {
    num: u32,
    order: usize,
    sec: SecId,
    local_offset: u64,
}

// ============================================================================
// Comment Stripping & Statement Lexer
// ============================================================================

fn lex_statements(source: &str) -> Result<Vec<RawStmt>, AsmError> {
    let bytes = source.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut line = 1usize;
    let mut col = 1usize;

    let mut stmts = Vec::new();
    let mut cur = String::new();
    let mut cur_line = 1usize;
    let mut cur_col = 1usize;
    let mut in_str = false;
    let mut in_chr = false;

    let flush_stmt = |cur: &mut String, cur_line: usize, cur_col: usize, out: &mut Vec<RawStmt>| {
        let trimmed = cur.trim();
        if !trimmed.is_empty() {
            let leading_ws = cur.len() - cur.trim_start().len();
            out.push(RawStmt {
                line: cur_line,
                col: cur_col + leading_ws,
                text: trimmed.to_string(),
            });
        }
        cur.clear();
    };

    while i < len {
        let b = bytes[i];

        if b == b'\r' {
            i += 1;
            continue;
        }

        if !in_str && !in_chr {
            // Block comment /* ... */
            if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
                let start_line = line;
                let start_col = col;
                i += 2;
                col += 2;
                let mut closed = false;
                while i < len {
                    if bytes[i] == b'\r' {
                        i += 1;
                        continue;
                    }
                    if bytes[i] == b'*' && i + 1 < len && bytes[i + 1] == b'/' {
                        i += 2;
                        col += 2;
                        closed = true;
                        break;
                    }
                    if bytes[i] == b'\n' {
                        line += 1;
                        col = 1;
                    } else {
                        col += 1;
                    }
                    i += 1;
                }
                if !closed {
                    return Err(AsmError::new(
                        start_line,
                        start_col,
                        "unterminated /* ... */ block comment",
                    ));
                }
                if !cur.is_empty() {
                    cur.push(' ');
                }
                continue;
            }

            // Line comment `#` or `//`
            if b == b'#' || (b == b'/' && i + 1 < len && bytes[i + 1] == b'/') {
                while i < len && bytes[i] != b'\n' {
                    i += 1;
                }
                continue;
            }

            // Statement separator `\n` or `;`
            if b == b'\n' {
                flush_stmt(&mut cur, cur_line, cur_col, &mut stmts);
                line += 1;
                col = 1;
                i += 1;
                cur_line = line;
                cur_col = col;
                continue;
            }
            if b == b';' {
                flush_stmt(&mut cur, cur_line, cur_col, &mut stmts);
                col += 1;
                i += 1;
                cur_line = line;
                cur_col = col;
                continue;
            }
        } else if b == b'\n' {
            return Err(AsmError::new(
                cur_line,
                cur_col,
                "unterminated string or character literal across newline",
            ));
        }

        if cur.is_empty() {
            cur_line = line;
            cur_col = col;
        }

        // Handle escapes inside string/char literals
        if (in_str || in_chr) && b == b'\\' {
            cur.push('\\');
            i += 1;
            col += 1;
            if i < len && bytes[i] != b'\n' && bytes[i] != b'\r' {
                if let Some(ch) = source[i..].chars().next() {
                    cur.push(ch);
                    i += ch.len_utf8();
                    col += 1;
                }
            }
            continue;
        }

        if b == b'"' && !in_chr {
            in_str = !in_str;
            cur.push('"');
            i += 1;
            col += 1;
            continue;
        }
        if b == b'\'' && !in_str {
            in_chr = !in_chr;
            cur.push('\'');
            i += 1;
            col += 1;
            continue;
        }

        if b < 0x80 {
            cur.push(b as char);
            i += 1;
        } else {
            let ch = source[i..].chars().next().unwrap();
            cur.push(ch);
            i += ch.len_utf8();
        }
        col += 1;
    }

    if in_str || in_chr {
        return Err(AsmError::new(
            cur_line,
            cur_col,
            "unterminated string or character literal at end of file",
        ));
    }
    flush_stmt(&mut cur, cur_line, cur_col, &mut stmts);
    Ok(stmts)
}

fn is_valid_ident(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_' || first == '.' || first == '$') {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '$')
}

type SplitLabels = (Vec<(String, usize)>, String, usize);

/// Splits leading labels (`foo:`, `.L1:`, `1:`) from the rest of a statement.
fn split_leading_labels(stmt: &RawStmt) -> Result<SplitLabels, AsmError> {
    let mut labels = Vec::new();
    let mut rest = stmt.text.as_str();
    let mut col_offset = 0usize;

    loop {
        let trimmed = rest.trim_start();
        col_offset += rest.len() - trimmed.len();
        rest = trimmed;
        if rest.is_empty() {
            break;
        }

        // Scan potential label token before `:` (outside quotes/parens)
        let mut colon_pos = None;
        for (idx, ch) in rest.char_indices() {
            if ch == ':' {
                colon_pos = Some(idx);
                break;
            }
            if ch.is_whitespace() || ch == '"' || ch == '\'' || ch == '(' || ch == ',' || ch == '='
            {
                break;
            }
        }

        let Some(cpos) = colon_pos else {
            break;
        };
        let candidate = &rest[..cpos];
        if candidate.is_empty() {
            return Err(AsmError::new(
                stmt.line,
                stmt.col + col_offset,
                "empty label name before ':'",
            ));
        }
        let is_numeric = candidate.chars().all(|c| c.is_ascii_digit());
        if !is_numeric && !is_valid_ident(candidate) {
            return Err(AsmError::new(
                stmt.line,
                stmt.col + col_offset,
                format!("invalid label identifier '{candidate}'"),
            ));
        }
        labels.push((candidate.to_string(), stmt.col + col_offset));
        rest = &rest[cpos + 1..];
        col_offset += cpos + 1;
    }

    let trimmed = rest.trim_start();
    col_offset += rest.len() - trimmed.len();
    Ok((labels, trimmed.to_string(), stmt.col + col_offset))
}

/// Splits comma-separated arguments while respecting `(...)`, `"..."`, and `'...'`.
fn split_comma_args(s: &str, line: usize, col: usize) -> Result<Vec<String>, AsmError> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let mut args = Vec::new();
    let mut cur = String::new();
    let mut depth = 0i32;
    let mut in_str = false;
    let mut in_chr = false;
    let mut chars = trimmed.chars().peekable();

    while let Some(ch) = chars.next() {
        if (in_str || in_chr) && ch == '\\' {
            cur.push(ch);
            if let Some(next_ch) = chars.next() {
                cur.push(next_ch);
            }
            continue;
        }
        if ch == '"' && !in_chr {
            in_str = !in_str;
            cur.push(ch);
            continue;
        }
        if ch == '\'' && !in_str {
            in_chr = !in_chr;
            cur.push(ch);
            continue;
        }
        if !in_str && !in_chr {
            if ch == '(' {
                depth += 1;
            } else if ch == ')' {
                depth -= 1;
                if depth < 0 {
                    return Err(AsmError::new(line, col, "unmatched ')' in operand list"));
                }
            } else if ch == ',' && depth == 0 {
                let piece = cur.trim().to_string();
                if piece.is_empty() {
                    return Err(AsmError::new(line, col, "empty operand around ','"));
                }
                args.push(piece);
                cur.clear();
                continue;
            }
        }
        cur.push(ch);
    }

    if depth != 0 {
        return Err(AsmError::new(line, col, "unclosed '(' in operand list"));
    }
    let piece = cur.trim().to_string();
    if piece.is_empty() {
        return Err(AsmError::new(line, col, "trailing ',' in operand list"));
    }
    args.push(piece);
    Ok(args)
}

fn unescape_string_literal(raw: &str, line: usize, col: usize) -> Result<Vec<u8>, AsmError> {
    let s = raw.trim();
    if s.len() < 2 || !s.starts_with('"') || !s.ends_with('"') {
        return Err(AsmError::new(
            line,
            col,
            format!("expected double-quoted string literal, got {s}"),
        ));
    }
    let inner = &s[1..s.len() - 1];
    let mut out = Vec::with_capacity(inner.len());
    let mut chars = inner.chars().peekable();

    while let Some(ch) = chars.next() {
        if ch != '\\' {
            let mut buf = [0u8; 4];
            out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
            continue;
        }
        let Some(esc) = chars.next() else {
            return Err(AsmError::new(line, col, "incomplete escape at end of string"));
        };
        match esc {
            'n' => out.push(b'\n'),
            'r' => out.push(b'\r'),
            't' => out.push(b'\t'),
            '0' => out.push(0),
            '\\' => out.push(b'\\'),
            '"' => out.push(b'"'),
            '\'' => out.push(b'\''),
            'x' => {
                let h1 = chars.next().ok_or_else(|| {
                    AsmError::new(line, col, "incomplete \\xHH escape in string literal")
                })?;
                let h2 = chars.next().ok_or_else(|| {
                    AsmError::new(line, col, "incomplete \\xHH escape in string literal")
                })?;
                let hex_str: String = [h1, h2].iter().collect();
                let byte = u8::from_str_radix(&hex_str, 16).map_err(|_| {
                    AsmError::new(line, col, format!("invalid hex escape \\x{hex_str}"))
                })?;
                out.push(byte);
            }
            other => {
                let mut buf = [0u8; 4];
                out.extend_from_slice(other.encode_utf8(&mut buf).as_bytes());
            }
        }
    }
    Ok(out)
}

// ============================================================================
// Constant & Relocation Expression Evaluator
// ============================================================================

#[derive(Debug, Clone, Copy)]
struct EvalVal {
    val: i64,
    has_addr: bool,
    pcrel_hi_delta: Option<i64>,
}

struct EvalCtx<'a> {
    constants: &'a HashMap<String, i64>,
    labels: Option<&'a HashMap<String, u64>>,
    num_labels: Option<&'a [NumericLabelDef]>,
    sec_bases: Option<&'a [u64; 4]>,
    pcrel_hi_sites: Option<&'a HashMap<u64, i64>>,
    current_pc: Option<u64>,
    current_order: usize,
}

struct ExprParser<'a, 'c> {
    src: &'a str,
    pos: usize,
    line: usize,
    col: usize,
    ctx: &'c EvalCtx<'c>,
}

impl<'a, 'c> ExprParser<'a, 'c> {
    fn skip_ws(&mut self) {
        while let Some(ch) = self.peek_char() {
            if ch.is_whitespace() {
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
    }

    fn peek_char(&self) -> Option<char> {
        self.src[self.pos..].chars().next()
    }

    fn starts_with(&self, pat: &str) -> bool {
        self.src[self.pos..].starts_with(pat)
    }

    fn starts_with_reloc(&self, pat: &str) -> bool {
        let Some(after) = self.src[self.pos..].strip_prefix(pat) else {
            return false;
        };
        match after.chars().next() {
            None | Some('(') => true,
            Some(c) => c.is_whitespace(),
        }
    }

    fn parse_all(&mut self) -> Result<EvalVal, AsmError> {
        let v = self.parse_bitor()?;
        self.skip_ws();
        if self.pos != self.src.len() {
            return Err(AsmError::new(
                self.line,
                self.col + self.pos,
                format!("unexpected token '{}' in expression", &self.src[self.pos..]),
            ));
        }
        Ok(v)
    }

    fn parse_bitor(&mut self) -> Result<EvalVal, AsmError> {
        let mut lhs = self.parse_bitxor()?;
        loop {
            self.skip_ws();
            if self.starts_with("|") && !self.starts_with("||") {
                self.pos += 1;
                let rhs = self.parse_bitxor()?;
                lhs = EvalVal {
                    val: lhs.val | rhs.val,
                    has_addr: lhs.has_addr || rhs.has_addr,
                    pcrel_hi_delta: None,
                };
            } else {
                break;
            }
        }
        Ok(lhs)
    }

    fn parse_bitxor(&mut self) -> Result<EvalVal, AsmError> {
        let mut lhs = self.parse_bitand()?;
        loop {
            self.skip_ws();
            if self.starts_with("^") {
                self.pos += 1;
                let rhs = self.parse_bitand()?;
                lhs = EvalVal {
                    val: lhs.val ^ rhs.val,
                    has_addr: false,
                    pcrel_hi_delta: None,
                };
            } else {
                break;
            }
        }
        Ok(lhs)
    }

    fn parse_bitand(&mut self) -> Result<EvalVal, AsmError> {
        let mut lhs = self.parse_shift()?;
        loop {
            self.skip_ws();
            if self.starts_with("&") && !self.starts_with("&&") {
                self.pos += 1;
                let rhs = self.parse_shift()?;
                lhs = EvalVal {
                    val: lhs.val & rhs.val,
                    has_addr: false,
                    pcrel_hi_delta: None,
                };
            } else {
                break;
            }
        }
        Ok(lhs)
    }

    fn parse_shift(&mut self) -> Result<EvalVal, AsmError> {
        let mut lhs = self.parse_add()?;
        loop {
            self.skip_ws();
            if self.starts_with("<<") {
                self.pos += 2;
                let rhs = self.parse_add()?;
                let sh = (rhs.val as u32) & 63;
                lhs = EvalVal {
                    val: ((lhs.val as u64).wrapping_shl(sh)) as i64,
                    has_addr: false,
                    pcrel_hi_delta: None,
                };
            } else if self.starts_with(">>") {
                self.pos += 2;
                let rhs = self.parse_add()?;
                let sh = (rhs.val as u32) & 63;
                lhs = EvalVal {
                    val: ((lhs.val as u64).wrapping_shr(sh)) as i64,
                    has_addr: false,
                    pcrel_hi_delta: None,
                };
            } else {
                break;
            }
        }
        Ok(lhs)
    }

    fn parse_add(&mut self) -> Result<EvalVal, AsmError> {
        let mut lhs = self.parse_mul()?;
        loop {
            self.skip_ws();
            if self.starts_with("+") {
                self.pos += 1;
                let rhs = self.parse_mul()?;
                lhs = EvalVal {
                    val: lhs.val.wrapping_add(rhs.val),
                    has_addr: lhs.has_addr || rhs.has_addr,
                    pcrel_hi_delta: lhs.pcrel_hi_delta.or(rhs.pcrel_hi_delta),
                };
            } else if self.starts_with("-") {
                self.pos += 1;
                let rhs = self.parse_mul()?;
                lhs = EvalVal {
                    val: lhs.val.wrapping_sub(rhs.val),
                    // `END - START` cancels out addressness -> pure constant byte span!
                    has_addr: lhs.has_addr ^ rhs.has_addr,
                    pcrel_hi_delta: None,
                };
            } else {
                break;
            }
        }
        Ok(lhs)
    }

    fn parse_mul(&mut self) -> Result<EvalVal, AsmError> {
        let mut lhs = self.parse_unary()?;
        loop {
            self.skip_ws();
            if self.starts_with("*") {
                self.pos += 1;
                let rhs = self.parse_unary()?;
                lhs = EvalVal {
                    val: lhs.val.wrapping_mul(rhs.val),
                    has_addr: false,
                    pcrel_hi_delta: None,
                };
            } else if self.starts_with("/") {
                self.pos += 1;
                let rhs = self.parse_unary()?;
                if rhs.val == 0 {
                    return Err(AsmError::new(
                        self.line,
                        self.col + self.pos,
                        "division by zero in constant expression",
                    ));
                }
                lhs = EvalVal {
                    val: lhs.val.wrapping_div(rhs.val),
                    has_addr: false,
                    pcrel_hi_delta: None,
                };
            } else if self.starts_with("%")
                && !self.starts_with_reloc("%hi")
                && !self.starts_with_reloc("%lo")
                && !self.starts_with_reloc("%pcrel_hi")
                && !self.starts_with_reloc("%pcrel_lo")
            {
                self.pos += 1;
                let rhs = self.parse_unary()?;
                if rhs.val == 0 {
                    return Err(AsmError::new(
                        self.line,
                        self.col + self.pos,
                        "modulo by zero in constant expression",
                    ));
                }
                lhs = EvalVal {
                    val: lhs.val.wrapping_rem(rhs.val),
                    has_addr: false,
                    pcrel_hi_delta: None,
                };
            } else {
                break;
            }
        }
        Ok(lhs)
    }

    fn parse_unary(&mut self) -> Result<EvalVal, AsmError> {
        self.skip_ws();
        if self.starts_with("+") {
            self.pos += 1;
            self.parse_unary()
        } else if self.starts_with("-") {
            self.pos += 1;
            let v = self.parse_unary()?;
            Ok(EvalVal {
                val: v.val.wrapping_neg(),
                has_addr: false,
                pcrel_hi_delta: None,
            })
        } else if self.starts_with("~") {
            self.pos += 1;
            let v = self.parse_unary()?;
            Ok(EvalVal {
                val: !v.val,
                has_addr: false,
                pcrel_hi_delta: None,
            })
        } else if self.starts_with("!") {
            self.pos += 1;
            let v = self.parse_unary()?;
            Ok(EvalVal {
                val: if v.val == 0 { 1 } else { 0 },
                has_addr: false,
                pcrel_hi_delta: None,
            })
        } else {
            self.parse_primary()
        }
    }

    fn parse_paren_inner(&mut self) -> Result<EvalVal, AsmError> {
        self.skip_ws();
        if !self.starts_with("(") {
            return Err(AsmError::new(
                self.line,
                self.col + self.pos,
                "expected '(' after relocation modifier",
            ));
        }
        self.pos += 1;
        let inner = self.parse_bitor()?;
        self.skip_ws();
        if !self.starts_with(")") {
            return Err(AsmError::new(
                self.line,
                self.col + self.pos,
                "expected ')' closing expression",
            ));
        }
        self.pos += 1;
        Ok(inner)
    }

    fn parse_primary(&mut self) -> Result<EvalVal, AsmError> {
        self.skip_ws();
        let Some(ch) = self.peek_char() else {
            return Err(AsmError::new(
                self.line,
                self.col + self.pos,
                "unexpected end of expression",
            ));
        };

        // Parenthesized subexpression
        if ch == '(' {
            return self.parse_paren_inner();
        }

        // Relocation modifiers: %hi(x), %lo(x), %pcrel_hi(x), %pcrel_lo(x)
        if ch == '%' {
            if self.starts_with_reloc("%hi") {
                self.pos += 3;
                let v = self.parse_paren_inner()?.val;
                let hi20 = (((v.wrapping_add(0x800) as i32 as u32) >> 12) & 0xFFFFF) as i64;
                return Ok(EvalVal {
                    val: hi20,
                    has_addr: false,
                    pcrel_hi_delta: None,
                });
            }
            if self.starts_with_reloc("%lo") {
                self.pos += 3;
                let v = self.parse_paren_inner()?.val;
                let lo12 = (((v as i32) << 20) >> 20) as i64;
                return Ok(EvalVal {
                    val: lo12,
                    has_addr: false,
                    pcrel_hi_delta: None,
                });
            }
            if self.starts_with_reloc("%pcrel_hi") {
                self.pos += 9;
                let pc = self.ctx.current_pc.ok_or_else(|| {
                    AsmError::new(self.line, self.col, "%pcrel_hi requires instruction PC")
                })?;
                let target = self.parse_paren_inner()?.val;
                let delta = target.wrapping_sub(pc as i64);
                let hi20 = (((delta.wrapping_add(0x800) as i32 as u32) >> 12) & 0xFFFFF) as i64;
                return Ok(EvalVal {
                    val: hi20,
                    has_addr: false,
                    pcrel_hi_delta: Some(delta),
                });
            }
            if self.starts_with_reloc("%pcrel_lo") {
                self.pos += 9;
                let pc = self.ctx.current_pc.ok_or_else(|| {
                    AsmError::new(self.line, self.col, "%pcrel_lo requires instruction PC")
                })?;
                let lbl_addr = self.parse_paren_inner()?.val as u64;
                let delta = if let Some(sites) = self.ctx.pcrel_hi_sites {
                    if let Some(&d) = sites.get(&lbl_addr) {
                        d
                    } else {
                        // Fallback if user passed target symbol directly following `auipc` at pc - 4
                        let ref_pc = if sites.contains_key(&pc.wrapping_sub(4)) {
                            pc.wrapping_sub(4)
                        } else {
                            pc
                        };
                        (lbl_addr as i64).wrapping_sub(ref_pc as i64)
                    }
                } else {
                    (lbl_addr as i64).wrapping_sub(pc as i64)
                };
                let lo12 = (((delta as i32) << 20) >> 20) as i64;
                return Ok(EvalVal {
                    val: lo12,
                    has_addr: false,
                    pcrel_hi_delta: None,
                });
            }
            return Err(AsmError::new(
                self.line,
                self.col + self.pos,
                format!("unknown relocation modifier at '{}'", &self.src[self.pos..]),
            ));
        }

        // Character literal `'A'` or `'\n'`
        if ch == '\'' {
            self.pos += 1;
            let c = self.parse_char_body()?;
            if self.peek_char() != Some('\'') {
                return Err(AsmError::new(
                    self.line,
                    self.col + self.pos,
                    "unclosed character literal",
                ));
            }
            self.pos += 1;
            return Ok(EvalVal {
                val: c as i64,
                has_addr: false,
                pcrel_hi_delta: None,
            });
        }

        // Numeric literal OR directional local label (`1b` / `1f`)
        if ch.is_ascii_digit() {
            let start = self.pos;
            while let Some(c) = self.peek_char() {
                if c.is_ascii_alphanumeric() || c == '_' {
                    self.pos += 1;
                } else {
                    break;
                }
            }
            let tok = &self.src[start..self.pos];
            // Check directional numeric label `0b`/`1b` or `0f`/`1f` (not `0x...` hex literals).
            // `digits.chars().all(|d| d.is_ascii_digit())` below already excludes `0b101b` etc.
            if !tok.starts_with("0x")
                && !tok.starts_with("0X")
                && (tok.ends_with('b')
                    || tok.ends_with('B')
                    || tok.ends_with('f')
                    || tok.ends_with('F'))
            {
                let digits = &tok[..tok.len() - 1];
                if !digits.is_empty() && digits.chars().all(|d| d.is_ascii_digit()) {
                    let num: u32 = digits.parse().map_err(|_| {
                        AsmError::new(self.line, self.col + start, "invalid numeric label")
                    })?;
                    let forward = tok.ends_with('f') || tok.ends_with('F');
                    let (Some(nlabels), Some(bases)) = (self.ctx.num_labels, self.ctx.sec_bases)
                    else {
                        return Err(AsmError::new(
                            self.line,
                            self.col + start,
                            "numeric label cannot be resolved in Pass 1 constant context",
                        ));
                    };
                    let found = if forward {
                        nlabels
                            .iter()
                            .find(|nl| nl.num == num && nl.order > self.ctx.current_order)
                    } else {
                        nlabels
                            .iter()
                            .rev()
                            .find(|nl| nl.num == num && nl.order <= self.ctx.current_order)
                    };
                    let Some(nl) = found else {
                        return Err(AsmError::new(
                            self.line,
                            self.col + start,
                            format!("undefined directional local label '{tok}'"),
                        ));
                    };
                    let addr = bases[nl.sec as usize].wrapping_add(nl.local_offset);
                    return Ok(EvalVal {
                        val: addr as i64,
                        has_addr: true,
                        pcrel_hi_delta: None,
                    });
                }
            }

            let val_u64 = parse_u64_token(tok).map_err(|msg| {
                AsmError::new(self.line, self.col + start, format!("{msg}: '{tok}'"))
            })?;
            return Ok(EvalVal {
                val: val_u64 as i64,
                has_addr: false,
                pcrel_hi_delta: None,
            });
        }

        // Current PC `.` or identifier (`.L1`, `sym`, `CONST`)
        if ch == '.' || ch.is_ascii_alphabetic() || ch == '_' || ch == '$' {
            let start = self.pos;
            while let Some(c) = self.peek_char() {
                if c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '$' {
                    self.pos += 1;
                } else {
                    break;
                }
            }
            let ident = &self.src[start..self.pos];
            if ident == "." {
                let pc = self.ctx.current_pc.ok_or_else(|| {
                    AsmError::new(
                        self.line,
                        self.col + start,
                        "current location '.' is unavailable here",
                    )
                })?;
                return Ok(EvalVal {
                    val: pc as i64,
                    has_addr: true,
                    pcrel_hi_delta: None,
                });
            }
            if let Some(&cval) = self.ctx.constants.get(ident) {
                return Ok(EvalVal {
                    val: cval,
                    has_addr: false,
                    pcrel_hi_delta: None,
                });
            }
            if let Some(labels) = self.ctx.labels {
                if let Some(&addr) = labels.get(ident) {
                    return Ok(EvalVal {
                        val: addr as i64,
                        has_addr: true,
                        pcrel_hi_delta: None,
                    });
                }
            }
            return Err(AsmError::new(
                self.line,
                self.col + start,
                format!("undefined symbol or constant '{ident}'"),
            ));
        }

        Err(AsmError::new(
            self.line,
            self.col + self.pos,
            format!("unexpected character '{ch}' in expression"),
        ))
    }

    fn parse_char_body(&mut self) -> Result<u8, AsmError> {
        let ch = self.peek_char().ok_or_else(|| {
            AsmError::new(self.line, self.col + self.pos, "empty character literal")
        })?;
        self.pos += ch.len_utf8();
        if ch != '\\' {
            return Ok(ch as u8);
        }
        let esc = self.peek_char().ok_or_else(|| {
            AsmError::new(
                self.line,
                self.col + self.pos,
                "incomplete escape in character literal",
            )
        })?;
        self.pos += esc.len_utf8();
        match esc {
            'n' => Ok(b'\n'),
            'r' => Ok(b'\r'),
            't' => Ok(b'\t'),
            '0' => Ok(0),
            '\\' => Ok(b'\\'),
            '\'' => Ok(b'\''),
            '"' => Ok(b'"'),
            'x' => {
                let rest = &self.src[self.pos..];
                if rest.len() < 2 {
                    return Err(AsmError::new(
                        self.line,
                        self.col + self.pos,
                        "incomplete \\xHH character escape",
                    ));
                }
                let byte = u8::from_str_radix(&rest[..2], 16).map_err(|_| {
                    AsmError::new(self.line, self.col + self.pos, "invalid \\xHH hex escape")
                })?;
                self.pos += 2;
                Ok(byte)
            }
            other => Ok(other as u8),
        }
    }
}

fn parse_u64_token(tok: &str) -> Result<u64, &'static str> {
    let clean: String = tok.chars().filter(|&c| c != '_').collect();
    if let Some(hex) = clean.strip_prefix("0x").or_else(|| clean.strip_prefix("0X")) {
        if hex.is_empty() {
            return Err("empty hex literal");
        }
        u64::from_str_radix(hex, 16).map_err(|_| "invalid hex integer literal")
    } else if let Some(bin) = clean.strip_prefix("0b").or_else(|| clean.strip_prefix("0B")) {
        if bin.is_empty() {
            return Err("empty binary literal");
        }
        u64::from_str_radix(bin, 2).map_err(|_| "invalid binary integer literal")
    } else if let Some(oct) = clean.strip_prefix("0o").or_else(|| clean.strip_prefix("0O")) {
        if oct.is_empty() {
            return Err("empty octal literal");
        }
        u64::from_str_radix(oct, 8).map_err(|_| "invalid octal integer literal")
    } else {
        clean
            .parse::<u64>()
            .map_err(|_| "invalid decimal integer literal")
    }
}

fn eval_expr(expr: &str, line: usize, col: usize, ctx: &EvalCtx<'_>) -> Result<EvalVal, AsmError> {
    let mut parser = ExprParser {
        src: expr,
        pos: 0,
        line,
        col,
        ctx,
    };
    parser.parse_all()
}

// ============================================================================
// Directive & Statement Parser
// ============================================================================

fn parse_section_directive(args: &[String], line: usize, col: usize) -> Result<SecId, AsmError> {
    let Some(first) = args.first() else {
        return Err(AsmError::new(
            line,
            col,
            ".section requires a section name",
        ));
    };
    let name = first.trim().trim_matches('"');
    let flags_str = args
        .get(1)
        .map(|s| s.trim().trim_matches('"').to_ascii_lowercase())
        .unwrap_or_default();
    let type_str = args
        .get(2)
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_default();

    if type_str.contains("nobits") || name == ".bss" || name.starts_with(".bss.") || name.starts_with(".sbss") {
        Ok(SecId::Bss)
    } else if flags_str.contains('x')
        || name == ".text"
        || name.starts_with(".text.")
        || name == ".init"
        || name == ".boot"
    {
        Ok(SecId::Text)
    } else if name == ".rodata"
        || name.starts_with(".rodata.")
        || name.starts_with(".srodata")
    {
        Ok(SecId::Rodata)
    } else if flags_str.contains('w')
        || name == ".data"
        || name.starts_with(".data.")
        || name.starts_with(".sdata")
    {
        Ok(SecId::Data)
    } else {
        Ok(SecId::Rodata)
    }
}

fn parse_stmt_body(
    body: &str,
    line: usize,
    col: usize,
    constants: &HashMap<String, i64>,
) -> Result<StmtKind, AsmError> {
    // Check `NAME = expr` constant assignment syntax
    if let Some(eq_pos) = body.find('=') {
        let after_eq = body.get(eq_pos + 1..).unwrap_or("");
        if !after_eq.starts_with('=') {
            let lhs = body[..eq_pos].trim();
            if is_valid_ident(lhs) && !lhs.starts_with('.') {
                return Ok(StmtKind::Equ {
                    name: lhs.to_string(),
                    expr: after_eq.trim().to_string(),
                });
            }
        }
    }

    // Split head token (directive or mnemonic) from operand string
    let split_idx = body
        .find(|c: char| c.is_whitespace())
        .unwrap_or(body.len());
    let head = &body[..split_idx];
    let rest = body[split_idx..].trim();
    let head_lower = head.to_ascii_lowercase();

    if head_lower.starts_with('.') {
        let eval_const = |e: &str| -> Result<i64, AsmError> {
            let ctx = EvalCtx {
                constants,
                labels: None,
                num_labels: None,
                sec_bases: None,
                pcrel_hi_sites: None,
                current_pc: None,
                current_order: 0,
            };
            Ok(eval_expr(e, line, col, &ctx)?.val)
        };

        match head_lower.as_str() {
            ".text" => Ok(StmtKind::Section(SecId::Text)),
            ".rodata" => Ok(StmtKind::Section(SecId::Rodata)),
            ".data" | ".sdata" => Ok(StmtKind::Section(SecId::Data)),
            ".bss" | ".sbss" => Ok(StmtKind::Section(SecId::Bss)),
            ".section" => {
                let args = split_comma_args(rest, line, col)?;
                Ok(StmtKind::Section(parse_section_directive(&args, line, col)?))
            }
            ".globl" | ".global" => {
                let args = split_comma_args(rest, line, col)?;
                if args.is_empty() {
                    return Err(AsmError::new(line, col, ".globl requires at least one symbol"));
                }
                for sym in &args {
                    if !is_valid_ident(sym) {
                        return Err(AsmError::new(
                            line,
                            col,
                            format!("invalid symbol name '{sym}' in .globl"),
                        ));
                    }
                }
                Ok(StmtKind::Globl(args))
            }
            ".equ" | ".set" => {
                let args = split_comma_args(rest, line, col)?;
                if args.len() != 2 {
                    return Err(AsmError::new(
                        line,
                        col,
                        format!("{head_lower} expects 'name, expr'"),
                    ));
                }
                if !is_valid_ident(&args[0]) {
                    return Err(AsmError::new(
                        line,
                        col,
                        format!("invalid constant identifier '{}'", args[0]),
                    ));
                }
                Ok(StmtKind::Equ {
                    name: args[0].clone(),
                    expr: args[1].clone(),
                })
            }
            ".size" => {
                let args = split_comma_args(rest, line, col)?;
                if args.len() == 2 && is_valid_ident(&args[0]) {
                    Ok(StmtKind::Size {
                        name: args[0].clone(),
                        expr: args[1].clone(),
                    })
                } else {
                    Ok(StmtKind::IgnoredDirective)
                }
            }
            ".local" | ".type" | ".option" | ".attribute" | ".file" | ".ident" | ".cfi_startproc"
            | ".cfi_endproc" | ".cfi_def_cfa_offset" | ".cfi_offset" | ".cfi_restore" => {
                Ok(StmtKind::IgnoredDirective)
            }
            ".align" | ".p2align" => {
                let args = split_comma_args(rest, line, col)?;
                if args.is_empty() {
                    return Err(AsmError::new(
                        line,
                        col,
                        format!("{head_lower} requires alignment argument"),
                    ));
                }
                let n = eval_const(&args[0])?;
                if n < 0 {
                    return Err(AsmError::new(line, col, "alignment cannot be negative"));
                }
                let align_bytes = if head_lower == ".align"
                    && n > 20
                    && (n as u64).is_power_of_two()
                    && (n as u64) <= MAX_PADDING_BYTES
                {
                    n as u64
                } else if n <= 20 {
                    1u64 << (n as u32)
                } else {
                    return Err(AsmError::new(
                        line,
                        col,
                        format!("{head_lower} alignment out of valid range (0..=20 or power-of-two <= 64MiB): {n}"),
                    ));
                };
                let fill = if let Some(fexpr) = args.get(1) {
                    if fexpr.is_empty() {
                        None
                    } else {
                        Some(eval_const(fexpr)? as u8)
                    }
                } else {
                    None
                };
                Ok(StmtKind::Align { align_bytes, fill })
            }
            ".balign" => {
                let args = split_comma_args(rest, line, col)?;
                if args.is_empty() {
                    return Err(AsmError::new(line, col, ".balign requires byte alignment"));
                }
                let b = eval_const(&args[0])?;
                if b <= 0 || (b as u64) > MAX_PADDING_BYTES || !(b as u64).is_power_of_two() {
                    return Err(AsmError::new(
                        line,
                        col,
                        format!(".balign value must be a power of two in 1..=64MiB, got {b}"),
                    ));
                }
                let fill = if let Some(fexpr) = args.get(1) {
                    Some(eval_const(fexpr)? as u8)
                } else {
                    None
                };
                Ok(StmtKind::Align {
                    align_bytes: b as u64,
                    fill,
                })
            }
            ".org" => {
                let args = split_comma_args(rest, line, col)?;
                if args.is_empty() || args.len() > 2 {
                    return Err(AsmError::new(line, col, ".org expects 'offset[, fill]'"));
                }
                let fill = if let Some(f) = args.get(1) {
                    Some(eval_const(f)? as u8)
                } else {
                    None
                };
                Ok(StmtKind::Org {
                    target_expr: args[0].clone(),
                    fill,
                })
            }
            ".byte" | ".1byte" => {
                let args = split_comma_args(rest, line, col)?;
                if args.is_empty() {
                    return Err(AsmError::new(line, col, ".byte requires at least one value"));
                }
                Ok(StmtKind::DataInts {
                    width: 1,
                    exprs: args,
                })
            }
            ".half" | ".short" | ".2byte" | ".hword" => {
                let args = split_comma_args(rest, line, col)?;
                if args.is_empty() {
                    return Err(AsmError::new(line, col, ".half requires at least one value"));
                }
                Ok(StmtKind::DataInts {
                    width: 2,
                    exprs: args,
                })
            }
            ".word" | ".long" | ".4byte" => {
                let args = split_comma_args(rest, line, col)?;
                if args.is_empty() {
                    return Err(AsmError::new(line, col, ".word requires at least one value"));
                }
                Ok(StmtKind::DataInts {
                    width: 4,
                    exprs: args,
                })
            }
            ".quad" | ".dword" | ".8byte" => {
                let args = split_comma_args(rest, line, col)?;
                if args.is_empty() {
                    return Err(AsmError::new(line, col, ".quad requires at least one value"));
                }
                Ok(StmtKind::DataInts {
                    width: 8,
                    exprs: args,
                })
            }
            ".ascii" | ".asciz" | ".string" => {
                let nul_term = head_lower != ".ascii";
                let args = split_comma_args(rest, line, col)?;
                if args.is_empty() {
                    return Err(AsmError::new(
                        line,
                        col,
                        format!("{head_lower} requires at least one string literal"),
                    ));
                }
                let mut bytes = Vec::new();
                for lit in &args {
                    bytes.extend(unescape_string_literal(lit, line, col)?);
                    if nul_term {
                        bytes.push(0);
                    }
                }
                Ok(StmtKind::DataBytes(bytes))
            }
            ".space" | ".skip" | ".zero" => {
                let args = split_comma_args(rest, line, col)?;
                if args.is_empty() || args.len() > 2 {
                    return Err(AsmError::new(
                        line,
                        col,
                        format!("{head_lower} expects 'count[, fill]'"),
                    ));
                }
                Ok(StmtKind::Space {
                    count_expr: args[0].clone(),
                    fill_expr: args.get(1).cloned(),
                })
            }
            _ => Err(AsmError::new(
                line,
                col,
                format!("unknown assembler directive '{head}'"),
            )),
        }
    } else {
        let operands = split_comma_args(rest, line, col)?;
        Ok(StmtKind::Instruction {
            mnemonic: head_lower,
            operands,
        })
    }
}

// ============================================================================
// Instruction Sizing (Pass 1) & Encoding (Pass 2)
// ============================================================================

#[inline]
fn align_up_u64(val: u64, align: u64) -> u64 {
    if align <= 1 {
        val
    } else {
        (val + align - 1) & !(align - 1)
    }
}

fn has_mem_reg_suffix(op: &str) -> bool {
    let s = op.trim();
    if !s.ends_with(')') {
        return false;
    }
    let Some(open) = find_matching_final_open_paren(s) else {
        return false;
    };
    let inner = &s[open + 1..s.len() - 1];
    parse_reg(inner).is_some()
}

fn find_matching_final_open_paren(s: &str) -> Option<usize> {
    if !s.ends_with(')') {
        return None;
    }
    let bytes = s.as_bytes();
    let mut depth = 0i32;
    for i in (0..bytes.len()).rev() {
        if bytes[i] == b')' {
            depth += 1;
        } else if bytes[i] == b'(' {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
    }
    None
}

fn parse_mem_operand(
    op: &str,
    line: usize,
    col: usize,
    ctx: &EvalCtx<'_>,
) -> Result<(u8, EvalVal), AsmError> {
    let s = op.trim();
    let Some(open) = find_matching_final_open_paren(s) else {
        return Err(AsmError::new(
            line,
            col,
            format!("expected memory operand 'offset(rs1)' or '(rs1)', got '{s}'"),
        ));
    };
    let reg_str = s[open + 1..s.len() - 1].trim();
    let rs1 = parse_reg(reg_str).ok_or_else(|| {
        AsmError::new(
            line,
            col,
            format!("invalid base register '{reg_str}' in memory operand '{s}'"),
        )
    })?;
    let prefix = s[..open].trim();
    let offset_val = if prefix.is_empty() {
        EvalVal {
            val: 0,
            has_addr: false,
            pcrel_hi_delta: None,
        }
    } else {
        eval_expr(prefix, line, col, ctx)?
    };
    Ok((rs1, offset_val))
}

fn req_reg(op: &str, line: usize, col: usize) -> Result<u8, AsmError> {
    parse_reg(op).ok_or_else(|| {
        AsmError::new(
            line,
            col,
            format!("invalid RISC-V register name '{}'", op.trim()),
        )
    })
}

fn req_arity(
    mnemonic: &str,
    ops: &[String],
    expected: usize,
    line: usize,
    col: usize,
) -> Result<(), AsmError> {
    if ops.len() != expected {
        Err(AsmError::new(
            line,
            col,
            format!(
                "instruction '{mnemonic}' expects {expected} operand(s), got {}",
                ops.len()
            ),
        ))
    } else {
        Ok(())
    }
}

fn parse_csr_operand(op: &str, line: usize, col: usize, ctx: &EvalCtx<'_>) -> Result<u16, AsmError> {
    if let Some(addr) = parse_csr(op) {
        return Ok(addr);
    }
    let val = eval_expr(op, line, col, ctx)?.val;
    if !(0..=0x0FFF).contains(&val) {
        return Err(AsmError::new(
            line,
            col,
            format!("CSR address out of 12-bit range (0x000..=0xfff): {val:#x}"),
        ));
    }
    Ok(val as u16)
}

fn compute_pc_rel_offset(ev: EvalVal, pc: u64, base_addr: u64) -> i64 {
    if ev.has_addr
        || (base_addr >= 0x1000
            && ev.val >= 0
            && (ev.val as u64) >= base_addr
            && (ev.val as u64) < base_addr.saturating_add(0x1000_0000))
    {
        (ev.val as u64).wrapping_sub(pc) as i64
    } else {
        ev.val
    }
}

fn split_pcrel_hi_lo(target_addr: u64, pc: u64, line: usize, col: usize) -> Result<(i64, i64), AsmError> {
    let delta = (target_addr as i64).wrapping_sub(pc as i64);
    let hi_shifted = ((delta.wrapping_add(0x800) as i32) & !0xFFF) as i64;
    let lo12 = delta.wrapping_sub(hi_shifted);
    if !(-2048..=2047).contains(&lo12) {
        return Err(AsmError::new(
            line,
            col,
            format!("PC-relative target {target_addr:#x} out of +/-2GiB range from PC {pc:#x}"),
        ));
    }
    Ok((hi_shifted, lo12))
}

fn determine_instr_size(
    mnemonic: &str,
    operands: &[String],
    line: usize,
    col: usize,
    constants: &HashMap<String, i64>,
) -> Result<(u64, Option<usize>), AsmError> {
    if mnemonic.starts_with("c.") {
        return Ok((2, None));
    }
    match mnemonic {
        "la" | "call" | "tail" => Ok((8, None)),
        "lb" | "lh" | "lw" | "ld" | "lbu" | "lhu" | "lwu" => {
            if operands.len() == 2 && !has_mem_reg_suffix(&operands[1]) {
                // Global load pseudo: `ld rd, symbol` -> `auipc rd, hi; ld rd, lo(rd)`
                Ok((8, None))
            } else {
                Ok((4, None))
            }
        }
        "sb" | "sh" | "sw" | "sd" => {
            if operands.len() == 3 && !has_mem_reg_suffix(&operands[1]) {
                // Global store pseudo: `sd rs2, symbol, rt` -> `auipc rt, hi; sd rs2, lo(rt)`
                Ok((8, None))
            } else {
                Ok((4, None))
            }
        }
        "li" => {
            req_arity("li", operands, 2, line, col)?;
            let rd = req_reg(&operands[0], line, col)?;
            let ctx = EvalCtx {
                constants,
                labels: None,
                num_labels: None,
                sec_bases: None,
                pcrel_hi_sites: None,
                current_pc: None,
                current_order: 0,
            };
            if let Ok(ev) = eval_expr(&operands[1], line, col, &ctx) {
                let count = expand_li(rd, ev.val).len();
                Ok(((count * 4) as u64, None))
            } else {
                // Forward-referenced symbol expression (e.g. `li a0, END - START`):
                // reserve max 8 instruction slots and NOP-pad in Pass 2 so addresses never shift!
                Ok((8 * 4, Some(8)))
            }
        }
        _ => Ok((4, None)),
    }
}

fn parse_amo_mnemonic(mnemonic: &str) -> Option<(&str, bool, bool)> {
    let (base, aq, rl) = if let Some(b) = mnemonic.strip_suffix(".aqrl") {
        (b, true, true)
    } else if let Some(b) = mnemonic.strip_suffix(".aq") {
        (b, true, false)
    } else if let Some(b) = mnemonic.strip_suffix(".rl") {
        (b, false, true)
    } else {
        (mnemonic, false, false)
    };

    match base {
        "lr.w" | "sc.w" | "amoswap.w" | "amoadd.w" | "amoxor.w" | "amoand.w" | "amoor.w"
        | "amomin.w" | "amomax.w" | "amominu.w" | "amomaxu.w" | "lr.d" | "sc.d" | "amoswap.d"
        | "amoadd.d" | "amoxor.d" | "amoand.d" | "amoor.d" | "amomin.d" | "amomax.d"
        | "amominu.d" | "amomaxu.d" => Some((base, aq, rl)),
        _ => None,
    }
}

#[allow(clippy::too_many_lines, clippy::too_many_arguments)]
fn encode_instruction_bytes(
    mnemonic: &str,
    ops: &[String],
    fixed_li_slots: Option<usize>,
    pc: u64,
    base_addr: u64,
    line: usize,
    col: usize,
    ctx: &EvalCtx<'_>,
) -> Result<(Vec<u8>, Option<i64>), AsmError> {
    if mnemonic.starts_with("c.") {
        let raw16 = encode_rvc_instruction(mnemonic, ops, pc, base_addr, line, col, ctx)?;
        return Ok((raw16.to_le_bytes().to_vec(), None));
    }

    let mut pcrel_delta_recorded = None;

    // Multi-instruction / canonical expansions into `Vec<Instr>`
    let instrs: Vec<Instr> = if let Some((amo_base, aq, rl)) = parse_amo_mnemonic(mnemonic) {
        if amo_base == "lr.w" || amo_base == "lr.d" {
            req_arity(mnemonic, ops, 2, line, col)?;
            let rd = req_reg(&ops[0], line, col)?;
            let (rs1, off) = parse_mem_operand(&ops[1], line, col, ctx)?;
            if off.val != 0 {
                return Err(AsmError::new(
                    line,
                    col,
                    format!("{mnemonic} memory offset must be 0, got {}", off.val),
                ));
            }
            if amo_base == "lr.w" {
                vec![Instr::LrW { rd, rs1, aq, rl }]
            } else {
                vec![Instr::LrD { rd, rs1, aq, rl }]
            }
        } else {
            req_arity(mnemonic, ops, 3, line, col)?;
            let rd = req_reg(&ops[0], line, col)?;
            let rs2 = req_reg(&ops[1], line, col)?;
            let (rs1, off) = parse_mem_operand(&ops[2], line, col, ctx)?;
            if off.val != 0 {
                return Err(AsmError::new(
                    line,
                    col,
                    format!("{mnemonic} memory offset must be 0, got {}", off.val),
                ));
            }
            let instr = match amo_base {
                "sc.w" => Instr::ScW { rd, rs1, rs2, aq, rl },
                "amoswap.w" => Instr::AmoswapW { rd, rs1, rs2, aq, rl },
                "amoadd.w" => Instr::AmoaddW { rd, rs1, rs2, aq, rl },
                "amoxor.w" => Instr::AmoxorW { rd, rs1, rs2, aq, rl },
                "amoand.w" => Instr::AmoandW { rd, rs1, rs2, aq, rl },
                "amoor.w" => Instr::AmoorW { rd, rs1, rs2, aq, rl },
                "amomin.w" => Instr::AmominW { rd, rs1, rs2, aq, rl },
                "amomax.w" => Instr::AmomaxW { rd, rs1, rs2, aq, rl },
                "amominu.w" => Instr::AmominuW { rd, rs1, rs2, aq, rl },
                "amomaxu.w" => Instr::AmomaxuW { rd, rs1, rs2, aq, rl },
                "sc.d" => Instr::ScD { rd, rs1, rs2, aq, rl },
                "amoswap.d" => Instr::AmoswapD { rd, rs1, rs2, aq, rl },
                "amoadd.d" => Instr::AmoaddD { rd, rs1, rs2, aq, rl },
                "amoxor.d" => Instr::AmoxorD { rd, rs1, rs2, aq, rl },
                "amoand.d" => Instr::AmoandD { rd, rs1, rs2, aq, rl },
                "amoor.d" => Instr::AmoorD { rd, rs1, rs2, aq, rl },
                "amomin.d" => Instr::AmominD { rd, rs1, rs2, aq, rl },
                "amomax.d" => Instr::AmomaxD { rd, rs1, rs2, aq, rl },
                "amominu.d" => Instr::AmominuD { rd, rs1, rs2, aq, rl },
                "amomaxu.d" => Instr::AmomaxuD { rd, rs1, rs2, aq, rl },
                _ => unreachable!(),
            };
            vec![instr]
        }
    } else {
        match mnemonic {
            // ================================================================
            // Pseudo-Instructions
            // ================================================================
            "nop" => {
                req_arity(mnemonic, ops, 0, line, col)?;
                vec![Instr::Addi { rd: 0, rs1: 0, imm: 0 }]
            }
            "mv" => {
                req_arity(mnemonic, ops, 2, line, col)?;
                vec![Instr::Addi {
                    rd: req_reg(&ops[0], line, col)?,
                    rs1: req_reg(&ops[1], line, col)?,
                    imm: 0,
                }]
            }
            "not" => {
                req_arity(mnemonic, ops, 2, line, col)?;
                vec![Instr::Xori {
                    rd: req_reg(&ops[0], line, col)?,
                    rs1: req_reg(&ops[1], line, col)?,
                    imm: -1,
                }]
            }
            "neg" => {
                req_arity(mnemonic, ops, 2, line, col)?;
                vec![Instr::Sub {
                    rd: req_reg(&ops[0], line, col)?,
                    rs1: 0,
                    rs2: req_reg(&ops[1], line, col)?,
                }]
            }
            "negw" => {
                req_arity(mnemonic, ops, 2, line, col)?;
                vec![Instr::Subw {
                    rd: req_reg(&ops[0], line, col)?,
                    rs1: 0,
                    rs2: req_reg(&ops[1], line, col)?,
                }]
            }
            "sext.w" => {
                req_arity(mnemonic, ops, 2, line, col)?;
                vec![Instr::Addiw {
                    rd: req_reg(&ops[0], line, col)?,
                    rs1: req_reg(&ops[1], line, col)?,
                    imm: 0,
                }]
            }
            "zext.b" => {
                req_arity(mnemonic, ops, 2, line, col)?;
                vec![Instr::Andi {
                    rd: req_reg(&ops[0], line, col)?,
                    rs1: req_reg(&ops[1], line, col)?,
                    imm: 0xFF,
                }]
            }
            "seqz" => {
                req_arity(mnemonic, ops, 2, line, col)?;
                vec![Instr::Sltiu {
                    rd: req_reg(&ops[0], line, col)?,
                    rs1: req_reg(&ops[1], line, col)?,
                    imm: 1,
                }]
            }
            "snez" => {
                req_arity(mnemonic, ops, 2, line, col)?;
                vec![Instr::Sltu {
                    rd: req_reg(&ops[0], line, col)?,
                    rs1: 0,
                    rs2: req_reg(&ops[1], line, col)?,
                }]
            }
            "sltz" => {
                req_arity(mnemonic, ops, 2, line, col)?;
                vec![Instr::Slt {
                    rd: req_reg(&ops[0], line, col)?,
                    rs1: req_reg(&ops[1], line, col)?,
                    rs2: 0,
                }]
            }
            "sgtz" => {
                req_arity(mnemonic, ops, 2, line, col)?;
                vec![Instr::Slt {
                    rd: req_reg(&ops[0], line, col)?,
                    rs1: 0,
                    rs2: req_reg(&ops[1], line, col)?,
                }]
            }
            "li" => {
                req_arity(mnemonic, ops, 2, line, col)?;
                let rd = req_reg(&ops[0], line, col)?;
                let imm = eval_expr(&ops[1], line, col, ctx)?.val;
                let mut seq = expand_li(rd, imm);
                if let Some(slots) = fixed_li_slots {
                    if seq.len() > slots {
                        return Err(AsmError::new(
                            line,
                            col,
                            "forward-referenced li expansion exceeded 8-instruction slot",
                        ));
                    }
                    while seq.len() < slots {
                        seq.push(Instr::Addi { rd: 0, rs1: 0, imm: 0 });
                    }
                }
                seq
            }
            "la" => {
                req_arity(mnemonic, ops, 2, line, col)?;
                let rd = req_reg(&ops[0], line, col)?;
                let target = eval_expr(&ops[1], line, col, ctx)?.val as u64;
                let (hi_shifted, lo12) = split_pcrel_hi_lo(target, pc, line, col)?;
                vec![
                    Instr::Auipc {
                        rd,
                        imm: hi_shifted,
                    },
                    Instr::Addi {
                        rd,
                        rs1: rd,
                        imm: lo12,
                    },
                ]
            }
            "call" => {
                let (rd, sym_op) = if ops.len() == 1 {
                    (1u8, &ops[0])
                } else if ops.len() == 2 {
                    (req_reg(&ops[0], line, col)?, &ops[1])
                } else {
                    return Err(AsmError::new(line, col, "call expects '[rd,] symbol'"));
                };
                let link = if rd == 0 { 6 } else { rd };
                let target = eval_expr(sym_op, line, col, ctx)?.val as u64;
                let (hi_shifted, lo12) = split_pcrel_hi_lo(target, pc, line, col)?;
                vec![
                    Instr::Auipc {
                        rd: link,
                        imm: hi_shifted,
                    },
                    Instr::Jalr {
                        rd,
                        rs1: link,
                        offset: lo12,
                    },
                ]
            }
            "tail" => {
                req_arity(mnemonic, ops, 1, line, col)?;
                let target = eval_expr(&ops[0], line, col, ctx)?.val as u64;
                let (hi_shifted, lo12) = split_pcrel_hi_lo(target, pc, line, col)?;
                vec![
                    Instr::Auipc {
                        rd: 6, // t1
                        imm: hi_shifted,
                    },
                    Instr::Jalr {
                        rd: 0,
                        rs1: 6,
                        offset: lo12,
                    },
                ]
            }
            "j" => {
                req_arity(mnemonic, ops, 1, line, col)?;
                let ev = eval_expr(&ops[0], line, col, ctx)?;
                let offset = compute_pc_rel_offset(ev, pc, base_addr);
                vec![Instr::Jal { rd: 0, offset }]
            }
            "jr" => {
                req_arity(mnemonic, ops, 1, line, col)?;
                if has_mem_reg_suffix(&ops[0]) {
                    let (rs1, off) = parse_mem_operand(&ops[0], line, col, ctx)?;
                    vec![Instr::Jalr {
                        rd: 0,
                        rs1,
                        offset: off.val,
                    }]
                } else {
                    vec![Instr::Jalr {
                        rd: 0,
                        rs1: req_reg(&ops[0], line, col)?,
                        offset: 0,
                    }]
                }
            }
            "ret" => {
                req_arity(mnemonic, ops, 0, line, col)?;
                vec![Instr::Jalr {
                    rd: 0,
                    rs1: 1,
                    offset: 0,
                }]
            }

            // Branch pseudos
            "beqz" | "bnez" | "blez" | "bgez" | "bltz" | "bgtz" => {
                req_arity(mnemonic, ops, 2, line, col)?;
                let rs = req_reg(&ops[0], line, col)?;
                let ev = eval_expr(&ops[1], line, col, ctx)?;
                let offset = compute_pc_rel_offset(ev, pc, base_addr);
                let instr = match mnemonic {
                    "beqz" => Instr::Beq { rs1: rs, rs2: 0, offset },
                    "bnez" => Instr::Bne { rs1: rs, rs2: 0, offset },
                    "blez" => Instr::Bge { rs1: 0, rs2: rs, offset },
                    "bgez" => Instr::Bge { rs1: rs, rs2: 0, offset },
                    "bltz" => Instr::Blt { rs1: rs, rs2: 0, offset },
                    "bgtz" => Instr::Blt { rs1: 0, rs2: rs, offset },
                    _ => unreachable!(),
                };
                vec![instr]
            }
            "bgt" | "ble" | "bgtu" | "bleu" => {
                req_arity(mnemonic, ops, 3, line, col)?;
                let rs = req_reg(&ops[0], line, col)?;
                let rt = req_reg(&ops[1], line, col)?;
                let ev = eval_expr(&ops[2], line, col, ctx)?;
                let offset = compute_pc_rel_offset(ev, pc, base_addr);
                let instr = match mnemonic {
                    "bgt" => Instr::Blt { rs1: rt, rs2: rs, offset },
                    "ble" => Instr::Bge { rs1: rt, rs2: rs, offset },
                    "bgtu" => Instr::Bltu { rs1: rt, rs2: rs, offset },
                    "bleu" => Instr::Bgeu { rs1: rt, rs2: rs, offset },
                    _ => unreachable!(),
                };
                vec![instr]
            }

            // CSR pseudos
            "csrr" => {
                req_arity(mnemonic, ops, 2, line, col)?;
                let rd = req_reg(&ops[0], line, col)?;
                let csr = parse_csr_operand(&ops[1], line, col, ctx)?;
                vec![Instr::Csrrs { rd, rs1: 0, csr }]
            }
            "csrw" | "csrs" | "csrc" => {
                req_arity(mnemonic, ops, 2, line, col)?;
                let csr = parse_csr_operand(&ops[0], line, col, ctx)?;
                let rs1 = req_reg(&ops[1], line, col)?;
                let instr = match mnemonic {
                    "csrw" => Instr::Csrrw { rd: 0, rs1, csr },
                    "csrs" => Instr::Csrrs { rd: 0, rs1, csr },
                    "csrc" => Instr::Csrrc { rd: 0, rs1, csr },
                    _ => unreachable!(),
                };
                vec![instr]
            }
            "csrwi" | "csrsi" | "csrci" => {
                req_arity(mnemonic, ops, 2, line, col)?;
                let csr = parse_csr_operand(&ops[0], line, col, ctx)?;
                let zimm_val = eval_expr(&ops[1], line, col, ctx)?.val;
                if !(0..32).contains(&zimm_val) {
                    return Err(AsmError::new(
                        line,
                        col,
                        format!("{mnemonic} zimm out of 5-bit range (0..31): {zimm_val}"),
                    ));
                }
                let zimm = zimm_val as u8;
                let instr = match mnemonic {
                    "csrwi" => Instr::Csrrwi { rd: 0, zimm, csr },
                    "csrsi" => Instr::Csrrsi { rd: 0, zimm, csr },
                    "csrci" => Instr::Csrrci { rd: 0, zimm, csr },
                    _ => unreachable!(),
                };
                vec![instr]
            }
            "rdcycle" | "rdtime" | "rdinstret" => {
                req_arity(mnemonic, ops, 1, line, col)?;
                let rd = req_reg(&ops[0], line, col)?;
                let csr = match mnemonic {
                    "rdcycle" => 0xC00,
                    "rdtime" => 0xC01,
                    "rdinstret" => 0xC02,
                    _ => unreachable!(),
                };
                vec![Instr::Csrrs { rd, rs1: 0, csr }]
            }

            // ================================================================
            // Architectural RV64I / RV64M / Zicsr / Privileged Instructions
            // ================================================================
            "lui" | "auipc" => {
                req_arity(mnemonic, ops, 2, line, col)?;
                let rd = req_reg(&ops[0], line, col)?;
                let ev = eval_expr(&ops[1], line, col, ctx)?;
                if mnemonic == "auipc" {
                    pcrel_delta_recorded = ev.pcrel_hi_delta;
                }
                if !(-0x80000..=0xFFFFF).contains(&ev.val) {
                    return Err(AsmError::new(
                        line,
                        col,
                        format!("{mnemonic} 20-bit upper immediate out of range: {:#x}", ev.val),
                    ));
                }
                let shifted_imm = (((ev.val as u32) & 0xFFFFF) << 12) as i32 as i64;
                if mnemonic == "lui" {
                    vec![Instr::Lui { rd, imm: shifted_imm }]
                } else {
                    vec![Instr::Auipc { rd, imm: shifted_imm }]
                }
            }
            "jal" => {
                let (rd, target_op) = if ops.len() == 1 {
                    (1u8, &ops[0])
                } else if ops.len() == 2 {
                    (req_reg(&ops[0], line, col)?, &ops[1])
                } else {
                    return Err(AsmError::new(
                        line,
                        col,
                        "jal expects '[rd,] target'",
                    ));
                };
                let ev = eval_expr(target_op, line, col, ctx)?;
                let offset = compute_pc_rel_offset(ev, pc, base_addr);
                vec![Instr::Jal { rd, offset }]
            }
            "jalr" => {
                let (rd, rs1, offset) = match ops.len() {
                    1 => {
                        if has_mem_reg_suffix(&ops[0]) {
                            let (r, off) = parse_mem_operand(&ops[0], line, col, ctx)?;
                            (1u8, r, off.val)
                        } else {
                            (1u8, req_reg(&ops[0], line, col)?, 0)
                        }
                    }
                    2 => {
                        let rd = req_reg(&ops[0], line, col)?;
                        if has_mem_reg_suffix(&ops[1]) {
                            let (rs1, off) = parse_mem_operand(&ops[1], line, col, ctx)?;
                            (rd, rs1, off.val)
                        } else {
                            (rd, req_reg(&ops[1], line, col)?, 0)
                        }
                    }
                    3 => {
                        let rd = req_reg(&ops[0], line, col)?;
                        let rs1 = req_reg(&ops[1], line, col)?;
                        let off = eval_expr(&ops[2], line, col, ctx)?.val;
                        (rd, rs1, off)
                    }
                    _ => {
                        return Err(AsmError::new(
                            line,
                            col,
                            "jalr expects 1, 2, or 3 operands",
                        ))
                    }
                };
                vec![Instr::Jalr { rd, rs1, offset }]
            }
            "beq" | "bne" | "blt" | "bge" | "bltu" | "bgeu" => {
                req_arity(mnemonic, ops, 3, line, col)?;
                let rs1 = req_reg(&ops[0], line, col)?;
                let rs2 = req_reg(&ops[1], line, col)?;
                let ev = eval_expr(&ops[2], line, col, ctx)?;
                let offset = compute_pc_rel_offset(ev, pc, base_addr);
                let instr = match mnemonic {
                    "beq" => Instr::Beq { rs1, rs2, offset },
                    "bne" => Instr::Bne { rs1, rs2, offset },
                    "blt" => Instr::Blt { rs1, rs2, offset },
                    "bge" => Instr::Bge { rs1, rs2, offset },
                    "bltu" => Instr::Bltu { rs1, rs2, offset },
                    "bgeu" => Instr::Bgeu { rs1, rs2, offset },
                    _ => unreachable!(),
                };
                vec![instr]
            }
            "lb" | "lh" | "lw" | "ld" | "lbu" | "lhu" | "lwu" => {
                req_arity(mnemonic, ops, 2, line, col)?;
                let rd = req_reg(&ops[0], line, col)?;
                if has_mem_reg_suffix(&ops[1]) {
                    let (rs1, off) = parse_mem_operand(&ops[1], line, col, ctx)?;
                    let offset = off.val;
                    let instr = match mnemonic {
                        "lb" => Instr::Lb { rd, rs1, offset },
                        "lh" => Instr::Lh { rd, rs1, offset },
                        "lw" => Instr::Lw { rd, rs1, offset },
                        "ld" => Instr::Ld { rd, rs1, offset },
                        "lbu" => Instr::Lbu { rd, rs1, offset },
                        "lhu" => Instr::Lhu { rd, rs1, offset },
                        "lwu" => Instr::Lwu { rd, rs1, offset },
                        _ => unreachable!(),
                    };
                    vec![instr]
                } else {
                    if rd == 0 {
                        return Err(AsmError::new(
                            line,
                            col,
                            format!("{mnemonic} global symbol pseudo requires non-zero rd"),
                        ));
                    }
                    let target = eval_expr(&ops[1], line, col, ctx)?.val as u64;
                    let (hi_shifted, lo12) = split_pcrel_hi_lo(target, pc, line, col)?;
                    let load_instr = match mnemonic {
                        "lb" => Instr::Lb { rd, rs1: rd, offset: lo12 },
                        "lh" => Instr::Lh { rd, rs1: rd, offset: lo12 },
                        "lw" => Instr::Lw { rd, rs1: rd, offset: lo12 },
                        "ld" => Instr::Ld { rd, rs1: rd, offset: lo12 },
                        "lbu" => Instr::Lbu { rd, rs1: rd, offset: lo12 },
                        "lhu" => Instr::Lhu { rd, rs1: rd, offset: lo12 },
                        "lwu" => Instr::Lwu { rd, rs1: rd, offset: lo12 },
                        _ => unreachable!(),
                    };
                    vec![
                        Instr::Auipc {
                            rd,
                            imm: hi_shifted,
                        },
                        load_instr,
                    ]
                }
            }
            "sb" | "sh" | "sw" | "sd" => {
                if ops.len() == 3 && !has_mem_reg_suffix(&ops[1]) {
                    let rs2 = req_reg(&ops[0], line, col)?;
                    let target = eval_expr(&ops[1], line, col, ctx)?.val as u64;
                    let rt = req_reg(&ops[2], line, col)?;
                    if rt == 0 || rt == rs2 {
                        return Err(AsmError::new(
                            line,
                            col,
                            format!("{mnemonic} global symbol pseudo requires distinct non-zero scratch register rt"),
                        ));
                    }
                    let (hi_shifted, lo12) = split_pcrel_hi_lo(target, pc, line, col)?;
                    let store_instr = match mnemonic {
                        "sb" => Instr::Sb { rs1: rt, rs2, offset: lo12 },
                        "sh" => Instr::Sh { rs1: rt, rs2, offset: lo12 },
                        "sw" => Instr::Sw { rs1: rt, rs2, offset: lo12 },
                        "sd" => Instr::Sd { rs1: rt, rs2, offset: lo12 },
                        _ => unreachable!(),
                    };
                    vec![
                        Instr::Auipc {
                            rd: rt,
                            imm: hi_shifted,
                        },
                        store_instr,
                    ]
                } else {
                    req_arity(mnemonic, ops, 2, line, col)?;
                    let rs2 = req_reg(&ops[0], line, col)?;
                    let (rs1, off) = parse_mem_operand(&ops[1], line, col, ctx)?;
                    let offset = off.val;
                    let instr = match mnemonic {
                        "sb" => Instr::Sb { rs1, rs2, offset },
                        "sh" => Instr::Sh { rs1, rs2, offset },
                        "sw" => Instr::Sw { rs1, rs2, offset },
                        "sd" => Instr::Sd { rs1, rs2, offset },
                        _ => unreachable!(),
                    };
                    vec![instr]
                }
            }
            "addi" | "slti" | "sltiu" | "xori" | "ori" | "andi" | "addiw" => {
                req_arity(mnemonic, ops, 3, line, col)?;
                let rd = req_reg(&ops[0], line, col)?;
                let rs1 = req_reg(&ops[1], line, col)?;
                let imm = eval_expr(&ops[2], line, col, ctx)?.val;
                let instr = match mnemonic {
                    "addi" => Instr::Addi { rd, rs1, imm },
                    "slti" => Instr::Slti { rd, rs1, imm },
                    "sltiu" => Instr::Sltiu { rd, rs1, imm },
                    "xori" => Instr::Xori { rd, rs1, imm },
                    "ori" => Instr::Ori { rd, rs1, imm },
                    "andi" => Instr::Andi { rd, rs1, imm },
                    "addiw" => Instr::Addiw { rd, rs1, imm },
                    _ => unreachable!(),
                };
                vec![instr]
            }
            "slli" | "srli" | "srai" | "slli.uw" | "rori" | "bclri" | "bexti" | "binvi"
            | "bseti" => {
                req_arity(mnemonic, ops, 3, line, col)?;
                let rd = req_reg(&ops[0], line, col)?;
                let rs1 = req_reg(&ops[1], line, col)?;
                let sh = eval_expr(&ops[2], line, col, ctx)?.val;
                if !(0..64).contains(&sh) {
                    return Err(AsmError::new(
                        line,
                        col,
                        format!("{mnemonic} shift/bit amount out of range (0..63): {sh}"),
                    ));
                }
                let shamt = sh as u8;
                let instr = match mnemonic {
                    "slli" => Instr::Slli { rd, rs1, shamt },
                    "srli" => Instr::Srli { rd, rs1, shamt },
                    "srai" => Instr::Srai { rd, rs1, shamt },
                    "slli.uw" => Instr::SlliUw { rd, rs1, shamt },
                    "rori" => Instr::Rori { rd, rs1, shamt },
                    "bclri" => Instr::Bclri { rd, rs1, shamt },
                    "bexti" => Instr::Bexti { rd, rs1, shamt },
                    "binvi" => Instr::Binvi { rd, rs1, shamt },
                    "bseti" => Instr::Bseti { rd, rs1, shamt },
                    _ => unreachable!(),
                };
                vec![instr]
            }
            "slliw" | "srliw" | "sraiw" | "roriw" => {
                req_arity(mnemonic, ops, 3, line, col)?;
                let rd = req_reg(&ops[0], line, col)?;
                let rs1 = req_reg(&ops[1], line, col)?;
                let sh = eval_expr(&ops[2], line, col, ctx)?.val;
                if !(0..32).contains(&sh) {
                    return Err(AsmError::new(
                        line,
                        col,
                        format!("{mnemonic} word shift amount out of range (0..31): {sh}"),
                    ));
                }
                let shamt = sh as u8;
                let instr = match mnemonic {
                    "slliw" => Instr::Slliw { rd, rs1, shamt },
                    "srliw" => Instr::Srliw { rd, rs1, shamt },
                    "sraiw" => Instr::Sraiw { rd, rs1, shamt },
                    "roriw" => Instr::Roriw { rd, rs1, shamt },
                    _ => unreachable!(),
                };
                vec![instr]
            }
            "clz" | "clzw" | "ctz" | "ctzw" | "cpop" | "cpopw" | "sext.b" | "sext.h"
            | "zext.h" | "orc.b" | "rev8" | "zext.w" => {
                req_arity(mnemonic, ops, 2, line, col)?;
                let rd = req_reg(&ops[0], line, col)?;
                let rs1 = req_reg(&ops[1], line, col)?;
                let instr = match mnemonic {
                    "clz" => Instr::Clz { rd, rs1 },
                    "clzw" => Instr::Clzw { rd, rs1 },
                    "ctz" => Instr::Ctz { rd, rs1 },
                    "ctzw" => Instr::Ctzw { rd, rs1 },
                    "cpop" => Instr::Cpop { rd, rs1 },
                    "cpopw" => Instr::Cpopw { rd, rs1 },
                    "sext.b" => Instr::SextB { rd, rs1 },
                    "sext.h" => Instr::SextH { rd, rs1 },
                    "zext.h" => Instr::ZextH { rd, rs1 },
                    "orc.b" => Instr::OrcB { rd, rs1 },
                    "rev8" => Instr::Rev8 { rd, rs1 },
                    "zext.w" => Instr::AddUw { rd, rs1, rs2: 0 },
                    _ => unreachable!(),
                };
                vec![instr]
            }
            "add" | "sub" | "sll" | "slt" | "sltu" | "xor" | "srl" | "sra" | "or" | "and"
            | "addw" | "subw" | "sllw" | "srlw" | "sraw" | "mul" | "mulh" | "mulhsu" | "mulhu"
            | "div" | "divu" | "rem" | "remu" | "mulw" | "divw" | "divuw" | "remw" | "remuw"
            | "add.uw" | "sh1add" | "sh1add.uw" | "sh2add" | "sh2add.uw" | "sh3add"
            | "sh3add.uw" | "andn" | "orn" | "xnor" | "max" | "maxu" | "min" | "minu"
            | "rol" | "rolw" | "ror" | "rorw" | "czero.eqz" | "czero.nez" | "bclr" | "bext"
            | "binv" | "bset" => {
                req_arity(mnemonic, ops, 3, line, col)?;
                let rd = req_reg(&ops[0], line, col)?;
                let rs1 = req_reg(&ops[1], line, col)?;
                let rs2 = req_reg(&ops[2], line, col)?;
                let instr = match mnemonic {
                    "add" => Instr::Add { rd, rs1, rs2 },
                    "sub" => Instr::Sub { rd, rs1, rs2 },
                    "sll" => Instr::Sll { rd, rs1, rs2 },
                    "slt" => Instr::Slt { rd, rs1, rs2 },
                    "sltu" => Instr::Sltu { rd, rs1, rs2 },
                    "xor" => Instr::Xor { rd, rs1, rs2 },
                    "srl" => Instr::Srl { rd, rs1, rs2 },
                    "sra" => Instr::Sra { rd, rs1, rs2 },
                    "or" => Instr::Or { rd, rs1, rs2 },
                    "and" => Instr::And { rd, rs1, rs2 },
                    "addw" => Instr::Addw { rd, rs1, rs2 },
                    "subw" => Instr::Subw { rd, rs1, rs2 },
                    "sllw" => Instr::Sllw { rd, rs1, rs2 },
                    "srlw" => Instr::Srlw { rd, rs1, rs2 },
                    "sraw" => Instr::Sraw { rd, rs1, rs2 },
                    "mul" => Instr::Mul { rd, rs1, rs2 },
                    "mulh" => Instr::Mulh { rd, rs1, rs2 },
                    "mulhsu" => Instr::Mulhsu { rd, rs1, rs2 },
                    "mulhu" => Instr::Mulhu { rd, rs1, rs2 },
                    "div" => Instr::Div { rd, rs1, rs2 },
                    "divu" => Instr::Divu { rd, rs1, rs2 },
                    "rem" => Instr::Rem { rd, rs1, rs2 },
                    "remu" => Instr::Remu { rd, rs1, rs2 },
                    "mulw" => Instr::Mulw { rd, rs1, rs2 },
                    "divw" => Instr::Divw { rd, rs1, rs2 },
                    "divuw" => Instr::Divuw { rd, rs1, rs2 },
                    "remw" => Instr::Remw { rd, rs1, rs2 },
                    "remuw" => Instr::Remuw { rd, rs1, rs2 },
                    "add.uw" => Instr::AddUw { rd, rs1, rs2 },
                    "sh1add" => Instr::Sh1add { rd, rs1, rs2 },
                    "sh1add.uw" => Instr::Sh1addUw { rd, rs1, rs2 },
                    "sh2add" => Instr::Sh2add { rd, rs1, rs2 },
                    "sh2add.uw" => Instr::Sh2addUw { rd, rs1, rs2 },
                    "sh3add" => Instr::Sh3add { rd, rs1, rs2 },
                    "sh3add.uw" => Instr::Sh3addUw { rd, rs1, rs2 },
                    "andn" => Instr::Andn { rd, rs1, rs2 },
                    "orn" => Instr::Orn { rd, rs1, rs2 },
                    "xnor" => Instr::Xnor { rd, rs1, rs2 },
                    "max" => Instr::Max { rd, rs1, rs2 },
                    "maxu" => Instr::Maxu { rd, rs1, rs2 },
                    "min" => Instr::Min { rd, rs1, rs2 },
                    "minu" => Instr::Minu { rd, rs1, rs2 },
                    "rol" => Instr::Rol { rd, rs1, rs2 },
                    "rolw" => Instr::Rolw { rd, rs1, rs2 },
                    "ror" => Instr::Ror { rd, rs1, rs2 },
                    "rorw" => Instr::Rorw { rd, rs1, rs2 },
                    "czero.eqz" => Instr::CzeroEqz { rd, rs1, rs2 },
                    "czero.nez" => Instr::CzeroNez { rd, rs1, rs2 },
                    "bclr" => Instr::Bclr { rd, rs1, rs2 },
                    "bext" => Instr::Bext { rd, rs1, rs2 },
                    "binv" => Instr::Binv { rd, rs1, rs2 },
                    "bset" => Instr::Bset { rd, rs1, rs2 },
                    _ => unreachable!(),
                };
                vec![instr]
            }
            "csrrw" | "csrrs" | "csrrc" => {
                req_arity(mnemonic, ops, 3, line, col)?;
                let rd = req_reg(&ops[0], line, col)?;
                let csr = parse_csr_operand(&ops[1], line, col, ctx)?;
                let rs1 = req_reg(&ops[2], line, col)?;
                let instr = match mnemonic {
                    "csrrw" => Instr::Csrrw { rd, rs1, csr },
                    "csrrs" => Instr::Csrrs { rd, rs1, csr },
                    "csrrc" => Instr::Csrrc { rd, rs1, csr },
                    _ => unreachable!(),
                };
                vec![instr]
            }
            "csrrwi" | "csrrsi" | "csrrci" => {
                req_arity(mnemonic, ops, 3, line, col)?;
                let rd = req_reg(&ops[0], line, col)?;
                let csr = parse_csr_operand(&ops[1], line, col, ctx)?;
                let zimm_val = eval_expr(&ops[2], line, col, ctx)?.val;
                if !(0..32).contains(&zimm_val) {
                    return Err(AsmError::new(
                        line,
                        col,
                        format!("{mnemonic} zimm out of 5-bit range (0..31): {zimm_val}"),
                    ));
                }
                let zimm = zimm_val as u8;
                let instr = match mnemonic {
                    "csrrwi" => Instr::Csrrwi { rd, zimm, csr },
                    "csrrsi" => Instr::Csrrsi { rd, zimm, csr },
                    "csrrci" => Instr::Csrrci { rd, zimm, csr },
                    _ => unreachable!(),
                };
                vec![instr]
            }
            "fence" => {
                if !(ops.is_empty() || ops.len() == 2) {
                    return Err(AsmError::new(line, col, "fence expects 0 or 2 operands"));
                }
                for pred_succ in ops {
                    let p = pred_succ.trim().to_ascii_lowercase();
                    if p.is_empty() || !p.chars().all(|c| matches!(c, 'i' | 'o' | 'r' | 'w')) {
                        return Err(AsmError::new(
                            line,
                            col,
                            format!("invalid fence ordering set '{pred_succ}' (expected i/o/r/w)"),
                        ));
                    }
                }
                vec![Instr::Fence]
            }
            "fence.i" => {
                req_arity(mnemonic, ops, 0, line, col)?;
                vec![Instr::FenceI]
            }
            "ecall" => {
                req_arity(mnemonic, ops, 0, line, col)?;
                vec![Instr::Ecall]
            }
            "ebreak" => {
                req_arity(mnemonic, ops, 0, line, col)?;
                vec![Instr::Ebreak]
            }
            "mret" => {
                req_arity(mnemonic, ops, 0, line, col)?;
                vec![Instr::Mret]
            }
            "sret" => {
                req_arity(mnemonic, ops, 0, line, col)?;
                vec![Instr::Sret]
            }
            "wfi" => {
                req_arity(mnemonic, ops, 0, line, col)?;
                vec![Instr::Wfi]
            }
            "sfence.vma" => match ops.len() {
                0 => vec![Instr::SfenceVma { rs1: 0, rs2: 0 }],
                1 => vec![Instr::SfenceVma {
                    rs1: req_reg(&ops[0], line, col)?,
                    rs2: 0,
                }],
                2 => vec![Instr::SfenceVma {
                    rs1: req_reg(&ops[0], line, col)?,
                    rs2: req_reg(&ops[1], line, col)?,
                }],
                _ => {
                    return Err(AsmError::new(
                        line,
                        col,
                        "sfence.vma expects 0, 1, or 2 operands",
                    ))
                }
            },
            _ => {
                return Err(AsmError::new(
                    line,
                    col,
                    format!("unknown RV64 mnemonic '{mnemonic}'"),
                ))
            }
        }
    };

    let mut bytes = Vec::with_capacity(instrs.len() * 4);
    for instr in &instrs {
        let word = encode_u32(instr).map_err(|msg| AsmError::new(line, col, msg))?;
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    Ok((bytes, pcrel_delta_recorded))
}

// ============================================================================
// RV64C Explicit 16-bit Compressed Instruction Encoder (`c.*`)
// ============================================================================

fn req_rvc_prime_reg(op: &str, line: usize, col: usize) -> Result<u16, AsmError> {
    let r = req_reg(op, line, col)?;
    if (8..=15).contains(&r) {
        Ok((r - 8) as u16)
    } else {
        Err(AsmError::new(
            line,
            col,
            format!("RVC compressed register must be in s0..a5 (x8..x15), got '{}'", op.trim()),
        ))
    }
}

fn encode_ci_imm6(imm: i64, mnemonic: &str, line: usize, col: usize) -> Result<(u16, u16), AsmError> {
    if !(-32..=31).contains(&imm) {
        return Err(AsmError::new(
            line,
            col,
            format!("{mnemonic} 6-bit signed immediate out of range [-32, 31]: {imm}"),
        ));
    }
    let u = (imm as i32 as u16) & 0x3F;
    Ok(((u >> 5) & 1, u & 0x1F))
}

#[allow(clippy::too_many_lines)]
fn encode_rvc_instruction(
    mnemonic: &str,
    ops: &[String],
    pc: u64,
    base_addr: u64,
    line: usize,
    col: usize,
    ctx: &EvalCtx<'_>,
) -> Result<u16, AsmError> {
    match mnemonic {
        "c.nop" => {
            req_arity(mnemonic, ops, 0, line, col)?;
            Ok(0x0001)
        }
        "c.ebreak" => {
            req_arity(mnemonic, ops, 0, line, col)?;
            Ok(0x9002)
        }
        "c.addi" | "c.addiw" | "c.li" => {
            let (rd, imm_op) = if ops.len() == 2 {
                (req_reg(&ops[0], line, col)? as u16, &ops[1])
            } else if ops.len() == 3 && mnemonic != "c.li" {
                let rd = req_reg(&ops[0], line, col)?;
                let rs1 = req_reg(&ops[1], line, col)?;
                if rd != rs1 {
                    return Err(AsmError::new(line, col, format!("{mnemonic} requires rd == rs1")));
                }
                (rd as u16, &ops[2])
            } else {
                return Err(AsmError::new(line, col, format!("invalid operands for {mnemonic}")));
            };
            if mnemonic == "c.addiw" && rd == 0 {
                return Err(AsmError::new(line, col, "c.addiw rd cannot be x0"));
            }
            let imm = eval_expr(imm_op, line, col, ctx)?.val;
            let (b5, b4_0) = encode_ci_imm6(imm, mnemonic, line, col)?;
            let funct3 = match mnemonic {
                "c.addi" => 0b000,
                "c.addiw" => 0b001,
                "c.li" => 0b010,
                _ => unreachable!(),
            };
            Ok((funct3 << 13) | (b5 << 12) | (rd << 7) | (b4_0 << 2) | 0b01)
        }
        "c.lui" => {
            req_arity(mnemonic, ops, 2, line, col)?;
            let rd = req_reg(&ops[0], line, col)? as u16;
            if rd == 0 || rd == 2 {
                return Err(AsmError::new(line, col, "c.lui rd cannot be x0 or x2 (sp)"));
            }
            let imm = eval_expr(&ops[1], line, col, ctx)?.val;
            let imm6 = if (-32..=31).contains(&imm) && imm != 0 {
                imm
            } else if (0xFFFE0..=0xFFFFF).contains(&imm) {
                imm - 0x100000
            } else {
                return Err(AsmError::new(
                    line,
                    col,
                    format!("c.lui non-zero 6-bit immediate out of range: {imm:#x}"),
                ));
            };
            let (b5, b4_0) = encode_ci_imm6(imm6, mnemonic, line, col)?;
            Ok((0b011 << 13) | (b5 << 12) | (rd << 7) | (b4_0 << 2) | 0b01)
        }
        "c.addi16sp" => {
            let imm_op = if ops.len() == 1 {
                &ops[0]
            } else if ops.len() == 2 && req_reg(&ops[0], line, col)? == 2 {
                &ops[1]
            } else {
                return Err(AsmError::new(line, col, "c.addi16sp expects '[sp,] imm'"));
            };
            let imm = eval_expr(imm_op, line, col, ctx)?.val;
            if imm == 0 || (imm & 0xF) != 0 || !(-512..=496).contains(&imm) {
                return Err(AsmError::new(
                    line,
                    col,
                    format!("c.addi16sp immediate must be non-zero 16B-aligned in [-512, 496]: {imm}"),
                ));
            }
            let u = imm as i32 as u16;
            let b9 = (u >> 9) & 1;
            let b8_7 = (u >> 7) & 0x3;
            let b6 = (u >> 6) & 1;
            let b5 = (u >> 5) & 1;
            let b4 = (u >> 4) & 1;
            Ok((0b011 << 13)
                | (b9 << 12)
                | (2 << 7)
                | (b4 << 6)
                | (b6 << 5)
                | (b8_7 << 3)
                | (b5 << 2)
                | 0b01)
        }
        "c.addi4spn" => {
            let (rd_p, imm_op) = if ops.len() == 2 {
                (req_rvc_prime_reg(&ops[0], line, col)?, &ops[1])
            } else if ops.len() == 3 && req_reg(&ops[1], line, col)? == 2 {
                (req_rvc_prime_reg(&ops[0], line, col)?, &ops[2])
            } else {
                return Err(AsmError::new(line, col, "c.addi4spn expects 'rd', [sp,] uimm'"));
            };
            let uimm = eval_expr(imm_op, line, col, ctx)?.val;
            if uimm <= 0 || (uimm & 0x3) != 0 || uimm > 1020 {
                return Err(AsmError::new(
                    line,
                    col,
                    format!("c.addi4spn immediate must be 4B-aligned in 4..=1020: {uimm}"),
                ));
            }
            let u = uimm as u16;
            let b9_6 = (u >> 6) & 0xF;
            let b5_4 = (u >> 4) & 0x3;
            let b3 = (u >> 3) & 1;
            let b2 = (u >> 2) & 1;
            Ok((b5_4 << 11) | (b9_6 << 7) | (b2 << 6) | (b3 << 5) | (rd_p << 2))
        }
        "c.slli" => {
            let (rd, sh_op) = if ops.len() == 2 {
                (req_reg(&ops[0], line, col)? as u16, &ops[1])
            } else if ops.len() == 3 && req_reg(&ops[0], line, col)? == req_reg(&ops[1], line, col)?
            {
                (req_reg(&ops[0], line, col)? as u16, &ops[2])
            } else {
                return Err(AsmError::new(line, col, "c.slli expects 'rd, shamt'"));
            };
            let sh = eval_expr(sh_op, line, col, ctx)?.val;
            if !(0..64).contains(&sh) {
                return Err(AsmError::new(line, col, "c.slli shamt out of range 0..63"));
            }
            let u = sh as u16;
            Ok((((u >> 5) & 1) << 12) | (rd << 7) | ((u & 0x1F) << 2) | 0b10)
        }
        "c.srli" | "c.srai" | "c.andi" => {
            let (rd_p, imm_op) = if ops.len() == 2 {
                (req_rvc_prime_reg(&ops[0], line, col)?, &ops[1])
            } else if ops.len() == 3
                && req_rvc_prime_reg(&ops[0], line, col)? == req_rvc_prime_reg(&ops[1], line, col)?
            {
                (req_rvc_prime_reg(&ops[0], line, col)?, &ops[2])
            } else {
                return Err(AsmError::new(line, col, format!("{mnemonic} expects 'rd', imm'")));
            };
            let val = eval_expr(imm_op, line, col, ctx)?.val;
            if mnemonic == "c.andi" {
                let (b5, b4_0) = encode_ci_imm6(val, mnemonic, line, col)?;
                Ok((0b100 << 13) | (b5 << 12) | (0b10 << 10) | (rd_p << 7) | (b4_0 << 2) | 0b01)
            } else {
                if !(0..64).contains(&val) {
                    return Err(AsmError::new(line, col, format!("{mnemonic} shamt out of range")));
                }
                let u = val as u16;
                let funct2 = if mnemonic == "c.srli" { 0b00 } else { 0b01 };
                Ok((0b100 << 13)
                    | (((u >> 5) & 1) << 12)
                    | (funct2 << 10)
                    | (rd_p << 7)
                    | ((u & 0x1F) << 2)
                    | 0b01)
            }
        }
        "c.mv" | "c.add" => {
            req_arity(mnemonic, ops, 2, line, col)?;
            let rd = req_reg(&ops[0], line, col)? as u16;
            let rs2 = req_reg(&ops[1], line, col)? as u16;
            if rs2 == 0 {
                return Err(AsmError::new(line, col, format!("{mnemonic} rs2 cannot be x0")));
            }
            let b12 = if mnemonic == "c.add" { 1u16 } else { 0u16 };
            Ok((0b100 << 13) | (b12 << 12) | (rd << 7) | (rs2 << 2) | 0b10)
        }
        "c.jr" | "c.jalr" => {
            req_arity(mnemonic, ops, 1, line, col)?;
            let rs1 = req_reg(&ops[0], line, col)? as u16;
            if rs1 == 0 {
                return Err(AsmError::new(line, col, format!("{mnemonic} rs1 cannot be x0")));
            }
            let b12 = if mnemonic == "c.jalr" { 1u16 } else { 0u16 };
            Ok((0b100 << 13) | (b12 << 12) | (rs1 << 7) | 0b10)
        }
        "c.sub" | "c.xor" | "c.or" | "c.and" | "c.subw" | "c.addw" => {
            req_arity(mnemonic, ops, 2, line, col)?;
            let rd_p = req_rvc_prime_reg(&ops[0], line, col)?;
            let rs2_p = req_rvc_prime_reg(&ops[1], line, col)?;
            let (b12, sub_op) = match mnemonic {
                "c.sub" => (0u16, 0b00u16),
                "c.xor" => (0, 0b01),
                "c.or" => (0, 0b10),
                "c.and" => (0, 0b11),
                "c.subw" => (1, 0b00),
                "c.addw" => (1, 0b01),
                _ => unreachable!(),
            };
            Ok((0b100 << 13)
                | (b12 << 12)
                | (0b11 << 10)
                | (rd_p << 7)
                | (sub_op << 5)
                | (rs2_p << 2)
                | 0b01)
        }
        "c.j" => {
            req_arity(mnemonic, ops, 1, line, col)?;
            let ev = eval_expr(&ops[0], line, col, ctx)?;
            let offset = compute_pc_rel_offset(ev, pc, base_addr);
            if (offset & 1) != 0 || !(-2048..=2046).contains(&offset) {
                return Err(AsmError::new(
                    line,
                    col,
                    format!("c.j offset must be 2B-aligned in [-2048, 2046]: {offset}"),
                ));
            }
            let u = offset as i32 as u16;
            let encoded = (((u >> 11) & 1) << 12)
                | (((u >> 4) & 1) << 11)
                | (((u >> 8) & 0x3) << 9)
                | (((u >> 10) & 1) << 8)
                | (((u >> 6) & 1) << 7)
                | (((u >> 7) & 1) << 6)
                | (((u >> 1) & 0x7) << 3)
                | (((u >> 5) & 1) << 2);
            Ok((0b101 << 13) | encoded | 0b01)
        }
        "c.beqz" | "c.bnez" => {
            req_arity(mnemonic, ops, 2, line, col)?;
            let rs1_p = req_rvc_prime_reg(&ops[0], line, col)?;
            let ev = eval_expr(&ops[1], line, col, ctx)?;
            let offset = compute_pc_rel_offset(ev, pc, base_addr);
            if (offset & 1) != 0 || !(-256..=254).contains(&offset) {
                return Err(AsmError::new(
                    line,
                    col,
                    format!("{mnemonic} offset must be 2B-aligned in [-256, 254]: {offset}"),
                ));
            }
            let u = offset as i32 as u16;
            let funct3 = if mnemonic == "c.beqz" { 0b110 } else { 0b111 };
            Ok((funct3 << 13)
                | (((u >> 8) & 1) << 12)
                | (((u >> 3) & 0x3) << 10)
                | (rs1_p << 7)
                | (((u >> 6) & 0x3) << 5)
                | (((u >> 1) & 0x3) << 3)
                | (((u >> 5) & 1) << 2)
                | 0b01)
        }
        "c.lw" | "c.sw" => {
            req_arity(mnemonic, ops, 2, line, col)?;
            let r_p = req_rvc_prime_reg(&ops[0], line, col)?;
            let (rs1_raw, off) = parse_mem_operand(&ops[1], line, col, ctx)?;
            if !(8..=15).contains(&rs1_raw) {
                return Err(AsmError::new(
                    line,
                    col,
                    format!("{mnemonic} base register must be in x8..x15"),
                ));
            }
            let rs1_p = (rs1_raw - 8) as u16;
            let o = off.val;
            if o < 0 || (o & 0x3) != 0 || o > 124 {
                return Err(AsmError::new(
                    line,
                    col,
                    format!("{mnemonic} offset must be 4B-aligned in 0..=124: {o}"),
                ));
            }
            let u = o as u16;
            let funct3 = if mnemonic == "c.lw" { 0b010 } else { 0b110 };
            Ok((funct3 << 13)
                | (((u >> 3) & 0x7) << 10)
                | (rs1_p << 7)
                | (((u >> 2) & 1) << 6)
                | (((u >> 6) & 1) << 5)
                | (r_p << 2))
        }
        "c.ld" | "c.sd" => {
            req_arity(mnemonic, ops, 2, line, col)?;
            let r_p = req_rvc_prime_reg(&ops[0], line, col)?;
            let (rs1_raw, off) = parse_mem_operand(&ops[1], line, col, ctx)?;
            if !(8..=15).contains(&rs1_raw) {
                return Err(AsmError::new(
                    line,
                    col,
                    format!("{mnemonic} base register must be in x8..x15"),
                ));
            }
            let rs1_p = (rs1_raw - 8) as u16;
            let o = off.val;
            if o < 0 || (o & 0x7) != 0 || o > 248 {
                return Err(AsmError::new(
                    line,
                    col,
                    format!("{mnemonic} offset must be 8B-aligned in 0..=248: {o}"),
                ));
            }
            let u = o as u16;
            let funct3 = if mnemonic == "c.ld" { 0b011 } else { 0b111 };
            Ok((funct3 << 13)
                | (((u >> 3) & 0x7) << 10)
                | (rs1_p << 7)
                | (((u >> 6) & 0x3) << 5)
                | (r_p << 2))
        }
        "c.lwsp" | "c.ldsp" => {
            req_arity(mnemonic, ops, 2, line, col)?;
            let rd = req_reg(&ops[0], line, col)? as u16;
            if rd == 0 {
                return Err(AsmError::new(line, col, format!("{mnemonic} rd cannot be x0")));
            }
            let (rs1, off) = parse_mem_operand(&ops[1], line, col, ctx)?;
            if rs1 != 2 {
                return Err(AsmError::new(line, col, format!("{mnemonic} base register must be sp")));
            }
            let o = off.val;
            if mnemonic == "c.lwsp" {
                if o < 0 || (o & 0x3) != 0 || o > 252 {
                    return Err(AsmError::new(line, col, "c.lwsp offset out of range 0..=252"));
                }
                let u = o as u16;
                Ok((0b010 << 13)
                    | (((u >> 5) & 1) << 12)
                    | (rd << 7)
                    | (((u >> 2) & 0x7) << 4)
                    | (((u >> 6) & 0x3) << 2)
                    | 0b10)
            } else {
                if o < 0 || (o & 0x7) != 0 || o > 504 {
                    return Err(AsmError::new(line, col, "c.ldsp offset out of range 0..=504"));
                }
                let u = o as u16;
                Ok((0b011 << 13)
                    | (((u >> 5) & 1) << 12)
                    | (rd << 7)
                    | (((u >> 3) & 0x3) << 5)
                    | (((u >> 6) & 0x7) << 2)
                    | 0b10)
            }
        }
        "c.swsp" | "c.sdsp" => {
            req_arity(mnemonic, ops, 2, line, col)?;
            let rs2 = req_reg(&ops[0], line, col)? as u16;
            let (rs1, off) = parse_mem_operand(&ops[1], line, col, ctx)?;
            if rs1 != 2 {
                return Err(AsmError::new(line, col, format!("{mnemonic} base register must be sp")));
            }
            let o = off.val;
            if mnemonic == "c.swsp" {
                if o < 0 || (o & 0x3) != 0 || o > 252 {
                    return Err(AsmError::new(line, col, "c.swsp offset out of range 0..=252"));
                }
                let u = o as u16;
                Ok((0b110 << 13)
                    | (((u >> 2) & 0xF) << 9)
                    | (((u >> 6) & 0x3) << 7)
                    | (rs2 << 2)
                    | 0b10)
            } else {
                if o < 0 || (o & 0x7) != 0 || o > 504 {
                    return Err(AsmError::new(line, col, "c.sdsp offset out of range 0..=504"));
                }
                let u = o as u16;
                Ok((0b111 << 13)
                    | (((u >> 3) & 0x7) << 10)
                    | (((u >> 6) & 0x7) << 7)
                    | (rs2 << 2)
                    | 0b10)
            }
        }
        _ => Err(AsmError::new(
            line,
            col,
            format!("unknown RV64C compressed mnemonic '{mnemonic}'"),
        )),
    }
}

// ============================================================================
// Two-Pass Assembly Driver
// ============================================================================

#[allow(clippy::too_many_lines)]
fn assemble_impl(source: &str, base_addr: u64) -> Result<AssembledProgram, AsmError> {
    let raw_stmts = lex_statements(source)?;

    // Pass 1 state
    let mut cur_sec = SecId::Text;
    let mut sec_offsets = [0u64; 4];
    let mut sec_max_align = [
        SecId::Text.default_align(),
        SecId::Rodata.default_align(),
        SecId::Data.default_align(),
        SecId::Bss.default_align(),
    ];
    let mut sec_touched = [false; 4];

    let mut constants: HashMap<String, i64> = HashMap::new();
    let mut deferred_equs: Vec<(String, String, usize, usize)> = Vec::new();
    let mut explicit_sizes: Vec<(String, String, usize, usize)> = Vec::new();
    let mut globls: HashSet<String> = HashSet::new();
    let mut label_defs: Vec<LabelDef> = Vec::new();
    let mut seen_labels: HashSet<String> = HashSet::new();
    let mut num_labels: Vec<NumericLabelDef> = Vec::new();
    let mut placed_items: Vec<PlacedItem> = Vec::new();

    for (stmt_idx, raw) in raw_stmts.iter().enumerate() {
        let order = stmt_idx * 2;
        let (labels, body, body_col) = split_leading_labels(raw)?;

        // Bind labels at current section offset
        for (lbl, lcol) in labels {
            sec_touched[cur_sec as usize] = true;
            if lbl.chars().all(|c| c.is_ascii_digit()) {
                let num: u32 = lbl
                    .parse()
                    .map_err(|_| AsmError::new(raw.line, lcol, "numeric label out of u32 range"))?;
                num_labels.push(NumericLabelDef {
                    num,
                    order,
                    sec: cur_sec,
                    local_offset: sec_offsets[cur_sec as usize],
                });
            } else {
                if !seen_labels.insert(lbl.clone()) {
                    return Err(AsmError::new(
                        raw.line,
                        lcol,
                        format!("duplicate label definition '{lbl}'"),
                    ));
                }
                label_defs.push(LabelDef {
                    name: lbl,
                    sec: cur_sec,
                    local_offset: sec_offsets[cur_sec as usize],
                    line: raw.line,
                    col: lcol,
                });
            }
        }

        if body.is_empty() {
            continue;
        }

        let kind = parse_stmt_body(&body, raw.line, body_col, &constants)?;
        let item_order = order + 1;

        match kind {
            StmtKind::Section(sec) => {
                cur_sec = sec;
            }
            StmtKind::Globl(names) => {
                for n in names {
                    globls.insert(n);
                }
            }
            StmtKind::Equ { name, expr } => {
                let ctx = EvalCtx {
                    constants: &constants,
                    labels: None,
                    num_labels: None,
                    sec_bases: None,
                    pcrel_hi_sites: None,
                    current_pc: None,
                    current_order: item_order,
                };
                if let Ok(ev) = eval_expr(&expr, raw.line, body_col, &ctx) {
                    constants.insert(name, ev.val);
                } else {
                    deferred_equs.push((name, expr, raw.line, body_col));
                }
            }
            StmtKind::Size { name, expr } => {
                explicit_sizes.push((name, expr, raw.line, body_col));
            }
            StmtKind::IgnoredDirective => {}
            StmtKind::Align { align_bytes, fill } => {
                let idx = cur_sec as usize;
                sec_max_align[idx] = sec_max_align[idx].max(align_bytes);
                let old_off = sec_offsets[idx];
                let new_off = align_up_u64(old_off, align_bytes);
                let pad_len = new_off - old_off;
                if pad_len > 0 {
                    sec_touched[idx] = true;
                    placed_items.push(PlacedItem {
                        order: item_order,
                        sec: cur_sec,
                        local_offset: old_off,
                        byte_len: pad_len,
                        line: raw.line,
                        col: body_col,
                        raw_text: body,
                        kind: PlacedKind::AlignPad { fill },
                    });
                    sec_offsets[idx] = new_off;
                }
            }
            StmtKind::Org { target_expr, fill } => {
                let ctx = EvalCtx {
                    constants: &constants,
                    labels: None,
                    num_labels: None,
                    sec_bases: None,
                    pcrel_hi_sites: None,
                    current_pc: None,
                    current_order: item_order,
                };
                let target_raw = eval_expr(&target_expr, raw.line, body_col, &ctx)?.val;
                if target_raw < 0 {
                    return Err(AsmError::new(
                        raw.line,
                        body_col,
                        ".org target offset cannot be negative",
                    ));
                }
                let target_u64 = target_raw as u64;
                let target_local = if target_u64 >= base_addr && base_addr != 0 {
                    target_u64 - base_addr
                } else {
                    target_u64
                };
                let idx = cur_sec as usize;
                let old_off = sec_offsets[idx];
                if target_local < old_off {
                    return Err(AsmError::new(
                        raw.line,
                        body_col,
                        format!(
                            ".org cannot move location counter backwards ({target_local:#x} < {old_off:#x})"
                        ),
                    ));
                }
                let pad_len = target_local - old_off;
                if pad_len > MAX_PADDING_BYTES {
                    return Err(AsmError::new(
                        raw.line,
                        body_col,
                        format!(".org padding exceeds maximum 64MiB ({pad_len} bytes)"),
                    ));
                }
                if pad_len > 0 {
                    sec_touched[idx] = true;
                    placed_items.push(PlacedItem {
                        order: item_order,
                        sec: cur_sec,
                        local_offset: old_off,
                        byte_len: pad_len,
                        line: raw.line,
                        col: body_col,
                        raw_text: body,
                        kind: PlacedKind::OrgPad { fill },
                    });
                    sec_offsets[idx] = target_local;
                }
            }
            StmtKind::DataInts { width, exprs } => {
                let idx = cur_sec as usize;
                let byte_len = (width * exprs.len()) as u64;
                let old_off = sec_offsets[idx];
                sec_touched[idx] = true;
                placed_items.push(PlacedItem {
                    order: item_order,
                    sec: cur_sec,
                    local_offset: old_off,
                    byte_len,
                    line: raw.line,
                    col: body_col,
                    raw_text: body,
                    kind: PlacedKind::DataInts { width, exprs },
                });
                sec_offsets[idx] = old_off + byte_len;
            }
            StmtKind::DataBytes(bytes) => {
                if cur_sec.is_nobits() && bytes.iter().any(|&b| b != 0) {
                    return Err(AsmError::new(
                        raw.line,
                        body_col,
                        "cannot emit non-zero initialized string data inside .bss section",
                    ));
                }
                let idx = cur_sec as usize;
                let byte_len = bytes.len() as u64;
                let old_off = sec_offsets[idx];
                sec_touched[idx] = true;
                placed_items.push(PlacedItem {
                    order: item_order,
                    sec: cur_sec,
                    local_offset: old_off,
                    byte_len,
                    line: raw.line,
                    col: body_col,
                    raw_text: body,
                    kind: PlacedKind::DataBytes(bytes),
                });
                sec_offsets[idx] = old_off + byte_len;
            }
            StmtKind::Space {
                count_expr,
                fill_expr,
            } => {
                let ctx = EvalCtx {
                    constants: &constants,
                    labels: None,
                    num_labels: None,
                    sec_bases: None,
                    pcrel_hi_sites: None,
                    current_pc: None,
                    current_order: item_order,
                };
                let count = eval_expr(&count_expr, raw.line, body_col, &ctx)?.val;
                if !(0..=64 * 1024 * 1024).contains(&count) {
                    return Err(AsmError::new(
                        raw.line,
                        body_col,
                        format!(".space/.zero count out of valid range (0..=64MiB): {count}"),
                    ));
                }
                let idx = cur_sec as usize;
                let byte_len = count as u64;
                let old_off = sec_offsets[idx];
                sec_touched[idx] = true;
                placed_items.push(PlacedItem {
                    order: item_order,
                    sec: cur_sec,
                    local_offset: old_off,
                    byte_len,
                    line: raw.line,
                    col: body_col,
                    raw_text: body,
                    kind: PlacedKind::Space { fill_expr },
                });
                sec_offsets[idx] = old_off + byte_len;
            }
            StmtKind::Instruction { mnemonic, operands } => {
                if cur_sec.is_nobits() {
                    return Err(AsmError::new(
                        raw.line,
                        body_col,
                        format!("cannot emit executable instruction '{mnemonic}' inside .bss section"),
                    ));
                }
                let idx = cur_sec as usize;
                // Auto-align 32-bit instructions to 2-byte halfword boundary if preceded by odd `.byte`
                let min_align = 2u64;
                sec_max_align[idx] = sec_max_align[idx].max(min_align);
                let aligned_off = align_up_u64(sec_offsets[idx], min_align);
                if aligned_off > sec_offsets[idx] {
                    placed_items.push(PlacedItem {
                        order: item_order,
                        sec: cur_sec,
                        local_offset: sec_offsets[idx],
                        byte_len: aligned_off - sec_offsets[idx],
                        line: raw.line,
                        col: body_col,
                        raw_text: String::new(),
                        kind: PlacedKind::AlignPad { fill: Some(0) },
                    });
                    sec_offsets[idx] = aligned_off;
                }

                let (byte_len, fixed_li_slots) =
                    determine_instr_size(&mnemonic, &operands, raw.line, body_col, &constants)?;
                let old_off = sec_offsets[idx];
                sec_touched[idx] = true;
                placed_items.push(PlacedItem {
                    order: item_order,
                    sec: cur_sec,
                    local_offset: old_off,
                    byte_len,
                    line: raw.line,
                    col: body_col,
                    raw_text: body,
                    kind: PlacedKind::Instruction {
                        mnemonic,
                        operands,
                        fixed_li_slots,
                    },
                });
                sec_offsets[idx] = old_off + byte_len;
            }
        }
    }

    // Assign final base addresses for each section (maintaining `sec_base % sec_max_align == 0`!)
    let mut sec_bases = [base_addr; 4];
    let mut cursor = base_addr;
    for sec in SecId::ALL {
        let idx = sec as usize;
        if sec_touched[idx] || sec_offsets[idx] > 0 {
            cursor = align_up_u64(cursor, sec_max_align[idx]);
            sec_bases[idx] = cursor;
            cursor = cursor.saturating_add(sec_offsets[idx]);
        } else {
            sec_bases[idx] = cursor;
        }
    }

    // Finalize label symbol map
    let mut labels_map: HashMap<String, u64> = HashMap::with_capacity(label_defs.len());
    for ldef in &label_defs {
        let _ = (ldef.line, ldef.col);
        let addr = sec_bases[ldef.sec as usize].wrapping_add(ldef.local_offset);
        labels_map.insert(ldef.name.clone(), addr);
    }

    // Resolve deferred `.equ` / `.set` expressions that depended on labels (like `LEN = END - START`)
    for _ in 0..deferred_equs.len().max(1) {
        let mut progressed = false;
        let mut remaining = Vec::new();
        for (name, expr, lno, col) in deferred_equs {
            let ctx = EvalCtx {
                constants: &constants,
                labels: Some(&labels_map),
                num_labels: Some(&num_labels),
                sec_bases: Some(&sec_bases),
                pcrel_hi_sites: None,
                current_pc: None,
                current_order: 0,
            };
            match eval_expr(&expr, lno, col, &ctx) {
                Ok(ev) => {
                    constants.insert(name, ev.val);
                    progressed = true;
                }
                Err(_) => remaining.push((name, expr, lno, col)),
            }
        }
        if remaining.is_empty() {
            break;
        }
        if !progressed {
            let (_name, expr, lno, col) = &remaining[0];
            let ctx = EvalCtx {
                constants: &constants,
                labels: Some(&labels_map),
                num_labels: Some(&num_labels),
                sec_bases: Some(&sec_bases),
                pcrel_hi_sites: None,
                current_pc: None,
                current_order: 0,
            };
            eval_expr(expr, *lno, *col, &ctx)?;
        }
        deferred_equs = remaining;
    }

    // Pre-scan `auipc ..., %pcrel_hi(...)` sites so even forward `%pcrel_lo` references resolve
    let mut pcrel_hi_sites: HashMap<u64, i64> = HashMap::new();
    for item in &placed_items {
        if let PlacedKind::Instruction {
            mnemonic, operands, ..
        } = &item.kind
        {
            if mnemonic == "auipc" && operands.len() == 2 && operands[1].contains("%pcrel_hi") {
                let pc = sec_bases[item.sec as usize].wrapping_add(item.local_offset);
                let ctx = EvalCtx {
                    constants: &constants,
                    labels: Some(&labels_map),
                    num_labels: Some(&num_labels),
                    sec_bases: Some(&sec_bases),
                    pcrel_hi_sites: None,
                    current_pc: Some(pc),
                    current_order: item.order,
                };
                let ev = eval_expr(&operands[1], item.line, item.col, &ctx)?;
                if let Some(delta) = ev.pcrel_hi_delta {
                    pcrel_hi_sites.insert(pc, delta);
                }
            }
        }
    }

    // Pass 2: Emit bytes per section & build source_map
    let mut sec_buffers: [Vec<u8>; 4] = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
    for sec in SecId::ALL {
        if !sec.is_nobits() && sec_offsets[sec as usize] > 0 {
            sec_buffers[sec as usize].reserve(sec_offsets[sec as usize] as usize);
        }
    }
    let mut source_map: Vec<(u64, usize, String)> = Vec::new();

    for item in &placed_items {
        let sec_idx = item.sec as usize;
        let pc = sec_bases[sec_idx].wrapping_add(item.local_offset);
        let ctx = EvalCtx {
            constants: &constants,
            labels: Some(&labels_map),
            num_labels: Some(&num_labels),
            sec_bases: Some(&sec_bases),
            pcrel_hi_sites: Some(&pcrel_hi_sites),
            current_pc: Some(pc),
            current_order: item.order,
        };

        match &item.kind {
            PlacedKind::AlignPad { fill } | PlacedKind::OrgPad { fill } => {
                if item.sec.is_nobits() && fill.unwrap_or(0) != 0 {
                    return Err(AsmError::new(
                        item.line,
                        item.col,
                        "non-zero alignment/.org fill is not allowed in .bss",
                    ));
                }
                if !item.sec.is_nobits() {
                    let buf = &mut sec_buffers[sec_idx];
                    let count = item.byte_len as usize;
                    if let Some(f) = *fill {
                        buf.extend(std::iter::repeat(f).take(count));
                    } else if item.sec == SecId::Text {
                        // Pad executable alignment/.org gaps with architectural NOPs (`c.nop` / `nop`)
                        let mut rem = count;
                        if rem % 4 == 2 {
                            buf.extend_from_slice(&0x0001u16.to_le_bytes());
                            rem -= 2;
                        }
                        while rem >= 4 {
                            buf.extend_from_slice(&0x0000_0013u32.to_le_bytes());
                            rem -= 4;
                        }
                        buf.extend(std::iter::repeat(0u8).take(rem));
                    } else {
                        buf.extend(std::iter::repeat(0u8).take(count));
                    }
                }
            }
            PlacedKind::DataInts { width, exprs } => {
                for expr in exprs {
                    let v = eval_expr(expr, item.line, item.col, &ctx)?.val;
                    if item.sec.is_nobits() {
                        if v != 0 {
                            return Err(AsmError::new(
                                item.line,
                                item.col,
                                "non-zero data initializer is not allowed in .bss section",
                            ));
                        }
                        continue;
                    }
                    let buf = &mut sec_buffers[sec_idx];
                    match width {
                        1 => {
                            if !(-128..=255).contains(&v) {
                                return Err(AsmError::new(
                                    item.line,
                                    item.col,
                                    format!(".byte value out of 8-bit range [-128, 255]: {v}"),
                                ));
                            }
                            buf.push(v as u8);
                        }
                        2 => {
                            if !(-32768..=65535).contains(&v) {
                                return Err(AsmError::new(
                                    item.line,
                                    item.col,
                                    format!(".half value out of 16-bit range [-32768, 65535]: {v}"),
                                ));
                            }
                            buf.extend_from_slice(&(v as u16).to_le_bytes());
                        }
                        4 => {
                            if !(i32::MIN as i64..=u32::MAX as i64).contains(&v) {
                                return Err(AsmError::new(
                                    item.line,
                                    item.col,
                                    format!(".word value out of 32-bit range: {v:#x}"),
                                ));
                            }
                            buf.extend_from_slice(&(v as u32).to_le_bytes());
                        }
                        8 => {
                            buf.extend_from_slice(&(v as u64).to_le_bytes());
                        }
                        _ => unreachable!(),
                    }
                }
            }
            PlacedKind::DataBytes(bytes) => {
                if !item.sec.is_nobits() {
                    sec_buffers[sec_idx].extend_from_slice(bytes);
                }
            }
            PlacedKind::Space { fill_expr } => {
                let fill_byte = if let Some(fe) = fill_expr {
                    eval_expr(fe, item.line, item.col, &ctx)?.val as u8
                } else {
                    0u8
                };
                if item.sec.is_nobits() && fill_byte != 0 {
                    return Err(AsmError::new(
                        item.line,
                        item.col,
                        "non-zero .space fill is not allowed in .bss section",
                    ));
                }
                if !item.sec.is_nobits() {
                    sec_buffers[sec_idx]
                        .extend(std::iter::repeat(fill_byte).take(item.byte_len as usize));
                }
            }
            PlacedKind::Instruction {
                mnemonic,
                operands,
                fixed_li_slots,
            } => {
                let (bytes, maybe_delta) = encode_instruction_bytes(
                    mnemonic,
                    operands,
                    *fixed_li_slots,
                    pc,
                    base_addr,
                    item.line,
                    item.col,
                    &ctx,
                )?;
                if let Some(d) = maybe_delta {
                    pcrel_hi_sites.insert(pc, d);
                }
                debug_assert_eq!(bytes.len() as u64, item.byte_len);
                sec_buffers[sec_idx].extend_from_slice(&bytes);
                source_map.push((pc, item.line, item.raw_text.clone()));
            }
        }
    }

    // Build LoadSegments
    let mut segments = Vec::new();
    for sec in SecId::ALL {
        let idx = sec as usize;
        let memsz = sec_offsets[idx];
        if memsz == 0 {
            continue;
        }
        let vaddr = sec_bases[idx];
        let data = if sec.is_nobits() {
            Vec::new()
        } else {
            std::mem::take(&mut sec_buffers[idx])
        };
        segments.push(LoadSegment {
            vaddr,
            paddr: vaddr,
            memsz,
            data,
            flags: sec.flags(),
        });
    }

    // Compute symbol table with inferred spans (excluding `.L*` temporary labels unless `.globl`)
    let mut size_overrides: HashMap<String, u64> = HashMap::new();
    for (sname, sexpr, lno, col) in &explicit_sizes {
        let sym_addr = labels_map.get(sname).copied().unwrap_or(base_addr);
        let ctx = EvalCtx {
            constants: &constants,
            labels: Some(&labels_map),
            num_labels: Some(&num_labels),
            sec_bases: Some(&sec_bases),
            pcrel_hi_sites: Some(&pcrel_hi_sites),
            current_pc: Some(sym_addr),
            current_order: 0,
        };
        let sz = eval_expr(sexpr, *lno, *col, &ctx)?.val;
        if sz >= 0 {
            size_overrides.insert(sname.clone(), sz as u64);
        }
    }

    let mut per_sec_syms: BTreeMap<SecId, Vec<(u64, String)>> = BTreeMap::new();
    for ldef in &label_defs {
        if ldef.name.starts_with(".L") && !globls.contains(&ldef.name) {
            continue;
        }
        let addr = sec_bases[ldef.sec as usize].wrapping_add(ldef.local_offset);
        per_sec_syms
            .entry(ldef.sec)
            .or_default()
            .push((addr, ldef.name.clone()));
    }

    let mut symbols: Vec<AsmSymbol> = Vec::new();
    for (sec, mut list) in per_sec_syms {
        list.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        let sec_end = sec_bases[sec as usize].saturating_add(sec_offsets[sec as usize]);
        for i in 0..list.len() {
            let (addr, ref name) = list[i];
            let inferred_size = if let Some(&ov) = size_overrides.get(name) {
                ov
            } else {
                // Find next symbol with strictly greater address in the same section
                let mut next_addr = sec_end;
                for item in list.iter().skip(i + 1) {
                    if item.0 > addr {
                        next_addr = item.0;
                        break;
                    }
                }
                next_addr.saturating_sub(addr)
            };
            symbols.push(AsmSymbol {
                name: name.clone(),
                addr,
                size: inferred_size,
            });
        }
    }
    symbols.sort_by(|a, b| a.addr.cmp(&b.addr).then_with(|| a.name.cmp(&b.name)));

    // Resolve entry point: `_start` -> first `.globl` in `.text` -> `.text` base -> `base_addr`
    let entry = if let Some(&start_addr) = labels_map.get("_start") {
        start_addr
    } else if let Some(globl_text) = label_defs
        .iter()
        .find(|l| l.sec == SecId::Text && globls.contains(&l.name))
    {
        sec_bases[SecId::Text as usize].wrapping_add(globl_text.local_offset)
    } else if sec_offsets[SecId::Text as usize] > 0 {
        sec_bases[SecId::Text as usize]
    } else if let Some(first_seg) = segments.first() {
        first_seg.vaddr
    } else {
        base_addr
    };

    let mut prog = AssembledProgram {
        entry,
        segments,
        symbols,
        source_map,
        elf_bytes: Vec::new(),
    };
    prog.elf_bytes = build_elf64(&prog);
    Ok(prog)
}
