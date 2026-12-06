# SimCore 系统总体架构与核心模块详细设计说明书

> **项目名称**：SimCore — 面向操作系统教学与全栈系统剖析的多核 RISC-V 全系统模拟器及编译调试平台  
> **参赛高校**：复旦大学 ｜ **赛队名称**：`SimCore` ｜ **队伍 ID**：`T2026102469913154`  
> **开源许可**：代码遵循 `MulanPSL-2.0 / Apache-2.0`，文档遵循 `CC-BY-SA 4.0`

---

## 目录

1. [总体设计原则、工程取舍与十大 Crate 依赖拓扑](#1-总体设计原则工程取舍与十大-crate-依赖拓扑)
2. [全系统物理内存映射与外设互连总线 (`simcore-hw`)](#2-全系统物理内存映射与外设互连总线-simcore-hw)
3. [RV64IMAC + B + Zicond + RVC 指令集架构与立即数不变量 (`simcore-isa`)](#3-rv64imac--b--zicond--rvc-指令集架构与立即数不变量-simcore-isa)
4. [双遍汇编器与双向 ELF64 符号工具链 (`simcore-asm`)](#4-双遍汇编器与双向-elf64-符号工具链-simcore-asm)
5. [SysC 系统级优化交叉编译器设计 (`simcore-compiler`)](#5-sysc-系统级优化交叉编译器设计-simcore-compiler)
6. [多核 SMP 特权级引擎、SimSBI 与 Sv39/Sv48 虚存内省 (`simcore-core`)](#6-多核-smp-特权级引擎simsbi-与-sv39sv48-虚存内省-simcore-core)
7. [SMP 安全基本块译码缓存 (`DecodeCache`) 一致性协议](#7-smp-安全基本块译码缓存-decodecache-一致性协议)
8. [乱序超标量流水线冒险方程与多核 MESI 侦听一致性 (`simcore-pipeline`)](#8-乱序超标量流水线冒险方程与多核-mesi-侦听一致性-simcore-pipeline)
9. [微架构预测/预取、DiffTest/Fuzz 与 SimProbe 校验器 (`simcore-frontier` & `simcore-fuzz`)](#9-微架构预测预取difftestfuzz-与-simprobe-校验器-simcore-frontier--simcore-fuzz)
10. [4KB 脏页增量时间旅行、火焰图与硬件故障注入 (`simcore-trace`)](#10-4kb-脏页增量时间旅行火焰图与硬件故障注入-simcore-trace)
11. [统一协同会话、GDB RSP 逆向调试与 Studio/TUI 协议 (`simcore-cli` & `web`)](#11-统一协同会话gdb-rsp-逆向调试与-studiotui-协议-simcore-cli--web)
12. [关键硬件外设 MMIO 与 PMP 寄存器规范详解](#12-关键硬件外设-mmio-与-pmp-寄存器规范详解)
13. [Sv39 与 Sv48 虚拟内存位域结构及权限判定矩阵](#13-sv39-与-sv48-虚拟内存位域结构及权限判定矩阵)
14. [SysC 文法、TAC IR、SimProbe 字节码与 Kanata 协议规范](#14-sysc-文法tac-irsimprobe-字节码与-kanata-协议规范)
15. [十大 Crate 源码模块清单与工程验证矩阵](#15-十大-crate-源码模块清单与工程验证矩阵)

---

## 1. 总体设计原则、工程取舍与十大 Crate 依赖拓扑

### 1.1 核心工程原则与范围取舍

SimCore 在架构设计阶段明确了以下工程约束与适用边界：

1. **纯安全 Rust 与内存安全边界**：工作空间全部 10 个 Crate 入口均声明 `#![forbid(unsafe_code)]`，利用切片边界检查与所有权机制避免裸指针解引用、缓冲区越界及未定义行为（UB）。在模拟客户机错误页表、非法指令流与越界 DMA 描述符时，宿主机模拟器保持受控的异常返回而不会产生段错误。
2. **零外部第三方依赖（Zero External Crates）**：全仓 `Cargo.toml` 除工作空间内部路径依赖外无外部依赖。词法/语法分析器、ELF64 编解码器、大端序设备树（FDT v17）生成器、SVG 火焰图/Roofline 渲染器、JSON 序列化器、HTTP/1.1 服务端、ANSI TUI 与 GDB RSP 协议栈均基于标准库 `std` 实现，满足 openEuler EulerMaker / OBS 离线构建要求。相应取舍是 HTTP、ELF 与 TUI 仅覆盖教学与调试所需的标准子集。
3. **快路径吞吐与参考模型锁步解耦**：通过耦合式 `SoftTLB (uITLB/uDTLB)` 与宏指令融合超循环提升模拟吞吐率，同时内置香山/NEMU 风格的 `DiffTestEngine` 与受约束随机差分模糊测试器 `simcore-fuzz`，在指令提交边界对快路径被测机（DUT）与禁用快路径的多级 PTW 参考机（REF）执行完整状态帧锁步校验。
4. **无副作用白盒观测与建模边界**：内省接口（`peek_bytes`、`inspect_sv39_page_table`、`SimProbeVm`、`ExecutionProfiler`）通过宿主侧只读通道提取状态，不改动客户机寄存器、TLB 计数或硬件页表项 `A/D` 标志位。当前 ISA 聚焦系统内核核心整数与位操作扩展（`RV64IMAC + B + Zicond`），暂不包含浮点扩展（`F/D`）。

### 1.2 十大 Crate 有向无环图（DAG）分层拓扑

```mermaid
flowchart BT
    ISA["simcore-isa (Layer 0: RV64IMAC+B+Zicond+RVC AST / 编解码 / CSR 与 Trap 规范)"]
    HW["simcore-hw (Layer 1: SystemBus / DRAM / CLINT / PLIC / UART / VirtIO-Blk/RNG / RTC / PMP / DTB)"]
    ASM["simcore-asm (Layer 1: 双遍汇编器 / 重定位 / ELF64 构建解析 / 内置实验目录)"]
    COMP["simcore-compiler (Layer 1: SysC 前端 / TAC IR / -O0..-O3 CSE+Zba/Zbb/Zbs/Zicond)"]
    PIPE["simcore-pipeline (Layer 1: 5级/2发射/4-Wide OoO ROB+PRF+LSQ / SMP MESI)"]
    TRACE["simcore-trace (Layer 1: 4KB 脏页增量 Time-Travel / SVG 火焰图 / Perfetto / 故障注入)"]
    FRONT["simcore-frontier (Layer 1: Seznec TAGE / Chen&Baer RPT / DiffTest / SimProbe / Roofline / Kanata)"]
    CORE["simcore-core (Layer 2: 1..8 Hart SMP / SimSBI / Sstc / PMP / Sv39/Sv48 / SoftTLB+超循环)"]
    FUZZ["simcore-fuzz (Layer 2.5: SplitMix64 随机指令生成与快慢路径差分 Fuzz 引擎)"]
    CLI["simcore-cli (Layer 3: 统一协同 Session / CLI / 18 端点 HTTP 服务 / TUI / GDB RSP)"]

    ISA --> HW
    ISA --> ASM
    ISA --> CORE
    HW --> CORE
    ISA --> FUZZ
    HW --> FUZZ
    CORE --> FUZZ
    FRONT --> FUZZ
    ISA --> CLI
    HW --> CLI
    ASM --> CLI
    COMP --> CLI
    PIPE --> CLI
    TRACE --> CLI
    FRONT --> CLI
    CORE --> CLI
    FUZZ --> CLI
```

各 Crate 之间不存在任何循环依赖，其中 `simcore-compiler`、`simcore-pipeline`、`simcore-trace` 与 `simcore-frontier` 甚至完全独立于底层内存总线实现，通过清晰的纯数据结构（`TraceInstr`、`ArchStateFrame`、`HartSnapshot`、`ProbeContext`）在顶层 `simcore-cli::session::Session` 中实现松耦合事件流编排。

---

## 2. 全系统物理内存映射与外设互连总线 (`simcore-hw`)

### 2.1 QEMU `virt` 兼容全系统物理地址空间

`simcore-hw::SystemBus` 与 `simcore-core::exec` 共同实现了与主流操作系统教学内核（rCore、xv6-riscv、Linux 最小引导镜像及 SimCore 十一阶实验）兼容的物理内存映射与 16 项硬件 PMP 保护：

| 物理起始地址 | 物理结束地址 | 空间大小 | 设备/区域标识 | 中断路由与访问语义 | 核心功能职责 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `0x0010_0000` | `0x0010_0FFF` | `4 KiB` | **`SiFive Test Finisher`** | 无中断；32 位 MMIO 写触发 | 兼容 QEMU `virt` 自动化测试退场：`0x5555` (`FinisherPass`)、`0x3333` (`FinisherFail`)、`0x7777` (`Reset/Shutdown`) |
| `0x0010_1000` | `0x0010_1FFF` | `4 KiB` | **`Goldfish RTC`** | `PLIC IRQ 11` | 确定性纳秒实时钟（`epoch_ns + mtime * 100`）：支持 `TIME_LOW` 锁存 `TIME_HIGH`、64 位闹钟报警与 FDT `/soc/rtc@101000` |
| `0x0200_0000` | `0x0200_FFFF` | `64 KiB` | **`CLINT`** | 直连 Hart `0..7` 的 `MSIP` / `MTIP` | 核内中断器：`+0x0000` 为 `msip[0..8]`（IPI 软件中断），`+0x4000` 为 `mtimecmp[0..8]`，`+0xBFF8` 为全局 64 位 `mtime` |
| `0x0C00_0000` | `0x0CFF_FFFF` | `4 MiB` | **`PLIC`** | 驱动 16 个 M/S 上下文 `MEIP` / `SEIP` | 平台级中断控制器：管理外部中断源 `1..31` 优先级、使能位图、上下文阈值及原子 `Claim/Complete` 握手 |
| `0x1000_0000` | `0x1000_00FF` | `256 B` | **`UART0 (NS16550A)`** | `PLIC IRQ 10` | 工业标准异步串口：完整建模 `RBR/THR/DLL`、`IER/DLM`、`IIR/FCR`、`LCR`、`MCR`、`LSR`（`THRE=0x20`、`DR=0x01`）与 RX/TX FIFO |
| `0x1000_1000` | `0x1000_1FFF` | `4 KiB` | **`VIRTIO0 (VirtIO-Blk)`** | `PLIC IRQ 1` | OASIS VirtIO-MMIO v2 块控制器（`Magic=0x74726976`、`Version=2`、`DeviceID=2`），支持 Split Virtqueue 描述符链 DMA 读写 |
| `0x1000_2000` | `0x1000_2FFF` | `4 KiB` | **`VIRTIO1 (VirtIO-RNG)`** | `PLIC IRQ 2` | VirtIO-MMIO v2 确定性硬件随机熵源（`DeviceID=4`），支持 Virtqueue DMA 与 `+0x100` 寄存器直读 64 位熵种子 |
| `0x8000_0000` | `0x80FF_FFFF` | 默认 `16 MiB` | **`DRAM`** | 经 `CacheProfiler` 与 `16-Entry PMP` 保护 | 主物理内存（容量可按需扩展）：存放内核 `.text/.rodata/.data/.bss`、多核栈、Sv39/Sv48 页表与 Virtqueue 环形队列 |
| `DRAM_TOP - N` | `DRAM_TOP - 1` | `4 KiB` 对齐 | **`FDT / DTB`** | 引导约定 `a0 = hartid, a1 = dtb_pa` | `boot_with_dtb` 动态生成大端序 Flattened Devicetree v17（魔数 `0xd00dfeed`），自动置于物理内存顶端对齐页 |

### 2.2 关键外设微架构与无副作用观测设计

1. **CLINT 多核独立定时器与核间中断**：`Clint` 为最多 `MAX_HARTS = 8` 个硬件线程维护独立的 `msip[hart]`（32 位最低位有效）与 `mtimecmp[hart]`（64 位无符号比较值，复位初值 `u64::MAX`）。每当 `SystemBus::tick(cycles)` 推进 `mtime` 时，各核独立判定 $\text{MTIP}_h \iff \text{mtime} \ge \text{mtimecmp}[h]$。
2. **PLIC 16 上下文仲裁器**：按照 QEMU `virt` 标准约定，Hart $h$ 的 Machine 态外部中断映射至 Context $2h$，Supervisor 态外部中断映射至 Context $2h + 1$。仲裁逻辑在所有挂起且在当前上下文使能的中断源中选取优先级严格大于 `threshold[ctx]` 的最高优先级中断号（同优先级取最小 IRQ 号）；读取 `claim` 寄存器原子清除对应 `pending` 位并标记 `in_service`，直至驱动向同一地址写回 IRQ 号完成 `complete`。
3. **VirtIO-MMIO v2 Split Virtqueue DMA 引擎**：`VirtioBlk` 完整检验状态机握手位（`ACKNOWLEDGE(1) -> DRIVER(2) -> FEATURES_OK(8) -> DRIVER_OK(4)`）。当客户机驱动写入 `QueueNotify (0x050)` 时，控制器直接访问 `Dram` 解析三段式描述符链：
   - **描述符 0（16B Header，设备只读）**：提取请求类型 `VIRTIO_BLK_T_IN (0)` 或 `VIRTIO_BLK_T_OUT (1)` 及 64 位起始扇区号 `sector`；
   - **描述符 1（$512 \times K$ Bytes 数据区）**：执行主机磁盘镜像与客户机物理内存间的零拷贝扇区传输；
   - **描述符 2（1B Status，`VRING_DESC_F_WRITE`）**：写回 `VIRTIO_BLK_S_OK (0)` 或 `IOERR (1)`，随后推进 `UsedRing.idx` 并置位 `InterruptStatus (bit 0)` 拉高 `PLIC IRQ 1`。
4. **无副作用旁路读取 `peek_bytes`** 与 **大端序 FDT 生成器**：若调试器直接调用常规 `read_u8` 读取 `0x1000_0000`（UART `RBR`）或 `0x0C20_0004`（PLIC `Claim`），将意外消费串口输入字节或改变中断挂起状态。因此 `SystemBus::peek_bytes` 专门调用 `Uart16550::peek_reg` 等纯只读接口，确保内存查看器与反汇编窗口零副作用。同时，`dtb.rs` 手写实现了符合 Devicetree Spec v0.4 的 FDT v17 二进制序列化器，完整生成 `/cpus/cpu@0..N`、`riscv,isa = "rv64imac"`、`mmu-type = "riscv,sv39"`、`/memory@80000000`、`/soc/clint`、`/soc/plic`、`/soc/uart`、`/soc/virtio_mmio` 与 `/chosen/bootargs` 节点。

---

## 3. RV64IMAC + B + Zicond + RVC 指令集架构与立即数不变量 (`simcore-isa`)

### 3.1 统一指令抽象语法树与 16 位 RVC 透明归一化

`simcore-isa` 完整覆盖 **RV64I 基础整数指令集**、**M 乘除法扩展**（13 条，遵循 RISC-V 规范处理除以零返回全 `1` 及最小负数 `-2^63 / -1` 算术溢出不触发异常）、**A 原子指令扩展**（22 条，含 `lr.w/d`、`sc.w/d` 及全部 9 类 `amoswap/add/xor/and/or/min/max/minu/maxu` 的 `.w/.d` 与 `aq/rl` 内存序位）、**完整 `B` 位操作扩展与 `Zicond` 条件扩展（共 42 条：`Zba` 地址生成 8 条 `add.uw/sh1add[.uw]/sh2add[.uw]/sh3add[.uw]/slli.uw`、`Zbb` 基础位操作 24 条 `andn/orn/xnor/clz[w]/ctz[w]/cpop[w]/min[u]/max[u]/rol[w]/ror[i][w]/sext.b/sext.h/zext.h/orc.b/rev8`、`Zbs` 单比特操作 8 条 `bclr[i]/bext[i]/binv[i]/bset[i]`、`Zicond` v1.0 无分支整数条件清零 2 条 `czero.eqz/czero.nez`）**、**C 16 位压缩指令扩展**、**Zicsr**、**Zifencei** 与 **M/S/U 特权指令**（`ecall`、`ebreak`、`mret`、`sret`、`wfi`、`sfence.vma`）。

解码入口 `decode(bytes: &[u8]) -> Result<DecodedInstr, Exception>` 根据最低两位判别指令字长：
- 当 `bytes[0] & 0b11 != 0b11` 时，调用 `decode_rvc(raw16)` 将 Quadrant 0 / Quadrant 1 / Quadrant 2 的全部合法 RV64C 16 位编码（如 `c.addi4spn`、`c.ld`、`c.sd`、`c.addi16sp`、`c.lui`、`c.srli`、`c.andi`、`c.j`、`c.beqz`、`c.ldsp`、`c.jr`、`c.jalr`、`c.ebreak`、`c.sdsp` 等）直接归一化为等价的标准 `Instr` 枚举变体，并在 `DecodedInstr` 中保留精确字长 **`len = 2`**；同时对架构规定的非法保留编码（如 `0x0000`、`c.addi4spn nzuimm=0`、`c.lui nzimm=0`、`c.addi16sp nzimm=0`、`c.jr rs1=0`）精确抛出 `Exception::IllegalInstruction`；
- 当 `bytes[0] & 0b11 == 0b11` 时，调用 `decode_u32(raw32)` 解析 32 位标准编码并标记 **`len = 4`**。

这种“**语义归一化 + 字长精确保留**”的设计，使后端执行引擎、流水线时序模型、反汇编器与编译器窥孔分析只需处理单一套正交的 `Instr` 变体，同时保证顺序流 `next_pc = pc + len`、函数调用返回地址 `ra = pc + len` 以及跨 4KiB 页边界的“前 2 字节在页 $P$、后 2 字节在页 $P+1$”两段式取指异常（`fault_pc` 精确定位至缺失子页）100% 符合特权规范。

### 3.2 `Lui` / `Auipc` 预移位立即数全栈不变量（Pre-Shifted Immediate Invariant）

在模拟器全栈工具链中，U 型指令（`lui`、`auipc`）的高 20 位立即数表示是最常见的跨模块语义不一致根源。SimCore 在 `simcore-isa` 中确立了全仓统一的不变量契约：

$$\text{Instr::Lui / Auipc .imm} = \operatorname{sext}_{32\to 64}(\text{raw}_{31:12} \ll 12), \quad \text{且满足 } (\text{imm} \mathbin{\&} \text{0xFFF}) = 0$$

- **解码侧**（`decode_u32` 与 `decode_rvc` 的 `c.lui`）：立即完成左移 12 位与 32 位符号扩展，执行引擎只需直接计算 `gpr[rd] = imm as u64`（`lui`）或 `pc.wrapping_add(imm as u64)`（`auipc`）；
- **编码侧**（`encode_u32`）：显式断言 `(imm & 0xFFF) == 0` 且处于有符号 32 位可表示区间，防止调用方误传未移位的 20 位裸值；
- **汇编与编译侧**（`simcore-asm` 与 `simcore-compiler`）：`lui rd, 0x80000` 或 `%hi(sym)` 重定位在构造 `Instr::Lui` 时统一左移 12 位，从而保证“编译器 -> 汇编器 -> 编码器 -> 解码器 -> 执行核 -> 反汇编器”往返恒等。

---

## 4. 双遍汇编器与双向 ELF64 符号工具链 (`simcore-asm`)

`simcore-asm` 提供了零外部依赖的裸机/内核级汇编与二进制封装能力：

1. **双遍扫描与段布局（Pass 1 & Pass 2）**：
   - 支持 `.text`、`.rodata`、`.data`、`.bss` 四大标准段切换，支持 `.align` / `.balign` / `.p2align` 对齐填充、`.byte/.half/.word/.dword`、`.asciz/.string/.ascii`、`.space/.zero` 及 `.equ/.set` 符号常量定义；
   - 支持**局部数字方向标号**（如 `1:` 配合向后引用 `1b` 与向前引用 `1f`），完美支撑自旋锁重试循环与内联宏展开；
   - 支持显式重定位修饰符 `%hi(sym)`、`%lo(sym)`、`%pcrel_hi(sym)`、`%pcrel_lo(label)`。
2. **智能伪指令展开与任意 64 位 `li` 合成**：
   - `expand_li(rd, imm: i64)` 根据常量位宽自动选择最优指令序列：12 位有符号常量生成单条 `addi`；32 位有符号常量拆分为 `lui + addi`（自动补偿 `addi` 负立即数的符号扩展借位：`hi = (imm + 0x800) >> 12`）；超过 32 位的全 64 位常量（如 Sv39 高半核基址 `0xFFFF_FFC0_8000_0000`）递归拆分为高 32 位构造 + 移位累加序列，绝不产生截断错误；
   - 完整展开 `la`、`call`、`tail`、`mv`、`not`、`neg`、`seqz/snez`、`beqz/bnez/blez/bgez/bltz/bgtz`、`bgt/ble/bgtu/bleu` 及 `csrr/csrw/csrs/csrc/csrwi/csrsi/csrci` 等全套 RISC-V 伪指令。
3. **双向 ELF64 构建与解析（`elf.rs`）**：
   - `build_elf64` 将汇编产物打包为标准 Little-Endian `ELF64`（`e_machine = EM_RISCV (243)`），不仅生成 `PT_LOAD` 程序头，还自动构建 `.symtab` 与 `.strtab` 符号表节；
   - `parse_elf64` 既能加载自身产出的 ELF，也能无缝解析外部 `riscv64-unknown-elf-gcc` 或 `rustc` 生成的标准内核 ELF64 镜像，提取入口地址、段权限标志与全部函数/对象符号供 `ExecutionProfiler` 与 `SimProbeVm` 使用。

---

## 5. SysC 系统级优化交叉编译器设计 (`simcore-compiler`)

为消除初学者配置交叉工具链的门槛并直观揭示高级语言到机器指令的编译优化机理，`simcore-compiler` 自主实现了面向系统编程的 C 语言子集编译器 **SysC**。

```mermaid
flowchart LR
    SRC["SysC 源码 (.sc)\n结构体 / 指针 / OS 原语"] --> LEX["1. 词法分析 (lexer.rs)\nUTF-8 安全的行列定位切分"]
    LEX --> PARSE["2. 语法与语义检查 (parser/sema.rs)\n自然对齐布局与指针步长推导"]
    PARSE --> TAC["3. TAC IR 下降 (ir.rs)\n结构化三地址码与显式栈槽"]
    TAC --> OPT["4. -O0..-O3 多遍优化 (opt.rs)\n常量传播 / 强度削减 / CSE / DCE"]
    OPT --> CG["5. RVA23 代码生成与窥孔 (codegen.rs)\nZba/Zbb/Zbs/Zicond + 前向 t6 活性检查"]
```

### 5.1 系统级语言特性与静态语义推导

- **丰富类型系统与内存布局**：支持 `void`、`int` (`i32`)、`uint` (`u32`)、`i64`、`u64`、`u8`、`u16`、`char`、任意级指针 `T*`、定长数组 `T[N]` 以及支持自引用指针的 `struct`。`sema.rs` 严格按照自然对齐规则计算每个字段偏移 $\text{offset}_k = \lceil \text{cur} / \text{align}(T_k) \rceil \cdot \text{align}(T_k)$ 与结构体总对齐填充大小，并对指针加减运算 `p + idx` 自动乘以目标类型字节宽度 $\operatorname{sizeof}(T)$。
- **裸机与内核内建原语（OS Intrinsics）**：语言级内置 `mmio_read8/16/32/64(addr)`、`mmio_write8/16/32/64(addr, val)`、`csr_read(csr_imm)`、`csr_write(csr_imm, val)`、`csr_set(csr_imm, mask)`、`csr_clear(csr_imm, mask)`、`ecall(eid, fid, a0, a1, a2)` 以及内联汇编 `asm("...")`。所有具有硬件副作用的原语在 IR 层均携带易失标记（Side-Effect Barrier），确保优化器绝不错误重排或删除串口轮询与寄存器配置指令。

### 5.2 三地址码（TAC IR）多遍不动点优化与 `-O3 (RVA23)` 流水线

`optimize_ir(program, opt_level)` 提供四档可观测优化等级（`-O0` 直通保留全部原始 IR；`-O1` 单遍局部化简；`-O2` 执行最多 **24 轮不动点迭代**；**`-O3 (RVA23)`** 在 `-O2` 基础上进一步激活基本块局部公共子表达式消除 `pass_local_cse`、安全无分支 `If-Conversion` 与 `Zba/Zbb/Zicond` 目标代码生成）：

1. **入口支配单定义常量/拷贝传播与块内局部传播（`pass_propagate_constants_and_copies`）**：静态扫描函数全局单次定义虚拟寄存器（$\text{def\_count}(v) = 1$），收集入口基本块支配全函数的常量赋值与栈槽/全局地址基址，并在每个基本块内进行局部值传播；同时将 `v_addr = AddrOfSlot(s, off0)` 后接 `v2 = Add(v_addr, delta)` 直接折叠为单条带偏移寻址 `AddrOfSlot(s, off0 + delta)`，大幅消除结构体字段与数组下标的冗余地址加法。
2. **常量折叠、代数恒等式与乘除强度削减（`pass_fold_and_reduce`）**：在编译期精确求值全部算术/位运算/比较双常量表达式；化简 `x + 0 -> x`、`x * 1 -> x`、`x & 0 -> 0`、`x ^ 0 -> x`；针对无符号或非负 2 的幂次乘除取模执行**强度削减（Strength Reduction）**：
   $$x \times 2^k \longrightarrow x \ll k, \qquad u \div 2^k \longrightarrow u \gg_L k, \qquad u \bmod 2^k \longrightarrow u \mathbin{\&} (2^k - 1)$$
   直接将多周期乘法（3 周期）与非流水化除法（12 周期）替换为单周期移位/掩码 ALU 指令。
3. **局部公共子表达式消除（`-O3` `pass_local_cse`）、安全 `If-Conversion` 与死代码消除（DCE）**：在基本块内对交换律归一化后的纯值三地址运算消除重复求值；对不包含内存解引用或除零风险的菱形条件赋值分支自动折叠为 `Select` 原语并在后端生成 **RVA23 `Zicond` (`czero.eqz + czero.nez + or`)** 无分支指令序列，同时将数组/结构体指针缩放 `base + (idx << 1/2/3)` 直接发射为单周期 **`Zba` (`sh1add/sh2add/sh3add`)** 变址指令。

### 5.3 带前向暂存器活性验证的 RV64 汇编窥孔优化器

在目标代码生成阶段（`codegen.rs` + `peephole_optimize_asm`），编译器生成符合标准 RISC-V 调用约定的栈帧序言/尾声与指令序列，并执行汇编级窥孔优化（消除自搬运 `mv rx, rx`、将 `li t6, imm12` + `add rd, rs, t6` 折叠为单条 `addi rd, rs, imm12`、同栈槽 `sd + ld` 存后即取转发、直落跳转 `j .Lnext` 消除）。

**关键正确性保障——`t6` 前向活性扫描**：当函数局部栈帧尺寸 $\ge 2048$ 字节（超出 RISC-V 12 位有符号偏移 $[-2048, 2047]$）时，序言/尾声与远距离栈槽访存会借助暂存寄存器 `t6` 构造大偏移地址（如 `li t6, 2048; add t6, sp, t6; ld a0, 0(t6)`）。若窥孔优化盲目删除 `li t6, imm` 而未检查后续指令是否仍读取 `t6`，将破坏栈指针偏移计算。SimCore 的窥孔器内置**基本块内前向寄存器活性检查（Forward Scratch Liveness Check）**：仅当确认 `t6` 在下次被覆写或函数返回前不再作为源操作数读取时，才消去前置 `li t6` 指令，并通过包含大栈帧边界（`frame_size == 2048`）与 4 字节对齐结构体拷贝在内的 48 项锁步回归测试验证 `-O0 == -O1 == -O2 == -O3` 运行结果一致。

---

## 6. 多核 SMP 特权级引擎、SimSBI 与 Sv39/Sv48 虚存内省 (`simcore-core`)

### 6.1 多核 SMP 轮转调度与特权级陷阱传递

`Machine` 支持实例化 $N \in [1, 8]$ 个对称多处理硬件线程（`HartState`），维护轮转游标 `rr_cursor` 保证多核公平推进并避免主核饥饿：
- **精确特权级与 CSR 视图**：完整建模 `User (0)`、`Supervisor (1)`、`Machine (3)` 三级特权态；`mstatus` 与 `sstatus`、`mie` 与 `sie`、`mip` 与 `sip`（RMW 写操作仅更新软件可控位而不误锁存外部 PLIC `SEIP` 或只读 `Sstc STIP`）共享底层状态并实施 S 态掩码过滤与 WARL 合法化；支持 `Sstc` 扩展（`menvcfg.STCE` 与 `stimecmp 0x14D` 监管态直通定时器）以及 16 项物理内存保护寄存器（`pmpcfg0`、`pmpcfg2`、`pmpaddr0..15`）。
- **同步异常与异步中断委托方程**：设陷阱原因为 $c$（中断置位 `bit 63`），当前特权级为 $p \in \{U, S, M\}$。当且仅当 $p \le S$ 且对应委托寄存器（异常查 `medeleg[c]`，中断查 `mideleg[c]`）第 $c$ 位为 `1` 时，陷阱直接陷入 **Supervisor 态**（更新 `sepc`、`scause`、`stval`、`sstatus.SPP/SPIE/SIE`，跳转至 `stvec` Direct 或 `BASE + 4 * cause` Vectored 入口）；否则一律陷入 **Machine 态**。此外，当 `wfi` 休眠核检测到 `(mip & mie) != 0` 时（无论全局 `mstatus.MIE` 是否开启），立即按规范唤醒继续执行。

### 6.2 内置零 ROM 开销 `SimSBI` v0.2 / v1.0 固件

为使 S 态操作系统内核无需额外编译加载数万行 OpenSBI 固件即可直接使用标准 SBI 服务，`simcore-core::sbi` 在 S 态（或裸机兼容模式）执行 `ecall` 时按 `a7 (EID)` 与 `a6 (FID)` 原生拦截并服务以下扩展：

| 扩展族名称 | EID 编码 | 支持的函数 FID 与核心硬件动作 | 返回约定 |
| :--- | :--- | :--- | :--- |
| **Legacy v0.1** | `0x00..0x03`, `0x08` | `set_timer`、`console_putchar`、`console_getchar`、`clear_ipi`、`shutdown` | `a0` 返回状态，`a1` 保持不变 |
| **Base (`v1.0`)** | `0x10` | 查询 SBI 规范版本（`v1.0`）、实现 ID/版本、`probe_extension`、`mvendorid/marchid/mimpid` | `a0 = err`, `a1 = value` |
| **Timer (`TIME`)** | `0x54494D45` | `FID 0`: `sbi_set_timer(stime_value)` — 写入本核 `CLINT.mtimecmp` 并立即清除挂起的 `sip.STIP` | `a0 = 0`, `a1 = 0` |
| **IPI (`sPI`)** | `0x00735049` | `FID 0`: `sbi_send_ipi(hart_mask, hart_mask_base)` — 对目标核掩码置位 `CLINT.msip` 与 `sip.SSIP` 并唤醒 `WFI` | `a0 = 0`, `a1 = 0` |
| **RFENCE (`RFEN`)** | `0x5246454E` | `FID 0..4`: 远程 `fence.i` 与远程 `sfence.vma` / `ASID` 选择性 TLB 击落，同步刷新 `DecodeCache` | `a0 = 0`, `a1 = 0` |
| **HSM (`HSM`)** | `0x0048534D` | `FID 0`: `hart_start(hartid, start_pa, opaque)`（将从核设为 `Supervisor` 态、`pc=start_pa`、`a0=hartid`、`a1=opaque` 并启动）；`FID 1`: `hart_stop`；`FID 2`: `hart_get_status`；`FID 3`: `hart_suspend` | 标准 `SBI_SUCCESS` / `ERR_*` |
| **SRST (`SRST`)** | `0x53525354` | `FID 0`: `sbi_system_reset(type, reason)` — 触发受控停机 `MachineExit::Shutdown { code }` | 终止机器运行循环 |
| **DBCN (`DBCN`)** | `0x4442434E` | `FID 2`: `debug_console_write_byte` — 向 `UART0` 写入单字节调试输出 | `a0 = 0`, `a1 = 1` |

若客户机发出的 `a7` 不属于已知 SBI EID（例如 U 态任务发起 `SYS_WRITE = 64` 系统调用，或 S 态自定义软中断测试），`handle_sbi_ecall` 返回 `SbiOutcome::NotHandled`，交由标准硬件异常委托管线精确投递 `EnvCallFromU` / `EnvCallFromS`。

### 6.3 硬件级 `Sv39` / `Sv48` 多级页表遍历与无副作用页表重构

当有效特权级 $p_{\text{eff}} \in \{U, S\}$（考虑 `mstatus.MPRV` 对 Load/Store 的特权级覆盖，但取指 `Fetch` 永不启用 `MPRV`）且 `satp[63:60]` 处于 `MODE = 8 (Sv39)` 或 `MODE = 9 (Sv48)` 时，`mmu::translate_vaddr` 执行硬件三级或四级页表遍历（PTW）：

1. **39 位 / 48 位规范地址校验（Canonical Check）**：`Sv39` 要求高 25 位等于第 38 位符号扩展；`Sv48` 要求高 16 位等于第 47 位符号扩展，否则直接触发对应访问类型的 Page Fault（`InstructionPageFault=12` / `LoadPageFault=13` / `StorePageFault=15`）。
2. **多级遍历与大页对齐检查**：从根物理页 `root_ppn << 12` 出发，按 $i = L-1 \dots 0$（`Sv39` $L=3$，`Sv48` $L=4$）依次索引 $\text{VPN}[i] = (va \gg (12 + 9i)) \mathbin{\&} \text{0x1FF}$：
   - 若 `PTE.V == 0`、保留高位 `PTE[63:54] != 0` 或出现保留权限组合 `(R=0, W=1)`，触发 Page Fault；
   - 若 `R=0 && X=0`，该项为指向下一级页表的中间目录项（若已在 $i=0$ 仍非叶子则故障）；
   - 若 `R=1 || X=1`，命中叶子页表项。当 $i > 0$（`512 GiB`、`1 GiB` 或 `2 MiB` 大页）时，检查低位帧号对齐 $\forall j < i,\ \text{PPN}[j] = 0$，未对齐大页触发 Page Fault。
3. **特权级权限与硬件原子 A/D 更新**：
   - 用户态（$p_{\text{eff}} = U$）要求 `PTE.U == 1`；监管态（$p_{\text{eff}} = S$）访问 `PTE.U == 1` 的用户页时，取指一律禁止，数据读写仅当 `mstatus.SUM == 1` 时放行；当 `mstatus.MXR == 1` 时，只执行页（`X=1, R=0`）允许数据读取；
   - 验证通过后，通知 `TlbProfiler` 记录 `(vpn, asid)` 命中/缺失，并在物理内存中原子置位 `PTE.A = 1`（及写操作下的 `PTE.D = 1`）。

**无副作用全页表重构器（`inspect_sv39_page_table`）**：为支撑 `SimCore Studio` 与 `simcore tui` 实时透视内核虚存布局，`mmu.rs` 提供了纯只读遍历函数：自动识别 `Sv39`（3 级）与 `Sv48`（4 级），将高地址还原为规范符号扩展形式（如 `0xFFFF_FFC0_8000_0000` 或 `0xFFFF_8000_8000_0000`），并通过 `push_or_coalesce_mapping` 将**同层级、同权限掩码（`DAGUXWRV`）且虚拟地址与物理地址均连续**的相邻页表项归并为紧凑区间记录，不修改 DRAM 中的 `A/D` 位，也不干扰 TLB 性能计数器。

---

## 7. SMP 安全基本块译码缓存 (`DecodeCache`) 一致性协议

为兼顾全系统解释吞吐率与多核自修改代码/页表切换下的状态一致性，`simcore-core::decode_cache` 设计了**双纪元失效 + 起始物理地址标签校验**的直接映射基本块译码缓存：

```mermaid
flowchart LR
    FETCH["Hart h 发起取指 (PC -> paddr)"] --> CURSOR{"Hart 块内游标有效?\n(slot + block_start_paddr\n+ global_epoch + page_epoch)"}
    CURSOR -->|"全部匹配 (O(1) 命中)"| HIT["直接取出 block.instrs[idx]\n推进游标, stats.hits++"]
    CURSOR -->|"游标失效或未建立"| LOOKUP{"查询直接映射槽位\nslot = (paddr >> 1) & 2047"}
    LOOKUP -->|"start_paddr 与双纪元匹配"| SLOT_HIT["命中块首指令\n初始化 Hart BlockCursor"]
    LOOKUP -->|"槽位未命中"| BUILD["在当前 4KiB 物理页内顺序解码\n最多 16 条指令直至控制流终结符\n标记 page_has_code[bucket]=true"]
```

### 7.1 四重微架构加速与安全不变量（Coupled `SoftTLB` + 宏操作融合超循环）

1. **单 4KiB 物理页边界截断**：每个 `DecodedBlock` 最多容纳 `MAX_BLOCK_INSTRS = 16` 条指令，一旦前瞻解码触及 4KiB 物理页边界、控制流/CSR/系统终结符（`is_terminator()`）或潜在非法指令，立即截断基本块。因此块内后续指令绝不会跨越虚拟页或 PMP 保护边界。
2. **耦合式每核 `SoftTLB (uITLB / uDTLB)` 与宏操作融合超循环（Linux `159.30–167.49 MIPS`）**：仅当硬件 `translate_vaddr` 完整校验 Sv39/Sv48 权限、16 项硬件 `PMP`（`OFF/TOR/NA4/NAPOT`）并在物理 DRAM 中置位 `PTE.A / PTE.D` 后，才将 `(satp, priv, sum_mxr, vpn) -> ppn_base` 填入每核快表；同时在构建基本块时静态识别相邻指令对并融合为 `FusedOp`（`LiConst`、`AuipcAddi`、`ShiftLeftAdd`、`AddiBranchZero`），由 `try_exec_cached_block` 超循环无分支批量推进，在 Intel Xeon Platinum 8259CL @ 2.50GHz Linux 实测将 Sv39 分页吞吐率推升至 **`159.30 MIPS`（`22.51x` 加速）**。
3. **双纪元 $O(1)$ 一致性维护**：
   - **全局纪元 `fetch_epoch`**：当任一核执行 `fence.i`、`sfence.vma`、远程 `SBI RFENCE`、`satp/mstatus/pmp*` 写入或重新加载镜像时，立即冲刷快表并将 `fetch_epoch` 自增 1（$O(1)$ 开销）；
   - **页级纪元 `page_epochs[1024]` + `page_has_code[1024]`**：仅当 Store / AMO 落入标记了 `page_has_code[b] == true` 的 4KiB 物理代码页桶时才递增对应 `page_epochs[b]`，对普通内核栈/堆数据写实现零误伤、对自修改代码实现零漏检。
4. **多核 SMP 槽位别名安全防护（`BlockCursor::block_start_paddr`）**：在双核或多核并发执行时，`HartState::BlockCursor` 显式保存 `block_start_paddr`，每次 `try_step_cursor` 强制验证 `block.start_paddr == expected_block_start_paddr`，避免不同物理页映射至同一直接映射槽位时的跨核指令串扰。

---

## 8. 乱序超标量流水线冒险方程与多核 MESI 侦听一致性 (`simcore-pipeline`)

### 8.1 5 级顺序、双发射与 `4-Wide OoO`（`ROB/PRF/LSQ`）时序建模

除支持单发射经典五级流水线（`issue_width = 1`）与双发射超标量顺序流水线（`issue_width = 2`）外，`simcore-pipeline::ooo::OooCoreSim` 进一步实现了参数化的 **4 发射乱序超标量核心（默认 `width = 4, rob_size = 64, phys_regs = 96, iq_size = 32, lsq_size = 16`）**：
- **物理寄存器重命名（RAT + PRF）**：每次架构寄存器写操作动态分配新物理寄存器槽位，消除 `WAR` 与 `WAW` 假数据相关（在 `Lab 8 -O3` 上消除 `7,720` 次假相关）；
- **加载存储队列与存储到加载旁路转发（LSQ + STLF）**：对年轻 `Load` 动态检索 LSQ 中同物理地址的年长在途 `Store`，一旦命中即以 1 周期延迟直接完成数据旁路转发（`stlf_hits`），按严格 ROB 程序序退休并将有效 IPC 提升至 **`2.721`（相对 5 级顺序流水线 `3.26x`）**。

在顺序流水线对比模型中，仿真器跟踪每条退休指令在 `IF -> ID -> EX -> MEM -> WB` 五个阶段的精确时钟周期时间戳：

设第 $i$ 条指令所在发射槽允许的最早取指周期为 $t_{\text{IF}}(i)$（双发射下同一周期最多取指 2 条指令，除非前一条为分支误预测或 `FenceFlush` 栅栏指令），译码周期满足 $t_{\text{ID}}(i) \ge \max(t_{\text{IF}}(i) + 1,\ t_{\text{ID\_slot}})$。在进入执行级 `EX` 时，仿真器维护 32 个寄存器的**数据就绪周期表 `reg_ready_for_ex[r]`** 与 **写回完成周期表 `reg_wb_cycle[r]`**（其中 `x0` 恒就绪于周期 0）：

- **启用旁路转发（`enable_forwarding = true`）**：
  - ALU 单周期指令在 $t_{\text{EX}} + 1$ 即可通过 EX/MEM 旁路向后继指令提供结果；
  - `Load` 指令数据需等待 `MEM` 级结束，即 $t_{\text{ready}} = t_{\text{MEM}} + 1 + \Delta_{\text{mem}}$，因此紧邻读取同一目标寄存器的后继指令自动产生 **1 周期（加额外访存停顿）Load-Use 气泡**；
  - 多周期 `Mul`（默认 3 周期）与非流水化除法器 `Div`（默认 12 周期，同时更新结构忙碌时间戳 `div_busy_until`）在运算完成拍唤醒消费者：
  $$t_{\text{EX}}(i) = \max\!\Big(t_{\text{ID}}(i) + 1,\ t_{\text{EX\_slot}},\ t_{\text{div\_struct}},\ \max_{r \in \operatorname{src}(i)} \text{reg\_ready\_for\_ex}[r]\Big)$$
- **禁用旁路转发（`enable_forwarding = false`，供教学对比）**：消费者必须等待生产者完成 `WB` 级后才可读取寄存器堆，RAW 数据停顿显著拉长。
- **控制冒险冲刷惩罚**：分支指令交由可切换预测器（`AlwaysNotTaken`、`BTFNT`、`Bimodal`、`GShare`、`Tournament` + 4 路组相联 `BTB` + 16 项环形返回地址栈 `RAS`）预测方向与目标地址；一旦方向失配或目标地址未命中，下一条指令的取指时间被推迟 `branch_mispred_penalty` 周期并累计 `control_flush_cycles`。

### 8.2 多核 SMP MESI 侦听缓存一致性与伪共享检测

`MesiCoherencySim` 为 `1..8` 个核心各构建独立的组相联 L1 数据缓存（64 字节缓存行），在共享侦听总线上精确模拟四状态协议：

```mermaid
stateDiagram-v2
    [*] --> Invalid
    Invalid --> Exclusive : 本地读缺失 (BusRd, 远端无副本)
    Invalid --> Shared : 本地读缺失 (BusRd, 远端存在副本并提供干预)
    Invalid --> Modified : 本地写缺失 (BusRdX, 作废全部远端副本)
    Shared --> Shared : 本地读命中
    Shared --> Modified : 本地写命中 (BusUpgr, 作废其他共享核)
    Exclusive --> Exclusive : 本地读命中
    Exclusive --> Modified : 本地写命中 (静默升级, 零总线事务)
    Modified --> Modified : 本地读/写命中
    Modified --> Shared : 侦听到远端 BusRd (写回内存并干预降级)
    Exclusive --> Shared : 侦听到远端 BusRd (降级为共享)
    Modified --> Invalid : 侦听到远端 BusRdX (写回脏行并作废)
    Exclusive --> Invalid : 侦听到远端 BusRdX (作废)
    Shared --> Invalid : 侦听到远端 BusRdX 或 BusUpgr (作废)
```

**64B 伪共享（False Sharing）与乒乓热点识别**：仿真器为每个被访问的 64 字节对齐缓存行跟踪历史写入核心掩码 `writer_harts_mask`、上次写核心 `last_writer` 及行内字节偏移集合。当不同核心交替发出写请求导致同一缓存行在核间反复经历 `Modified -> Invalid -> Modified` 抢占时，记为一次 **`ping_pong`**；若各核实际读写的行内字节偏移互不重叠（如两个相邻线程计数器恰好共享同一 64B 缓存行），则进一步精确标记为 **`false_sharing`** 并输出热点排行榜，供操作系统多核锁与每核数据结构对齐调优（如 `__attribute__((aligned(64)))`）提供直观证据。

---

## 9. 微架构预测/预取、DiffTest/Fuzz 与 SimProbe 校验器 (`simcore-frontier` & `simcore-fuzz`)

> 关于各项微架构算法与 Berkeley Roofline 模型的完整文献综述与数学推导，可参阅专题报告 [`docs/frontier-research.md`](frontier-research.md)；本节聚焦其工程状态机、差分模糊测试与静态验证设计。

### 9.1 Seznec `TAGE` 几何历史分支预测器与 Chen & Baer `RPT` 预取器

1. **TAGE 多表并行架构**：由 2048 项 Bimodal 基础表 $T_0$ 与 4 张带标签几何历史表 $T_1 \dots T_4$（历史长度 $L = [4, 12, 32, 96]$）组成。每个标记表采用双宽度循环移位折叠哈希寄存器（`csr_idx`、`csr_tag0`、`csr_tag1`）在 $O(1)$ 步内维护长达 96 位的全局分支历史摘要；预测时取最长历史命中表为 `Provider`、次长命中表（或 $T_0$）为 `altpred`，利用 4-bit 自适应计数器 `use_alt_on_na` 保护新分配弱表项，并通过奇偶轮交替掩码清零（`u &= 0b01` / `u &= 0b10`）实现 2-bit 有用度位平缓衰减。仿真器同步运行影子 Bimodal 预测器，实时输出两者在相同指令流下的 **MPKI（Mispredictions Per Kilo-Instructions）** 对比与 5 个预测源的贡献占比。
2. **Chen & Baer 四状态 RPT 步长预取器与影子缓存污染统计**：按访存指令 `PC` 索引引用预测表，维护 `prev_addr`、`stride` 与四状态（`Init`、`Transient`、`Steady`、`NoPred`）。为精确度量硬件预取是否挤占了有用热数据，引擎同步维护一个**纯按需影子缓存（Shadow Demand-Only Cache）**与**被预取驱逐受害者集合（Victim Filter）**：
   $$\text{Accuracy} = \frac{N_{\text{useful}}}{N_{\text{issued}}}, \quad \text{Coverage} = \frac{N_{\text{useful}}}{N_{\text{demand\_misses}} + N_{\text{useful}}}, \quad \text{PollutionRate} = \frac{N_{\text{pollution\_misses}}}{N_{\text{demand\_misses}}}$$
   当且仅当某缓存行曾被投机预取行驱逐、随后按需访问缺失且影子按需缓存在同一时刻命中该行时，才计入 $N_{\text{pollution\_misses}}$。

### 9.2 香山/NEMU 风格 `DiffTest` 逐退休指令锁步验证架构

```mermaid
sequenceDiagram
    participant DUT as "DUT 快路径机器 (enable_decode_cache = true)"
    participant HOOK as "Session 锁步监督器 (DiffTestEngine)"
    participant REF as "REF 黄金参考机器 (enable_decode_cache = false)"

    loop 每条退休指令 / 每次精确陷阱提交
        DUT->>HOOK: 提交 StepTrace + 导出 DUT ArchStateFrame
        REF->>HOOK: 同步单步黄金路径 + 导出 REF ArchStateFrame
        HOOK->>HOOK: 逐字段比对 PC / PrivMode / GPR[0..31] / 7大核心特权CSR
        alt 存在任意 1-bit 失配
            HOOK-->>DUT: 冻结执行并生成 DiffMismatchReport (XOR 位掩码 + 环形缓冲指令回溯)
        else 完全一致
            HOOK->>HOOK: 写入退休指令环形缓冲区, verified_instructions++
        end
    end
    HOOK-->>DUT: 负载正常结束, 签发 EquivalenceCertificate (100% 锁步等价证书)
```

`ArchStateFrame` 覆盖 `hart_id`、`instret`、`pc`、`priv_mode`、全部 `gpr[0..32]` 以及 `mstatus`、`sstatus`、`satp`、`mepc`、`sepc`、`mcause`、`scause`。针对外设异步输入等架构允许的非确定性读取，提供单次寄存器豁免接口 `skip_gpr_diff_once(rd)`。一旦发生偏差，`DiffMismatchReport` 精确指出首个失配指令序号、期望值与实际值十六进制、异或翻转比特数以及此前最近 $K$ 条退休指令轨迹。此外，独立验证模块 `crates/simcore-fuzz` 基于确定性 `SplitMix64` 随机生成器构造预置极值寄存器（`0`、`-1`、`i64::MIN`、`u64::MAX`）与随机合法 `RV64IMAC + B (Zba/Zbb/Zbs) + Zicond + RVC` 指令序列，自动驱动快慢路径锁步差分模糊测试。

### 9.3 类 eBPF 非侵入式安全字节码探针虚拟机（`SimProbe`）

`SimProbeVm` 允许开发者在不重编译客户机内核的前提下，将紧凑字节码探针挂载于 `OnPc(u64)`、`OnSymbol(String)`、`OnTrap`、`OnSyscall`、`OnTlbMiss` 五类钩子点。为确保外部输入的探针程序绝不会导致模拟器死循环或栈溢出，加载期强制执行静态校验算法 `verify_bytecode(prog)`：

1. **有界长度与无环停机证明**：检查指令条数 $1 \le |P| \le N_{\max}$（默认 64 条）；指令集仅包含顺序算术/访存读取、聚合记录与零值提前终止指令 `AbortIfZero`，**不存在任何后向跳转指令**，故每次触发的最坏执行步数恒满足 $T(P) \le |P|$，在数学上严格保证有限步停机。
2. **静态抽象解释栈深度推导**：设第 $k$ 条指令执行前操作数栈深度为 $d_k$（初值 $d_0 = 0$），每条字节码指令具有确定的出栈数 $\operatorname{pop}(op_k)$ 与入栈数 $\operatorname{push}(op_k)$。校验器逐条验证：
   $$\forall k \in [0, |P|),\quad d_k \ge \operatorname{pop}(op_k) \quad \land \quad d_{k+1} = d_k - \operatorname{pop}(op_k) + \operatorname{push}(op_k) \le D_{\max} \ (= 16)$$
   同时验证 `LoadGpr(r)` 满足 $r < 32$。任何违反约束的探针在挂载前即被静态拒绝，运行期无需重复边界分支检查，可直接驱动 `CounterMap` 键值表与 64 桶 `Log2LatencyHistogram`（桶索引 $b = 64 - \operatorname{lzcnt}(v)$）。

---

## 10. 4KB 脏页增量时间旅行、火焰图与硬件故障注入 (`simcore-trace`)

### 10.1 4KB 稀疏脏页写时差分时间旅行算法（Time-Travel Debugging）

全系统逆向调试若在每条指令后拷贝完整 16 MiB DRAM，运行仅 1000 步即消耗 16 GiB 宿主机内存。`simcore-trace::timetravel::TimeTravelLog` 采用 **“4KiB 稀疏脏页增量检查点 + 精确目标步前向确定性重放”** 两级混合架构：

1. **稀疏脏页快照生成（`record_snapshot`）**：将初始加载后的 DRAM 记录为不可变基线 `baseline_dram`。每隔 `snapshot_interval`（如每 256 或 1024 条指令）拍摄检查点时，按 4096 字节页帧粒度扫描当前 DRAM：仅当第 $p$ 页内容与基线页不相等（`cur_page != base_page`）时，才将 `(p as u32, cur_page.to_vec())` 压入 `MachineSnapshot::dirty_pages`，同时保存紧凑的多核寄存器/稀疏 CSR 状态与外设快照。对于典型教学微内核负载（仅修改栈页、页表页与少量 `.bss` 页，约 4～16 个脏页），单次快照体积仅约 **16～64 KiB**，相对 16 MiB 全量内存实现 **250×～1000× 的空间压缩比**。
2. **任意步数倒退与异常现场一键回溯（`plan_rewind`）**：
   - 当用户请求倒退 $n$ 步（`step_back(n)` -> $\text{target} = \text{instret} - n$）或回退至上次异常触发前一瞬（`reverse_to_last_trap()` -> 读取异常日志最近一条记录的 `trap.instret.saturating_sub(1)`）时，`plan_rewind` 在环形快照队列中二分/逆序检索满足 $\text{snap.instret} \le \text{target}$ 的最近检查点 $S_k$；
   - 调用 `restore_dram` 先以基线覆写脏区再打上 $S_k$ 的 4KiB 脏页补丁，恢复全部 Hart 与外设状态，随后确定性前向快进 $\Delta = \text{target} - S_k.\text{instret}$ 步（满足 $0 \le \Delta < \text{snapshot\_interval}$，耗时低于 1 毫秒），即可精确停在目标历史指令处。

### 10.2 影子调用栈火焰图、Perfetto 多轨时序与硬件故障注入

- **`ExecutionProfiler`**：基于每核独立影子调用栈（跟踪 `is_call` / `is_ret` 与 `on_trap_enter` / `on_trap_exit`）统计每个内核符号的自身周期（`self_cycles`）与包含子调用周期（`inclusive_cycles`）：
  - `render_flamegraph_svg`：纯 Rust 直接拼接暖色渐变、支持鼠标悬停详情提示的独立 `<svg>` 矢量火焰图，零 Perl/Python 脚本依赖；
  - `export_chrome_trace_json`：输出符合 Google Chrome `about:tracing` 与 **Perfetto UI** 规范的 JSON 事件流，包含多核函数调用区间（`B`/`E` 事件）、中断/异常生命周期跨度以及周期性 IPC / Cache 命中率 / TLB 缺失率计数器轨道（`C` 事件）。
- **`FaultInjector`**：支持按精确退休指令计数 `trigger_instret` 单次或周期性注入 5 类硬件级故障——`FlipDramBit`（模拟宇宙射线单粒子翻转 SEU）、`InjectSpuriousIrq`（虚假外部中断压测驱动健壮性）、`CorruptVirtioSector`（磁盘扇区静默位损坏检验校验和逻辑）、`ForceTlbFlush` 与 `StallBusCycles`，并自动生成故障恢复事件报告。

---

## 11. 统一协同会话、GDB RSP 逆向调试与 Studio/TUI 协议 (`simcore-cli` & `web`)

### 11.1 `Session` 全栈协同仿真数据流

`crates/simcore-cli/src/session.rs` 将底层模块编排为统一的有状态仿真会话：每次推进客户机执行时，`run_steps_with_hook` 的步进回调同步将 `StepTrace` 分发至 `PipelineSim`、`OooCoreSim`、`TagePredictor`、`RptPrefetcher`、`MesiCoherencySim`、`ExecutionProfiler`、`KanataExporter`、`SimProbeVm`、`TimeTravelLog` 与可选的影子 `DiffTestEngine`，使命令行批处理、Web 工作台、SSH TUI 与 GDB 调试器共享一致的状态视图。

### 11.2 支持逆向单步/逆向继续的 GDB Remote Serial Protocol (`gdb.rs`)

`simcore gdb <target> --port 1234` 基于 `std::net::TcpListener` 实现了标准 GDB RSP 协议帧（`$<payload>#<2-hex-checksum>` 与 `+/-` 应答握手），兼容 `riscv64-unknown-elf-gdb`、`gdb-multiarch` 及 VS Code Native Debug：

| RSP 命令包 | 协议语义与 SimCore 内部映射动作 |
| :--- | :--- |
| `qSupported` | 宣告数据包缓冲区大小及硬件断点/逆向执行能力（`ReverseStep+;ReverseContinue+`） |
| `?` | 查询当前暂停信号（正常断点/单步返回 `S05` `SIGTRAP`） |
| `g` / `G` | 读取或批量写回当前选中 Hart（由 `Hg` 指定）的 32 个 64 位小端序 GPR + `PC`（共 $33 \times 16$ 个十六进制字符） |
| `p<n>` / `P<n>=<val>` | 读写单个通用寄存器、`PC`（寄存器号 `32`）或 RISC-V CSR 寄存器 |
| `m<addr>,<len>` / `M<addr>,<len>:<hex>` | 通过无副作用 `peek_translate_vaddr` + `peek_bytes` 读取虚存/物存，或向 DRAM 写入调试补丁并自动刷新 `DecodeCache` |
| `Z0,<addr>,<kind>` / `z0,<addr>,<kind>` | 插入或移除硬件级精确 PC 断点（`Machine::add_breakpoint` / `remove_breakpoint`） |
| `s` / `c` | 正向单步执行一条指令（`step_cycle`）或全速运行直至命中 PC 断点/程序停机 |
| **`bs` / `bc`** | **时间旅行逆向单步与逆向继续**：调用 `TimeTravelLog::step_back(1)` 或逆向检索最近断点现场恢复机器快照（若位于起始步则返回 `T05replaylog:begin;`） |

### 11.3 `SimCore Studio` 18 端点 HTTP/1.1 REST 协议与 `simcore tui` 终端座舱

`simcore serve` 内置纯标准库 HTTP/1.1 服务与静态资源内嵌回退（支持 `HEAD` 请求与 `/usr/share/simcore/web` 自动解析，同时配套零依赖 ANSI 终端五窗格交互调试座舱 `simcore tui`），对外暴露 **18 个结构化 API 端点**：

| 序号 | HTTP 方法与路径 | 请求参数 / JSON 请求体 | 响应内容与前端联动面板 |
| :---: | :--- | :--- | :--- |
| 1 | `GET /api/state[?hart=N]` | 可选查询参数 `hart=0..7` | 返回全局周期、指令数、停机状态、全核状态数组 `harts`、选中核 GPR/CSR、反汇编窗口、UART 输出、Cache/TLB 与 Trap 日志 |
| 2 | `GET /api/labs` | 无 | 返回严格排序的全部 **11 个内置教学实验**（`lab1_hello_uart` .. `lab11_sv48_virtio_rng`）元数据与源码 |
| 3 | `POST /api/load_lab` | `{"id": "lab11_sv48_virtio_rng"}` | 编译/汇编并加载指定实验（自动配置单核或双核 SMP 并初始化基线快照） |
| 4 | `POST /api/step` | `{"count": N}` | 正向单步推进 `N` 周期并返回最新机器状态 |
| 5 | `POST /api/step_back` | `{"count": N}` 或 `{"to_last_trap": true}` | 触发 4KB 脏页增量时间旅行，精确倒退 `N` 步或一键回退至上次异常触发前一瞬 |
| 6 | `POST /api/run` | `{"max_cycles": M}` | 连续运行至断点、停机或达到最大周期预算 |
| 7 | `POST /api/reset` | 无 | 复位当前加载镜像至上电初始状态并清空轨迹统计 |
| 8 | `POST /api/assemble` | `{"source": "..."}` | 调用 `simcore-asm` 在线双遍汇编用户编写的 RV64IMAC+RVA23 源码并热加载至 `0x8000_0000` |
| 9 | `POST /api/compile_sysc` | `{"source": "...", "opt_level": 0\|1\|2\|3}` | 调用 `simcore-compiler` (`-O0..-O3 RVA23`) 编译 SysC 代码，返回优化前后 `TAC IR` 对比与汇编并加载运行 |
| 10 | `POST /api/uart_rx` | `{"data": "..."}` | 向 `UART0 (16550A)` 接收 FIFO 注入键盘交互字符并同步更新 `PLIC IRQ 10` |
| 11 | `POST /api/breakpoint` | `{"pc": "0x80000024", "enable": true}` | 动态增删硬件 PC 断点 |
| 12 | `GET /api/memory` | `?addr=0x80000000&len=256` | 无副作用读取任意物理地址区间十六进制与 ASCII 视图 |
| 13 | `GET /api/pagetable[?hart=N]` | 可选查询参数 `hart=0..7` | 调用 `inspect_sv39_mappings` 返回 `satp` 模式、ASID、根页表 PPN 及合并后的虚实地址映射表 |
| 14 | `GET /api/microarch` | 无 | 返回 `DiffTest` 状态、流水线瀑布图、`4-Wide OoO` (`ROB/LSQ/STLF`) 对决数据、`TAGE` MPKI、`RPT` 污染率与 `MESI` 矩阵 |
| 15 | `GET /api/export/flamegraph.svg` | 无 | 实时渲染并返回 `image/svg+xml` 暖色调交互式火焰图 |
| 16 | `GET /api/export/roofline.svg` | 无 | 调用 `simcore-frontier::roofline` 实时渲染并返回双对数 L1/L2/DRAM 三级屋顶 `Berkeley Roofline` `<svg>` 图谱 |
| 17 | `GET /api/export/perfetto.json` | 无 | 导出标准 `Chrome / Perfetto trace_event` 多核时序追踪 JSON |
| 18 | `GET /api/export/kanata.log` | 无 | 导出严格单调递增周期的 `Kanata\t0004` 标准流水线轨迹文件（直连 Konata 查看器） |

`web/` 前端代码严格遵循**零外部 CDN / 零外部字体脚本**规范（使用原生 JavaScript `BigInt` 精确执行 64 位 Sv39 位域拆解与地址运算，并内置浏览器端离线仿真回退引擎），确保在完全物理断网的考场、机房与保密实验室内 100% 即开即用。

---

## 12. 关键硬件外设 MMIO 与 PMP 寄存器规范详解

为保证操作系统教学实验与外部内核镜像（如 rCore / xv6-riscv）能够按标准硬件手册进行寄存器级编程，本节列出 `simcore-hw` 中核心外设与 PMP 的寄存器偏移及状态语义。

### 12.1 CLINT（核内中断器，基址 `0x0200_0000`）

| 内部偏移 | 绝对物理地址（Hart $h \in [0, 7]$） | 位宽 | 寄存器名称 | 读写权限 | 硬件触发条件与副作用 |
| :--- | :--- | :---: | :--- | :---: | :--- |
| `+ 4 * h` | `0x0200_0000 + 4 * h` | 32-bit | `msip[h]` | `R/W` | 仅 bit 0 有效；写 `1` 置位 Hart $h$ 的 `mip.MSIP` 软中断并唤醒 `WFI`，写 `0` 清零 |
| `+ 0x4000 + 8 * h` | `0x0200_4000 + 8 * h` | 64-bit | `mtimecmp[h]` | `R/W` | Hart $h$ 独立定时器比较阈值（复位初值 `0xFFFF_FFFF_FFFF_FFFF`）；当 `mtime >= mtimecmp[h]` 时持续拉高 `mip.MTIP` |
| `+ 0xBFF8` | `0x0200_BFF8` | 64-bit | `mtime` | `R/W` | 全局单调递增自由运行周期计数器，随 `SystemBus::tick(cycles)` 同步推进 |

### 12.2 PLIC（平台级中断控制器，基址 `0x0C00_0000`）

| 内部偏移区间 | 位宽 | 寄存器族名称 | 硬件映射与仲裁行为（Context $c = 2h$ 为 M 态，$2h+1$ 为 S 态） |
| :--- | :---: | :--- | :--- |
| `0x0000_0004 .. 0x0000_007C` | 32-bit | `priority[1..=31]` | 配置外部中断源 `IRQ 1..31` 优先级（`0` 表示永不触发，`1..7` 数值越大优先级越高；`IRQ 1` 为 `VIRTIO0`，`IRQ 10` 为 `UART0`） |
| `0x0000_1000` | 32-bit | `pending` | 只读位图，bit $k$ 反映第 $k$ 号外部中断源当前是否挂起且尚未被任何上下文 `claim` |
| `0x0000_2000 + 0x80 * c` | 32-bit | `enable[c]` | Context $c$ 的中断源使能位图（bit 0 恒为 0） |
| `0x0020_0000 + 0x1000 * c` | 32-bit | `threshold[c]` | Context $c$ 的优先级屏蔽阈值；仅当 `priority[irq] > threshold[c]` 时才向对应 Hart 拉高 `MEIP` 或 `SEIP` |
| `0x0020_0004 + 0x1000 * c` | 32-bit | `claim / complete[c]` | **读（Claim）**：返回当前最高优先级挂起 IRQ（无挂起返回 `0`）并原子清除其 `pending` 位；**写（Complete）**：写回已处理完毕的 IRQ 号以解除 `in_service` 锁定 |

### 12.3 NS16550A UART0（异步串口控制台，基址 `0x1000_0000`）

| 偏移 | `DLAB=0` 读 | `DLAB=0` 写 | `DLAB=1` 读写 | 关键控制位与 FIFO 交互语义 |
| :---: | :--- | :--- | :--- | :--- |
| `+0` | `RBR`（接收缓冲） | `THR`（发送保持） | `DLL`（波特率低字节） | 读 `RBR` 弹出 1 字节 RX FIFO（若队列排空则自动清除 `LSR.DR`）；写 `THR` 追加至 TX 流并立即置位 `THRE` |
| `+1` | `IER`（中断使能） | `IER`（中断使能） | `DLM`（波特率高字节） | `bit 0`（`ERBFI` 接收数据就绪中断使能）、`bit 1`（`ETBEI` 发送保持空中断使能） |
| `+2` | `IIR`（中断标识） | `FCR`（FIFO 控制） | `IIR / FCR` | `FCR bit 1/2` 清空 RX/TX FIFO；`IIR` 按优先级报告无中断（`0x01`）、接收就绪（`0x04`）或发送空（`0x02`） |
| `+3` | `LCR`（线路控制） | `LCR`（线路控制） | `LCR` | `bit 7` 为除数锁存访问位 `DLAB`；`0x03` 表示标准 `8N1` 数据帧格式 |
| `+5` | `LSR`（线路状态） | 只读忽略 | `LSR` | `bit 0` (`0x01`, `DR`)：RX FIFO 非空可读；`bit 5` (`0x20`, `THRE`) 与 `bit 6` (`0x40`, `TEMT`)：发送器空闲可写 |

### 12.4 VirtIO-MMIO v2 块设备控制器（基址 `0x1000_1000`）

| 偏移 | 寄存器名称 | 权限 | 返回值 / 驱动编程契约 |
| :---: | :--- | :---: | :--- |
| `0x000` | `MagicValue` | `R` | 固定返回小端序魔数 `0x7472_6976` (`"virt"`) |
| `0x004` | `Version` | `R` | 固定返回 `2`（符合 OASIS VirtIO v1.0+ 非 Legacy MMIO 规范，采用独立物理地址寄存器而非页帧号） |
| `0x008` | `DeviceID` | `R` | 返回 `2`（Block Device 块存储设备） |
| `0x00C` | `VendorID` | `R` | 返回 `0x554D_4551`（兼容 QEMU `virt` 驱动探测） |
| `0x010` | `DeviceFeatures` | `R` | 根据 `DeviceFeaturesSel` 返回设备特性位图 |
| `0x030` | `QueueSel` | `W` | 选择当前配置的虚拟队列索引（块设备使用队列 `0`） |
| `0x034` | `QueueNumMax` | `R` | 队列支持的最大描述符槽位数（默认 `16` 或 `128`） |
| `0x038` | `QueueNum` | `W` | 驱动实际启用的环形队列大小 $N$ |
| `0x044` | `QueueReady` | `R/W` | 写 `1` 激活当前 Virtqueue |
| `0x050` | `QueueNotify` | `W` | 驱动写入队列号通知硬件：立即触发 `process_queues(&mut dram)` 执行三段式 DMA 扇区搬运 |
| `0x060` | `InterruptStatus` | `R` | `bit 0` (`USED_BUFFER_NOTIFICATION`) 指示已有请求写入 `UsedRing` |
| `0x064` | `InterruptACK` | `W` | 驱动写对应位清零中断状态并释放 `PLIC IRQ 1` |
| `0x070` | `Status` | `R/W` | 写 `0` 复位控制器；按序置位 `1 (ACK) -> 2 (DRIVER) -> 8 (FEATURES_OK) -> 4 (DRIVER_OK)` |
| `0x080/0x084` | `QueueDescLow/High` | `W` | 描述符表（`vring_desc`）64 位物理起始地址 |
| `0x090/0x094` | `QueueAvailLow/High` | `W` | 可用环（`vring_avail`，驱动写、设备读）64 位物理起始地址 |
| `0x0A0/0x0A4` | `QueueUsedLow/High` | `W` | 已用环（`vring_used`，设备写、驱动读）64 位物理起始地址 |
| `0x100` | `Config (Capacity)` | `R` | 64 位设备总容量（以 512 字节扇区为单位） |

### 12.5 Goldfish RTC（`0x0010_1000`）、VirtIO-RNG（`0x1000_2000`）与 16 项硬件 PMP

- **`Goldfish RTC`（`0x0010_1000`，`PLIC IRQ 11`）**：`TIME_LOW (+0x00)` 读取纳秒时间戳低 32 位并原子锁存高 32 位至 `TIME_HIGH (+0x04)`；`ALARM_HIGH (+0x0C)` 暂存高 32 位并在写入 `ALARM_LOW (+0x08)` 时原子武装 64 位闹钟（兼容单次 64 位总线写），配套 `IRQ_ENABLED (+0x10)`、`CLEAR_ALARM (+0x14)` 与 `CLEAR_INTERRUPT (+0x1C)`。
- **`VirtIO-RNG`（`0x1000_2000`，`PLIC IRQ 2`）**：遵循 VirtIO-MMIO v2 标准头（`DeviceID = 4`），同时兼容标准 Split Virtqueue DMA 熵填充与 `+0x100` 寄存器窗口直读确定性 64 位非零随机种子，快照状态随 `CoreStateSnapshot` 完整保存与恢复。
- **16 项硬件 `PmpUnit`（CSR `pmpcfg0 = 0x3A0`、`pmpcfg2 = 0x3A2`、`pmpaddr0..15 = 0x3B0..0x3BF`）**：按 `0..15` 优先级顺序匹配 `OFF`、`TOR`、`NA4` 与 `NAPOT`（含全空间 `u64::MAX` `u128` 无溢出解码）；跨匹配边界的未对齐访存按特权规范 §3.7.1 一律拒绝；置位锁定位 `L=1` 后对 Machine 态同样强制执行权限并锁定该表项（及 `TOR` 前驱地址项）。

---

## 13. Sv39 与 Sv48 虚拟内存位域结构及权限判定矩阵

### 13.1 `satp`、39/48 位规范虚拟地址与 64 位页表项（PTE）位域布局

1. **`satp` 控制状态寄存器（CSR `0x180`）**：
   $$\underbrace{\text{MODE}}_{[63:60]\ (4\text{b})} \;\Vert\; \underbrace{\text{ASID}}_{[59:44]\ (16\text{b})} \;\Vert\; \underbrace{\text{PPN}}_{[43:0]\ (44\text{b})}$$
   其中 `MODE = 0` 表示 `Bare` 物理直通模式，`MODE = 8` 激活 `Sv39` 三级分页（512 GiB 规范虚存空间），`MODE = 9` 激活 `Sv48` 四级分页（256 TiB 规范虚存空间，高半核起始于 `0xFFFF_8000_0000_0000`），根页表物理基址为 $\text{PPN} \times 4096$。
2. **Sv39 / Sv48 规范虚拟地址（Canonical VA）拆解**：
   $$\text{Sv39: }\underbrace{\text{SignExt}(\text{bit } 38)}_{[63:39]} \Vert \underbrace{\text{VPN}[2..0]}_{3 \times 9\text{b}} \Vert \underbrace{\text{Offset}}_{12\text{b}}, \qquad \text{Sv48: }\underbrace{\text{SignExt}(\text{bit } 47)}_{[63:48]} \Vert \underbrace{\text{VPN}[3..0]}_{4 \times 9\text{b}} \Vert \underbrace{\text{Offset}}_{12\text{b}}$$
   不满足符号扩展规则的中间空洞地址在进入页表遍历前直接触发 Page Fault。
3. **64 位 Sv39 页表项（PTE）格式**：
   $$\underbrace{\text{Reserved (0)}}_{[63:54]\ (10\text{b})} \;\Vert\; \underbrace{\text{PPN}[2]}_{[53:28]\ (26\text{b})} \;\Vert\; \underbrace{\text{PPN}[1]}_{[27:19]\ (9\text{b})} \;\Vert\; \underbrace{\text{PPN}[0]}_{[18:10]\ (9\text{b})} \;\Vert\; \underbrace{\text{RSW}}_{[9:8]} \;\Vert\; \underbrace{\text{D A G U X W R V}}_{[7:0]\ (8\text{b})}$$

### 13.2 硬件级访问权限完整真值表

| 有效特权级 $p_{\text{eff}}$ | 叶子 PTE `U` 位 | `mstatus.SUM` | `mstatus.MXR` | 取指 (`Fetch`) | 数据读取 (`Load`) | 数据写入 (`Store/AMO`) |
| :---: | :---: | :---: | :---: | :---: | :---: | :---: |
| **`U` (User)** | `U = 0` | 任意 | 任意 | **Page Fault** | **Page Fault** | **Page Fault** |
| **`U` (User)** | `U = 1` | 任意 | `0` | 要求 `X = 1` | 要求 `R = 1` | 要求 `R = 1 && W = 1` |
| **`U` (User)** | `U = 1` | 任意 | `1` | 要求 `X = 1` | 要求 `R = 1 \|\| X = 1` | 要求 `R = 1 && W = 1` |
| **`S` (Supervisor)** | `U = 0` | 任意 | `0` | 要求 `X = 1` | 要求 `R = 1` | 要求 `R = 1 && W = 1` |
| **`S` (Supervisor)** | `U = 0` | 任意 | `1` | 要求 `X = 1` | 要求 `R = 1 \|\| X = 1` | 要求 `R = 1 && W = 1` |
| **`S` (Supervisor)** | `U = 1` | `SUM = 0` | 任意 | **Page Fault（SMEP 防护）** | **Page Fault（SMAP 防护）** | **Page Fault（SMAP 防护）** |
| **`S` (Supervisor)** | `U = 1` | `SUM = 1` | `0 / 1` | **Page Fault（S 态永不可执行 U 页）** | 要求 `R=1`（或 `MXR && X=1`） | 要求 `R = 1 && W = 1` |

---

## 14. SysC 文法、TAC IR、SimProbe 字节码与 Kanata 协议规范

### 14.1 `SysC` 核心语法子集（EBNF 摘要）

```text
Program      ::= ( ConstDecl | StructDecl | GlobalVarDecl | FuncDecl )*
ConstDecl    ::= "const" Ident "=" Expr ";"
StructDecl   ::= "struct" Ident "{" ( Type Ident ";" )+ "}" ";"
FuncDecl     ::= Type Ident "(" ParamList? ")" Block
Type         ::= ("void" | "int" | "uint" | "i64" | "u64" | "u8" | "u16" | "char" | "struct" Ident) "*"*
Stmt         ::= Block | VarDecl | IfStmt | WhileStmt | ForStmt | ReturnStmt | BreakStmt | ContinueStmt | ExprStmt
Intrinsic    ::= ("mmio_read8" | "mmio_read16" | "mmio_read32" | "mmio_read64") "(" Expr ")"
               | ("mmio_write8" | "mmio_write16" | "mmio_write32" | "mmio_write64") "(" Expr "," Expr ")"
               | "csr_read" "(" ConstImm ")" | ("csr_write" | "csr_set" | "csr_clear") "(" ConstImm "," Expr ")"
               | "ecall" "(" Expr "," Expr "," Expr "," Expr "," Expr ")" | "asm" "(" StringLit ")"
```

### 14.2 `SimProbe` 静态验证字节码操作数栈效应表

| 字节码指令 (`ProbeOp`) | 出栈数 ($\operatorname{pop}$) | 入栈数 ($\operatorname{push}$) | 净栈深变化 ($\Delta d$) | 运行时语义与安全检查 |
| :--- | :---: | :---: | :---: | :--- |
| `Const(imm64)` | `0` | `1` | `+1` | 将 64 位常量压入探针操作数栈 |
| `LoadGpr(reg)` | `0` | `1` | `+1` | 加载期静态验证 `reg < 32`；只读压入客户机 `x[reg]` 当前值 |
| `LoadCycle` / `LoadArg` | `0` | `1` | `+1` | 压入当前全局机器周期或挂载事件上下文参数（如 `scause` / `sysno` / `vaddr`） |
| `Add` / `Sub` / `And` / `CmpEq` | `2` | `1` | `-1` | 弹出栈顶两个 64 位无符号整数执行环绕算术/按位与/相等判定并压回结果 |
| `AbortIfZero` | `1` | `0` | `-1` | 弹出谓词值；若为 `0` 则立即安全终止本次探针触发（零分支跳转实现条件过滤） |
| `MapInc { map_id }` | `1` | `0` | `-1` | 弹出键值 `key`，在宿主侧 `CounterMap[map_id]` 中对 `count[key]` 原子加 1 |
| `HistRecordLog2 { hist_id }` | `1` | `0` | `-1` | 弹出样本值 `val`，归入 `Log2LatencyHistogram[hist_id]` 对应 $2^k$ 对数桶 |
| `TimerStart { slot }` | `0` | `0` | `0` | 将当前周期记入宿主计时器槽位 `slot`（用于函数入口/Trap 入口打点） |
| `TimerStopRecord { slot, hist_id }` | `0` | `0` | `0` | 计算 `cycle - start[slot]` 耗时并自动记入指定对数直方图 |

### 14.3 `Kanata\t0004` 超标量流水线轨迹导出协议记录表

| 记录首字符 | 制表符分隔字段格式 | 语义说明与 Konata 可视化映射 |
| :---: | :--- | :--- |
| `Kanata` | `Kanata\t0004` | 文件首行协议魔数与版本号声明 |
| `C=` | `C=\t<start_cycle>` | 锚定轨迹起始绝对时钟周期 |
| `C` | `C\t<delta_cycles>` | 推进全局显示时钟周期（`KanataExporter` 保证严格 $\Delta \ge 0$ 单调非负） |
| `I` | `I\t<file_id>\t<inst_id>\t<tid>` | 声明一条新进入流水线的动态指令实例与所属 Hart 线程号 |
| `L` | `L\t<id>\t<type>\t<text>` | 绑定文本标注：`type=0` 为左侧主反汇编文本，`type=1` 为鼠标悬停详情，`type=2` 为停顿原因标注 |
| `S` / `E` | `S\t<id>\t<lane>\t<stage>` / `E\t...` | 标记指令进入或离开 `IF`、`ID`、`EX`、`MEM`、`WB` 阶段条带 |
| `W` | `W\t<consumer_id>\t<producer_id>\t0` | 绘制寄存器 RAW 数据相关旁路唤醒箭头 |
| `R` | `R\t<id>\t<retire_id>\t<type>` | 结束指令生命周期：`type=0` 正常提交退休，`type=1` 分支误预测冲刷（红色 Squash 渲染） |

---

## 15. 十大 Crate 源码模块清单与工程验证矩阵

下表汇总了工作空间全部 **10 个 Crate**（共计 `369` 项测试：363 项单元与集成测试 + 6 项文档测试）的源码模块划分及核心验证不变量：

| Crate 名称 | 核心源码模块列表 (`src/*.rs`) | 关键验证不变量与测试覆盖域 |
| :--- | :--- | :--- |
| **`simcore-isa`** | `lib.rs`, `opcodes.rs`, `decode.rs`, `encode.rs`, `disasm.rs`, `regs.rs`, `csr.rs`, `trap.rs` | RV64IMAC + 42 条 `B (Zba/Zbb/Zbs) + Zicond` 编解码往返恒等、16 位 RVC 展开与保留码拦截、Trap `bit 63` 与预移位立即数断言 |
| **`simcore-hw`** | `lib.rs`, `bus.rs`, `dram.rs`, `clint.rs`, `plic.rs`, `uart.rs`, `virtio_blk.rs`, `virtio_rng.rs`, `rtc.rs`, `pmp.rs`, `cache.rs`, `dtb.rs` | QEMU `virt` 路由、8 核 CLINT、16 上下文 PLIC、VirtIO-Blk/RNG、`GoldfishRtc` 锁存报警、16 项硬件 PMP 跨界检查与 FDT v17 校验 |
| **`simcore-asm`** | `lib.rs`, `assembler.rs`, `elf.rs`, `labs.rs` | 双遍重定位、42 条 RVA23 助记符、`stimecmp`/`menvcfg`、64 位 `li` 合成、双向 ELF64 符号解析（含 Sv39/Sv48 高虚址边界）与 10 个内置汇编实验 |
| **`simcore-compiler`** | `lib.rs`, `lexer.rs`, `ast.rs`, `parser.rs`, `sema.rs`, `ir.rs`, `opt.rs`, `codegen.rs` | 指针缩放、对齐结构体拷贝、`-O0..-O3` 锁步等价（局部 `CSE`、`Zba` 变址、`Zicond` 无分支选择、`Zbb/Zbs` 原语）与 `t6` 前向活性窥孔 |
| **`simcore-core`** | `lib.rs`, `machine.rs`, `hart.rs`, `exec.rs`, `mmu.rs`, `sbi.rs`, `csr_file.rs`, `decode_cache.rs` | `1..8` 核 SMP、`SimSBI`、`Sstc` 零陷入定时器、16 项 PMP、`Sv39/Sv48` 多级 PTW 与无损重构、耦合式 `SoftTLB` + 宏指令融合超循环 (`159.30 MIPS` Sv39 / `167.49 MIPS` Bare) |
| **`simcore-pipeline`** | `lib.rs`, `pipeline.rs`, `ooo.rs`, `branch.rs`, `mesi.rs` | 5 级 / 双发射 / `4-Wide OoO (ROB/PRF/LSQ/STLF + 原子栅栏)` IPC 对比、5 类预测器 + BTB/RAS、`1..8` 核 MESI 侦听与 64B 伪共享检测 |
| **`simcore-trace`** | `lib.rs`, `timetravel.rs`, `profiler.rs`, `fault.rs` | 4KB 脏页增量快照 (`743.2x` 压缩)、`step_back` / `reverse_to_last_trap`、独立 SVG 火焰图、Perfetto JSON 与 5 类硬件故障注入 |
| **`simcore-frontier`** | `lib.rs`, `tage.rs`, `prefetcher.rs`, `difftest.rs`, `simprobe.rs`, `roofline.rs`, `kanata.rs` | Seznec TAGE、Chen & Baer RPT 影子缓存污染率、单比特 `DiffTest` 捕获、`SimProbe` 静态校验器、Berkeley `Roofline` `<svg>` 与 `Kanata v0004` |
| **`simcore-fuzz`** | `lib.rs`, `generator.rs`, `runner.rs` | `SplitMix64` 受约束随机指令序列生成（覆盖边界寄存器极值、RVA23 `B/Zicond`、RVC 与对齐访存/原子指令）及快慢路径锁步差分 Fuzz |
| **`simcore-cli`** | `lib.rs`, `main.rs`, `cli.rs`, `labs.rs`, `session.rs`, `server.rs`, `tui.rs`, `gdb.rs`, `bench.rs`, `json.rs` | 11 阶实验 `91,570` 次 `DiffTest` 提交零偏差、18 端点 HTTP 服务、`simcore tui` 终端座舱、`simcore fuzz`、GDB RSP (`$bs`/`$bc`) 与 6 项基准套件 |
