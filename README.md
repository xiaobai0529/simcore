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
| **自主研发与安全声明** | **100% 自主研发，零外部第三方库依赖（9 大 Rust Crate 仅依赖标准库 `std`），全仓强制启用 `#![forbid(unsafe_code)]`** |
| **官方赛事仓库** | `https://gitlab.eduxiji.net/T2026102469913154/project3331747-425893.git` |

---

## 目录导航

- [一、项目背景与核心定位](#一项目背景与核心定位)
- [二、系统总体架构（9 Crates + Studio/TUI + 10 Labs）](#二系统总体架构9-crates--studiotui--10-labs)
- [三、核心技术创新亮点（编译 × 体系结构 × OS 三维融合）](#三核心技术创新亮点编译--体系结构--os-三维融合)
- [四、演示视频与在线展示](#演示视频)
- [五、快速上手指南（openEuler / Linux / Windows）](#五快速上手指南openeuler--linux--windows)
- [六、十阶递进式实验体系总览](#六十阶递进式实验体系总览)
- [七、仓库目录结构与全套文档索引](#七仓库目录结构与全套文档索引)

---

## 一、项目背景与核心定位

在高校计算机系统能力贯通式培养（**编译原理 × 计算机体系结构 × 操作系统**）以及底层内核工程实践中，传统模拟与调试工具存在明显断层：**QEMU** 采用动态二进制翻译（TCG）高速运行客户机内核，但屏蔽了微架构流水线、乱序重命名、缓存一致性与硬件页表遍历过程，宛如“性能黑盒”；**Ripes** 提供直观的五级流水线可视化，却仅支持单核用户态教学，缺乏 M/S/U 特权级、Sv39 虚拟内存、按需调页/写时复制（CoW）、外设中断与多核 SMP 能力；**gem5** 与 RTL 验证环境构建沉重，难以实现课堂秒级交互反馈。

为此，复旦大学 `SimCore` 团队基于 **openEuler 24.03 LTS** 原生研发了 **SimCore**——一套 **100% 纯安全 Rust（`#![forbid(unsafe_code)]`）、零第三方外部依赖** 的多核 RISC-V（**RV64IMAC + RVA23 `Zba/Zbb/Zicond/Sstc` + Sv39 + 16-Entry PMP**）全系统白盒模拟器、优化交叉编译链与非侵入式全栈剖析平台。在耦合式 **SoftTLB (`uITLB`/`uDTLB`) + 宏操作融合超循环（Macro-Op Fused Superloop）** 驱动下，SimCore 在保持 **10 阶实验 `87,939` 次 `DiffTest` 锁步提交零偏差** 的前提下实现了高达 **`324.86 MIPS`（Sv39 分页模式，`17.30x` 加速）** 与 **`368.58 MIPS`（裸机模式，`16.41x` 加速）** 的仿真吞吐率！

| 评估维度 | QEMU (`TCG`) | Spike (`riscv-isa-sim`) | gem5 (`O3` / `Ruby`) | Ripes | **SimCore（本项目）** |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **工程实现与依赖** | C（百万行，依赖 GLib） | C++（依赖外部构建链） | C++/Python 混合巨型工程 | C++（重度依赖 Qt6） | **纯 Safe Rust 2021（9 大 Crate 零第三方依赖）** |
| **ISA 与现代 RVA23** | RV64GC + RVA23（黑盒） | 官方跟进最快（无 GUI） | 逐步跟进（构建极慢） | 仅基础 RV32/64IM | **RV64IMAC + RVA23 (`Zba/Zbb/Zicond/Sstc`) + 16-PMP** |
| **多核全系统与虚存** | SMP + Sv39/48（黑盒） | 多核 Sv39（无图形透视） | 多核 Sv39（启动缓慢） | 仅单核用户态，无 MMU | **1..8 核 SMP + `SimSBI` + `Sv39` 页表无损重构 + CoW 实验** |
| **仿真快路径吞吐率** | JIT 极快（无精确微架构） | 轻量译码缓存 | 离散事件极慢（KIPS 级） | 图形步进慢 | **SoftTLB + 宏操作融合超循环：`324.86–368.58 MIPS` (`17.30x`)** |
| **内置系统编译工具链** | 无（需外部 GCC/LLVM） | 无（需外部 GCC/LLVM） | 无（需外部交叉工具链） | 仅基础用户态汇编 | **自研 `SysC` (`-O0..-O3 RVA23` CSE/无分支转换) + 双遍汇编 + ELF64** |
| **流水线与前沿微架构** | 无流水线与预测/预取模型 | 仅基础单核缓存计数 | O3 + LTAGE + Ruby | 仅单发射 5 级 + 简单预测 | **5级 / 双发射 / `4-Wide OoO (ROB/PRF/LSQ)` + `TAGE` + `RPT` + `MESI`** |
| **锁步验证与动态探针** | 无内置锁步；插件需编译 `.so` | 常作被动参考端 | Python Probe 耦合深 | 无锁步验证与系统探针 | **香山风格 `DiffTest` 证书 + 类 eBPF 安全探针 `SimProbe`** |
| **逆向调试与多维剖析** | 录制重放繁琐，无火焰图 | 无逆向调试与火焰图 | 无时间旅行与原生火焰图 | 仅短步回退，无系统剖析 | **4KB 脏页 `Time-Travel` (`743.2x` 压缩) + 火焰图 + `Roofline` + `TUI`** |

---

## 二、系统总体架构（9 Crates + Studio/TUI + 10 Labs）

SimCore 采用严格有向无环图（DAG）分层架构，由 **9 个纯标准库 Rust Crate**、**离线自包含 Web 驾驶舱 `SimCore Studio` (`web/`)**、**无头终端座舱 `simcore tui`**、**十阶递进式跨学科实验套件 (`labs/lab1..lab10`)** 及 **openEuler 生产级打包套件 (`packaging/openeuler/`)** 组成：

```mermaid
flowchart TB
    subgraph STUDIO_TOOLS["交互式工作台、SSH 终端座舱与标准生态工具层"]
        WEB["SimCore Studio 浏览器工作台 (web/index.html + style.css + app.js)"]
        TUI["openEuler 无头 SSH 多窗格终端座舱 (simcore tui ANSI Cockpit)"]
        GDB["GDB 远程调试客户端 (gdb-multiarch / VS Code Native Debug)"]
        VIZ["标准剖析生态 (SVG FlameGraph / Berkeley Roofline SVG / Perfetto / Konata v0004)"]
    end

    subgraph GATEWAY["统一命令门户与协同仿真会话层 (crates/simcore-cli)"]
        CLI["simcore 统一入口 (run / cc / asm / disasm / lab / bench / tui / gdb / serve)"]
        REST["纯标准库 HTTP/1.1 服务 (18 个 /api/* JSON 与矢量图导出端点)"]
        RSP["GDB Remote Serial Protocol 服务端 (:1234 正向与 bs/bc 逆向调试)"]
    end

    subgraph COMPILER_ASM["自研 RVA23 优化编译与二进制工具链层"]
        SYSC["simcore-compiler (SysC 前端 / TAC IR / -O0..-O3 CSE + Zba/Zbb/Zicond 无分支生成)"]
        ASM["simcore-asm (双遍 RV64IMAC+RVA23 汇编器 / 宏展开重定位 / 双向 ELF64 符号解析)"]
    end

    subgraph CORE_EXEC["多核全系统高速执行引擎层 (crates/simcore-core)"]
        SMP["1..8 Hart SMP | M/S/U + Sstc 直通定时器 | 16项硬件 PMP | SimSBI v1.0 固件"]
        FAST["Sv39 硬件 PTW 与无损页表重构 | Coupled SoftTLB (uITLB/uDTLB) + 宏操作融合超循环"]
    end

    subgraph MICROARCH_OBS["乱序超标量仿真、前沿研究子系统与时间旅行剖析层"]
        PIPE["simcore-pipeline (5级顺序 / 2发射超标量 / 4-Wide OoO ROB+PRF+LSQ+STLF | SMP MESI)"]
        FRONT["simcore-frontier (Seznec TAGE | Chen&Baer RPT | DiffTest | SimProbe VM | Roofline | Kanata)"]
        TRACE["simcore-trace (4KB 脏页增量 Time-Travel 逆向回退 | SVG 火焰图 | Perfetto JSON | 故障注入)"]
    end

    subgraph HW_ISA["硬件外设总线与现代 RISC-V 指令集规范基座层"]
        HW["simcore-hw (SystemBus | DRAM | CLINT | PLIC | UART | VirtIO-Blk | Goldfish RTC | PMP | DTB)"]
        ISA["simcore-isa (RV64IMAC + RVA23 Zba/Zbb/Zicond + RVC 16位归一化 + CSR/Trap)"]
    end

    LABS["十阶递进式实验套件 (labs/lab1_hello_uart .. lab10_cow_demand_paging)"]

    WEB <-->|"REST JSON / SVG"| REST
    TUI --> CLI
    GDB <-->|"TCP RSP"| RSP
    CLI --> REST
    CLI --> RSP
    CLI --> SYSC
    CLI --> ASM
    CLI --> SMP
    CLI --> PIPE
    CLI --> FRONT
    CLI --> TRACE
    CLI --> LABS
    CLI --> VIZ
    SMP --> FAST
    FAST --> HW
    SMP --> ISA
    ASM --> ISA
    HW --> ISA
```

### 九大核心 Rust Crate 工程职责矩阵

| 序号 | Crate 名称与路径 | 核心技术实现 | 外部依赖 | 安全约束 |
| :---: | :--- | :--- | :---: | :---: |
| 1 | [`crates/simcore-isa`](crates/simcore-isa) | RV64IMAC + **RVA22/RVA23 (`Zba` 8 条、`Zbb` 24 条、`Zicond` 2 条)** + Zicsr + Zifencei + Priv 指令集 AST、16 位 RVC 透明归一化、编解码器、反汇编器与 `Sstc`/PMP CSR 规范 | `0` | `#![forbid(unsafe_code)]` |
| 2 | [`crates/simcore-hw`](crates/simcore-hw) | QEMU `virt` 兼容总线、`Dram`、`Clint`、`Plic`、`Uart16550`、`VirtioBlk`、**`GoldfishRtc` (`0x0010_1000`, IRQ 11)**、**16 项硬件 `PmpUnit` (`OFF/TOR/NA4/NAPOT`)**、Cache/TLB 剖析器与 FDT `.dtb` 生成器 | `0` | `#![forbid(unsafe_code)]` |
| 3 | [`crates/simcore-asm`](crates/simcore-asm) | 双遍 RV64IMAC + RVA23 汇编器（支持 34 条位操作/条件指令、`stimecmp`/`menvcfg`、任意 64 位 `li`、`%hi/%lo/%pcrel`、局部标号 `1b/1f`）、双向 `ELF64` 符号构建解析器与内置汇编实验集 | `0` | `#![forbid(unsafe_code)]` |
| 4 | [`crates/simcore-compiler`](crates/simcore-compiler) | 自研 `SysC` 系统级 C 子集编译器：支持指针缩放、自然对齐结构体、OS 原语及 **`-O0..-O3 (RVA23)` 四级优化**（含局部 `CSE`、`Zba` 变址寻址、`Zicond` 安全无分支 `If-Conversion`、`Zbb` 位操作与 `t6` 前向活性窥孔） | `0` | `#![forbid(unsafe_code)]` |
| 5 | [`crates/simcore-core`](crates/simcore-core) | `1..8` 核 SMP 执行引擎、`SimSBI`、`Sstc` 零陷入监管态定时器、16 项硬件 PMP 检查、`Sv39` PTW 与无损区间合并内省、**耦合式 `SoftTLB (uITLB/uDTLB)` + 宏操作融合超循环（`324.86–368.58 MIPS`）** | `0` | `#![forbid(unsafe_code)]` |
| 6 | [`crates/simcore-pipeline`](crates/simcore-pipeline) | 三档微架构时序引擎：**5 级顺序**、**2 发射超标量** 与 **4 发射乱序超标量 `OooCoreSim` (`ROB=64, PRF=96, IQ=32, LSQ=16` + `STLF` 转发)**、5 类分支预测器+BTB+RAS、多核 `SMP MESI` 侦听与伪共享检测 | `0` | `#![forbid(unsafe_code)]` |
| 7 | [`crates/simcore-trace`](crates/simcore-trace) | 基于 4KB 稀疏脏页写时差分的 `TimeTravelLog`（`743.2x` 空间压缩比，毫秒级 `step_back` / `reverse_to_last_trap`）、影子调用栈 `SVG FlameGraph`、`Perfetto JSON` 导出器与硬件 `FaultInjector` | `0` | `#![forbid(unsafe_code)]` |
| 8 | [`crates/simcore-frontier`](crates/simcore-frontier) | Seznec `TAGE` 预测器 (`L=[4,12,32,96]`)、Chen & Baer 四状态 `RPT` 预取器（影子缓存污染率量化）、香山风格 `DiffTestEngine`、类 eBPF 探针 `SimProbeVm`、**Berkeley 双对数 `Roofline` `<svg>` 分析器**、`Kanata v0004` | `0` | `#![forbid(unsafe_code)]` |
| 9 | [`crates/simcore-cli`](crates/simcore-cli) | 统一协同会话 `Session`、CLI 门户（`run/cc/asm/disasm/lab/bench/tui/gdb/serve`）、**openEuler `simcore tui` 终端多窗格调试座舱**、18 端点 HTTP 服务与支持逆向执行的 `GDB RSP` 服务器 | `0` | `#![forbid(unsafe_code)]` |

---

## 三、核心技术创新亮点（编译 × 体系结构 × OS 三维融合）

### 1. 编译技术维：自研 `SysC -O3 (RVA23)` 多遍优化编译器与双向 `ELF64` 闭环
- **面向裸机与内核的高级系统语言 `SysC`**：原生支持强类型指针步长缩放、自然对齐 `struct`、全局数组，以及 `mmio_*`、`csr_*`、`ecall`、`asm(...)` 与位操作内建原语，彻底免除复杂的宿主机交叉 GCC 环境配置。
- **四级可透视编译优化流水线（`-O0 / -O1 / -O2 / -O3 RVA23`）**：在 `-O2` 跨块常量传播、乘除强度削减、死代码消除与带 `t6` 前向活性验证的窥孔优化之上，**`-O3` 进一步引入基本块公共子表达式消除（CSE）、`Zba` 单周期变址加法（`sh1add/sh2add/sh3add`）、`Zicond` 安全无分支条件选择（`czero.eqz + czero.nez + or`）及 `Zbb` 指令选择**，在 `Lab 8` 上削减 **`16.2%` TAC IR、`26.9%` 机器码体积与 `26.5%` 执行周期**。

### 2. 计算机体系结构维：4 发射乱序 `OoO`、宏操作融合快路径、`TAGE`/`RPT` 与 `Roofline`
- **从 5 级顺序、2 发射超标量到 `4-Wide OoO` 的三代微架构横向剖析**：`OooCoreSim` 完整建模 96 项物理寄存器重命名（PRF，消除 `WAR/WAW` 假相关）、64 项重排序缓冲区（ROB）、32 项动态发射队列（IQ）与带 **存储到加载转发（STLF）** 的 16 项 LSQ，在内核负载上达到 **`2.729` IPC（相对 5 级流水线实现 `3.27x` 加速）**。
- **耦合式 `SoftTLB` + 宏操作融合超循环（`324.86–368.58 MIPS`）**：受 QEMU SoftTLB 与 UC Berkeley BOOM 宏操作融合启发，`simcore-core` 将 `uITLB`/`uDTLB` 快表与基本块内惯用指令对融合（`LiConst`、`AuipcAddi`、`ShiftLeftAdd`、`AddiBranchZero`）耦合，在 Sv39 三级分页下实现 **`324.86 MIPS`（`17.30x` 实测加速）**，且经 `DiffTest` 逐退休指令证明 100% 零语义偏差。
- **国际顶会级预测/预取与 Berkeley `Roofline` 界限模型**：内置 Seznec **TAGE**（`97.78%` 准确率、`4.60` MPKI）、Chen & Baer **四状态 RPT 步长预取器**（`98.86%` 准确率、`97.75%` 覆盖率、`0.38%` 污染率）、多核 **SMP MESI** 侦听一致性，以及双对数坐标系 **L1/L2/DRAM 多级带宽屋顶 `Roofline` `<svg>` 自动瓶颈归因引擎**。

### 3. 操作系统原理与系统剖析维：`SMP + Sstc + CoW 按需调页`、`Time-Travel`、`SimProbe` 与 `TUI`
- **现代 OS 全景硬件支撑**：覆盖 `1..8` 核 SMP、`SimSBI v1.0`、**RVA23 `Sstc`（S 态直写 `stimecmp` 零 M 态陷入定时器）**、16 项硬件 PMP、`Goldfish RTC` 实时钟、`Sv39` 无副作用页表重构，以及经典的 **惰性按需调页（Demand Paging）与 `fork()` 写时复制（Copy-on-Write）缺页异常恢复**。
- **743.2 倍压缩比 `Time-Travel` 逆向调试 + 类 eBPF `SimProbe` + 双态交互座舱**：4KB 稀疏脏页写时差分快照节省 **`99.87%`** 内存，支持浏览器 **`SimCore Studio`**、openEuler 纯 SSH 终端多窗格座舱 **`simcore tui`** 以及 **`GDB RSP` (`bs`/`bc`)** 三端时间旅行逆向排障！

---

## 演示视频

依据《2026 全国大学生计算机系统能力大赛操作系统设计赛华东区域赛技术方案》第 3.2.1 节要求，本赛队提供完整实机录制的系统功能与教学实验演示视频：

| 资源项 | 访问链接与说明 |
| :--- | :--- |
| **赛事官方仓库主页与发行附件** | [https://gitlab.eduxiji.net/T2026102469913154/project3331747-425893](https://gitlab.eduxiji.net/T2026102469913154/project3331747-425893)（赛事平台提交包同步附带高清 MP4 演示视频） |
| **演示视频直达链接（GitLab 仓库归档与评测入口）** | [SimCore 全栈系统模拟器实机演示视频（赛事平台与仓库 Release 视频入口）](https://gitlab.eduxiji.net/T2026102469913154/project3331747-425893/-/releases) |
| **现场复现与逐帧演示脚本** | 详见 [`docs/demo-guide.md`](docs/demo-guide.md)（含全部实机命令、Studio/TUI 交互动线与评委问答） |

### 演示视频章节时间轴概览

| 章节序号 | 时间区间 | 演示主题 | 核心展示看点 |
| :---: | :---: | :--- | :--- |
| **第 1 章** | `00:00 - 01:30` | 赛题痛点与 9-Crate 全栈架构总览 | 展示纯 Safe Rust 零第三方依赖结构、`#![forbid(unsafe_code)]` 与编译/体系结构/OS 三维融合 |
| **第 2 章** | `01:30 - 03:30` | openEuler 离线构建、十阶实验 `DiffTest` 与 `368 MIPS` 基准 | 演示 `10/10` 实验 `87,939` 次锁步零误差通过、`17.30x` SoftTLB+超循环吞吐与 `4-Wide OoO` `3.27x` IPC |
| **第 3 章** | `03:30 - 05:30` | `SimCore Studio` 与 `SysC -O0` vs `-O3 (RVA23)` 透视 | 在浏览器实时切换 `-O0` 与 `-O3` 编译 `Lab 8`，对比 `Zba/Zbb/Zicond` 无分支汇编生成与 `-26.5%` 周期精简 |
| **第 4 章** | `05:30 - 07:15` | `Sv39` 高半核跳转、`Sstc` 零陷入时钟与 `CoW` 缺页恢复 | 演示 `Lab 3` 页表区间合并透视、`Lab 9` 零 M 态陷入定时中断与 `Lab 10` 写时复制缺页异常恢复 |
| **第 5 章** | `07:15 - 09:00` | 4KB 脏页 `Time-Travel` 逆向调试、`simcore tui` 与 `GDB` | 演示一键 `⏪ 回退至上次Trap`、openEuler SSH 无头多窗格 `simcore tui` 逆向单步与 GDB `reverse-stepi` |
| **第 6 章** | `09:00 - 10:45` | `4-Wide OoO`、Seznec `TAGE`、Chen & Baer `RPT` 与 `MESI` | 展示 `ROB/PRF/LSQ STLF` 指标、TAGE vs Bimodal MPKI、RPT 污染率与双核自旋锁 MESI 乒乓矩阵 |
| **第 7 章** | `10:45 - 12:00` | 同屏 `SVG 火焰图 + Berkeley Roofline` 与 `Konata` 导出 | 浏览器双图同屏查看热点火焰图与三级带宽屋顶 `Roofline` 图谱，一键导出 Perfetto / `Kanata v0004` 轨迹 |

---

## 五、快速上手指南（openEuler / Linux / Windows）

SimCore 全仓 **零外部第三方 Crate 依赖**，仅需系统具备 Rust 标准工具链（`rustc >= 1.70`、`cargo`）即可在完全断网环境下编译运行。

### 1. 在 openEuler 22.03 / 24.03 LTS 上一键构建、SSH TUI 调试与剖析

```bash
# 1) 安装 openEuler 官方源原生 Rust 工具链与 perf 剖析工具并离线构建测试
./packaging/openeuler/install_openeuler.sh deps
./packaging/openeuler/install_openeuler.sh build

# 2) 在无图形界面的 openEuler SSH 终端直接启动多窗格交互式系统座舱 (支持时间旅行倒退 b / trap!)
./target/release/simcore tui lab10_cow_demand_paging

# 3) （可选）构建标准 openEuler RPM 软件包或运行 Linux perf 宿主—客户机双层协同剖析
./packaging/openeuler/install_openeuler.sh rpm
./packaging/openeuler/install_openeuler.sh perf-bench
```

### 2. 跨平台通用构建与核心 CLI 命令速览（Linux / macOS / Windows PowerShell）

```bash
# 编译全工作空间 Release 可执行程序
cargo build --workspace --release

# 1) 一键运行全部 10 个跨学科实验，并开启香山风格 DiffTest 逐退休指令黄金锁步等价验证
./target/release/simcore lab --verify-all --difftest

# 2) 启动 SimCore Studio 浏览器全栈可视化工作台（默认监听 http://127.0.0.1:8080，零外部 CDN）
./target/release/simcore serve --addr 127.0.0.1:8080 --lab lab10_cow_demand_paging

# 3) 使用自研 SysC 编译器以 -O3 (RVA23 Zba/Zbb/Zicond) 优化编译内核，导出 TAC IR 与 ELF64
./target/release/simcore cc labs/lab8_sysc_shell/kernel.sc -O3 -o lab8_o3.elf --emit-ir --emit-asm

# 4) 启用 4-Wide 乱序超标量微架构运行实验，并同时导出 SVG 火焰图、Berkeley Roofline、Perfetto 与 Konata 轨迹
./target/release/simcore run labs/lab7_branch_locality/kernel.S --pipeline ooo --difftest \
    --flamegraph lab7_flame.svg --roofline lab7_roofline.svg --perfetto lab7.json --kanata lab7.kanata

# 5) 启动支持时间旅行逆向调试 (bs / bc) 的 GDB Remote Serial Protocol 服务器
./target/release/simcore gdb lab4_preempt_sched --port 1234

# 6) 运行六大子系统微架构与吞吐率量化基准评测（SoftTLB+Superloop / 3-Way OoO / TAGE / SysC -O3 / RPT+MESI / 快照压缩）
./target/release/simcore bench --markdown bench_summary.md --json bench_summary.json
```

---

## 六、十阶递进式实验体系总览

围绕“有助于操作系统教学（10%）”目标，SimCore 构建了从裸机串口、虚存分页、抢占微内核、块驱动、多核 SMP 同步、微架构局部性、高级语言优化编译，一路攀升至 **现代 RVA23/`Sstc` 零陷入定时器与 `Sv39` 按需调页/写时复制（CoW）** 的十阶完整实验套件（详见 [`docs/teaching-guide.md`](docs/teaching-guide.md)）：

| 阶次 | 实验标识 (`labs/*`) | 实验名称 | 核心融合知识域 | 实测周期与自动化通关判定（`simcore lab --verify-all --difftest`） |
| :---: | :--- | :--- | :--- | :--- |
| **Lab 1** | [`lab1_hello_uart`](labs/lab1_hello_uart) | 裸机启动与 NS16550A 串口驱动 | 体系结构 / 设备驱动 | `2,265` cyc：轮询 `0x1000_0000` LSR/THR 输出通关横幅并经 `SimSBI SRST` 关机 |
| **Lab 2** | [`lab2_trap_timer`](labs/lab2_trap_timer) | M/S 特权级委托与 CLINT 时钟中断 | 特权架构 / 中断机制 | `5,211` cyc：配置 `medeleg`/`mideleg`，响应 3 次时钟中断与跨特权级 `ecall` |
| **Lab 3** | [`lab3_sv39_paging`](labs/lab3_sv39_paging) | Sv39 三级页表构建与高半核虚存激活 | 虚拟内存 / MMU | `3,235` cyc：建立恒等映射与 `0xFFFF_FFC0_8000_0000` 高半核别名并跨高虚址跳转 |
| **Lab 4** | [`lab4_preempt_sched`](labs/lab4_preempt_sched) | SimOS 多任务进程调度器与系统调用 | 操作系统内核 / 调度 | `7,343` cyc：维护 3 个并发 U 态任务 PCB 与 TrapFrame，完成抢占式时间片轮转 |
| **Lab 5** | [`lab5_virtio_blk`](labs/lab5_virtio_blk) | VirtIO-MMIO v2 块设备驱动与描述符链 DMA | 存储子系统 / VirtIO | `12,358` cyc：配置 Split Virtqueue 三段式描述符链扇区读写与逐字节校验和比对 |
| **Lab 6** | [`lab6_smp_spinlock`](labs/lab6_smp_spinlock) | 双核 SMP 协同唤醒与 RV64A 原子自旋锁 | 多核 OS × 一致性 | `2,946` cyc (`4,170` instret)：双核竞争 `amoswap.w.aq/rl` 锁累加至精确 `200` |
| **Lab 7** | [`lab7_branch_locality`](labs/lab7_branch_locality) | 分支可预测性与缓存步长局部性微架构剖析 | 前沿微架构 / 剖析 | `16,967` cyc：对比 LFSR 分支与 Stride-64B 访存下的 `TAGE` MPKI、`RPT` 与 `Roofline` |
| **Lab 8** | [`lab8_sysc_shell`](labs/lab8_sysc_shell) | SysC 优化编译器内核诊断终端与编译剖析 | 编译技术 × OS 内核 | `18,411` cyc：用 `SysC` 结构体/指针/CSR 原语编写诊断内核，对比 `-O0..-O3` 优化收益 |
| **Lab 9** | [`lab9_rva23_sstc`](labs/lab9_rva23_sstc) | RVA23 位操作/条件选择扩展与 Sstc 零陷入定时器 | **现代 RVA23 × 特权时钟** | `7,400` cyc：验证 `Zba/Zbb/Zicond` 无分支运算，S 态直写 `stimecmp` 完成 3 次中断且 M 陷入 `= 0` |
| **Lab 10** | [`lab10_cow_demand_paging`](labs/lab10_cow_demand_paging) | Sv39 按需调页与写时复制 (CoW) 缺页异常恢复 | **高级 OS 虚存管理** | `10,579` cyc：捕获 `LoadPageFault(13)` 惰性分配零页 + `StorePageFault(15)` 写时复制分裂私有页 |

---

## 七、仓库目录结构与全套文档索引

### 1. 工程目录拓扑

```text
simcore/
├── Cargo.toml                           # 9-Crate 统一 Cargo Workspace 清单（零外部依赖，Release LTO）
├── OUTLINE.md                           # 赛题分析、三维贯通理念与十阶架构总体大纲
├── README.md                            # 项目主页、架构总览、演示视频入口与快速上手指南
├── LICENSE                              # 源代码开源许可证 (MulanPSL-2.0 / Apache-2.0)
├── LICENSE-DOCS                         # 文档开源许可证 (CC-BY-SA 4.0)
├── crates/
│   ├── simcore-isa/                     # [Crate 1] RV64IMAC + RVA23 (Zba/Zbb/Zicond) + RVC + CSR/Trap 规范
│   ├── simcore-hw/                      # [Crate 2] QEMU-virt 总线、DRAM、CLINT、PLIC、UART、VirtIO、Goldfish RTC、16-PMP、DTB
│   ├── simcore-asm/                     # [Crate 3] 双遍 RV64IMAC+RVA23 汇编器、重定位与双向 ELF64 符号工具链
│   ├── simcore-compiler/                # [Crate 4] SysC 编译器、TAC IR 与 -O0..-O3 (CSE + Zba/Zbb/Zicond + 活性窥孔)
│   ├── simcore-core/                    # [Crate 5] 1..8 核 SMP、SimSBI、Sstc、PMP、Sv39 内省与 SoftTLB+宏操作融合超循环
│   ├── simcore-pipeline/                # [Crate 6] 5级 / 2发射 / 4-Wide OoO (ROB/PRF/LSQ/STLF) 与多核 SMP MESI 一致性
│   ├── simcore-trace/                   # [Crate 7] 4KB 脏页增量 Time-Travel 逆向调试、SVG 火焰图、Perfetto、故障注入
│   ├── simcore-frontier/                # [Crate 8] Seznec TAGE、Chen&Baer RPT、DiffTest、SimProbe VM、Berkeley Roofline、Kanata
│   └── simcore-cli/                     # [Crate 9] 协同 Session、CLI、simcore tui 终端座舱、18 端点 HTTP 服务与 GDB RSP 桩
├── web/                                 # 零外部 CDN 离线自包含 SimCore Studio 全栈可视化驾驶舱 (含 -O3 / OoO / Roofline)
├── labs/                                # 十阶递进式跨学科教学实验套件 (lab1_hello_uart .. lab10_cow_demand_paging)
├── packaging/openeuler/                 # openEuler 24.03 LTS RPM Spec、多阶段安全容器、perf 协同脚本与基准运行器
└── docs/                                # 完整架构设计、前沿理论、十阶实验指导、基准评测、openEuler 适配与过程文档库
```

### 2. 核心技术文档导航矩阵

| 文档路径 | 文档定位与核心内容 | 对应评审维度 |
| :--- | :--- | :---: |
| [`OUTLINE.md`](OUTLINE.md) | 赛题需求拆解、三维融合设计理念、九大模块边界与评分标准对标总体大纲 | 总体方案（30%） |
| [`docs/design.md`](docs/design.md) | **系统详细设计说明书**：物理内存与 RTC/PMP 映射、RV64IMAC+RVA23 不变量、SimSBI 与 Sstc、Sv39 内省、SoftTLB+宏操作融合超循环、4-Wide OoO、TAGE/RPT/Roofline、SysC `-O3`、Time-Travel、DiffTest、SimProbe 及 HTTP/TUI/GDB 协议 | 设计文档（30%） |
| [`docs/frontier-research.md`](docs/frontier-research.md) | **前沿微架构与非侵入式观测研究报告**：RVA23 演进、4-Wide OoO + 宏操作融合、Berkeley Roofline 双对数模型、Seznec TAGE、Chen & Baer RPT、香山 DiffTest 与 eBPF/Kanata 文献推导 | 创新深度（30%） |
| [`docs/teaching-guide.md`](docs/teaching-guide.md) | **十阶实验教学指导手册**：传统实验痛点对比、Lab 1–Lab 10（含 RVA23/`Sstc` 与 `CoW` 缺页恢复）逐实验原理、Studio/TUI 白盒观测步骤、排障图谱与自动评分细则 | 操作系统教学（10%） |
| [`docs/comparison-and-benchmarks.md`](docs/comparison-and-benchmarks.md) | **横向对比与六大实测性能基准报告**：`324.86–368.58 MIPS` (`17.30x`) 快路径、`4-Wide OoO` (`2.729` IPC, `3.27x`)、TAGE MPKI、SysC `-O3` (`-26.5%` 周期)、RPT/MESI、`743.2x` 快照压缩及 10 阶实验 `87,939` 次锁步验证数据 | 代码与设计（60%） |
| [`docs/openeuler-adaptation.md`](docs/openeuler-adaptation.md) | **openEuler 24.03 LTS 深度适配指南**：离线零依赖构建、`simcore tui` 无头 SSH 终端座舱、标准 RPM Spec、多阶段容器、宿主机 `perf` 与客户机火焰图/Roofline 双层剖析及百人云实验室方案 | 开源生态适配 |
| [`docs/demo-guide.md`](docs/demo-guide.md) | **现场演示与答辩全流程手册**：12 分钟演示脚本、高光实机指令速查卡与 10 道高频评委深度问答 | 现场演示+答辩（20%） |
| [`docs/process/`](docs/process/) | 多阶段工程开发日志、真实边界缺陷拦截修复记录与软件工程规范审计 | 软件工程规范（10%） |
