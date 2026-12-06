# SimCore — 面向操作系统教学与全栈系统剖析的多核 RISC-V 全系统模拟器及编译调试平台

> **2026 全国大学生计算机系统能力大赛 · 操作系统设计赛（华东区域赛）— OS应用开发赛道**

---

## 参赛作品元数据与合规声明

| 项目属性 | 详细信息 |
| :--- | :--- |
| **参赛高校** | 复旦大学 |
| **赛队名称** | `SimCore` |
| **队伍 ID** | `T2026102469913154` |
| **参赛赛道与方向** | 操作系统应用开发赛道 — 方向（1）：系统模拟器工具（基于 openEuler 等开源操作系统） |
| **源代码开源协议** | `MulanPSL-2.0 / Apache-2.0`（详见 [`LICENSE`](LICENSE)） |
| **文档开源协议** | `CC-BY-SA 4.0`（详见 [`LICENSE-DOCS`](LICENSE-DOCS)） |
| **自主研发与安全声明** | **100% 自主研发，零外部第三方库依赖（10 个 Rust Crate 仅依赖标准库 `std`），全仓启用 `#![forbid(unsafe_code)]`** |
| **官方赛事仓库** | `https://gitlab.eduxiji.net/T2026102469913154/project3331747-425893.git` |

---

## 目录导航

- [一、项目背景、定位与工程取舍边界](#一项目背景定位与工程取舍边界)
- [二、系统总体架构（10 Crates + Studio/TUI + 11 Labs + SimOS）](#二系统总体架构10-crates--studiotui--11-labs--simos)
- [三、主要技术实现（编译 × 体系结构 × OS 三维协同）](#三主要技术实现编译--体系结构--os-三维协同)
- [四、演示视频与在线展示](#四演示视频与在线展示)
- [五、快速上手指南（openEuler / Linux / Windows）](#五快速上手指南openeuler--linux--windows)
- [六、十一阶递进式实验与 SimOS 微内核总览](#六十一阶递进式实验与-simos-微内核总览)
- [七、仓库目录结构与文档导航](#七仓库目录结构与文档导航)

---

## 一、项目背景、定位与工程取舍边界

在高校系统能力贯通式教学（编译原理、计算机体系结构、操作系统）与底层内核实验开发中，现有模拟工具往往在不同维度各有侧重：**QEMU** 通过动态二进制翻译（TCG）高速运行客户机内核，但不暴露流水线冒险、乱序重命名、缓存一致性与硬件页表遍历细节；**Ripes** 提供了直观的单发射五级流水线界面，但仅面向单核用户态指令集，不包含 M/S/U 特权级、Sv39/Sv48 虚拟内存、缺页异常与多核 SMP 同步机制；**gem5** 与 RTL 仿真环境微架构建模细致，但构建耗时长、依赖较重，较难在课堂实验与远程云主机中提供轻量级交互反馈。

围绕上述教学与实验剖析需求，复旦大学 `SimCore` 团队基于 **openEuler 24.03 LTS** 研发了 **SimCore**——一套基于纯安全 Rust（`#![forbid(unsafe_code)]`）、零第三方运行时依赖的多核 RISC-V 全系统白盒模拟器与编译调试平台。系统完整实现了 **RV64IMAC + 完整 `B` 扩展（`Zba` + `Zbb` + `Zbs`）+ `Zicond` + `Sstc` + `Sv39/Sv48` + 16 项硬件 PMP**。在耦合式 `SoftTLB (uITLB/uDTLB)` 与宏指令融合超循环驱动下，平台在保持 **11 阶教学实验 `91,570` 次 `DiffTest` 锁步提交零偏差** 及差分模糊测试通过的前提下，在双核 Intel Xeon Platinum 8259CL @ 2.50GHz Linux 主机上实测达到 **Sv39 分页模式 `159.30 MIPS`（`22.51x` 加速）** 与 **裸机模式 `167.49 MIPS`（`18.75x` 加速）** 的模拟吞吐率（并在 `openEuler 24.03 LTS` 容器内实测达到 `124.88–131.79 MIPS`）。

| 评估维度 | QEMU (`TCG`) | Spike (`riscv-isa-sim`) | gem5 (`O3` / `Ruby`) | Ripes | **SimCore（本项目）** |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **工程实现与依赖** | C（依赖 GLib 等多库） | C++（依赖外部构建链） | C++/Python 混合工程 | C++（依赖 Qt6 图形栈） | **纯 Safe Rust 2021（10 个 Crate 零第三方依赖）** |
| **ISA 与 RVA23 扩展** | RV64GC + RVA23（TCG 封装） | 官方标准参考实现 | 逐步跟进（构建较慢） | 仅基础 RV32/64IM | **RV64IMAC + `B (Zba/Zbb/Zbs)` + `Zicond` + `Sstc` + 16-PMP** |
| **多核与虚存内省** | SMP + Sv39/48（无图形透视） | 多核 Sv39/48（命令行） | 多核 Sv39/48（启动慢） | 单核用户态，无 MMU | **1..8 核 SMP + `SimSBI` + `Sv39/Sv48` 页表无损重构 + CoW 实验** |
| **模拟快路径吞吐率** | JIT 高吞吐（无微架构统计） | 解释执行 + 轻量译码缓存 | 离散事件周期模拟（KIPS 级） | 图形步进执行 | **SoftTLB + 宏指令融合超循环：`159.30–167.49 MIPS` (`22.51x`)** |
| **内置编译工具链** | 无（需外部 GCC/LLVM） | 无（需外部 GCC/LLVM） | 无（需外部交叉工具链） | 基础用户态汇编器 | **内置 `SysC` (`-O0..-O3` CSE/无分支选择) + 双遍汇编 + ELF64** |
| **流水线与前沿微架构** | 无原生时序与预测模型 | 仅基础单核缓存计数 | O3 + LTAGE + Ruby | 单发射 5 级 + 简单预测 | **5 级 / 2 发射 / `4-Wide OoO (ROB/PRF/LSQ)` + `TAGE` + `RPT` + `MESI`** |
| **锁步验证与动态探针** | 无内置锁步；插件需编译 `.so` | 常作被动参考端 | Python Probe 耦合较深 | 无锁步验证与系统探针 | **香山风格 `DiffTest` + `simcore-fuzz` + 类 eBPF 探针 `SimProbe`** |
| **逆向调试与多端交互** | 录制重放配置复杂，无火焰图 | 无逆向调试与火焰图 | 无时间旅行与原生火焰图 | 桌面 GUI（无 SSH TUI） | **4KB 脏页 `Time-Travel` (`743.2x`) + 火焰图 + `Roofline` + Web/`TUI`/GDB** |

### 设计范围与工程取舍边界

为保证代码库保持在高校本科教学可通读、可离线构建的合理边界内，项目做出以下明确的工程取舍：
- **零外部依赖取舍**：选用纯 `std` 标准库是为了保证 openEuler RPM/容器断网环境一键编译及代码透明可读；相应代价是内置 HTTP/1.1 服务、ELF64 加载器与 ANSI TUI 仅针对教学调试所需的标准子集实现，不追求替代通用生产级 Web 服务器或动态链接器。
- **指令集与时序建模边界**：当前聚焦操作系统内核与系统编程核心整数/特权指令集（`RV64IMAC + B + Zicond + Priv`），暂未纳入单双精度浮点扩展（`F/D`）与向量扩展（`V`）；`4-Wide OoO` 引擎基于退休指令与访存地址流驱动重命名、ROB 与 LSQ 时序估算，定位为教学瓶颈对照分析工具而非门级 RTL 硬件验证替代品。

---

## 二、系统总体架构（10 Crates + Studio/TUI + 11 Labs + SimOS）

SimCore 采用有向无环图（DAG）分层组织，包含 **10 个纯标准库 Rust Crate**、**离线自包含 Web 工作台 `SimCore Studio` (`web/`)**、**无头 SSH 终端座舱 `simcore tui`**、**十一阶递进式实验 (`labs/lab1..lab11`)**、**`SimOS v1.0` 微内核示范套件 (`simos/`)** 及 **openEuler 打包工程 (`packaging/openeuler/`)**：

```mermaid
flowchart TB
    subgraph STUDIO_TOOLS["交互界面、SSH 终端座舱与标准剖析工具层"]
        WEB["SimCore Studio 浏览器工作台 (web/index.html + style.css + app.js)"]
        TUI["openEuler 无头 SSH 多窗格终端座舱 (simcore tui ANSI Cockpit)"]
        GDB["GDB 远程调试客户端 (gdb-multiarch / VS Code Native Debug)"]
        VIZ["标准剖析输出 (SVG FlameGraph / Berkeley Roofline SVG / Perfetto / Konata v0004)"]
    end

    subgraph GATEWAY["统一命令门户、协同会话与模糊验证层 (simcore-cli + simcore-fuzz)"]
        CLI["simcore 统一入口 (run / cc / asm / disasm / lab / fuzz / bench / tui / gdb / serve)"]
        FUZZ["simcore-fuzz (SplitMix64 随机指令生成与快慢路径差分 Fuzz 验证)"]
        REST["标准库 HTTP/1.1 服务 (18 个 /api/* JSON 与 SVG 导出端点)"]
        RSP["GDB Remote Serial Protocol 服务端 (:1234 正向与 bs/bc 逆向调试)"]
    end

    subgraph COMPILER_ASM["自研 RVA23 优化编译与二进制工具链层"]
        SYSC["simcore-compiler (SysC 前端 / TAC IR / -O0..-O3 CSE + Zba/Zbb/Zbs/Zicond 生成)"]
        ASM["simcore-asm (双遍 RV64IMAC+B+Zicond 汇编器 / 重定位 / 双向 ELF64 符号解析)"]
    end

    subgraph CORE_EXEC["多核全系统执行引擎层 (crates/simcore-core)"]
        SMP["1..8 Hart SMP | M/S/U + Sstc 直通定时器 | 16项硬件 PMP | SimSBI v1.0 固件"]
        FAST["Sv39/Sv48 硬件 PTW 与无损页表重构 | Coupled SoftTLB + 宏指令融合超循环"]
    end

    subgraph MICROARCH_OBS["乱序超标量建模、微架构子系统与时间旅行剖析层"]
        PIPE["simcore-pipeline (5级顺序 / 2发射超标量 / 4-Wide OoO ROB+PRF+LSQ+STLF | SMP MESI)"]
        FRONT["simcore-frontier (Seznec TAGE | Chen&Baer RPT | DiffTest | SimProbe VM | Roofline | Kanata)"]
        TRACE["simcore-trace (4KB 脏页增量 Time-Travel 逆向回退 | SVG 火焰图 | Perfetto JSON | 故障注入)"]
    end

    subgraph HW_ISA["硬件外设总线与指令集规范基座层"]
        HW["simcore-hw (SystemBus | DRAM | CLINT | PLIC | UART | VirtIO-Blk/RNG | Goldfish RTC | PMP | DTB)"]
        ISA["simcore-isa (RV64IMAC + B(Zba/Zbb/Zbs) + Zicond + RVC 16位归一化 + CSR/Trap)"]
    end

    WORKLOADS["十一阶递进实验 (labs/lab1..lab11) 与 SimOS v1.0 微内核套件 (simos/)"]

    WEB <-->|"REST JSON / SVG"| REST
    TUI --> CLI
    GDB <-->|"TCP RSP"| RSP
    CLI --> REST
    CLI --> RSP
    CLI --> FUZZ
    CLI --> SYSC
    CLI --> ASM
    CLI --> SMP
    CLI --> PIPE
    CLI --> FRONT
    CLI --> TRACE
    CLI --> WORKLOADS
    CLI --> VIZ
    FUZZ --> SMP
    FUZZ --> FRONT
    SMP --> FAST
    FAST --> HW
    SMP --> ISA
    ASM --> ISA
    HW --> ISA
```

### 十大核心 Rust Crate 工程职责一览

| 序号 | Crate 名称与路径 | 核心技术实现 | 外部依赖 | 安全约束 |
| :---: | :--- | :--- | :---: | :---: |
| 1 | [`crates/simcore-isa`](crates/simcore-isa) | RV64IMAC + **完整 `B` 扩展（`Zba` 8 + `Zbb` 24 + `Zbs` 8 = 40 条）+ `Zicond`（2 条）** + `SATP_MODE_SV39/SV48` + Priv AST、16 位 RVC 展开、编解码与反汇编器 | `0` | `#![forbid(unsafe_code)]` |
| 2 | [`crates/simcore-hw`](crates/simcore-hw) | QEMU `virt` 兼容总线、`Dram`、`Clint`、`Plic`、`Uart16550`、`VirtioBlk`、**`VirtioRng` (`0x1000_2000`, IRQ 2)**、**`GoldfishRtc` (`0x0010_1000`, IRQ 11)**、16 项 `PmpUnit`、Cache/TLB 剖析器与 FDT `.dtb` 生成器 | `0` | `#![forbid(unsafe_code)]` |
| 3 | [`crates/simcore-asm`](crates/simcore-asm) | 双遍 RV64IMAC + B + Zicond 汇编器（支持 42 条 RVA23 助记符、`stimecmp`/`menvcfg`、任意 64 位 `li`、`%hi/%lo/%pcrel`、局部标号 `1b/1f`）、双向 `ELF64` 构建解析器与内置实验目录 | `0` | `#![forbid(unsafe_code)]` |
| 4 | [`crates/simcore-compiler`](crates/simcore-compiler) | `SysC` 系统级 C 子集编译器：支持指针缩放、自然对齐结构体、OS 原语及 **`-O0..-O3 (RVA23)` 四级优化**（局部 `CSE`、`Zba` 变址寻址、`Zicond` 无分支条件转换、`Zbb/Zbs` 位操作与 `t6` 前向活性窥孔） | `0` | `#![forbid(unsafe_code)]` |
| 5 | [`crates/simcore-core`](crates/simcore-core) | `1..8` 核 SMP 执行引擎、`SimSBI`、`Sstc` 零陷入监管态定时器、16 项 PMP、**`Sv39` 三级与 `Sv48` 四级硬件页表遍历**与无损重构、耦合式 `SoftTLB` + 宏指令融合超循环（`159.30–167.49 MIPS`） | `0` | `#![forbid(unsafe_code)]` |
| 6 | [`crates/simcore-pipeline`](crates/simcore-pipeline) | 三档微架构时序引擎：**5 级顺序**、**2 发射超标量** 与 **4 发射乱序超标量 `OooCoreSim` (`ROB=64, PRF=96, IQ=32, LSQ=16` + `STLF` 转发)**、5 类分支预测器+BTB+RAS、多核 `SMP MESI` 伪共享分析 | `0` | `#![forbid(unsafe_code)]` |
| 7 | [`crates/simcore-trace`](crates/simcore-trace) | 基于 4KB 稀疏脏页写时差分的 `TimeTravelLog`（`743.2x` 空间压缩比，低延迟 `step_back` / `reverse_to_last_trap`）、影子调用栈 `SVG FlameGraph`、`Perfetto JSON` 导出器与硬件 `FaultInjector` | `0` | `#![forbid(unsafe_code)]` |
| 8 | [`crates/simcore-frontier`](crates/simcore-frontier) | Seznec `TAGE` 预测器 (`L=[4,12,32,96]`)、Chen & Baer 四状态 `RPT` 预取器（影子缓存污染率量化）、香山风格 `DiffTestEngine`、类 eBPF 探针 `SimProbeVm`、**Berkeley 双对数 `Roofline` `<svg>` 分析器**、`Kanata v0004` | `0` | `#![forbid(unsafe_code)]` |
| 9 | [`crates/simcore-fuzz`](crates/simcore-fuzz) | 受 `RISCV-DV` 启发的受约束随机差分模糊测试器：基于 `SplitMix64` 生成覆盖 RVA23 `B/Zicond`、16 位 RVC 与对齐访存/原子操作的指令序列，自动执行快慢路径锁步验证 | `0` | `#![forbid(unsafe_code)]` |
| 10 | [`crates/simcore-cli`](crates/simcore-cli) | 统一协同会话 `Session`、CLI 入口（`run/cc/asm/disasm/lab/fuzz/bench/tui/gdb/serve`）、**openEuler `simcore tui` 终端多窗格调试座舱**、18 端点 HTTP 服务与支持逆向执行的 `GDB RSP` 桩 | `0` | `#![forbid(unsafe_code)]` |

---

## 三、主要技术实现（编译 × 体系结构 × OS 三维协同）

### 1. 编译技术维：`SysC -O3 (RVA23)` 多遍优化编译器与双向 `ELF64` 工具链
- **面向裸机与内核的系统语言 `SysC`**：支持强类型指针步长自动缩放、自然对齐 `struct`、全局数组，以及 `mmio_*`、`csr_*`、`ecall`、`asm(...)` 与 `Zbb/Zbs` 单比特位操作原语（`bset/bclr/binv/bext`），降低跨平台交叉编译环境配置成本。
- **四级可对照优化流水线（`-O0 / -O1 / -O2 / -O3 RVA23`）**：在 `-O2` 跨块常量传播、乘除强度削减、死代码消除与带 `t6` 前向活性检查的窥孔优化基础上，`-O3` 引入基本块公共子表达式消除（CSE）、`Zba` 单周期变址加法（`sh1add/sh2add/sh3add`）、`Zicond` 无分支条件选择（`czero.eqz + czero.nez + or`）与 `Zbb/Zbs` 代码生成，在 `Lab 8` 上减少 **`18.6%` TAC IR、`29.0%` `.text` 机器码体积（`-27.9%` 汇编行数）与 `27.5%` 执行周期**。

### 2. 计算机体系结构维：4 发射乱序 `OoO`、宏指令融合快路径、`TAGE`/`RPT` 与 `Roofline`
- **5 级顺序、2 发射超标量与 `4-Wide OoO` 三向对比**：`OooCoreSim` 建模 96 项物理寄存器重命名（PRF，消除 `WAR/WAW` 假相关）、64 项顺序退休 ROB、32 项发射队列（IQ）及带存储到加载旁路转发（STLF）的 16 项 LSQ，在 `Lab 8 -O3` 负载上实测达到 **`2.721` IPC（相对 5 级流水线 `3.26x` 加速）**。
- **耦合式 `SoftTLB` + 宏指令融合超循环**：`simcore-core` 将经过权限、PMP 与 `A/D` 位校验的 `uITLB`/`uDTLB` 快表与基本块内惯用指令对融合（`LiConst`、`AuipcAddi`、`ShiftLeftAdd`、`AddiBranchZero`）结合，在 Linux 宿主机 Sv39 三级分页下达到 **`159.30 MIPS`（`22.51x` 加速）**（openEuler 24.03 容器达 **`124.88 MIPS` / `17.00x`**），并通过 `DiffTest` 与 `simcore fuzz` 双重锁步校验保持状态一致。
- **微架构预测/预取与 Berkeley `Roofline` 分析**：内置 Seznec **TAGE**（`97.78%` 准确率、`4.60` MPKI）、Chen & Baer **四状态 RPT 步长预取器**（`98.86%` 准确率、`97.75%` 覆盖率、`0.38%` 污染率）、多核 **SMP MESI** 侦听一致性，以及双对数坐标系 **L1/L2/DRAM 多级带宽屋顶 `Roofline` `<svg>` 瓶颈归因器**。

### 3. 操作系统原理与系统剖析维：`Sv39/Sv48 + Sstc + CoW`、`Time-Travel`、`SimProbe` 与 `TUI`
- **全栈内核硬件建模**：覆盖 `1..8` 核 SMP、`SimSBI v1.0`、RVA23 `Sstc`（S 态直写 `stimecmp` 零 M 态陷入定时器）、16 项硬件 PMP、`Goldfish RTC`、`VirtIO-Blk/RNG`、**`Sv39` 三级与 `Sv48` 四级硬件页表遍历与无副作用区间合并重构**，配套按需调页与写时复制（CoW）实验及 `SimOS v1.0` 微内核示范套件。
- **743.2 倍压缩比 `Time-Travel` 逆向调试 + `SimProbe` + 多端交互**：4KB 稀疏脏页写时差分快照节省 **`99.87%`** 内存；类 eBPF 探针虚拟机 `SimProbeVm` 通过加载期静态栈深与无环检查保证有界终止；同时支持浏览器 **`SimCore Studio`**、openEuler 纯 SSH 终端多窗格座舱 **`simcore tui`** 与 **`GDB RSP` (`bs`/`bc`)**。

---

## 四、演示视频与在线展示

依据《2026 全国大学生计算机系统能力大赛操作系统设计赛华东区域赛技术方案》第 3.2.1 节要求，本赛队提供实机录制的系统功能与教学实验演示视频：

| 资源项 | 访问链接与说明 |
| :--- | :--- |
| **赛事官方仓库主页与发行附件** | [https://gitlab.eduxiji.net/T2026102469913154/project3331747-425893](https://gitlab.eduxiji.net/T2026102469913154/project3331747-425893)（赛事平台提交包同步附带 MP4 演示视频） |
| **演示视频链接（仓库 Release 与在线播放入口）** | [SimCore 全栈系统模拟器实机演示视频入口](https://gitlab.eduxiji.net/T2026102469913154/project3331747-425893/-/releases) |
| **复现命令与分步演示指南** | 详见 [`docs/demo-guide.md`](docs/demo-guide.md) 与 [`presentation/`](presentation/) |

### 演示视频章节时间轴概览

| 章节序号 | 时间区间 | 演示主题 | 核心展示内容 |
| :---: | :---: | :--- | :--- |
| **第 1 章** | `00:00 - 01:30` | 赛题背景与 10-Crate 架构总览 | 展示纯 Safe Rust 零第三方依赖结构、`#![forbid(unsafe_code)]` 与工程取舍设计 |
| **第 2 章** | `01:30 - 03:30` | openEuler 离线构建、十一阶 `DiffTest` 与差分 `Fuzz` | 演示 `11/11` 实验 `91,570` 次锁步零偏差通过、`simcore fuzz` 与 `159.30–167.49 MIPS` 基准 |
| **第 3 章** | `03:30 - 05:30` | `SimCore Studio` 与 `SysC -O0` vs `-O3 (RVA23)` 对比 | 在浏览器对比 `-O0` 与 `-O3` 编译 `Lab 8`，检视 `CSE`、`Zba/Zbb/Zbs/Zicond` 代码生成与周期缩减 |
| **第 4 章** | `05:30 - 07:15` | `Sv39/Sv48` 高半核、`Sstc` 时钟与 `CoW` 缺页恢复 | 演示 `Lab 3`、`Lab 9` 零 M 陷入定时、`Lab 10` 写时复制分裂及 `Lab 11` 四级 `Sv48 + VirtIO-RNG` |
| **第 5 章** | `07:15 - 09:00` | 4KB 脏页 `Time-Travel` 逆向调试、`simcore tui` 与 `GDB` | 演示 Web 回退至异常现场、openEuler SSH 无头多窗格 `simcore tui` 逆向单步与 GDB `reverse-stepi` |
| **第 6 章** | `09:00 - 10:45` | `4-Wide OoO`、Seznec `TAGE`、Chen & Baer `RPT` 与 `MESI` | 展示 `ROB/PRF/LSQ STLF` 统计、TAGE MPKI、RPT 污染率与双核自旋锁 MESI 状态矩阵 |
| **第 7 章** | `10:45 - 12:00` | 同屏 `SVG 火焰图 + Berkeley Roofline` 与 `SimOS` 运行 | 浏览器双图同屏查看热点火焰图与 `Roofline` 图谱，运行 `simos/` 微内核并导出 `Kanata v0004` 轨迹 |

---

## 五、快速上手指南（openEuler / Linux / Windows）

SimCore 全仓无第三方 Crate 依赖，仅需系统安装标准 Rust 工具链（`rustc >= 1.70`、`cargo`）即可在离线环境下编译运行。

### 1. 在 openEuler 22.03 / 24.03 LTS 上构建、TUI 调试与打包

```bash
# 1) 安装 openEuler 官方源原生 Rust 工具链与 perf 剖析工具并离线构建测试
./packaging/openeuler/install_openeuler.sh deps
./packaging/openeuler/install_openeuler.sh build

# 2) 在无图形界面的 openEuler SSH 终端启动多窗格交互座舱 (支持时间旅行倒退 b / trap)
./target/release/simcore tui lab11_sv48_virtio_rng

# 3) （可选）构建标准 openEuler RPM 软件包或运行 Linux perf 宿主—客户机双层协同剖析
./packaging/openeuler/install_openeuler.sh rpm
./packaging/openeuler/install_openeuler.sh perf-bench
```

### 2. 跨平台通用构建与核心 CLI 命令速览（Linux / macOS / Windows PowerShell）

```bash
# 编译全工作空间 Release 可执行程序
cargo build --workspace --release

# 1) 运行全部 11 个跨学科实验，并开启香山风格 DiffTest 逐提交黄金锁步验证
./target/release/simcore lab --verify-all --difftest

# 2) 运行受约束随机指令流差分模糊测试 (覆盖 RV64IMAC + B + Zicond + RVC)
./target/release/simcore fuzz --cases 200 --steps 1000

# 3) 启动 SimCore Studio 浏览器工作台（默认监听 http://127.0.0.1:8080，零外部 CDN）
./target/release/simcore serve --addr 127.0.0.1:8080 --lab lab10_cow_demand_paging

# 4) 使用 SysC 编译器以 -O3 (RVA23) 优化编译内核，导出 TAC IR、RV64 汇编与 ELF64
./target/release/simcore cc labs/lab8_sysc_shell/kernel.sc -O3 -o lab8_o3.elf --emit-ir --emit-asm

# 5) 启用 4-Wide 乱序超标量模型运行实验，导出 SVG 火焰图、Berkeley Roofline、Perfetto 与 Konata 轨迹
./target/release/simcore run labs/lab7_branch_locality/kernel.S --pipeline ooo --difftest \
    --flamegraph lab7_flame.svg --roofline lab7_roofline.svg --perfetto lab7.json --kanata lab7.kanata

# 6) 启动支持时间旅行逆向调试 (bs / bc) 的 GDB Remote Serial Protocol 服务器
./target/release/simcore gdb lab4_preempt_sched --port 1234

# 7) 运行六项微架构与模拟吞吐率定量基准评测
./target/release/simcore bench --markdown bench_summary.md --json bench_summary.json
```

---

## 六、十一阶递进式实验与 SimOS 微内核总览

围绕操作系统、计算机体系结构与编译原理协同教学需求，项目提供 **11 阶自包含递进式实验 (`labs/lab1..lab11`)** 与独立综合工程 **[`SimOS v1.0`](simos/README.md)**（详细指导见 [`docs/teaching-guide.md`](docs/teaching-guide.md)）：

| 阶次 | 实验标识 (`labs/*`) | 实验名称 | 融合知识域 | 实测周期与自动验证标准（`simcore lab --verify-all --difftest`） |
| :---: | :--- | :--- | :--- | :--- |
| **Lab 1** | [`lab1_hello_uart`](labs/lab1_hello_uart) | 裸机启动与 NS16550A 串口驱动 | 体系结构 / 设备驱动 | `2,265` cyc：轮询 `0x1000_0000` LSR/THR 输出通关标识并经 `SimSBI SRST` 关机 |
| **Lab 2** | [`lab2_trap_timer`](labs/lab2_trap_timer) | M/S 特权级委托与 CLINT 时钟中断 | 特权架构 / 中断机制 | `5,211` cyc：配置 `medeleg`/`mideleg`，响应 3 次时钟中断与跨特权级 `ecall` |
| **Lab 3** | [`lab3_sv39_paging`](labs/lab3_sv39_paging) | Sv39 三级页表构建与高半核虚存激活 | 虚拟内存 / MMU | `3,235` cyc：建立恒等映射与 `0xFFFF_FFC0_8000_0000` 高半核别名并跨高虚址跳转 |
| **Lab 4** | [`lab4_preempt_sched`](labs/lab4_preempt_sched) | SimOS 多任务进程调度器与系统调用 | 操作系统内核 / 调度 | `7,343` cyc：维护 3 个并发 U 态任务 PCB 与 TrapFrame，完成抢占式时间片轮转 |
| **Lab 5** | [`lab5_virtio_blk`](labs/lab5_virtio_blk) | VirtIO-MMIO v2 块设备驱动与描述符链 DMA | 存储子系统 / VirtIO | `12,358` cyc：配置 Split Virtqueue 三段式描述符链扇区读写与逐字节校验和比对 |
| **Lab 6** | [`lab6_smp_spinlock`](labs/lab6_smp_spinlock) | 双核 SMP 协同唤醒与 RV64A 原子自旋锁 | 多核 OS × 一致性 | `2,946` cyc (`4,170` instret)：双核竞争 `amoswap.w.aq/rl` 锁累加至 `200` |
| **Lab 7** | [`lab7_branch_locality`](labs/lab7_branch_locality) | 分支可预测性与缓存步长局部性微架构剖析 | 微架构 / 性能剖析 | `16,967` cyc：对比 LFSR 分支与 Stride-64B 访存下的 `TAGE` MPKI、`RPT` 与 `Roofline` |
| **Lab 8** | [`lab8_sysc_shell`](labs/lab8_sysc_shell) | SysC 优化编译器内核诊断终端与编译剖析 | 编译技术 × OS 内核 | `18,215` cyc：用 `SysC` 结构体/指针/CSR 原语编写诊断内核，对比 `-O0..-O3` 优化效果 |
| **Lab 9** | [`lab9_rva23_sstc`](labs/lab9_rva23_sstc) | RVA23 位操作/条件选择扩展与 Sstc 零陷入定时器 | 现代 RVA23 × 特权时钟 | `7,400` cyc：验证 `Zba/Zbb/Zicond` 运算，S 态直写 `stimecmp` 完成 3 次中断且 M 陷入 `= 0` |
| **Lab 10** | [`lab10_cow_demand_paging`](labs/lab10_cow_demand_paging) | Sv39 按需调页与写时复制 (CoW) 缺页异常恢复 | 高级 OS 虚存管理 | `10,579` cyc：捕获 `LoadPageFault(13)` 惰性分配零页 + `StorePageFault(15)` 写时复制分裂私有页 |
| **Lab 11** | [`lab11_sv48_virtio_rng`](labs/lab11_sv48_virtio_rng) | Sv48 四级页表虚存、Zbs 位图分配与 VirtIO-RNG 熵源 | 服务器级虚存 / 硬件熵源 | `3,827` cyc：`Zbs` 单比特页框位图管理 + `Sv48 (MODE=9)` `0xFFFF_8000_8000_0000` 跳转 + `VirtIO-RNG` 采样 |

---

## 七、仓库目录结构与文档导航

### 1. 工程目录拓扑

```text
simcore/
├── Cargo.toml                           # 10-Crate Cargo Workspace 清单（零外部依赖，Release LTO）
├── Makefile                             # openEuler / Linux 常用构建、实验验证、基准与校验快捷入口
├── .gitlab-ci.yml                       # GitLab CI 四阶段流水线（合规检查 / 单测 / 11-Lab DiffTest / 基准）
├── OUTLINE.md                           # 赛题分析、三维协同设计、工程取舍边界与总体大纲
├── README.md                            # 项目主页、架构总览、演示视频链接与快速上手说明
├── LICENSE                              # 源代码开源许可证 (MulanPSL-2.0 / Apache-2.0)
├── LICENSE-DOCS                         # 文档开源许可证 (CC-BY-SA 4.0)
├── crates/
│   ├── simcore-isa/                     # [Crate 1] RV64IMAC + B(Zba/Zbb/Zbs) + Zicond + RVC + CSR/Trap 规范
│   ├── simcore-hw/                      # [Crate 2] QEMU-virt 总线、DRAM、CLINT、PLIC、UART、VirtIO-Blk/RNG、RTC、PMP、DTB
│   ├── simcore-asm/                     # [Crate 3] 双遍 RV64IMAC+RVA23 汇编器、重定位与双向 ELF64 符号工具链
│   ├── simcore-compiler/                # [Crate 4] SysC 编译器、TAC IR 与 -O0..-O3 (CSE + Zba/Zbb/Zbs/Zicond + 窥孔)
│   ├── simcore-core/                    # [Crate 5] 1..8 核 SMP、SimSBI、Sstc、PMP、Sv39/Sv48 与 SoftTLB+宏指令融合超循环
│   ├── simcore-pipeline/                # [Crate 6] 5级 / 2发射 / 4-Wide OoO (ROB/PRF/LSQ/STLF) 与多核 SMP MESI 一致性
│   ├── simcore-trace/                   # [Crate 7] 4KB 脏页增量 Time-Travel 逆向调试、SVG 火焰图、Perfetto、故障注入
│   ├── simcore-frontier/                # [Crate 8] Seznec TAGE、Chen&Baer RPT、DiffTest、SimProbe VM、Berkeley Roofline、Kanata
│   ├── simcore-fuzz/                    # [Crate 9] SplitMix64 受约束随机指令流生成器与快慢路径差分 Fuzz 引擎
│   └── simcore-cli/                     # [Crate 10] 协同 Session、CLI、simcore tui 终端座舱、18 端点 HTTP 服务与 GDB RSP 桩
├── web/                                 # 零外部 CDN 离线自包含 SimCore Studio 可视化工作台 (支持 Sv39/Sv48、-O3、OoO、Roofline)
├── labs/                                # 十一阶递进式教学实验套件 (lab1_hello_uart .. lab11_sv48_virtio_rng)
├── simos/                               # SimOS v1.0 微内核 (kernel/simos_v1.S)、3 个 SysC 应用与 SimFS 磁盘工具
├── scripts/                             # 仓库合规、零外部依赖、链接与 Mermaid 自动化校验脚本 (verify_contest_ready.py)
├── packaging/openeuler/                 # openEuler 24.03 LTS RPM Spec、多阶段容器、perf 协同脚本与基准运行器
├── presentation/                        # 区域赛离线演示幻灯片、演讲逐字稿与评委技术问答参考卡片
└── docs/                                # 架构详细设计、前沿理论、十一阶实验指导、基准评测、openEuler 适配与开发记录
```

### 2. 核心技术文档导航矩阵

| 文档路径 | 文档定位与主要内容 | 对应评审维度 |
| :--- | :--- | :---: |
| [`OUTLINE.md`](OUTLINE.md) | 赛题需求拆解、工程取舍边界、十大模块职责与评分标准对标大纲 | 总体方案（30%） |
| [`docs/design.md`](docs/design.md) | **系统详细设计说明书**：物理内存与 RTC/RNG/PMP 映射、RV64IMAC+B+Zicond 不变量、SimSBI 与 Sstc、Sv39/Sv48 内省、SoftTLB+宏指令融合超循环、4-Wide OoO、TAGE/RPT/Roofline、SysC `-O3`、Time-Travel、DiffTest/Fuzz、SimProbe 及 HTTP/TUI/GDB 协议 | 设计文档（30%） |
| [`docs/frontier-research.md`](docs/frontier-research.md) | **微架构与非侵入式观测专题报告**：RVA23 扩展、4-Wide OoO 与宏操作融合、Berkeley Roofline 双对数模型、Seznec TAGE、Chen & Baer RPT、香山 DiffTest 与 eBPF/Kanata 文献综述 | 技术深度（30%） |
| [`docs/teaching-guide.md`](docs/teaching-guide.md) | **十一阶实验教学指导手册**：传统实验痛点分析、Lab 1–Lab 11（含 RVA23/`Sstc`、`CoW` 缺页恢复与 `Sv48 + VirtIO-RNG`）分步原理、Studio/TUI 观测方法、排障指南与自动评分标准 | 操作系统教学（10%） |
| [`docs/comparison-and-benchmarks.md`](docs/comparison-and-benchmarks.md) | **横向对比与实测性能基准报告**：Linux `159.30–167.49 MIPS`（openEuler 容器 `124.88–131.79 MIPS`）快路径、`4-Wide OoO` (`2.721` IPC, `3.26x`)、TAGE MPKI、SysC `-O3` (`-27.5%` 周期)、RPT/MESI、`743.2x` 快照压缩及 11 阶实验 `91,570` 次锁步 + `200×1000` 差分 Fuzz 实测数据 | 代码与设计（60%） |
| [`docs/openeuler-adaptation.md`](docs/openeuler-adaptation.md) | **openEuler 24.03 LTS 适配与部署指南**：`--offline` 离线构建、`simcore tui` 无头 SSH 终端座舱、标准 RPM Spec、多阶段容器、宿主机 `perf` 与客户机双层协同剖析及云实验室部署方案 | 开源生态适配 |
| [`docs/demo-guide.md`](docs/demo-guide.md) | **现场演示与答辩指南**：12 分钟实机演示流程、常用命令速查表与 10 道技术问答 | 现场演示+答辩（20%） |
| [`simos/README.md`](simos/README.md) | **SimOS v1.0 微内核与系统应用文档**：集成 PMP、Sv39、`Sstc`、RTC、系统调用与 `SimFS` 块文件系统的综合内核工程说明 | 综合系统实践 |
| [`docs/process/`](docs/process/) | 研发过程工程日志、联调边界缺陷定位修复记录与文档代码规范自检报告 | 软件工程规范（10%） |
