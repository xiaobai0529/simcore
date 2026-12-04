//! # `simcore-compiler` — SysC 面向操作系统教学的 C 子集到 RV64IMAC 优化交叉编译器
//! # SysC: Self-Contained Optimizing Systems C-Subset to RV64IMAC Cross-Compiler
//!
//! 本模块实现了零外部依赖、纯 Rust 编写的四阶段可观测优化交叉编译器 **SysC**，支持在不依赖外部
//! GCC/Clang 工具链的前提下，将类 C 高级系统代码直接编译为可在 SimCore 全系统模拟器裸机或内核态运行的
//! 标准 RV64IMAC 汇编代码，贯通 **编译技术 × 操作系统原理 × 计算机体系结构** 三大核心课程：
//!
//! ## 四阶段编译流水线 / Four-Phase Inspectable Pipeline
//! 1. **词法分析 (`lexer`)**：支持 `//` 与 `/* ... */` 注释、十六进制/二进制/十进制字面量、转义字符/字符串及精确 `line:col` 诊断。
//! 2. **语法分析与静态类型检查 (`parser`, `sema`)**：完整 C 运算符优先级、词法嵌套作用域、结构体自然对齐字段偏移计算、**强类型指针步长自动缩放**（`ptr + k` 按 `sizeof(*ptr)` 字节缩放）。
//! 3. **三地址中间表示与多级优化器 (`ir`, `opt`)**：生成可读的 `TacFunc`/`TacInstr` 三地址码，在 `-O1`/`-O2` 下执行常量折叠、跨块安全常量与拷贝传播、代数恒等式化简、乘除移位强度削减（`x * 8 -> x << 3`, 无符号 `x / 4 -> x >> 2`）、死分支与死临时变量消除。
//! 4. **RV64IMAC 代码生成与窥孔优化 (`codegen`, `opt`)**：遵循标准 RISC-V LP64 调用约定（`a0..a7` 传参、`a0` 返回、`ra`/`s0` 保存、16B 对齐栈帧），内置 `mmio_*`、`csr_*`、`ecall`、`asm(...)` 操作系统硬件原语，并执行 `mv a0, a0` 消除与 `li + add -> addi`（12 位有符号立即数 `-2048..=2047`）窥孔折叠。

#![forbid(unsafe_code)]

pub mod ast;
pub mod codegen;
pub mod ir;
pub mod lexer;
pub mod opt;
pub mod parser;
pub mod sema;

use std::fmt;

pub use ast::{
    summarize_ast, AssignOp, BinOp, ConstDecl, Expr, ExprKind, FuncDecl, GlobalDecl, GlobalInit,
    IntrinsicKind, LocalVarDecl, ParamDecl, Program, Stmt, StructDef, StructField, SysType,
    TopDecl, UnaryOp, VarInit,
};
pub use codegen::emit_rv64_asm;
pub use ir::{
    lower_program, CastKind, LabelId, MemWidth, Operand, SlotId, TacBinOp, TacFunc, TacGlobal,
    TacGlobalInit, TacInstr, TacProgram, TacSlot, TacStringLit, TacUnaryOp, VReg,
};
pub use lexer::{tokenize, Span, Token, TokenKind};
pub use opt::{optimize_ir, peephole_optimize_asm, OptStats};
pub use parser::parse_program;
pub use sema::{
    check_program, lookup_csr_by_name, FieldLayout, FuncSig, ResolvedGlobal, ResolvedGlobalInit,
    SemanticContext, SemanticInfo, StructLayout,
};

/// 编译错误发生的流水线阶段 / Compiler pipeline phase where a `CompileError` originated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorStage {
    /// 词法分析阶段 (`lexer.rs`)
    Lexer,
    /// 语法分析阶段 (`parser.rs`)
    Parser,
    /// 语义与静态类型检查阶段 (`sema.rs`)
    Semantic,
    /// 三地址中间码降级阶段 (`ir.rs`)
    Ir,
    /// RV64 汇编生成阶段 (`codegen.rs`)
    Codegen,
}

impl ErrorStage {
    /// 阶段名称字符串 / Pipeline phase display label.
    pub const fn as_str(self) -> &'static str {
        match self {
            ErrorStage::Lexer => "Lexer",
            ErrorStage::Parser => "Parser",
            ErrorStage::Semantic => "Semantic",
            ErrorStage::Ir => "IR",
            ErrorStage::Codegen => "Codegen",
        }
    }
}

impl fmt::Display for ErrorStage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// 结构化编译诊断错误（含精确源码行列号）/ Structured compilation error with 1-based `line:col`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompileError {
    /// 报错所属编译阶段 / Pipeline phase
    pub stage: ErrorStage,
    /// 1-based 源码行号 / 1-based line number
    pub line: usize,
    /// 1-based 源码列号 / 1-based column number
    pub col: usize,
    /// 详细错误原因说明 / Diagnostic message
    pub message: String,
}

impl fmt::Display for CompileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "[{} Error] {}:{}: {}",
            self.stage, self.line, self.col, self.message
        )
    }
}

impl std::error::Error for CompileError {}

/// SysC 编译器配置选项 / SysC compilation options.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompileOptions {
    /// 优化等级：`0` (`-O0` 无优化)、`1` (`-O1` 基础局部优化)、`2` (`-O2` 多遍不动点 RV64IMAC 全局优化)、`3` (`-O3` RVA23 `Zba`+`Zbb`+`Zicond`+`CSE` 前沿优化后端)
    pub opt_level: u8,
    /// 是否在 `.text` 起始处生成裸机启动引导头 `_start:`（设置 `sp = stack_top`，调用 `main` 后执行 `ebreak`）
    pub emit_boot_header: bool,
    /// 裸机启动栈顶物理地址（默认 `0x8008_0000`）
    pub stack_top: u64,
}

impl Default for CompileOptions {
    fn default() -> Self {
        Self {
            opt_level: 2,
            emit_boot_header: true,
            stack_top: 0x8008_0000,
        }
    }
}

impl CompileOptions {
    /// 创建带指定优化等级的默认裸机编译配置 / Create bare-metal compile options with `opt_level`.
    pub const fn bare_metal(opt_level: u8) -> Self {
        Self {
            opt_level,
            emit_boot_header: true,
            stack_top: 0x8008_0000,
        }
    }

    /// 创建不带 `_start` 引导头的纯函数库编译配置 / Create library-mode options without `_start`.
    pub const fn library(opt_level: u8) -> Self {
        Self {
            opt_level,
            emit_boot_header: false,
            stack_top: 0x8008_0000,
        }
    }
}

/// 编译流水线各阶段量化统计指标 / Quantitative compilation pipeline metrics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompileStats {
    /// 词法单元数量（不含末尾合成 `Eof`）
    pub tokens: usize,
    /// 已编译函数定义数量（不含前向原型）
    pub functions: usize,
    /// 优化前可执行三地址指令条数
    pub ir_instrs_before: usize,
    /// 优化后可执行三地址指令条数
    pub ir_instrs_after: usize,
    /// 生成的非空汇编代码行数
    pub asm_lines: usize,
}

/// SysC 完整可观测编译产物 / Complete inspectable SysC compilation output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompileOutput {
    /// 最终生成的 RV64IMAC 汇编源码
    pub assembly: String,
    /// 包含结构体偏移布局、全局符号与函数语法树的可读 AST 摘要
    pub ast_summary: String,
    /// 优化前的三地址中间码文本
    pub ir_before_opt: String,
    /// 优化后的三地址中间码文本
    pub ir_after_opt: String,
    /// 编译各阶段量化统计信息
    pub stats: CompileStats,
}

/// 将 SysC 源码编译为 RV64IMAC 汇编及全阶段中间表示产物。
/// Compile SysC source code into RV64IMAC assembly alongside AST & TAC IR snapshots.
///
/// # Example
/// ```
/// use simcore_compiler::{compile, CompileOptions};
///
/// let src = "int main() { return 6 * 7; }";
/// let out = compile(src, &CompileOptions::bare_metal(2)).unwrap();
/// assert!(out.assembly.contains("_start:"));
/// assert!(out.ir_after_opt.contains("ret 42"));
/// ```
pub fn compile(source: &str, opts: &CompileOptions) -> Result<CompileOutput, CompileError> {
    // Phase 1: 词法分析
    let tokens = lexer::tokenize(source)?;
    let token_count = tokens.len().saturating_sub(1);

    // Phase 2a: 语法分析
    let mut program = parser::parse_program(tokens)?;

    // Phase 2b: 语义与静态类型检查
    let sema_info = sema::check_program(&mut program)?;
    let ast_summary = ast::summarize_ast(&program, &sema_info);

    // Phase 3a: 降级至三地址中间表示（TAC IR）
    let mut tac_prog = ir::lower_program(&program, &sema_info)?;
    let ir_instrs_before = tac_prog.instr_count();
    let ir_before_opt = tac_prog.to_string();
    let fn_count = tac_prog.functions.len();

    // Phase 3b: TAC 多遍优化
    opt::optimize_ir(&mut tac_prog, opts.opt_level);
    let ir_instrs_after = tac_prog.instr_count();
    let ir_after_opt = tac_prog.to_string();

    // Phase 4: RV64 汇编代码生成（含窥孔优化）
    let assembly = codegen::emit_rv64_asm(&tac_prog, opts)?;
    let asm_lines = assembly
        .lines()
        .filter(|l| !l.trim().is_empty())
        .count();

    Ok(CompileOutput {
        assembly,
        ast_summary,
        ir_before_opt,
        ir_after_opt,
        stats: CompileStats {
            tokens: token_count,
            functions: fn_count,
            ir_instrs_before,
            ir_instrs_after,
            asm_lines,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_01_lexer_literals_and_comments() {
        let src = r#"
            // Single-line comment
            /* Multi-line
               block comment */
            const HEX = 0x8000_0000ULL;
            const BIN = 0b1010_0101;
            int main() {
                char c = '\n';
                char* s = "SimOS\t\x41\n";
                return (int)c + BIN;
            }
        "#;
        let toks = tokenize(src).expect("valid tokens");
        assert!(toks.len() > 20);
        assert!(toks.iter().any(|t| t.kind == TokenKind::IntLit(0x8000_0000)));
        assert!(toks.iter().any(|t| t.kind == TokenKind::IntLit(0b1010_0101)));
        assert!(toks.iter().any(|t| t.kind == TokenKind::CharLit(b'\n')));
        assert!(toks
            .iter()
            .any(|t| t.kind == TokenKind::StrLit("SimOS\tA\n".to_string())));
    }

    #[test]
    fn test_02_lexer_exact_line_col_errors() {
        let bad_char = "int main() {\n    int x = @;\n}\n";
        let err = compile(bad_char, &CompileOptions::default()).unwrap_err();
        assert_eq!(err.stage, ErrorStage::Lexer);
        assert_eq!(err.line, 2);
        assert_eq!(err.col, 13);

        let unclosed_comment = "int x = 1;\n/* unterminated\nint y = 2;";
        let err2 = compile(unclosed_comment, &CompileOptions::default()).unwrap_err();
        assert_eq!(err2.stage, ErrorStage::Lexer);
        assert_eq!(err2.line, 2);
        assert_eq!(err2.col, 1);

        let unclosed_str = "int main() {\n  char* p = \"hello\n  return 0;\n}";
        let err3 = compile(unclosed_str, &CompileOptions::default()).unwrap_err();
        assert_eq!(err3.stage, ErrorStage::Lexer);
        assert_eq!(err3.line, 2);
        assert_eq!(err3.col, 13);
    }

    #[test]
    fn test_03_lexer_invalid_int_and_char() {
        let bad_hex = "int main() { return 0x; }";
        let err = compile(bad_hex, &CompileOptions::default()).unwrap_err();
        assert_eq!(err.stage, ErrorStage::Lexer);

        let bad_suffix = "int main() { return 123xyz; }";
        let err2 = compile(bad_suffix, &CompileOptions::default()).unwrap_err();
        assert_eq!(err2.stage, ErrorStage::Lexer);

        let empty_char = "int main() { return ''; }";
        let err3 = compile(empty_char, &CompileOptions::default()).unwrap_err();
        assert_eq!(err3.stage, ErrorStage::Lexer);
    }

    #[test]
    fn test_04_operator_precedence_and_associativity() {
        let src = r#"
            int main() {
                int a = 2 + 3 * 4;
                int b = (2 + 3) * 4;
                int c = 1 << 3 + 1;
                int d = 0xF0 & 0x3C | 0x03 ^ 0x01;
                int ok = a == 14 && b == 20 && c == 16 && d > 0;
                return ok ? a + b : -1;
            }
        "#;
        let out = compile(src, &CompileOptions::bare_metal(2)).expect("compile ok");
        // 在 -O2 下整个纯常量表达式树会被完全常量折叠为 `34`！
        assert!(
            out.ir_after_opt.contains("ret 34"),
            "expected constant-folded `ret 34`, got:\n{}",
            out.ir_after_opt
        );
    }

    #[test]
    fn test_05_short_circuit_logical_and_or() {
        let src = r#"
            int check(int* p) {
                if (p != 0 && *p == 42) {
                    return 1;
                }
                if (p == 0 || *p < 0) {
                    return 2;
                }
                return 0;
            }
        "#;
        let out = compile(src, &CompileOptions::library(1)).expect("short-circuit ok");
        assert!(out.assembly.contains("beq"));
        assert!(out.assembly.contains("bne"));
        assert!(!out.assembly.contains("_start:"));
    }

    #[test]
    fn test_06_boot_header_and_custom_stack_top() {
        let src = "fn main() -> int { return 0; }";
        let opts = CompileOptions {
            opt_level: 2,
            emit_boot_header: true,
            stack_top: 0x8020_0000,
        };
        let out = compile(src, &opts).expect("compile boot header");
        assert!(out.assembly.contains(".section .text"));
        assert!(out.assembly.contains(".globl _start"));
        assert!(out.assembly.contains("li sp, 0x80200000"));
        assert!(out.assembly.contains("jal ra, main"));
        assert!(out.assembly.contains("ebreak"));
    }

    #[test]
    fn test_07_fn_alias_variants_and_prototypes() {
        let src = r#"
            int add_pair(int x, int y);

            fn scale(val: int, factor: int) -> int {
                return add_pair(val, val) * factor;
            }

            fn int add_pair(int x, int y) {
                return x + y;
            }

            int main() {
                return scale(5, 4);
            }
        "#;
        let out = compile(src, &CompileOptions::bare_metal(2)).expect("fn aliases ok");
        assert_eq!(out.stats.functions, 3);
        assert!(out.assembly.contains("jal ra, add_pair"));
        assert!(out.assembly.contains("jal ra, scale"));
    }

    #[test]
    fn test_08_struct_layout_dot_and_arrow_access() {
        let src = r#"
            struct TrapFrame {
                u8 priv_mode;
                u32 irq;
                u64 sepc;
                u64 scause;
            };

            u64 inspect_trap(struct TrapFrame* tf) {
                if (tf->scause == 8) {
                    tf->sepc += 4;
                }
                return tf->sepc + (u64)tf->irq;
            }

            int main() {
                struct TrapFrame tf;
                tf.priv_mode = 1;
                tf.irq = 10;
                tf.sepc = 0x80001000;
                tf.scause = 8;
                return (int)inspect_trap(&tf);
            }
        "#;
        let out = compile(src, &CompileOptions::bare_metal(2)).expect("struct compile ok");
        // 验证自然对齐偏移：priv_mode@0, irq@4, sepc@8, scause@16, size=24B, align=8B
        assert!(out.ast_summary.contains("struct TrapFrame (size=24B, align=8B)"));
        assert!(out.ast_summary.contains("+0x00 priv_mode: u8"));
        assert!(out.ast_summary.contains("+0x04 irq: u32"));
        assert!(out.ast_summary.contains("+0x08 sepc: u64"));
        assert!(out.ast_summary.contains("+0x10 scause: u64"));
    }

    #[test]
    fn test_09_self_referential_struct_linked_list() {
        let src = r#"
            struct Node {
                int value;
                struct Node* next;
            };

            int sum_list(struct Node* head) {
                int total = 0;
                while (head != NULL) {
                    total += head->value;
                    head = head->next;
                }
                return total;
            }

            int main() {
                struct Node n2;
                struct Node n1;
                n2.value = 30;
                n2.next = 0;
                n1.value = 12;
                n1.next = &n2;
                return sum_list(&n1);
            }
        "#;
        let out = compile(src, &CompileOptions::bare_metal(2)).expect("linked list ok");
        assert!(out.ast_summary.contains("struct Node (size=16B, align=8B)"));
        assert!(out.assembly.contains("jal ra, sum_list"));
    }

    #[test]
    fn test_10_pointer_scaling_and_pointer_diff() {
        let src = r#"
            u64 read_third(u64* base, int idx) {
                u64* p = base + idx;
                p += 2;
                i64 elems = p - base;
                return *p + (u64)elems;
            }
        "#;
        let out_o0 = compile(src, &CompileOptions::library(0)).expect("O0 ok");
        let out_o2 = compile(src, &CompileOptions::library(2)).expect("O2 ok");
        // O0 下 `idx * 8` 为 `mul ..., 8`；O2 下强度削减为 `shl ..., 3`（汇编 `slli ..., 3`）
        assert!(out_o0.ir_before_opt.contains("mul"));
        assert!(
            out_o2.ir_after_opt.contains("shl") && out_o2.assembly.contains("slli"),
            "expected shift strength reduction for u64* scaling:\n{}",
            out_o2.ir_after_opt
        );
    }

    #[test]
    fn test_11_arrays_local_and_global_decay() {
        let src = r#"
            const BUF_LEN = 8;
            int g_weights[4] = {10, 20, 30, 40};

            int dot_sum(int* arr, int n) {
                int s = 0;
                for (int i = 0; i < n; i++) {
                    s += arr[i] + g_weights[i & 3];
                }
                return s;
            }

            int main() {
                int local_buf[BUF_LEN];
                for (int i = 0; i < BUF_LEN; i += 1) {
                    local_buf[i] = i * 2;
                }
                return dot_sum(local_buf, BUF_LEN);
            }
        "#;
        let out = compile(src, &CompileOptions::bare_metal(2)).expect("arrays ok");
        assert!(out.assembly.contains(".data"));
        assert!(out.assembly.contains("g_weights:"));
        assert!(out.assembly.contains(".word 10"));
        assert!(out.assembly.contains(".word 40"));
    }

    #[test]
    fn test_12_loops_break_continue_and_recursion() {
        let src = r#"
            int fib(int n) {
                if (n <= 1) {
                    return n;
                }
                return fib(n - 1) + fib(n - 2);
            }

            int main() {
                int acc = 0;
                for (int i = 0; i < 20; i++) {
                    if ((i & 1) == 0) {
                        continue;
                    }
                    if (i > 11) {
                        break;
                    }
                    acc += i;
                }
                return acc + fib(7);
            }
        "#;
        let out = compile(src, &CompileOptions::bare_metal(2)).expect("loops & fib ok");
        assert!(out.assembly.contains("jal ra, fib"));
        assert_eq!(out.stats.functions, 2);
    }

    #[test]
    fn test_13_o0_vs_o2_ir_and_asm_reduction() {
        let src = r#"
            int compute(uint x) {
                int k1 = 10 + 20 * 3;
                int k2 = k1 - 62;       // k2 == 8
                int dead_tmp = k1 * 99; // dead variable
                uint q = x / 16;        // strength reduce -> x >> 4
                uint r = x % 8;         // strength reduce -> x & 7
                int scaled = (int)q * k2 + 0; // strength reduce -> q << 3
                if (0) {
                    return 9999;
                }
                return scaled + (int)r * 1;
            }
        "#;
        let o0 = compile(src, &CompileOptions::library(0)).expect("O0 ok");
        let o1 = compile(src, &CompileOptions::library(1)).expect("O1 ok");
        let o2 = compile(src, &CompileOptions::library(2)).expect("O2 ok");

        assert_eq!(o0.stats.ir_instrs_before, o0.stats.ir_instrs_after);
        assert!(
            o2.stats.ir_instrs_after < o0.stats.ir_instrs_after / 2,
            "expected >50% IR reduction from O0 ({}) to O2 ({})",
            o0.stats.ir_instrs_after,
            o2.stats.ir_instrs_after
        );
        assert!(o1.stats.ir_instrs_after < o0.stats.ir_instrs_after);
        assert!(o2.stats.asm_lines < o0.stats.asm_lines);
        assert!(o2.ir_after_opt.contains("lshr"));
        assert!(o2.ir_after_opt.contains("shl"));
        assert!(o2.ir_after_opt.contains("and"));
        assert!(!o2.ir_after_opt.contains("9999"));
    }

    #[test]
    fn test_14_signed_vs_unsigned_division_strength_reduction_safety() {
        let src = r#"
            int signed_div(int x) { return x / 4; }
            uint unsigned_div(uint x) { return x / 4; }
        "#;
        let out = compile(src, &CompileOptions::library(2)).expect("div safety ok");
        // 有符号除法不得错误替换为逻辑右移，必须保留 `sdiv` / `div`；无符号除法必须强度削减为 `lshr` / `srli`
        assert!(out.ir_after_opt.contains("sdiv"));
        assert!(out.ir_after_opt.contains("lshr"));
        assert!(out.assembly.contains("div "));
        assert!(out.assembly.contains("srli "));
    }

    #[test]
    fn test_15_peephole_mv_and_addi_immediate_folding() {
        let raw_asm = "\
    mv a0, a0
    addi s0, s0, 0
    li t1, 128
    add t0, a1, t1
    li t1, 4096
    add a2, a3, t1
    j .L_next
.L_next:
    ret
";
        let opt_asm = peephole_optimize_asm(raw_asm, 2);
        assert!(!opt_asm.contains("mv a0, a0"));
        assert!(!opt_asm.contains("addi s0, s0, 0"));
        assert!(opt_asm.contains("addi t0, a1, 128"));
        // 4096 超出 12-bit 有符号立即数范围 `-2048..=2047`，必须保留 `li` + `add`！
        assert!(opt_asm.contains("li t1, 4096"));
        assert!(opt_asm.contains("add a2, a3, t1"));
        assert!(!opt_asm.contains("j .L_next"));
    }

    #[test]
    fn test_16_uart_16550_mmio_driver_compilation() {
        let src = r#"
            const UART0_BASE = 0x10000000;
            const UART_THR   = UART0_BASE + 0;
            const UART_LSR   = UART0_BASE + 5;
            const LSR_TX_IDLE = 1 << 5;

            void uart_putc(u8 ch) {
                while ((mmio_read8(UART_LSR) & LSR_TX_IDLE) == 0) {
                    // spin until THR empty
                }
                mmio_write8(UART_THR, ch);
            }

            void uart_puts(char* s) {
                while (*s != 0) {
                    uart_putc(*s);
                    s++;
                }
            }

            int main() {
                uart_puts("Hello from SysC OS!\n");
                return 0;
            }
        "#;
        let out = compile(src, &CompileOptions::bare_metal(2)).expect("UART driver compile ok");
        assert!(out.assembly.contains("0x10000005"));
        assert!(out.assembly.contains("0x10000000"));
        assert!(out.assembly.contains("lbu "));
        assert!(out.assembly.contains("sb "));
        assert!(out.assembly.contains(".asciz \"Hello from SysC OS!\\n\""));
    }

    #[test]
    fn test_17_mmio_32_and_64_volatile_preservation() {
        let src = r#"
            const CLINT_MTIME    = 0x0200BFF8;
            const CLINT_MTIMECMP = 0x02004000;
            const VIRTIO0_MAGIC  = 0x10001000;

            u32 probe_devices(u64 delta) {
                // 即使未接收返回值，易失性读取也绝不可被死代码消除！
                mmio_read32(VIRTIO0_MAGIC);
                u64 now = mmio_read64(CLINT_MTIME);
                mmio_write64(CLINT_MTIMECMP, now + delta);
                mmio_write32(0x10001070, 7);
                return mmio_read32(VIRTIO0_MAGIC);
            }
        "#;
        let out = compile(src, &CompileOptions::library(2)).expect("MMIO 32/64 ok");
        assert_eq!(out.ir_after_opt.matches("mmio_load.b4u").count(), 2);
        assert!(out.assembly.contains("ld "));
        assert!(out.assembly.contains("sd "));
        assert!(out.assembly.contains("sw "));
    }

    #[test]
    fn test_18_csr_and_inline_asm_privileged_kernel() {
        let src = r#"
            const CSR_MSTATUS = 0x300;
            const CSR_MTVEC   = 0x305;
            const CSR_SATP    = 0x180;
            const MSTATUS_MIE = 1 << 3;

            u64 setup_trap_and_mmu(u64 trap_vec, u64 root_ppn) {
                u64 old_status = csr_read(CSR_MSTATUS);
                csr_write(CSR_MTVEC, trap_vec);
                csr_set(CSR_MSTATUS, MSTATUS_MIE);
                csr_clear(0x304, 1 << 7);
                u64 satp_val = (8ULL << 60) | root_ppn;
                csr_write("satp", satp_val);
                asm("sfence.vma zero, zero");
                asm("wfi");
                asm("sret");
                return old_status;
            }
        "#;
        let out = compile(src, &CompileOptions::library(2)).expect("CSR & asm ok");
        assert!(out.assembly.contains("csrrs "));
        assert!(out.assembly.contains("csrrw "));
        assert!(out.assembly.contains("csrrc "));
        assert!(out.assembly.contains("0x300"));
        assert!(out.assembly.contains("0x305"));
        assert!(out.assembly.contains("0x180"));
        assert!(out.assembly.contains("sfence.vma zero, zero"));
        assert!(out.assembly.contains("wfi"));
        assert!(out.assembly.contains("sret"));
    }

    #[test]
    fn test_19_ecall_syscall_wrappers() {
        let src = r#"
            const SYS_WRITE = 64;
            const SYS_YIELD = 124;
            const SYS_EXIT  = 93;

            i64 sys_write(int fd, char* buf, u64 len) {
                return ecall(SYS_WRITE, fd, (u64)buf, len);
            }

            void sys_yield() {
                ecall(SYS_YIELD, 0, 0, 0);
            }

            int main() {
                char* msg = "syscall ok\n";
                sys_write(1, msg, 11);
                sys_yield();
                return (int)ecall(SYS_EXIT, 0, 0, 0);
            }
        "#;
        let out = compile(src, &CompileOptions::bare_metal(2)).expect("ecall compile ok");
        assert!(out.assembly.contains("li a7, 64"));
        assert!(out.assembly.contains("li a7, 124"));
        assert!(out.assembly.contains("li a7, 93"));
        assert!(out.assembly.contains("ecall"));
    }

    #[test]
    fn test_20_compound_assignments_and_bitwise_ops() {
        let src = r#"
            u64 bit_twiddle(u64 x) {
                x += 16;
                x -= 4;
                x &= 0xFF;
                x |= 0x100;
                x ^= 0x55;
                x <<= 2;
                x >>= 1;
                return ~x;
            }
        "#;
        let out = compile(src, &CompileOptions::library(1)).expect("compound assign ok");
        assert!(out.assembly.contains("andi "));
        assert!(out.assembly.contains("ori "));
        assert!(out.assembly.contains("xori "));
        assert!(out.assembly.contains("slli "));
        assert!(out.assembly.contains("srli "));
    }

    #[test]
    fn test_21_sizeof_primitives_arrays_and_structs() {
        let src = r#"
            struct PageEntry {
                u64 pte;
                u32 refcnt;
                u8 flags;
            };

            int main() {
                int arr[10];
                u64 s1 = sizeof(u64);
                u64 s2 = sizeof(arr);
                u64 s3 = sizeof(struct PageEntry);
                return (int)(s1 + s2 + s3);
            }
        "#;
        let out = compile(src, &CompileOptions::bare_metal(2)).expect("sizeof ok");
        // s1=8, s2=40, s3=16 -> 64
        assert!(out.ir_after_opt.contains("ret 64"));
    }

    #[test]
    fn test_22_many_parameters_stack_passing() {
        let src = r#"
            long sum10(long a0, long a1, long a2, long a3, long a4, long a5, long a6, long a7, long a8, long a9) {
                return a0 + a1 + a2 + a3 + a4 + a5 + a6 + a7 + a8 + a9;
            }

            int main() {
                return (int)sum10(1, 2, 3, 4, 5, 6, 7, 8, 9, 10);
            }
        "#;
        let out = compile(src, &CompileOptions::bare_metal(2)).expect("10-arg call ok");
        assert!(out.assembly.contains("ld t0, 0(s0)"));
        assert!(out.assembly.contains("ld t0, 8(s0)"));
    }

    #[test]
    fn test_23_large_stack_frame_over_2kb() {
        let src = r#"
            int main() {
                u64 page[512]; // 4096 bytes > 12-bit signed immediate
                page[0] = 0x1234;
                page[511] = 0x5678;
                return (int)(page[0] + page[511]);
            }
        "#;
        let out = compile(src, &CompileOptions::bare_metal(2)).expect("4KB stack frame ok");
        assert!(out.assembly.contains("sub sp, sp, t6"));
    }

    #[test]
    fn test_24_lexical_block_shadowing() {
        let src = r#"
            int main() {
                int x = 10;
                int total = x;
                {
                    int x = 25;
                    total += x;
                }
                total += x;
                return total;
            }
        "#;
        let out = compile(src, &CompileOptions::bare_metal(2)).expect("shadowing ok");
        assert!(out.ir_after_opt.contains("ret 45"));
    }

    #[test]
    fn test_25_struct_copy_assignment() {
        let src = r#"
            struct Pair {
                u64 a;
                u64 b;
            };

            int main() {
                struct Pair p1;
                p1.a = 100;
                p1.b = 200;
                struct Pair p2 = p1;
                return (int)(p2.a + p2.b);
            }
        "#;
        let out = compile(src, &CompileOptions::bare_metal(1)).expect("struct copy ok");
        assert!(out.assembly.contains("ld "));
        assert!(out.assembly.contains("sd "));
    }

    #[test]
    fn test_26_sema_error_break_outside_loop() {
        let src = "int main() { break; return 0; }";
        let err = compile(src, &CompileOptions::default()).unwrap_err();
        assert_eq!(err.stage, ErrorStage::Semantic);
        assert!(err.message.contains("break"));
    }

    #[test]
    fn test_27_sema_error_dot_vs_arrow_misuse() {
        let src = r#"
            struct S { int x; };
            int bad(struct S* p) { return p.x; }
        "#;
        let err = compile(src, &CompileOptions::default()).unwrap_err();
        assert_eq!(err.stage, ErrorStage::Semantic);
        assert!(err.message.contains("->"));
    }

    #[test]
    fn test_28_sema_error_undeclared_and_type_mismatch() {
        let src1 = "int main() { return missing_var; }";
        let err1 = compile(src1, &CompileOptions::default()).unwrap_err();
        assert_eq!(err1.stage, ErrorStage::Semantic);

        let src2 = "int main() { int x = 1; u64* p = &x; return 0; }";
        let err2 = compile(src2, &CompileOptions::default()).unwrap_err();
        assert_eq!(err2.stage, ErrorStage::Semantic);
        assert!(err2.message.contains("incompatible pointer types"));
    }

    #[test]
    fn test_29_sema_error_invalid_csr_range_and_recursive_struct() {
        let src1 = "void f() { csr_read(0x1FFF); }";
        let err1 = compile(src1, &CompileOptions::default()).unwrap_err();
        assert_eq!(err1.stage, ErrorStage::Semantic);
        assert!(err1.message.contains("12-bit"));

        let src2 = "struct Bad { int a; struct Bad self_val; }; int main() { return 0; }";
        let err2 = compile(src2, &CompileOptions::default()).unwrap_err();
        assert_eq!(err2.stage, ErrorStage::Semantic);
        assert!(err2.message.contains("recursive"));
    }

    #[test]
    fn test_30_parser_error_reporting() {
        let src = "int main(\n    int a\n{\n    return a;\n}";
        let err = compile(src, &CompileOptions::default()).unwrap_err();
        assert_eq!(err.stage, ErrorStage::Parser);
        assert_eq!(err.line, 3);
    }

    // ========================================================================
    // 端到端 RV64 语义执行验证器（验证生成的汇编在真实栈帧/内存模型下精确运行）
    // ========================================================================

    struct MiniRv64Vm {
        regs: [u64; 32],
        mem: Vec<u8>,
        dram_base: u64,
        uart_tx: Vec<u8>,
        ecall_log: Vec<(u64, u64, u64, u64)>,
    }

    impl MiniRv64Vm {
        fn run_asm(asm: &str) -> Self {
            let dram_base = 0x8000_0000u64;
            let mem_size = 0x0010_0000usize; // 1 MiB (covers 0x8000_0000..0x8010_0000, stack at 0x8008_0000)
            let mut mem = vec![0u8; mem_size];
            let mut labels: std::collections::HashMap<String, u64> = std::collections::HashMap::new();
            let mut text_insns: Vec<String> = Vec::new();
            let mut in_data = false;
            let mut data_cursor: usize = 0x0004_0000; // `.data` placed at 0x8004_0000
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
                        let v: i64 = Self::parse_num(rest.trim()).unwrap();
                        mem[data_cursor] = v as u8;
                        data_cursor += 1;
                    } else if let Some(rest) = line.strip_prefix(".word ") {
                        let v: i64 = Self::parse_num(rest.trim()).unwrap();
                        mem[data_cursor..data_cursor + 4].copy_from_slice(&(v as i32).to_le_bytes());
                        data_cursor += 4;
                    } else if let Some(rest) = line.strip_prefix(".quad ") {
                        let tok = rest.trim();
                        if let Some(v) = Self::parse_num(tok) {
                            mem[data_cursor..data_cursor + 8].copy_from_slice(&(v as u64).to_le_bytes());
                        } else {
                            pending_relocs.push((data_cursor, tok.to_string()));
                        }
                        data_cursor += 8;
                    } else if let Some(rest) = line.strip_prefix(".asciz ") {
                        let raw_bytes = Self::unescape_asciz(rest.trim());
                        for b in raw_bytes {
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
                let addr = *labels.get(&sym).expect("reloc symbol");
                mem[off..off + 8].copy_from_slice(&addr.to_le_bytes());
            }

            let mut vm = Self {
                regs: [0u64; 32],
                mem,
                dram_base,
                uart_tx: Vec::new(),
                ecall_log: Vec::new(),
            };

            let mut pc = *labels.get("_start").unwrap_or(&dram_base);
            for _step in 0..200_000 {
                let idx = ((pc - dram_base) / 4) as usize;
                let insn = &text_insns[idx];
                vm.regs[0] = 0;
                if insn == "ebreak" {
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
                other => panic!("unsupported register `{other}` in test VM"),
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
                u64::from_str_radix(h, 16).ok().map(|v| (v as i64).wrapping_neg())
            } else if let Some(h) = t.strip_prefix("0x") {
                u64::from_str_radix(h, 16).ok().map(|v| v as i64)
            } else {
                t.parse::<i64>().ok()
            }
        }

        fn unescape_asciz(quoted: &str) -> Vec<u8> {
            let inner = quoted.strip_prefix('"').unwrap().strip_suffix('"').unwrap();
            let mut out = Vec::with_capacity(inner.len());
            let mut chars = inner.chars();
            while let Some(c) = chars.next() {
                if c == '\\' {
                    match chars.next().unwrap() {
                        'n' => out.push(b'\n'),
                        'r' => out.push(b'\r'),
                        't' => out.push(b'\t'),
                        '0' => out.push(0),
                        '\\' => out.push(b'\\'),
                        '"' => out.push(b'"'),
                        '\'' => out.push(b'\''),
                        'x' => {
                            let h1 = chars.next().unwrap();
                            let h2 = chars.next().unwrap();
                            let hex: String = [h1, h2].iter().collect();
                            let byte = u8::from_str_radix(&hex, 16).unwrap();
                            out.push(byte);
                        }
                        other => {
                            let mut buf = [0u8; 4];
                            out.extend_from_slice(other.encode_utf8(&mut buf).as_bytes());
                        }
                    }
                } else {
                    let mut buf = [0u8; 4];
                    out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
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
            // UART0 LSR (0x10000005): always report THR empty (0x60)
            if addr == 0x1000_0005 && n == 1 {
                return 0x60;
            }
            assert_eq!(
                addr % (n as u64),
                0,
                "misaligned {n}-byte load at 0x{addr:x}"
            );
            let off = (addr - self.dram_base) as usize;
            let mut buf = [0u8; 8];
            buf[..n].copy_from_slice(&self.mem[off..off + n]);
            u64::from_le_bytes(buf)
        }

        fn write_bytes(&mut self, addr: u64, n: usize, val: u64) {
            if addr == 0x1000_0000 && n == 1 {
                self.uart_tx.push(val as u8);
                return;
            }
            assert_eq!(
                addr % (n as u64),
                0,
                "misaligned {n}-byte store at 0x{addr:x}"
            );
            let off = (addr - self.dram_base) as usize;
            let bytes = val.to_le_bytes();
            self.mem[off..off + n].copy_from_slice(&bytes[..n]);
        }

        fn exec_insn(
            &mut self,
            insn: &str,
            pc: u64,
            labels: &std::collections::HashMap<String, u64>,
            next_pc: &mut u64,
        ) {
            if insn == "ret" {
                *next_pc = self.regs[1];
                return;
            }
            if insn == "ecall" {
                self.ecall_log
                    .push((self.regs[17], self.regs[10], self.regs[11], self.regs[12]));
                self.regs[10] = self.regs[10].wrapping_add(100);
                return;
            }
            let (mnem, rest) = insn.split_once(' ').unwrap();
            let ops: Vec<&str> = rest.split(',').map(str::trim).collect();
            match mnem {
                "li" => {
                    let rd = Self::reg_idx(ops[0]);
                    self.regs[rd] = Self::parse_num(ops[1]).unwrap() as u64;
                }
                "la" => {
                    let rd = Self::reg_idx(ops[0]);
                    self.regs[rd] = *labels.get(ops[1]).expect("la label");
                }
                "mv" => {
                    let rd = Self::reg_idx(ops[0]);
                    let rs = Self::reg_idx(ops[1]);
                    self.regs[rd] = self.regs[rs];
                }
                "addi" => {
                    let (rd, rs) = (Self::reg_idx(ops[0]), Self::reg_idx(ops[1]));
                    let imm = Self::parse_num(ops[2]).unwrap() as u64;
                    self.regs[rd] = self.regs[rs].wrapping_add(imm);
                }
                "addiw" => {
                    let (rd, rs) = (Self::reg_idx(ops[0]), Self::reg_idx(ops[1]));
                    let imm = Self::parse_num(ops[2]).unwrap() as i32;
                    self.regs[rd] = (self.regs[rs] as i32).wrapping_add(imm) as i64 as u64;
                }
                "add" => {
                    let (rd, r1, r2) = (Self::reg_idx(ops[0]), Self::reg_idx(ops[1]), Self::reg_idx(ops[2]));
                    self.regs[rd] = self.regs[r1].wrapping_add(self.regs[r2]);
                }
                "sub" => {
                    let (rd, r1, r2) = (Self::reg_idx(ops[0]), Self::reg_idx(ops[1]), Self::reg_idx(ops[2]));
                    self.regs[rd] = self.regs[r1].wrapping_sub(self.regs[r2]);
                }
                "mul" => {
                    let (rd, r1, r2) = (Self::reg_idx(ops[0]), Self::reg_idx(ops[1]), Self::reg_idx(ops[2]));
                    self.regs[rd] = self.regs[r1].wrapping_mul(self.regs[r2]);
                }
                "div" => {
                    let (rd, r1, r2) = (Self::reg_idx(ops[0]), Self::reg_idx(ops[1]), Self::reg_idx(ops[2]));
                    self.regs[rd] = (self.regs[r1] as i64).wrapping_div(self.regs[r2] as i64) as u64;
                }
                "divu" => {
                    let (rd, r1, r2) = (Self::reg_idx(ops[0]), Self::reg_idx(ops[1]), Self::reg_idx(ops[2]));
                    self.regs[rd] = self.regs[r1].wrapping_div(self.regs[r2]);
                }
                "rem" => {
                    let (rd, r1, r2) = (Self::reg_idx(ops[0]), Self::reg_idx(ops[1]), Self::reg_idx(ops[2]));
                    self.regs[rd] = (self.regs[r1] as i64).wrapping_rem(self.regs[r2] as i64) as u64;
                }
                "remu" => {
                    let (rd, r1, r2) = (Self::reg_idx(ops[0]), Self::reg_idx(ops[1]), Self::reg_idx(ops[2]));
                    self.regs[rd] = self.regs[r1].wrapping_rem(self.regs[r2]);
                }
                "and" => {
                    let (rd, r1, r2) = (Self::reg_idx(ops[0]), Self::reg_idx(ops[1]), Self::reg_idx(ops[2]));
                    self.regs[rd] = self.regs[r1] & self.regs[r2];
                }
                "andi" => {
                    let (rd, rs) = (Self::reg_idx(ops[0]), Self::reg_idx(ops[1]));
                    self.regs[rd] = self.regs[rs] & (Self::parse_num(ops[2]).unwrap() as u64);
                }
                "or" => {
                    let (rd, r1, r2) = (Self::reg_idx(ops[0]), Self::reg_idx(ops[1]), Self::reg_idx(ops[2]));
                    self.regs[rd] = self.regs[r1] | self.regs[r2];
                }
                "ori" => {
                    let (rd, rs) = (Self::reg_idx(ops[0]), Self::reg_idx(ops[1]));
                    self.regs[rd] = self.regs[rs] | (Self::parse_num(ops[2]).unwrap() as u64);
                }
                "xor" => {
                    let (rd, r1, r2) = (Self::reg_idx(ops[0]), Self::reg_idx(ops[1]), Self::reg_idx(ops[2]));
                    self.regs[rd] = self.regs[r1] ^ self.regs[r2];
                }
                "xori" => {
                    let (rd, rs) = (Self::reg_idx(ops[0]), Self::reg_idx(ops[1]));
                    self.regs[rd] = self.regs[rs] ^ (Self::parse_num(ops[2]).unwrap() as u64);
                }
                "sll" => {
                    let (rd, r1, r2) = (Self::reg_idx(ops[0]), Self::reg_idx(ops[1]), Self::reg_idx(ops[2]));
                    self.regs[rd] = self.regs[r1].wrapping_shl((self.regs[r2] & 63) as u32);
                }
                "slli" => {
                    let (rd, rs) = (Self::reg_idx(ops[0]), Self::reg_idx(ops[1]));
                    let sh = (Self::parse_num(ops[2]).unwrap() & 63) as u32;
                    self.regs[rd] = self.regs[rs].wrapping_shl(sh);
                }
                "srl" => {
                    let (rd, r1, r2) = (Self::reg_idx(ops[0]), Self::reg_idx(ops[1]), Self::reg_idx(ops[2]));
                    self.regs[rd] = self.regs[r1].wrapping_shr((self.regs[r2] & 63) as u32);
                }
                "srli" => {
                    let (rd, rs) = (Self::reg_idx(ops[0]), Self::reg_idx(ops[1]));
                    let sh = (Self::parse_num(ops[2]).unwrap() & 63) as u32;
                    self.regs[rd] = self.regs[rs].wrapping_shr(sh);
                }
                "sra" => {
                    let (rd, r1, r2) = (Self::reg_idx(ops[0]), Self::reg_idx(ops[1]), Self::reg_idx(ops[2]));
                    self.regs[rd] = ((self.regs[r1] as i64).wrapping_shr((self.regs[r2] & 63) as u32)) as u64;
                }
                "srai" => {
                    let (rd, rs) = (Self::reg_idx(ops[0]), Self::reg_idx(ops[1]));
                    let sh = (Self::parse_num(ops[2]).unwrap() & 63) as u32;
                    self.regs[rd] = ((self.regs[rs] as i64).wrapping_shr(sh)) as u64;
                }
                "slt" => {
                    let (rd, r1, r2) = (Self::reg_idx(ops[0]), Self::reg_idx(ops[1]), Self::reg_idx(ops[2]));
                    self.regs[rd] = u64::from((self.regs[r1] as i64) < (self.regs[r2] as i64));
                }
                "slti" => {
                    let (rd, rs) = (Self::reg_idx(ops[0]), Self::reg_idx(ops[1]));
                    let imm = Self::parse_num(ops[2]).unwrap();
                    self.regs[rd] = u64::from((self.regs[rs] as i64) < imm);
                }
                "sltu" => {
                    let (rd, r1, r2) = (Self::reg_idx(ops[0]), Self::reg_idx(ops[1]), Self::reg_idx(ops[2]));
                    self.regs[rd] = u64::from(self.regs[r1] < self.regs[r2]);
                }
                "sltiu" => {
                    let (rd, rs) = (Self::reg_idx(ops[0]), Self::reg_idx(ops[1]));
                    let imm = Self::parse_num(ops[2]).unwrap() as u64;
                    self.regs[rd] = u64::from(self.regs[rs] < imm);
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
                    let (r1, r2) = (Self::reg_idx(ops[0]), Self::reg_idx(ops[1]));
                    if self.regs[r1] == self.regs[r2] {
                        *next_pc = *labels.get(ops[2]).expect("beq label");
                    }
                }
                "bne" => {
                    let (r1, r2) = (Self::reg_idx(ops[0]), Self::reg_idx(ops[1]));
                    if self.regs[r1] != self.regs[r2] {
                        *next_pc = *labels.get(ops[2]).expect("bne label");
                    }
                }
                "j" => {
                    *next_pc = *labels.get(ops[0]).expect("j label");
                }
                "jal" => {
                    let rd = Self::reg_idx(ops[0]);
                    self.regs[rd] = pc + 4;
                    *next_pc = *labels.get(ops[1]).expect("jal label");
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
                "clz" => {
                    let (rd, rs) = (Self::reg_idx(ops[0]), Self::reg_idx(ops[1]));
                    self.regs[rd] = self.regs[rs].leading_zeros() as u64;
                }
                "ctz" => {
                    let (rd, rs) = (Self::reg_idx(ops[0]), Self::reg_idx(ops[1]));
                    self.regs[rd] = self.regs[rs].trailing_zeros() as u64;
                }
                "cpop" => {
                    let (rd, rs) = (Self::reg_idx(ops[0]), Self::reg_idx(ops[1]));
                    self.regs[rd] = self.regs[rs].count_ones() as u64;
                }
                "rev8" => {
                    let (rd, rs) = (Self::reg_idx(ops[0]), Self::reg_idx(ops[1]));
                    self.regs[rd] = self.regs[rs].swap_bytes();
                }
                "orc.b" => {
                    let (rd, rs) = (Self::reg_idx(ops[0]), Self::reg_idx(ops[1]));
                    let v = self.regs[rs];
                    let mut acc = 0u64;
                    for b in 0..8 {
                        if ((v >> (b * 8)) & 0xFF) != 0 {
                            acc |= 0xFFu64 << (b * 8);
                        }
                    }
                    self.regs[rd] = acc;
                }
                "min" => {
                    let (rd, r1, r2) = (
                        Self::reg_idx(ops[0]),
                        Self::reg_idx(ops[1]),
                        Self::reg_idx(ops[2]),
                    );
                    self.regs[rd] = ((self.regs[r1] as i64).min(self.regs[r2] as i64)) as u64;
                }
                "minu" => {
                    let (rd, r1, r2) = (
                        Self::reg_idx(ops[0]),
                        Self::reg_idx(ops[1]),
                        Self::reg_idx(ops[2]),
                    );
                    self.regs[rd] = self.regs[r1].min(self.regs[r2]);
                }
                "max" => {
                    let (rd, r1, r2) = (
                        Self::reg_idx(ops[0]),
                        Self::reg_idx(ops[1]),
                        Self::reg_idx(ops[2]),
                    );
                    self.regs[rd] = ((self.regs[r1] as i64).max(self.regs[r2] as i64)) as u64;
                }
                "maxu" => {
                    let (rd, r1, r2) = (
                        Self::reg_idx(ops[0]),
                        Self::reg_idx(ops[1]),
                        Self::reg_idx(ops[2]),
                    );
                    self.regs[rd] = self.regs[r1].max(self.regs[r2]);
                }
                "bset" => {
                    let (rd, r1, r2) = (
                        Self::reg_idx(ops[0]),
                        Self::reg_idx(ops[1]),
                        Self::reg_idx(ops[2]),
                    );
                    let sh = (self.regs[r2] & 63) as u32;
                    self.regs[rd] = self.regs[r1] | (1u64 << sh);
                }
                "bseti" => {
                    let (rd, rs) = (Self::reg_idx(ops[0]), Self::reg_idx(ops[1]));
                    let sh = (Self::parse_num(ops[2]).unwrap() & 63) as u32;
                    self.regs[rd] = self.regs[rs] | (1u64 << sh);
                }
                "bclr" => {
                    let (rd, r1, r2) = (
                        Self::reg_idx(ops[0]),
                        Self::reg_idx(ops[1]),
                        Self::reg_idx(ops[2]),
                    );
                    let sh = (self.regs[r2] & 63) as u32;
                    self.regs[rd] = self.regs[r1] & !(1u64 << sh);
                }
                "bclri" => {
                    let (rd, rs) = (Self::reg_idx(ops[0]), Self::reg_idx(ops[1]));
                    let sh = (Self::parse_num(ops[2]).unwrap() & 63) as u32;
                    self.regs[rd] = self.regs[rs] & !(1u64 << sh);
                }
                "binv" => {
                    let (rd, r1, r2) = (
                        Self::reg_idx(ops[0]),
                        Self::reg_idx(ops[1]),
                        Self::reg_idx(ops[2]),
                    );
                    let sh = (self.regs[r2] & 63) as u32;
                    self.regs[rd] = self.regs[r1] ^ (1u64 << sh);
                }
                "binvi" => {
                    let (rd, rs) = (Self::reg_idx(ops[0]), Self::reg_idx(ops[1]));
                    let sh = (Self::parse_num(ops[2]).unwrap() & 63) as u32;
                    self.regs[rd] = self.regs[rs] ^ (1u64 << sh);
                }
                "bext" => {
                    let (rd, r1, r2) = (
                        Self::reg_idx(ops[0]),
                        Self::reg_idx(ops[1]),
                        Self::reg_idx(ops[2]),
                    );
                    let sh = (self.regs[r2] & 63) as u32;
                    self.regs[rd] = (self.regs[r1] >> sh) & 1;
                }
                "bexti" => {
                    let (rd, rs) = (Self::reg_idx(ops[0]), Self::reg_idx(ops[1]));
                    let sh = (Self::parse_num(ops[2]).unwrap() & 63) as u32;
                    self.regs[rd] = (self.regs[rs] >> sh) & 1;
                }
                other => panic!("unsupported mnemonic `{other}` in test VM"),
            }
        }
    }

    #[test]
    fn test_31_exec_lockstep_o0_o1_o2_recursive_fib() {
        let src = r#"
            int fib(int n) {
                if (n <= 1) return n;
                return fib(n - 1) + fib(n - 2);
            }
            int main() {
                return fib(10);
            }
        "#;
        for opt in [0, 1, 2] {
            let out = compile(src, &CompileOptions::bare_metal(opt)).unwrap();
            let vm = MiniRv64Vm::run_asm(&out.assembly);
            assert_eq!(vm.regs[10], 55, "fib(10) mismatch at -O{opt}");
        }
    }

    #[test]
    fn test_32_exec_lockstep_structs_pointers_and_linked_list() {
        let src = r#"
            struct Node {
                int val;
                struct Node* next;
            };

            void bump_all(struct Node* p, int delta) {
                while (p != 0) {
                    p->val += delta;
                    p = p->next;
                }
            }

            int sum_nodes(struct Node* p) {
                int s = 0;
                for (; p != 0; p = p->next) {
                    s += p->val;
                }
                return s;
            }

            int main() {
                struct Node c;
                struct Node b;
                struct Node a;
                c.val = 30; c.next = 0;
                b.val = 20; b.next = &c;
                a.val = 10; a.next = &b;
                bump_all(&a, 5);
                return sum_nodes(&a);
            }
        "#;
        for opt in [0, 1, 2] {
            let out = compile(src, &CompileOptions::bare_metal(opt)).unwrap();
            let vm = MiniRv64Vm::run_asm(&out.assembly);
            // (10+5) + (20+5) + (30+5) = 75
            assert_eq!(vm.regs[10], 75, "linked list sum mismatch at -O{opt}");
        }
    }

    #[test]
    fn test_33_exec_lockstep_bubble_sort_array_and_pointer_scaling() {
        let src = r#"
            void swap_ptr(int* a, int* b) {
                int tmp = *a;
                *a = *b;
                *b = tmp;
            }

            void bubble_sort(int* arr, int n) {
                for (int i = 0; i < n - 1; i++) {
                    for (int j = 0; j < n - 1 - i; j++) {
                        if (*(arr + j) > *(arr + j + 1)) {
                            swap_ptr(arr + j, arr + j + 1);
                        }
                    }
                }
            }

            int main() {
                int data[6] = {42, 5, 19, 2, 31, 11};
                bubble_sort(data, 6);
                // 验证严格递增排序：data = {2, 5, 11, 19, 31, 42}
                return data[0] * 1000 + data[2] * 10 + data[5];
            }
        "#;
        for opt in [0, 1, 2] {
            let out = compile(src, &CompileOptions::bare_metal(opt)).unwrap();
            let vm = MiniRv64Vm::run_asm(&out.assembly);
            // 2 * 1000 + 11 * 10 + 42 = 2152
            assert_eq!(vm.regs[10], 2152, "bubble_sort result mismatch at -O{opt}");
        }
    }

    #[test]
    fn test_34_exec_lockstep_loops_break_continue_and_globals() {
        let src = r#"
            int g_counter = 100;

            int main() {
                for (int i = 1; i <= 10; i++) {
                    if (i == 3 || i == 5) {
                        continue;
                    }
                    if (i == 8) {
                        break;
                    }
                    g_counter += i;
                }
                // 100 + (1 + 2 + 4 + 6 + 7) = 120
                return g_counter;
            }
        "#;
        for opt in [0, 1, 2] {
            let out = compile(src, &CompileOptions::bare_metal(opt)).unwrap();
            let vm = MiniRv64Vm::run_asm(&out.assembly);
            assert_eq!(vm.regs[10], 120, "for-loop break/continue mismatch at -O{opt}");
        }
    }

    #[test]
    fn test_35_exec_uart_mmio_tx_output_verification() {
        let src = r#"
            const UART0 = 0x10000000;
            void putc(u8 c) {
                while ((mmio_read8(UART0 + 5) & 0x20) == 0) {}
                mmio_write8(UART0, c);
            }
            void puts(char* s) {
                while (*s != 0) {
                    putc(*s);
                    s += 1;
                }
            }
            int main() {
                puts("SimOS Ready!\n");
                return 0;
            }
        "#;
        let out = compile(src, &CompileOptions::bare_metal(2)).unwrap();
        let vm = MiniRv64Vm::run_asm(&out.assembly);
        assert_eq!(String::from_utf8(vm.uart_tx).unwrap(), "SimOS Ready!\n");
    }

    #[test]
    fn test_36_exec_ecall_register_abi_verification() {
        let src = r#"
            i64 do_syscall(u64 num, u64 a0, u64 a1, u64 a2) {
                return ecall(num, a0, a1, a2);
            }
            int main() {
                return (int)do_syscall(64, 1, 0x80040000, 12);
            }
        "#;
        let out = compile(src, &CompileOptions::bare_metal(2)).unwrap();
        let vm = MiniRv64Vm::run_asm(&out.assembly);
        assert_eq!(vm.ecall_log, vec![(64, 1, 0x8004_0000, 12)]);
        // MiniRv64Vm returns a0 + 100 = 101 from ecall
        assert_eq!(vm.regs[10], 101);
    }

    #[test]
    fn test_37_exec_lockstep_exact_2048_frame_size_regression() {
        // 1. 直接验证窥孔优化器不会在 `add s0, sp, t6` 仍需读取 `t6` 时错误删除 `li t6, 2048`
        let prologue_2048 = "\
    mv t5, s0
    li t6, 2048
    sub sp, sp, t6
    add s0, sp, t6
    ret
";
        for opt in [1, 2] {
            let peep = peephole_optimize_asm(prologue_2048, opt);
            assert!(
                peep.contains("li t6, 2048") && peep.contains("add s0, sp, t6"),
                "peephole at -O{opt} clobbered live `t6` in 2048-byte prologue:\n{peep}"
            );
        }

        // 2. 端到端验证精确命中 `frame_size == 2048`（在 -O2 下 `buf[478]` 1912B + 16B ra/s0 + 15*8B VReg = 2048B）
        //    读写首尾边界元素并调用嵌套辅助函数，确保 `-O0 == -O1 == -O2` 完全一致！
        let src = r#"
            int mix(int a, int b) {
                return a * 3 + b;
            }

            int work_2048(int seed) {
                int buf[478];
                buf[0] = seed + 10;
                buf[477] = seed + 25;
                return mix(buf[0], buf[477]);
            }

            int main() {
                return work_2048(5);
            }
        "#;

        let out_o2 = compile(src, &CompileOptions::bare_metal(2)).unwrap();
        assert!(
            out_o2.assembly.contains("li t6, 2048"),
            "expected exact 2048-byte frame in -O2 assembly:\n{}",
            out_o2.assembly
        );

        for opt in [0, 1, 2, 3] {
            let out = compile(src, &CompileOptions::bare_metal(opt)).unwrap();
            let vm = MiniRv64Vm::run_asm(&out.assembly);
            // buf[0] = 15, buf[505] = 30 -> mix(15, 30) = 15 * 3 + 30 = 75
            assert_eq!(
                vm.regs[10], 75,
                "2048-byte stack frame execution mismatch at -O{opt}"
            );
        }
    }

    #[test]
    fn test_38_o3_rva23_zba_scaled_indexing_sh1add_sh2add_sh3add() {
        let src = r#"
            u64 gather_scaled(u16* h, u32* w, u64* d, int idx) {
                return (u64)h[idx] + (u64)w[idx] + d[idx];
            }

            int main() {
                u16 halfs[4] = {10, 20, 30, 40};
                u32 words[4] = {100, 200, 300, 400};
                u64 dwords[4] = {1000, 2000, 3000, 4000};
                return (int)gather_scaled(halfs, words, dwords, 2);
            }
        "#;

        let o2 = compile(src, &CompileOptions::bare_metal(2)).unwrap();
        let o3 = compile(src, &CompileOptions::bare_metal(3)).unwrap();

        // -O2 严格保持纯 RV64IMAC 指令（slli + add），绝不产生 Zba 指令
        assert!(!o2.assembly.contains("sh1add"));
        assert!(!o2.assembly.contains("sh2add"));
        assert!(!o2.assembly.contains("sh3add"));

        // -O3 生成 RVA23 Zba `sh1add` / `sh2add` / `sh3add` 并精简指令数
        assert!(o3.assembly.contains("sh1add "), "missing sh1add:\n{}", o3.assembly);
        assert!(o3.assembly.contains("sh2add "), "missing sh2add:\n{}", o3.assembly);
        assert!(o3.assembly.contains("sh3add "), "missing sh3add:\n{}", o3.assembly);
        assert!(
            o3.stats.ir_instrs_after < o2.stats.ir_instrs_after,
            "expected O3 IR ({}) < O2 IR ({})",
            o3.stats.ir_instrs_after,
            o2.stats.ir_instrs_after
        );
        assert!(o3.stats.asm_lines < o2.stats.asm_lines);

        for opt in [0, 1, 2, 3] {
            let out = compile(src, &CompileOptions::bare_metal(opt)).unwrap();
            let vm = MiniRv64Vm::run_asm(&out.assembly);
            // 30 + 300 + 3000 = 3330
            assert_eq!(vm.regs[10], 3330, "Zba gather_scaled mismatch at -O{opt}");
        }
    }

    #[test]
    fn test_39_o3_rva23_zicond_branchless_ternary_select() {
        let src = r#"
            int blend_select(int flag, int x, int y) {
                int a = flag ? (x * 3 + 1) : (y * 3 - 1);
                int b = (x > y) ? 100 : 200;
                return a + b;
            }

            int main() {
                return blend_select(5, 10, 4) + blend_select(0, 2, 8);
            }
        "#;

        let o2 = compile(src, &CompileOptions::bare_metal(2)).unwrap();
        let o3 = compile(src, &CompileOptions::bare_metal(3)).unwrap();

        // -O2 采用标准分支菱形（beq + j），不发射 Zicond 指令
        assert!(o2.assembly.contains("beq "));
        assert!(!o2.assembly.contains("czero.eqz"));
        assert!(!o2.assembly.contains("czero.nez"));

        // -O3 将两个三元表达式完全无分支化为 `czero.eqz` + `czero.nez` + `or`，消除条件分支与基本块标号
        assert!(o3.assembly.contains("czero.eqz "));
        assert!(o3.assembly.contains("czero.nez "));
        assert!(!o3.assembly.contains("beq "), "expected branchless O3:\n{}", o3.assembly);
        assert!(o3.stats.ir_instrs_after < o2.stats.ir_instrs_after);

        for opt in [0, 1, 2, 3] {
            let out = compile(src, &CompileOptions::bare_metal(opt)).unwrap();
            let vm = MiniRv64Vm::run_asm(&out.assembly);
            // blend_select(5, 10, 4) = (31) + 100 = 131
            // blend_select(0, 2, 8)  = (23) + 200 = 223
            // total = 354
            assert_eq!(vm.regs[10], 354, "Zicond ternary mismatch at -O{opt}");
        }
    }

    #[test]
    fn test_40_o3_local_cse_and_copy_propagation_ir_reduction() {
        let src = r#"
            int cse_kernel(int a, int b, int c) {
                int p1 = (a * 7 + b) ^ c;
                int p2 = (b + a * 7) ^ c;
                int p3 = (a * 7 + b) + (c ^ (b + a * 7));
                return p1 + p2 + p3;
            }

            int main() {
                return cse_kernel(6, 5, 3);
            }
        "#;

        let o2 = compile(src, &CompileOptions::bare_metal(2)).unwrap();
        let o3 = compile(src, &CompileOptions::bare_metal(3)).unwrap();

        assert!(
            o3.stats.ir_instrs_after < o2.stats.ir_instrs_after,
            "expected CSE to reduce IR from O2 ({}) to O3 ({})",
            o2.stats.ir_instrs_after,
            o3.stats.ir_instrs_after
        );
        assert!(o3.stats.asm_lines < o2.stats.asm_lines);
        // CSE 消除了重复的 `a * 7`：O3 中 `cse_kernel` 只应保留单次 `mul`
        assert_eq!(o3.ir_after_opt.matches(" = mul ").count(), 1);

        for opt in [0, 1, 2, 3] {
            let out = compile(src, &CompileOptions::bare_metal(opt)).unwrap();
            let vm = MiniRv64Vm::run_asm(&out.assembly);
            // a*7+b = 47; 47 ^ 3 = 44 -> p1=44, p2=44, p3 = 47 + 44 = 91 -> 44+44+91 = 179
            assert_eq!(vm.regs[10], 179, "CSE kernel mismatch at -O{opt}");
        }
    }

    #[test]
    fn test_41_rva23_zbb_bitmanip_intrinsics_clz_ctz_cpop_rev8_orcb_minmax() {
        let src = r#"
            u64 test_zbb(u64 mask, u64 be_word, u64 orcb_in, int s1, int s2, u64 u1, u64 u2) {
                u64 lz = clz(mask);
                u64 tz = ctz(mask);
                u64 pc = cpop(mask);
                u64 swapped = rev8(be_word);
                u64 orcb = orc_b(orcb_in);
                int lo_s = min(s1, s2);
                int hi_s = max(s1, s2);
                u64 hi_u = max(u1, u2);
                u64 lo_u = min(u1, u2);
                return lz + tz + pc + (swapped & 0xFF) + ((orcb >> 16) & 0xFF)
                     + (u64)(hi_s - lo_s) + (hi_u - lo_u);
            }

            int main() {
                // mask = 0x0010_0000_0000_0800 -> clz=11, ctz=11, cpop=2 (sum=24)
                // be_word = 0x3700_0000_0000_0000 -> rev8 low byte = 0x37 (55)
                // orcb on 0x0001_0000_0080_0000 -> byte 2 (0x80) becomes 0xFF (255)
                // hi_s - lo_s = 12 - (-8) = 20
                // hi_u - lo_u = 0xFFFF_FFFF_FFFF_FF10 - 0xFFFF_FFFF_FFFF_FF00 = 16
                // total = 24 + 55 + 255 + 20 + 16 = 370
                return (int)test_zbb(
                    0x0010000000000800ULL,
                    0x3700000000000000ULL,
                    0x0001000000800000ULL,
                    -8,
                    12,
                    0xFFFFFFFFFFFFFF00ULL,
                    0xFFFFFFFFFFFFFF10ULL
                );
            }
        "#;

        let o3 = compile(src, &CompileOptions::bare_metal(3)).unwrap();
        assert!(o3.assembly.contains("clz "));
        assert!(o3.assembly.contains("ctz "));
        assert!(o3.assembly.contains("cpop "));
        assert!(o3.assembly.contains("rev8 "));
        assert!(o3.assembly.contains("orc.b "));
        assert!(o3.assembly.contains("min "));
        assert!(o3.assembly.contains("max "));
        assert!(o3.assembly.contains("minu "));
        assert!(o3.assembly.contains("maxu "));

        for opt in [0, 1, 2, 3] {
            let out = compile(src, &CompileOptions::bare_metal(opt)).unwrap();
            let vm = MiniRv64Vm::run_asm(&out.assembly);
            assert_eq!(vm.regs[10], 370, "Zbb bitmanip mismatch at -O{opt}");
        }
    }

    #[test]
    fn test_42_o3_zicond_safety_preserves_null_deref_and_div_by_zero_guards() {
        let src = r#"
            int safe_deref_and_div(int* ptr, int denom) {
                int v1 = (ptr != 0) ? *ptr : 42;
                int v2 = (denom != 0) ? (100 / denom) : 8;
                return v1 + v2;
            }

            int main() {
                int real_val = 15;
                // 第 1 次传入空指针与 0 除数：若错误投机提升 Load 或 Div 将崩溃！
                int a = safe_deref_and_div((int*)0, 0);
                int b = safe_deref_and_div(&real_val, 5);
                return a + b;
            }
        "#;

        for opt in [0, 1, 2, 3] {
            let out = compile(src, &CompileOptions::bare_metal(opt)).unwrap();
            let vm = MiniRv64Vm::run_asm(&out.assembly);
            // a = 42 + 8 = 50; b = 15 + 20 = 35 -> 85
            assert_eq!(vm.regs[10], 85, "guarded ternary safety mismatch at -O{opt}");
        }
    }

    #[test]
    fn test_43_o3_rva23_full_pipeline_strictly_beats_o2() {
        let src = r#"
            u64 packet_score(u32* words, u64* weights, int n) {
                int unused_debug = 42;
                u64 acc = 0;
                for (int i = 0; i < n; i++) {
                    u64 hdr = rev8((u64)words[i]);
                    u64 w   = weights[i];
                    u64 lead = clz(w | 1ULL);
                    u64 mix1 = (w + lead * (1 + 2)) ^ hdr;
                    u64 mix2 = (lead * (1 + 2) + w) + mix1;
                    u64 clamped = (mix2 > 1000ULL) ? (mix2 & 0x3FFULL) : mix2;
                    acc += min(clamped, 900ULL);
                }
                return acc;
            }

            int main() {
                u32 w32[4] = {0x11223344, 0x55667788, 0x10203040, 0x01020304};
                u64 w64[4] = {16, 64, 256, 1024};
                return (int)packet_score(w32, w64, 4);
            }
        "#;

        let o0 = compile(src, &CompileOptions::bare_metal(0)).unwrap();
        let o1 = compile(src, &CompileOptions::bare_metal(1)).unwrap();
        let o2 = compile(src, &CompileOptions::bare_metal(2)).unwrap();
        let o3 = compile(src, &CompileOptions::bare_metal(3)).unwrap();

        assert!(o3.assembly.contains("sh2add "));
        assert!(o3.assembly.contains("sh3add "));
        assert!(o3.assembly.contains("czero.eqz "));
        assert!(o3.assembly.contains("czero.nez "));
        assert!(o3.assembly.contains("clz "));
        assert!(o3.assembly.contains("rev8 "));
        assert!(o3.assembly.contains("minu "));

        assert!(
            o3.stats.ir_instrs_after < o2.stats.ir_instrs_after
                && o2.stats.ir_instrs_after < o1.stats.ir_instrs_after
                && o1.stats.ir_instrs_after < o0.stats.ir_instrs_after,
            "expected strict monotonic IR reduction O3 ({}) < O2 ({}) < O1 ({}) < O0 ({})",
            o3.stats.ir_instrs_after,
            o2.stats.ir_instrs_after,
            o1.stats.ir_instrs_after,
            o0.stats.ir_instrs_after,
        );
        assert!(
            o3.stats.asm_lines < o2.stats.asm_lines && o2.stats.asm_lines < o0.stats.asm_lines,
            "expected strict asm_lines reduction O3 ({}) < O2 ({}) < O0 ({})",
            o3.stats.asm_lines,
            o2.stats.asm_lines,
            o0.stats.asm_lines,
        );

        let expected = MiniRv64Vm::run_asm(&o0.assembly).regs[10];
        for (lvl, out) in [(1, &o1), (2, &o2), (3, &o3)] {
            let actual = MiniRv64Vm::run_asm(&out.assembly).regs[10];
            assert_eq!(actual, expected, "lockstep equivalence failed at -O{lvl}");
        }
    }

    #[test]
    fn test_44_utf8_chinese_string_literal_asciz_roundtrip() {
        let src = r#"
            const UART0 = 0x10000000;
            void putc(u8 c) {
                while ((mmio_read8(UART0 + 5) & 0x20) == 0) {}
                mmio_write8(UART0, c);
            }
            void puts(char* s) {
                while (*s != 0) {
                    putc(*s);
                    s++;
                }
            }
            int main() {
                puts("你好，复旦 SimCore 操作系统!\n");
                return 0;
            }
        "#;

        let out = compile(src, &CompileOptions::bare_metal(3)).unwrap();
        // 验证每个 UTF-8 字节均格式化为合法的双位十六进制 `\xHH`（如“你” U+4F60 -> `\xe4\xbd\xa0`），绝不产生 `\x4f60`
        assert!(out.assembly.contains("\\xe4\\xbd\\xa0"));
        assert!(!out.assembly.contains("\\x4f60"));

        let vm = MiniRv64Vm::run_asm(&out.assembly);
        assert_eq!(
            String::from_utf8(vm.uart_tx).unwrap(),
            "你好，复旦 SimCore 操作系统!\n"
        );
    }

    #[test]
    fn test_45_struct_memcpy_4byte_aligned_12byte_guard() {
        let src = r#"
            struct Vec3 {
                int x;
                int y;
                int z;
            };

            int main() {
                // `arr[0]` 位于 8B 对齐槽位，而 `arr[1]` 位于 `+12`（仅 4B 对齐，非 8B 对齐！）
                struct Vec3 arr[2];
                arr[0].x = 11;
                arr[0].y = 22;
                arr[0].z = 33;
                arr[1] = arr[0];
                struct Vec3 local_copy = arr[1];
                return local_copy.x + local_copy.y + local_copy.z;
            }
        "#;

        let o2 = compile(src, &CompileOptions::bare_metal(2)).unwrap();
        assert!(o2.ast_summary.contains("struct Vec3 (size=12B, align=4B)"));

        // `MiniRv64Vm` 对每次访存强制校验 `addr % width == 0`：若 `emit_memcpy` 错误使用 8B `ld`/`sd` 访问 `arr[1]` (+12) 将立即触发断言！
        for opt in [0, 1, 2, 3] {
            let out = compile(src, &CompileOptions::bare_metal(opt)).unwrap();
            let vm = MiniRv64Vm::run_asm(&out.assembly);
            assert_eq!(vm.regs[10], 66, "Vec3 12B aligned copy mismatch at -O{opt}");
        }
    }

    #[test]
    fn test_46_rva23_zbs_single_bit_intrinsics_bset_bclr_binv_bext() {
        let src = r#"
            u64 manipulate_bits(u64 val, int dyn_bit) {
                // 常量位偏移 -> -O3 下发射 `bseti` / `bclri` / `binvi` / `bexti`
                u64 a = bset(val, 40);
                u64 b = bclr(a, 3);
                u64 c = binv(b, 7);
                u64 flag_const = bext(c, 40);

                // 动态寄存器位偏移 -> -O3 下发射 `bset` / `bclr` / `binv` / `bext`
                u64 d = bset(c, dyn_bit);
                u64 e = binv(d, dyn_bit + 1);
                u64 f = bclr(e, dyn_bit + 2);
                u64 flag_dyn = bext(f, dyn_bit);

                return (f & 0xFFULL) + flag_const * 1000ULL + flag_dyn * 2000ULL;
            }

            int main() {
                // val = 0x08 (bit 3 = 1), dyn_bit = 4:
                // a = bset(0x08, 40) -> (1<<40) | 0x08
                // b = bclr(a, 3)     -> (1<<40) | 0x00
                // c = binv(b, 7)     -> (1<<40) | 0x80, flag_const = 1
                // d = bset(c, 4)     -> (1<<40) | 0x90
                // e = binv(d, 5)     -> (1<<40) | 0xB0
                // f = bclr(e, 6)     -> (1<<40) | 0xB0 (176), flag_dyn = 1
                // result = 176 + 1000 + 2000 = 3176
                return (int)manipulate_bits(0x08ULL, 4);
            }
        "#;

        let o2 = compile(src, &CompileOptions::bare_metal(2)).unwrap();
        let o3 = compile(src, &CompileOptions::bare_metal(3)).unwrap();

        // -O0..-O2 使用移位/掩码回退，绝不发射 Zbs 指令
        assert!(!o2.assembly.contains("bset"));
        assert!(!o2.assembly.contains("bclr"));
        assert!(!o2.assembly.contains("binv"));
        assert!(!o2.assembly.contains("bext"));

        // -O3 完整发射全部 8 条 Zbs 寄存器与立即数单比特指令
        for mnem in ["bseti ", "bclri ", "binvi ", "bexti ", "bset ", "bclr ", "binv ", "bext "] {
            assert!(
                o3.assembly.contains(mnem),
                "expected `{mnem}` in -O3 assembly:\n{}",
                o3.assembly
            );
        }
        assert!(o3.stats.asm_lines < o2.stats.asm_lines);

        for opt in [0, 1, 2, 3] {
            let out = compile(src, &CompileOptions::bare_metal(opt)).unwrap();
            let vm = MiniRv64Vm::run_asm(&out.assembly);
            assert_eq!(vm.regs[10], 3176, "Zbs bitmanip mismatch at -O{opt}");
        }
    }

    #[test]
    fn test_47_const_expr_signed_vs_unsigned_shr_and_ternary() {
        let src = r#"
            const NEG_SHIFT = (-16) >> 2;
            const U64_SHIFT = ((u64)(-1)) >> 60;
            const TERNARY_C = (NEG_SHIFT < 0) ? 100 : 200;
            const LOG_AND_SC = (0 && (10 / 0)) ? 1 : 7;

            i64 g_neg = (-16) >> 2;
            u64 g_u64 = ((u64)(-1)) >> 60;

            int main() {
                int ok1 = (NEG_SHIFT == -4) && (g_neg == -4);
                int ok2 = (U64_SHIFT == 15) && (g_u64 == 15ULL);
                int ok3 = (TERNARY_C == 100) && (LOG_AND_SC == 7);
                return ok1 * 100 + ok2 * 10 + ok3;
            }
        "#;

        for opt in [0, 1, 2, 3] {
            let out = compile(src, &CompileOptions::bare_metal(opt)).unwrap();
            assert!(out.ast_summary.contains("const NEG_SHIFT = -4 "));
            assert!(out.ast_summary.contains("const U64_SHIFT = 15 "));
            assert!(out.ast_summary.contains("const TERNARY_C = 100 "));
            let vm = MiniRv64Vm::run_asm(&out.assembly);
            assert_eq!(vm.regs[10], 111, "const expr signedness/ternary mismatch at -O{opt}");
        }
    }

    #[test]
    fn test_48_u32_subword_wrapping_bitnot_neg_and_shift_lockstep() {
        let wrap_src = r#"
            u32 add_u32_wrap(u32 a, u32 b) {
                u32 sum = a + b;
                return sum;
            }
        "#;
        let wrap_o0 = compile(wrap_src, &CompileOptions::library(0)).unwrap();
        let wrap_o2 = compile(wrap_src, &CompileOptions::library(2)).unwrap();
        assert_eq!(wrap_o0.ir_before_opt.matches("zext.u32").count(), 3);
        assert_eq!(wrap_o2.ir_after_opt.matches("zext.u32").count(), 1);

        let src = r#"
            u64 check_u32_ops(u32 a, u32 b, u8 ch) {
                u32 x = (u32)(-1);
                u32 z = 0;
                u32 msb = (u32)0x80000000;
                int c1 = (~x == 0) ? 1 : 0;
                int c2 = (~z == 0xFFFFFFFF) ? 1 : 0;
                int c3 = ((msb << 1) == 0) ? 1 : 0;
                int c4 = (((z - 1U) >> 1) == 0x7FFFFFFF) ? 1 : 0;
                int c5 = (-(u32)1 == 0xFFFFFFFF) ? 1 : 0;
                int c6 = (~ch == 0) ? 1 : 0;
                u32 sum = a + b;
                int c7 = (sum == 1) && (((a + b) >> 1) == 0);
                return (u64)(c1 + c2 * 2 + c3 * 4 + c4 * 8 + c5 * 16 + c6 * 32 + c7 * 64);
            }

            int main() {
                return (int)check_u32_ops((u32)0xFFFFFFFF, 2U, (u8)0xFF);
            }
        "#;

        for opt in [0, 1, 2, 3] {
            let out = compile(src, &CompileOptions::bare_metal(opt)).unwrap();
            let vm = MiniRv64Vm::run_asm(&out.assembly);
            assert_eq!(vm.regs[10], 127, "u32/subword wrapping mismatch at -O{opt}");
        }
    }

    #[test]
    fn test_49_mixed_signed_unsigned_integer_promotion_cmp_div_minmax() {
        let src = r#"
            int check_mixed(u8 a8, u16 b16, u32 u32_max, u32 u32_msb, int s_neg5, int s_neg2, i64 s64_neg5) {
                int r = 0;
                if (a8 > s_neg5) r += 1;
                if (b16 > s_neg5) r += 2;
                if (((-10) / a8) == -1) r += 4;
                if (min(a8, s_neg5) == -5) r += 8;
                if (((u32)10 > s64_neg5)) r += 16;
                if (u32_max == (int)-1) r += 32;
                if (!(u32_max < s_neg2)) r += 64;
                if ((s_neg2 / (u32)2) == 0x7FFFFFFF) r += 128;
                if (max(s_neg2, u32_msb) == 0xFFFFFFFE) r += 256;
                return r;
            }

            int main() {
                return check_mixed(10, 10, (u32)0xFFFFFFFF, (u32)0x80000000, -5, -2, -5);
            }
        "#;

        for opt in [0, 1, 2, 3] {
            let out = compile(src, &CompileOptions::bare_metal(opt)).unwrap();
            let vm = MiniRv64Vm::run_asm(&out.assembly);
            assert_eq!(vm.regs[10], 511, "mixed signed/unsigned promotion mismatch at -O{opt}");
        }
    }

    #[test]
    fn test_50_symmetric_const_index_plus_ptr_folding_and_o3_cse() {
        let src = r#"
            int g_vec[5] = {10, 20, 30, 40, 50};

            int read_sym(int idx) {
                int local[5] = {1, 2, 3, 4, 5};
                int a = *(2 + local);
                int b = *(local + 2);
                int c = *(3 + g_vec);
                int d = *(g_vec + idx);
                return a + b + c + d;
            }

            int main() {
                return read_sym(4);
            }
        "#;

        let o2 = compile(src, &CompileOptions::bare_metal(2)).unwrap();
        let o3 = compile(src, &CompileOptions::bare_metal(3)).unwrap();
        assert!(
            o2.ir_after_opt.contains("addr_slot $slot0 + 8"),
            "expected symmetric local offset folding at -O2:\n{}",
            o2.ir_after_opt
        );
        assert!(
            o2.ir_after_opt.contains("addr_global @g_vec + 12"),
            "expected symmetric global offset folding at -O2:\n{}",
            o2.ir_after_opt
        );
        assert!(
            o3.assembly.contains("sh2add "),
            "expected Zba sh2add for dynamic index at -O3:\n{}",
            o3.assembly
        );

        for opt in [0, 1, 2, 3] {
            let out = compile(src, &CompileOptions::bare_metal(opt)).unwrap();
            let vm = MiniRv64Vm::run_asm(&out.assembly);
            // 3 + 3 + 40 + 50 = 96
            assert_eq!(vm.regs[10], 96, "symmetric pointer offset mismatch at -O{opt}");
        }
    }
}
