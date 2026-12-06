# Lab 8: SysC 优化编译器内核诊断终端与交叉编译剖析 (`lab8_sysc_shell`)

## 一、实验定位与教学目标

本实验是 **SimCore** 贯通 **“编译技术 × 操作系统原理 × 计算机体系结构”** 的压轴综合实验。学生无需安装外部 `riscv64-unknown-elf-gcc` 或 `clang` 交叉编译工具链，即可直接使用 SimCore 内置的零外部依赖优化交叉编译器 **`simcore-compiler`（SysC）**，将高级类 C 内核源码 [`kernel.sc`](./kernel.sc) 编译为标准 RV64IMAC 汇编并在裸机全系统模拟器上直接引导运行：

1. **掌握四阶段可观测编译流水线**：观察从 SysC 源码经过 **词法分析（Lexer）→ 递归下降语法分析与静态类型检查（Parser & Sema）→ 三地址中间码（TAC IR）→ RV64IMAC 代码生成（Codegen）** 的完整变换过程。
2. **量化剖析 `-O0 / -O1 / -O2 / -O3 (RVA23)` 四级优化效果**：对比同一份内核源码在不同优化等级下的三地址指令数（`ir_instrs_before` vs `ir_instrs_after`）与生成的 RV64 汇编行数：
   - **常量折叠与跨循环单定义常量传播**：如 `int lane_scale = 4 * 2;` 自动折叠并跨基本块传播至循环内部；
   - **乘除移位强度削减（Strength Reduction）**：如 `* 8` 转化为单周期移位 `slli ..., 3`，无符号 `word / 16` 与 `i % 8` 转化为 `srli ..., 4` 与 `andi ..., 7`；
   - **死分支与死变量消除（DCE）**：如 `if (0)` 不可达分支及无副作用冗余临时变量被彻底裁剪，而 `mmio_read8` / `mmio_write8` / `csr_read` 等硬件易失性原语被严格保留；
   - **RV64 窥孔优化与 `-O3` RVA23 指令融合（CSE + `Zba`/`Zbb`/`Zicond`）**：合并 `li + add` 为 `addi`，在 `-O3` 下执行局部公共子表达式消除（CSE）、将指针缩放融合为 `sh1add`/`sh2add`/`sh3add`、并将安全三元分支转换为无分支 `czero.eqz`/`czero.nez`。
3. **高级语言裸机系统编程**：综合运用自然对齐结构体（`struct ShellContext`、`struct DiagRecord`）、强类型指针算术缩放（`u64*` 步长 8B、`u32*` 步长 4B）、特权 CSR 内省（`mhartid`、`misa`、`mcycle`）与 NS16550A 串口驱动构建嵌入式内核自检终端。

---

## 二、硬件与特权寄存器映射

| 类别 | 符号 / 地址 | 宽度 / 权限 | 功能说明 |
| :---: | :--- | :---: | :--- |
| **MMIO** | `UART0_BASE` (`0x1000_0000`) | 8-bit RW | NS16550A 串口控制器（`THR=+0`, `IER=+1`, `FCR=+2`, `LCR=+3`, `LSR=+5`） |
| **CSR** | `mstatus` (`0x300`) | 64-bit MRW | 机器态全局中断与特权级状态寄存器 |
| **CSR** | `misa` (`0x301`) | 64-bit MRO | 硬件支持的指令集扩展位图（RV64IMAC） |
| **CSR** | `mcycle` (`0xB00`) | 64-bit MRW | 处理器精确时钟周期硬件计数器 |
| **CSR** | `mhartid` (`0xF14`) | 64-bit MRO | 当前硬件线程（Hart）物理编号 |
| **DRAM** | `_start` (`0x8000_0000`) | RX / RW | 内核代码段加载入口，栈顶初始化于 `0x8008_0000`（16B 对齐） |

---

## 三、诊断终端内置自检流程

`kernel.sc` 启动后依次调度执行 4 条内核诊断命令并将校验结果写入 `struct DiagRecord records[4]`：

1. **`hartinfo`**：读取 `mhartid` 与 `misa`，输出当前核心编号与 RV64IMAC 架构编码。
2. **`csr_timer`**：读取 `mcycle` 与 `mstatus`，验证硬件周期计数器单调递增特性。
3. **`arena_ptr`**：在函数栈帧分配 `u64 arena[8]`，通过强类型指针 `*(base + i)`（自动按 `sizeof(u64) = 8` 字节缩放）写入序列并校验指针减法 `tail - base == 7` 与累加和 `583`。
4. **`sig_hash`**：对驻留 `.data` 段的全局签名数组 `g_signature[4]` 运行 `compute_diag_checksum`，检验全局重定位与算术强度削减正确性。

---

## 四、运行方式与预期通关输出

通过 CLI 编译运行或执行自动评测（也可在 **SimCore Studio** 左侧 **“SysC 高级语言编译器”** 面板中切换 `-O0 / -O1 / -O2 / -O3` 实时对比 TAC IR 与流水线瀑布图）：

```bash
simcore cc labs/lab8_sysc_shell/kernel.sc -O3 --emit-asm --emit-ir
simcore lab lab8_sysc_shell --difftest
```

串口终端完整输出通关横幅并以 `exit_code = 0` 停机：

```text
[SimCore Lab8] Booting SysC Optimizing Cross-Compiled Kernel Shell...
[SysC-Shell]# hartinfo
  hart_id=0 misa=0x8000000000141105
[SysC-Shell]# csr_timer
  mcycle_delta=...
[SysC-Shell]# arena_ptr
  arena_score=583
[SysC-Shell]# sig_hash
  signature_crc=0x...
[PASS] Lab8: SysC Optimizing Compiler Kernel Shell & Diagnostics Verified!
```
