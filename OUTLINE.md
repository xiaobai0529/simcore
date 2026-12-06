# SimCore：面向操作系统教学与全栈微架构剖析的 RVA23 多核全系统模拟器总体大纲

> **赛事名称**：2026 全国大学生计算机系统能力大赛 · 操作系统设计赛（华东区域赛）  
> **参赛赛道**：操作系统应用开发赛道 — 方向 1（基于 openEuler 等开源操作系统开发系统模拟器工具）  
> **参赛高校**：复旦大学  
> **队伍名称**：`SimCore` ｜ **队伍编号**：`T2026102469913154`  
> **开源许可**：源代码遵循 `MulanPSL-2.0 / Apache-2.0`（见 `LICENSE`），全部文档遵循 `CC-BY-SA 4.0`（见 `LICENSE-DOCS`）

---

## 一、赛题分析与项目定位

### 1.1 赛题背景与全栈系统工具痛点剖析

《2026 全国大学生计算机系统能力大赛操作系统设计赛华东区域赛技术方案》第一条第 6 款第 (1) 项明确提出：

> **OS 应用开发赛道方向（1）**：基于开源操作系统（如 openEuler 等）开发系统工具，包括但不限于：系统性能测试工具、系统功能测试工具、系统漏洞分析工具、系统软件调试工具、**系统模拟器工具**、系统移植工具等。鼓励各参赛队综合运用各种知识（包括但不局限于**编译技术、操作系统、计算机体系结构**等），展示面向特定需求的系统工具开发能力。

在高校系统能力贯通式培养（“编译原理 + 计算机体系结构 + 操作系统”）与现代 RISC-V 内核研发中，传统模拟与剖析工具面临四大核心挑战：

1. **高速模拟快路径与体系结构精确性的验证张力**：全系统模拟器引入译码缓存与快表加速后，极易在跨页取指、PMP 物理内存保护、Sv39/Sv48 多级页表缺页恢复（按需分页与写时复制 CoW）或特权级委托边界产生隐蔽偏差；初学者在编写页表与中断代码时，缺乏实时虚存透视与**时间旅行逆向回退（Time-Travel Debugging）**能力。
2. **现代 RVA23 指令集演进与乱序超标量微架构在教学中的缺位**：主流教学工具仍停留在早期基础整数子集与单发射五级流水线，既未完整覆盖 **RISC-V RVA22/RVA23 标准扩展（完整 `B = Zba + Zbb + Zbs` 位操作、`Zicond` 无分支条件运算、`Sstc` 零陷入监管态定时器、`Sv48` 四级页表）**，也缺乏 **4 发射乱序执行（ROB/物理寄存器重命名/LSQ 存储转发）**、**Seznec TAGE 预测器**、**Chen & Baer RPT 预取器**与 **Berkeley Roofline 算力—带宽天花板模型**。
3. **非侵入式内核动态观测与无桌面服务器调试割裂**：在客户机内核植入日志会破坏指令流与缓存状态（Heisenbug 效应）；而在无图形界面的 openEuler 云服务器 SSH 终端中，缺乏原生 ANSI 多窗格终端调试驾驶舱（`TUI`）与类 eBPF 安全字节码探针。
4. **外部交叉工具链门槛高**：原生内嵌支持 **`-O3` RVA23 指令选择的系统级 C 子集优化交叉编译器（SysC）与双遍 ELF64 汇编工具链**，可在浏览器、SSH 终端与离线容器中实现零外部工具链闭环。

### 1.2 与主流模拟器及开源验证工具的定位对比

**SimCore** 定位于面向高校系统课程教学与微架构实验剖析的白盒 RVA23 多核全系统模拟器——在零第三方外部依赖的纯 Safe Rust 模块化代码库之上，整合多核全系统模拟（`SoftTLB + 宏指令融合超循环` 在 2 vCPU Xeon Linux 上实测达 **Sv39 分页模式 `159.30 MIPS` / 裸机模式 `167.49 MIPS`**，`openEuler 24.03 LTS` 容器实测 **`124.88 / 131.79 MIPS`**）、`SysC -O3` RVA23 编译器、4 发射乱序时序模型（`2.721 IPC`）与 TAGE/RPT/MESI/Roofline 分析、香山/NEMU 风格 `DiffTest` 锁步验证与差分模糊测试（`simcore-fuzz`）、类 eBPF `SimProbe` 动态探针、时间旅行逆向调试及 Web/TUI/GDB 三种交互界面，并在 **openEuler 24.03 LTS** 上支持原生离线构建与容器验证。

| 对比维度 | QEMU (`TCG` + Plugin) | Spike (`riscv-isa-sim`) | gem5 (`O3` / `Ruby`) | Ripes | 香山 / NEMU `DiffTest` | **SimCore（本项目）** |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **核心定位** | 动态二进制翻译虚拟化 | RISC-V 官方功能参考模型 | 离散事件微架构科研模拟 | 单核用户态流水线 GUI | 乱序核 RTL 锁步验证框架 | **编译 × 体系结构 × OS 教学与系统剖析工具** |
| **实现与安全依赖** | C（百万行级，依赖 GLib） | C++（依赖外部构建链） | C++/Python 庞大混合构建 | C++（重度依赖 Qt6） | Chisel/C++ 跨语言动态库 | **纯 Safe Rust 2021（全仓零第三方运行时依赖）** |
| **RVA23 与特权硬件** | 支持 RVA23 / PMP / RTC | 标准扩展参考实现 | 逐步跟进 RVA23（运行较慢） | **仅 RV32/64IM 用户态** | 昆明湖面向 RVA23 | **RV64IMAC + 完整 `B (Zba/Zbb/Zbs)` + `Zicond` + `Sstc` + 16-PMP** |
| **多核与虚存内省** | 多核 + Sv39/48（TCG 封装） | 多核 + Sv39/48（无图形透视） | 多核 + Sv39/48（配置繁琐） | **单核、无 MMU 页表** | RTL 页表遍历 | **1..8 核 SMP + SimSBI + Sv39/Sv48 硬件遍历与可视化 (`159.30 MIPS`)** |
| **内置编译工具链** | 无（需外部 GCC/LLVM） | 无（需外部 GCC/LLVM） | 无（需外部交叉工具链） | 仅基础用户态汇编器 | 无内置编译器 | **内置 `SysC -O0..-O3` RVA23 交叉编译器 + 双遍汇编 + ELF64** |
| **流水线与乱序核** | 无原生流水线时序模型 | 无流水线时序模型 | O3CPU（全系统耗时较长） | 单发射五级（无乱序） | 依赖 RTL 波形查看器 | **5 级顺序 / 2 发射超标量 / 4 发射乱序 (`ROB/PRF/LSQ`, `2.721 IPC`)** |
| **预测、预取与 Roofline** | 无预测/预取/Roofline | 仅基础缓存命中计数 | LTAGE / Stride（无内建 SVG） | 仅静态/2-bit 简单预测 | RTL TAGE-SC + SMS | **Seznec TAGE `[4,12,32,96]` + RPT 预取 + SMP MESI + Berkeley Roofline SVG** |
| **锁步验证与动态探针** | C 插件需编译 `.so`，无锁步 | 常作被动参考端 | Python Probe 耦合较深 | 无系统探针与锁步验证 | **原生逐指令 `DiffTest`** | **内置 `DiffTest` + 差分 Fuzz + 类 eBPF 静态校验探针 `SimProbe`** |
| **逆向调试与多端交互** | 录制重放配置复杂，无 Web | 纯命令行调试 | 无时间旅行与内置火焰图 | 桌面 GUI（无 SSH TUI） | GB 级波形转储 | **4KB 脏页时间旅行 (`743.2x`) + SVG 火焰图/Perfetto + Web / `TUI` / GDB** |
| **openEuler 适配** | 多库构建依赖较多 | 需手动编译适配 | 编译耗时较长 | 服务器端缺图形栈难部署 | 工具链依赖较多 | **原生 `--offline` 离线构建 + RPM Spec + 容器 + `simcore tui` + `perf` 协同** |

### 1.3 设计范围与工程取舍边界

为保证代码库保持在高校教学可通读、可维护的合理规模内，项目做出如下明确的范围界定：
1. **指令集范围**：聚焦操作系统内核与系统编程最核心的整数、乘除、原子、压缩与位操作/条件扩展（`RV64IMAC + Zba/Zbb/Zbs + Zicond + Zicsr/Zifencei + M/S/U + Sstc + Sv39/Sv48`），暂未实现单双精度浮点扩展（`F/D`）与向量扩展（`V`）。
2. **时序与功能解耦边界**：主执行引擎保证周期确定性与指令级架构精确性；`simcore-pipeline` 中的顺序、超标量与 4 发射乱序核采用退休指令与访存地址流驱动的时序建模，用于定量教学实验与瓶颈归因，而非替代硬件 RTL 门级仿真。
3. **零外部依赖取舍**：HTTP 服务、JSON 编解码、ELF64 解析器与 TUI 界面均为针对模拟器交互需求定制的标准库精简实现，重在离线可移植性与协议逻辑透明，不追求通用工业级中间件的全量特性。

---

## 二、核心设计理念：编译技术 × 计算机体系结构 × 操作系统原理 三维贯通

SimCore 构建了从高级系统语言 `-O3` RVA23 编译优化，到乱序超标量微架构与宏指令融合快路径，再到多核操作系统 Sv39/Sv48 虚存与非侵入式观测的**全栈三维闭环架构**：

```mermaid
flowchart TB
    subgraph COMP["第一维：编译技术与指令融合加速 (simcore-compiler + simcore-asm + simcore-core)"]
        C1["SysC 系统语言前端与 TAC IR 优化器 (-O0..-O2 常量折叠/强度削减/DCE/窥孔活性分析)"]
        C2["SysC -O3 RVA23 后端: 局部 CSE + Zba 移位寻址 (sh1/2/3add) + Zicond 无分支条件选择 (czero.*)"]
        C3["双遍 RVA23 汇编器 (完整 B=Zba/Zbb/Zbs + Zicond + Sstc CSR) 与带符号表双向 ELF64 工具链"]
        C4["宏指令融合超循环 + 耦合 SoftTLB (uITLB/uDTLB): Sv39 159.30 MIPS / Bare 167.49 MIPS"]
    end

    subgraph ARCH["第二维：计算机体系结构与前沿微架构 (simcore-isa + simcore-hw + simcore-pipeline + simcore-frontier)"]
        A1["RV64IMAC + Zba/Zbb/Zbs/Zicond + Sstc + 16 项 PMP + VirtIO-Blk/RNG / Goldfish RTC / CLINT / PLIC"]
        A2["5 级顺序 vs 2 发射超标量 vs 4 发射乱序 (ROB=64 / PRF=96 重命名 / LSQ=16 存储到加载转发)"]
        A3["Seznec TAGE L=[4,12,32,96] 分支预测 + Chen & Baer RPT 步长预取 + 1..8 核 SMP MESI 一致性"]
        A4["Berkeley 分层对数 Roofline SVG 天花板模型 + 香山/NEMU DiffTest 锁步与 Fuzz 验证 + Kanata v0004"]
    end

    subgraph OS["第三维：操作系统原理与多模态观测 (simcore-core + simcore-trace + simcore-cli + labs + simos)"]
        O1["1..8 核 SMP 调度、SimSBI 固件、Sstc 零陷入时钟与 Sv39/Sv48 四级页表 / CoW 写时复制恢复"]
        O2["类 eBPF 静态安全校验动态内核探针 (SimProbe) + 4KB 脏页增量时间旅行逆向调试 (743.2x 压缩)"]
        O3["原生交互式 SVG 火焰图、Perfetto 时序导出与确定性硬件故障注入韧性评测"]
        O4["十一阶递进式实验 (Labs 1-11) + 独立 SimOS v1.0 微内核 + Web / openEuler TUI / GDB 三模工作台"]
    end

    COMP -->|"输出无分支/融合友好 RVA23 机器码"| ARCH
    ARCH -->|"反馈 IPC/MPKI/STLF/Roofline 算术强度与 DiffTest 证明"| OS
    OS -->|"驱动真实微内核分页/多核负载与非侵入探针验证"| COMP
```

---

## 三、系统总体架构与模块划分

### 3.1 模块分层架构图

SimCore 由 **纯 Safe Rust 核心 Crate 群**、**离线自包含 Web 驾驶舱 (`web/`)**、**十一阶贯通式教学实验 (`labs/lab1..lab11`)**、**独立综合微内核与应用集 (`simos/`)** 及 **openEuler 打包与 CI 工程 (`packaging/openeuler/`, `scripts/`)** 构成严格有向无环图（DAG）：

```mermaid
flowchart TD
    subgraph CLIENTS["三模交互终端与外部可视化生态层"]
        WEB["SimCore Studio Web 驾驶舱 (web/index.html + style.css + app.js)"]
        TUI["openEuler 终端多窗格驾驶舱 (simcore tui ANSI Cockpit)"]
        GDB["标准 GDB 客户端 (gdb-multiarch / VS Code RSP)"]
        EXT["火焰图 & Roofline SVG / Perfetto UI / Konata / openEuler perf"]
    end

    subgraph SERVICE["统一门户、模糊验证与多协议服务层"]
        CLI["simcore CLI (crates/simcore-cli: run / cc / asm / disasm / tui / serve / gdb / lab / bench)"]
        FUZZ["差分模糊验证套件 (crates/simcore-fuzz: 随机指令流/MMU/编译器锁步 Fuzz)"]
        HTTP["零依赖 HTTP/1.1 RESTful API 服务 (/api/* 18 端点)"]
        RSP["GDB Remote Serial Protocol 调试桩 (:1234 含 $bs/$bc 逆向调试)"]
    end

    subgraph ENGINE_TOOLCHAIN["RVA23 多核超循环引擎与优化编译链层"]
        CORE["多核全系统核心引擎 (crates/simcore-core)\n1..8 Hart SMP | SimSBI | Sstc & 16-PMP | Sv39/Sv48 SoftTLB | 宏指令融合超循环"]
        COMP_CRATE["SysC RVA23 优化交叉编译器 (crates/simcore-compiler)\nLexer/Parser/Sema | TAC IR | -O0..-O2 + -O3 (CSE/Zba/Zbb/Zicond) | RV64 Codegen"]
        ASM["双遍 RVA23 汇编器与 ELF64 工具链 (crates/simcore-asm)\n伪指令展开 | Zba/Zbb/Zbs/Zicond & Sstc CSR | ELF64 符号表生成与解析"]
    end

    subgraph FRONTIER_TRACE_PIPE["乱序微架构仿真、前沿研究子系统与时间旅行层"]
        FRONT["前沿微架构与非侵入观测 (crates/simcore-frontier)\nSeznec TAGE | Chen & Baer RPT | Berkeley Roofline SVG | DiffTest | SimProbe | Kanata"]
        PIPE["三级微架构时序与一致性 (crates/simcore-pipeline)\n5级顺序 | 2发射超标量 | 4发射乱序 OoO (ROB/PRF/LSQ STLF) | SMP MESI"]
        TRACE["时间旅行、火焰图与故障注入 (crates/simcore-trace)\n4KB 脏页增量快照回退 | SVG FlameGraph | Chrome/Perfetto JSON | FaultInjector"]
    end

    subgraph BASE["底层硬件外设总线与 RVA23 指令集基座层"]
        HW["系统总线与设备模型 (crates/simcore-hw)\nSystemBus | DRAM | CLINT | PLIC | UART | VirtIO-Blk/RNG | Goldfish RTC | PMP | Cache/TLB | DTB"]
        ISA["RISC-V RVA23 架构规范层 (crates/simcore-isa)\nRV64IMAC + B(Zba/Zbb/Zbs=40) + Zicond(2) + Zicsr/Priv | RVC 归一化 | 编解码与反汇编"]
    end

    WORKLOADS["十一阶教学实验 (labs/lab1..lab11) + SimOS v1.0 微内核与应用栈 (simos/)"]

    WEB <-->|"REST JSON / SVG"| HTTP
    TUI --> CLI
    GDB <-->|"TCP RSP"| RSP
    CLI --> HTTP
    CLI --> RSP
    CLI --> CORE
    CLI --> COMP_CRATE
    CLI --> ASM
    CLI --> FRONT
    CLI --> PIPE
    CLI --> TRACE
    CLI --> WORKLOADS
    CLI --> EXT
    FUZZ --> CORE
    FUZZ --> COMP_CRATE
    FUZZ --> FRONT
    CORE --> HW
    CORE --> ISA
    ASM --> ISA
    HW --> ISA
```

### 3.2 核心 Crate 与工程目录职责详表

| 模块路径 | 模块名称 | 核心技术内容与工程职责 | 第三方依赖 |
| :--- | :--- | :--- | :--- |
| `crates/simcore-isa` | RVA23 指令集与特权规范层 | 完整定义 RV64IMAC + **完整 `B` 扩展（`Zba` 8 + `Zbb` 24 + `Zbs` 8 = 40 条）+ `Zicond`（2 条）** + `SATP_MODE_SV39/SV48` + Zicsr/Priv `Instr` AST、16 位 RVC 展开解码器、`encode_u32` 与反汇编器 | **0（纯 `std`）** |
| `crates/simcore-hw` | 硬件外设总线、RTC、RNG 与 PMP | 实现 QEMU-`virt` 多核兼容 `SystemBus`、`Dram`、`Uart16550`、`Clint`、`Plic`、`VirtioBlk`、**`VirtioRng`（`0x1000_2000`, IRQ 2 确定性硬件熵源）**、**`GoldfishRtc`（`0x0010_1000`, IRQ 11）**、**16 项 `PmpUnit`**、Cache/TLB 剖析器及 FDT `.dtb` 生成器 | **0（纯 `std`）** |
| `crates/simcore-pipeline` | 顺序/超标量/乱序微架构与 MESI | 实现 **5 级顺序**、**2 发射超标量**与 **4 发射乱序核 `OooCoreSim`（`ROB=64`、`PRF=96` 重命名、`IQ=32`、`LSQ=16` STLF 转发）** 三向对比，以及 5 类预测器与 SMP MESI 伪共享分析 | **0（纯 `std`）** |
| `crates/simcore-compiler` | SysC `-O3` RVA23 交叉编译器 | 面向裸机与 OS 的系统语言编译器：在 `-O0/-O1/-O2` 基础上提供 **`-O3` RVA23 优化后端**（局部 `CSE`、`Zba` 变址寻址 `sh1/2/3add`、`Zicond` 无分支条件选择 `czero.*` 及 `Zbb/Zbs` 位操作内建函数） | **0（纯 `std`）** |
| `crates/simcore-asm` | 双遍 RVA23 汇编与 ELF64 链 | 支持全量 RV64IMAC + 42 条 `Zba/Zbb/Zbs/Zicond` 助记符、`stimecmp`/`menvcfg` CSR、任意 64 位 `li` 展开、`%hi/%lo/%pcrel` 重定位及带符号表的双向 `ELF64` 构建解析 | **0（纯 `std`）** |
| `crates/simcore-trace` | 时间旅行、火焰图与故障注入 | 基于 4KB 稀疏脏页快照实现 **`743.2x` 内存压缩**与毫秒级逆向回退（`step_back` / `reverse_to_last_trap`）；纯 Rust 渲染交互式 **SVG 火焰图**、导出 **Chrome/Perfetto JSON** 并驱动硬件故障注入 | **0（纯 `std`）** |
| `crates/simcore-frontier` | 前沿微架构、Roofline 与探针 | 实现 **Seznec TAGE `[4,12,32,96]`**、**Chen & Baer 四状态 RPT 预取器**、**Berkeley 双对数 Roofline `<svg>` 分析器**、**香山风格 `DiffTest` 引擎**、类 eBPF **`SimProbe` 虚拟机**及 **`Kanata v0004` 导出器** | **0（纯 `std`）** |
| `crates/simcore-core` | 多核超循环引擎与 Sv39/Sv48 | 驱动 `1..8` 核 SMP、`SimSBI`、**`Sstc` 监管态直通定时器**、**16 项 PMP**、**`Sv39` 三级与 `Sv48` 四级硬件页表遍历**及 **耦合 `SoftTLB` + 宏指令融合超循环（Linux `159.30 / 167.49 MIPS`）** | **0（纯 `std`）** |
| `crates/simcore-fuzz` | 随机化差分模糊验证引擎 | 生成随机合法 RV64IMAC+B+Zicond 指令流、边界立即数、访存与 SysC 表达式，对快路径超循环与未缓存黄金参考模型执行高强度锁步差分 Fuzz 验证 | **0（纯 `std`）** |
| `crates/simcore-cli` | CLI、TUI、Web 后端与 GDB 桩 | 提供统一 `simcore` 二进制：涵盖 `run`/`cc`/`asm`/`disasm`/`lab`/`bench`、**openEuler 无头终端驾驶舱 `simcore tui`**、18 端点 HTTP Studio 服务与支持逆向执行的 GDB RSP 桩 | **0（纯 `std`）** |
| `web/`、`labs/`、`simos/` | 可视化工作台、十一阶实验与 SimOS | 零外部 CDN Web Studio、覆盖裸机到 `Sv48 + VirtIO-RNG` 的 **11 阶教学实验**，以及包含 `SimOS v1.0` 内核、3 个 `SysC` 应用与 `SimFS` 镜像工具的完整微内核套件 | **0（零外部依赖）** |

### 3.3 全系统物理内存映射规范（QEMU `virt` 完整兼容布局）

| 物理起始地址 | 物理结束地址 | 大小 | 设备模块 | 中断与特权属性 | 功能说明 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `0x0000_1000` | `0x0000_1FFF` | 4 KiB | Boot ROM / FDT | `a0 = hartid`, `a1 = dtb_pa` | 复位引导序列与自动生成的大端序 FDT v17 (`.dtb`, `0xd00dfeed`) |
| `0x0010_0000` | `0x0010_0FFF` | 4 KiB | **SiFive Finisher** | — | 标准测试退出器（`0x5555` PASS / `0x3333` FAIL 退出码） |
| `0x0010_1000` | `0x0010_1FFF` | 4 KiB | **Goldfish RTC** | PLIC `IRQ 11` | 标准实时时钟（`TIME_LOW/HIGH` 原子锁存纳秒墙钟与 `ALARM` 闹钟中断） |
| `0x0200_0000` | `0x0200_FFFF` | 64 KiB | **CLINT** | 8 核独立 `MSIP` / `MTIP` | 核内中断器：多核软件中断 IPI 与机器态定时器（联动 `Sstc` `stimecmp`） |
| `0x0C00_0000` | `0x0CFF_FFFF` | 4 MiB | **PLIC** | 16 个 M/S 态中断上下文 | 平台级中断控制器：汇聚 VirtIO-Blk (`1`)、VirtIO-RNG (`2`)、UART (`10`)、RTC (`11`) |
| `0x1000_0000` | `0x1000_00FF` | 256 B | **UART0 (16550A)** | PLIC `IRQ 10` | 标准异步串口控制器，无缝桥接 CLI、TUI 与 Web 交互终端 |
| `0x1000_1000` | `0x1000_1FFF` | 4 KiB | **VIRTIO0 (Blk)** | PLIC `IRQ 1` | VirtIO-MMIO v2 块设备（DeviceID `2`），支持 Split Virtqueue 描述符链 DMA 读写 |
| `0x1000_2000` | `0x1000_2FFF` | 4 KiB | **VIRTIO1 (RNG)** | PLIC `IRQ 2` | VirtIO-MMIO v2 硬件熵源（DeviceID `4`），支持确定性 SplitMix64 与 Virtqueue 随机数填充 |
| `0x8000_0000` | `0x80FF_FFFF+` | 默认 16 MiB（可配） | **DRAM** | 受 16-PMP / SoftTLB / Cache / 脏页快照保护 | 主物理内存（默认内核加载入口 `0x8000_0000`） |

---

## 四、关键技术设计与实现特点

1. **零外部依赖纯 Safe Rust 模块化工程**：全仓启用 `#![forbid(unsafe_code)]`，第三方运行时依赖为 **0**，适配 openEuler `rpmbuild --offline` 无网络构建沙箱，利用 Rust 类型系统避免内存越界等未定义行为。
2. **耦合 `SoftTLB (uITLB/uDTLB)` + 宏指令融合超循环（Linux `159.30 / 167.49 MIPS`）**：在完整保留 Sv39/Sv48 页权限、`PMP` 物理保护、PTE `A/D` 位更新与微架构缓存计数一致性的前提下，缓存热页转换并在 `DecodeCache` 构建期融合高频相邻指令对（`LiConst`、`AuipcAddi`、`ShiftLeftAdd`、`AddiBranchZero`），在 2 vCPU Intel Xeon Linux 主机 Sv39 S 态实测达 **`159.30 MIPS`（`22.51x` 加速）**、裸机 M 态达 **`167.49 MIPS`（`18.75x` 加速）**，在 `openEuler 24.03 LTS` 容器实测达 **`124.88 / 131.79 MIPS`**，并通过 `DiffTest` 逐指令锁步验证。
3. **支持 RISC-V RVA23 位操作（`B = Zba+Zbb+Zbs`）、`Zicond`、`Sstc`、`Sv48` 与 16 项硬件 PMP**：实现全部 40 条标准 `B` 扩展指令、2 条 `Zicond` 条件清零指令、`stimecmp` 零陷入监管态定时器、48 位四级页表 `Sv48`（`512GiB/1GiB/2MiB/4KiB` 多粒度页）与 16 项硬件 PMP 保护。
4. **自研 `SysC -O3` RVA23 优化交叉编译器**：在三地址码层引入局部公共子表达式消除（`CSE`）、条件分支无分支化（在无访存/除零副作用约束下生成 `czero.eqz` + `czero.nez`）及变址寻址强度削减（生成 `sh1add`/`sh2add`/`sh3add`），在 `Lab 8` 上相比 `-O0` 缩减 **`29.0%`** `.text` 代码体积（`-27.9%` 汇编行数）与 **`27.5%`** 执行周期。
5. **三类微架构时序模型对比（5 级顺序 vs 2 发射超标量 vs 4 发射乱序 `OoO`）**：`OooCoreSim` 建模 64 项重排序缓冲（`ROB`）、96 个物理寄存器重命名（`RAT/PRF`）、32 项动态唤醒发射队列（`IQ`）与 1 周期存储到加载转发（`LSQ STLF`），在测试内核上实测乱序 IPC 为 **`2.721`（相对 5 级顺序流水线 `3.26x`）**。
6. **分支预测、步长预取与 Berkeley Roofline 瓶颈分析**：集成 **Seznec TAGE `[4,12,32,96]`（`97.78%` 准确率，`4.60 MPKI`）**、**Chen & Baer 四状态 RPT 步长预取器（`98.86%` 准确率，`97.75%` 覆盖率）**、**多核 SMP MESI 伪共享检测**及纯 Rust 生成的**双对数 Berkeley Roofline `<svg>` 图谱**。
7. **`DiffTest` 黄金锁步验证 + `simcore-fuzz` 差分模糊测试 + 类 eBPF `SimProbe` 探针**：逐退休指令比对快路径与未缓存参考模型的架构状态帧；`SimProbe` 通过加载期静态无环与栈深度验证保证有界步数停机，实现非侵入式内核事件计数与延迟直方图统计。
8. **4KB 稀疏时间旅行调试 + Web / openEuler TUI / GDB 三模交互**：以 **`743.2x` 内存压缩率**支持低开销逆向单步与异常现场回退，同时提供浏览器离线 Studio、SSH 服务器原生 ANSI 多窗格 `simcore tui` 及支持 `$bs`/`$bc` 的 GDB RSP 调试桩。

---

## 五、十一阶贯通式教学实验与 SimOS 微内核体系（OS × 体系结构 × 编译原理）

SimCore 构建了覆盖本科操作系统、计算机体系结构与编译原理全部核心与高阶主题的**十一阶递进式实验套件（`labs/lab1..lab11`）**与**独立综合微内核系统（`simos/`）**，全数通过 `simcore lab --verify-all --difftest` 逐指令黄金锁步验证：

```mermaid
flowchart LR
    subgraph S1["基础与特权篇 (Labs 1-3)"]
        L1["Lab 1: 裸机启动与 UART"] --> L2["Lab 2: 时钟中断与异常委托"]
        L2 --> L3["Lab 3: Sv39 页表与高半核跳转"]
    end
    subgraph S2["内核与多核篇 (Labs 4-6)"]
        L3 --> L4["Lab 4: SimOS 抢占调度与系统调用"]
        L4 --> L5["Lab 5: VirtIO-MMIO 块设备驱动"]
        L5 --> L6["Lab 6: 双核 SMP 唤醒与原子自旋锁"]
    end
    subgraph S3["编译、RVA23 与高阶虚存篇 (Labs 7-11)"]
        L6 --> L7["Lab 7: 分支相关性与缓存局部性"]
        L7 --> L8["Lab 8: SysC 优化编译内核 Shell"]
        L8 --> L9["Lab 9: RVA23 位操作与 Sstc 零陷入时钟"]
        L9 --> L10["Lab 10: Sv39 按需分页与写时复制 CoW"]
        L10 --> L11["Lab 11: Sv48 四级页表、Zbs 位图与 VirtIO-RNG"]
    end
```

| 实验编号与目录 | 实验名称 | 贯通知识域 | 核心机制与 `simcore lab --verify-all --difftest` 验证点 |
| :--- | :--- | :--- | :--- |
| **Lab 1** `lab1_hello_uart` | 裸机启动与 NS16550A 串口驱动 | 体系结构 / MMIO | 栈初始化、轮询 `0x1000_0000` 串口输出启动横幅并经 SimSBI SRST 正常关机 |
| **Lab 2** `lab2_trap_timer` | M/S 特权级委托与 CLINT 时钟中断 | 特权架构 / 中断 | 配置 `medeleg`/`mideleg`，响应 3 次周期时钟中断与 S 态 `ecall` 陷入恢复 |
| **Lab 3** `lab3_sv39_paging` | Sv39 三级页表与高半核虚存映射 | 体系结构 / 虚存 | 构建三级页表映射恒等区与高半核别名 `0xFFFF_FFC0_8000_0000`，激活 `satp` 跨虚存跳转 |
| **Lab 4** `lab4_preempt_sched` | SimOS 抢占式多任务调度与系统调用 | 操作系统核心 | 3 个用户态任务 PCB 上下文切换、时钟时间片抢占与 `sys_write`/`sys_yield`/`sys_exit` |
| **Lab 5** `lab5_virtio_blk` | VirtIO-MMIO v2 块设备 DMA 驱动 | 操作系统 / 存储 | 组织三段式 Split Virtqueue 写入并读回第 0 扇区，完成逐字节校验和比对 |
| **Lab 6** `lab6_smp_spinlock` | 双核 SMP 动态唤醒与原子自旋锁 | 多核 OS × MESI | 经 SimSBI HSM 唤醒从核，双核通过 `amoswap`/`amoadd` 并发累加验证精确结果 `200` |
| **Lab 7** `lab7_branch_locality` | 分支可预测性与缓存步长局部性 | 微架构性能剖析 | 对比规律/伪随机分支与行优先/跨行步长访存下的 TAGE MPKI、RPT 覆盖率与 OoO IPC |
| **Lab 8** `lab8_sysc_shell` | 基于 SysC 编译器的内核诊断 Shell | **编译技术 × OS** | 使用 SysC 结构体、指针与硬件原语编写诊断内核，对比 `-O0..-O3` IR 与运行周期缩减 |
| **Lab 9** `lab9_rva23_sstc` | RVA23 `Zba/Zbb/Zicond` 与 `Sstc` 零陷入时钟 | **RVA23 新特性 × OS** | 配置硬件 PMP 与 `menvcfg.STCE`，验证位操作/无分支条件选择及 `stimecmp` 零 M 态陷入时钟中断 |
| **Lab 10** `lab10_cow_demand_paging` | Sv39 惰性按需分页与写时复制（CoW） | **高阶 OS 虚存管理** | U 态触发缺页异常（`13`/`15`），S 态动态分配零页、复制只读共享父页升级私有可写页并 `sret` 无缝恢复执行 |
| **Lab 11** `lab11_sv48_virtio_rng` | Sv48 四级页表、`Zbs` 页位图与 `VirtIO-RNG` 熵源 | **48 位虚存 × 硬件安全** | 构建四级页表映射规范高半核 `0xFFFF_8000_8000_0000`，以 `Zbs` 单比特指令管理页位图并读取 `VirtIO-RNG` 随机种子 |

此外，`simos/` 目录提供独立的 **`SimOS v1.0` 综合微内核系统**，包含集成 PMP、Goldfish RTC、Sv39、Sstc 与 U 态系统调用的内核镜像（`simos_v1.S`）、3 个代表性 `SysC` 系统级剖析应用（分块矩阵乘 Roofline、RVA23 哈希认证、物理页伙伴分配器）及 `SimFS` 磁盘文件系统构建校验工具（`mkfs_simfs.py`）。

---

## 六、openEuler 开源操作系统深度适配方案

1. **原生跨架构零依赖离线构建**：兼容 openEuler 22.03 / 24.03 LTS 的 **`x86_64`** 与 **鲲鹏 `aarch64` / `riscv64`** 架构，仅需 `dnf install rust cargo gcc` 即可通过 `cargo build --workspace --release --offline` 在离线构建沙箱中快速完成编译。
2. **SSH 云服务器原生终端驾驶舱（`simcore tui`）**：针对高校广泛部署的无桌面 openEuler 实验云主机，内置零依赖 ANSI 多窗格终端调试器，支持通过普通 SSH 会话交互式单步、时间旅行倒退（`b` / `trap`）、切换多核 Hart 与检视 Sv39/Sv48 页表。
3. **标准 RPM Spec 打包、容器化与 CI 质量门禁**：提供遵循 `MulanPSL-2.0` 与 EulerMaker 离线自检规范的 `simcore.spec`、基于 `openeuler/openeuler:24.03-lts` 的多阶段 `Dockerfile.openeuler`、`.gitlab-ci.yml` 四阶段自动化流水线及一键合规检查脚本 `scripts/verify_contest_ready.py`。
4. **openEuler Linux `perf` 宿主—客户机双层协同剖析**：将宿主机内核 `perf stat` 硬件计数器与客户机 SoftTLB/宏指令融合吞吐、4 发射乱序 IPC、火焰图及 Roofline 图谱联合对照分析。

---

## 七、分阶段开发实施路线与工程演进记录

| 阶段划分 | 里程碑主题 | 核心工程产出 | 质量门禁结果 |
| :--- | :--- | :--- | :--- |
| **第一阶段** | 需求分析、总体大纲与开源基建 | `.gitignore`、`OUTLINE.md`、`LICENSE`、`LICENSE-DOCS`、`packaging/openeuler/*`、`docs/process/01-*.md` | 零隐私文件校验、双开源协议完备 |
| **第二阶段** | ISA 编解码基座、QEMU-virt 外设与 Web 原型 | `simcore-isa`、`simcore-hw`、`web/` 初版工作台、`docs/process/02-*.md` | 零警告、零外部依赖、离线隔离验证 |
| **第三阶段** | 超标量流水线、时间旅行与前沿微架构子系统 | `simcore-pipeline`、`simcore-trace`、`simcore-frontier`、`docs/frontier-research.md`、`docs/process/03-*.md` | TAGE/RPT/MESI/DiffTest/SimProbe/Kanata 全绿 |
| **第四阶段** | SysC 编译器、汇编链、多核 SoftTLB 与 CLI 集成 | `simcore-compiler`、`simcore-asm`、`simcore-core`、`simcore-cli`、`labs/lab1..8`、`docs/process/04..05-*.md` | 多档编译锁步等价、回环 HTTP/GDB 全绿 |
| **第五阶段** | RVA23(`B+Zicond+Sstc`)、Sv48、4发射乱序、SimOS 与 Fuzz 收官 | 完整 `B` 扩展、`Sv48`、`VirtIO-RNG`、Goldfish RTC & 16-PMP、4 发射乱序核、`SysC -O3`、Roofline SVG、`Labs 9-11`、`simos/`、`simcore-fuzz`、`simcore tui` 与 CI/答辩材料 | **全量实验 100% DiffTest 锁步零偏差**、全仓 **300+ 项自动化测试**零警告通过 |

---

## 八、华东区域赛评分标准逐项对标矩阵

| 评分维度 | 官方权重 | 核心评审关注点 | SimCore 对应工程实现与验证支撑 | 仓库核心交付物路径 |
| :--- | :---: | :--- | :--- | :--- |
| **1. 代码实现**<br>（工具实现与实验设计） | **30%** | 系统完整性、跨学科融合度、架构特性覆盖与测试质量 | 纯 Safe Rust 零依赖实现完整模拟器工具链：涵盖 RVA23（`B=Zba/Zbb/Zbs`、`Zicond`、`Sstc`）+ `Sv39/Sv48` + 16-PMP 多核引擎（Linux `159.30 / 167.49 MIPS` 宏融合超循环）、`SysC -O3` 编译器、4 发射乱序核（`2.721 IPC`）、TAGE/RPT/MESI/Roofline、DiffTest + Fuzz、SimProbe、4KB 时间旅行（`743.2x`）及 Web/TUI/GDB 交互，配备 **369 项单元/集成/文档测试** | `crates/simcore-*/`<br>`web/`、`simos/`<br>`labs/lab1..lab11/` |
| **2. 设计文档**<br>（设计方案与实验指导） | **30%** | 架构设计思路、算法与状态机说明、同类对比及实验指导书质量 | 提供总体大纲、系统详细设计书、体系结构与观测机制研究报告、实测性能与同类工具横向对比报告、openEuler 适配指南、演示指南及十一阶实验指导书 | `OUTLINE.md`、`README.md`<br>`docs/{design,frontier-research,teaching-guide,comparison-and-benchmarks,openeuler-adaptation,demo-guide}.md` |
| **3. 有助于操作系统教学** | **10%** | 对课程实验痛点的改进、内核状态可视化与课程内容覆盖度 | 支持白盒观察 **Sv39 CoW 写时复制**、**Sv48 四级页表**、**Sstc 零陷入时钟**、双核自旋锁 MESI 交互、`-O0..-O3` 编译优化及顺序/超标量/乱序 IPC 变化，提供批量自动验证子命令 | `web/`、`simcore tui`<br>`labs/lab1..lab11/`、`simos/`<br>`docs/teaching-guide.md` |
| **4. 软件工程规范**<br>（文档撰写与代码注释） | **10%** | 模块解耦、`#![forbid(unsafe_code)]`、文档注释、CI 与开源合规 | 无环分层模块设计；全仓 `cargo doc -D warnings` 零警告；`.gitlab-ci.yml` + `verify_contest_ready.py` 自动化检查；7 篇开发与排障记录；代码 `MulanPSL-2.0` + 文档 `CC-BY-SA 4.0` 双协议声明 | `LICENSE`、`LICENSE-DOCS`<br>`Makefile`、`.gitlab-ci.yml`<br>`docs/process/01..07` |
| **5. 现场演示 + 答辩** | **20%** | 运行稳定性、多端交互直观度与定量实验可复现性 | 支持现场运行 Web Studio（SysC `-O3` 编译、CoW 缺页追踪、时间旅行倒退、火焰图 + Roofline 双 SVG）、SSH `simcore tui` 多窗格调试、18 页离线 HTML5 答辩幻灯片及 11 阶实验自动化校验 | `simcore serve`、`simcore tui`<br>`presentation/*`<br>`simcore lab --verify-all --difftest` |

---

## 九、GitLab 仓库命名与提交指引

依据《2026 全国大学生计算机系统能力大赛操作系统设计赛华东区域赛技术方案》第三条第 2 款及第四条第 1 款规定，项目托管与元数据设置指引如下：

- **官方赛事平台**：`https://os.educg.net`
- **团队 GitLab 远程仓库地址**：`https://gitlab.eduxiji.net/T2026102469913154/project3331747-425893.git`
- **GitLab 项目名称建议修改为**（`Settings -> General -> Project name`）：
  ```text
  系统模拟器工具-SimCore
  ```
- **GitLab 项目描述建议修改为**（`Settings -> General -> Project description`）：
  ```text
  复旦大学，T2026102469913154，SimCore，操作系统应用开发-系统模拟器工具，SimCore教学与系统剖析RISC-V全系统模拟器
  ```
- **提交合规核查要点**：确保包含完整源码与构建环境文件、设计文档与十一阶实验指导、阶段性工程过程记录（`docs/process/`）、`README.md` 演示视频链接、`LICENSE` 与 `LICENSE-DOCS` 双开源协议，且全量提交历史严格通过隐私脱敏审查。
