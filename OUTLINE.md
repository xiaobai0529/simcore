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

1. **高速模拟快路径与体系结构精确性的验证张力**：全系统模拟器引入译码缓存与快表加速后，极易在跨页取指、PMP 物理内存保护、Sv39 缺页恢复（如按需分页与写时复制 CoW）或特权级委托边界产生隐蔽偏差；而初学者在编写页表与中断代码时，缺乏实时虚存透视与**时间旅行逆向回退（Time-Travel Debugging）**能力。
2. **现代 RVA23 指令集演进与乱序超标量微架构在教学中的缺位**：主流教学模拟器仍停留在早期基础整数子集与单发射五级流水线，既未覆盖 **RISC-V RVA22/RVA23 标准扩展（`Zba`/`Zbb` 位操作、`Zicond` 无分支条件运算、`Sstc` 零陷入监管态定时器）**，也缺乏 **4 发射乱序执行（ROB/物理寄存器重命名/LSQ 存储转发）**、**Seznec TAGE 预测器**、**Chen & Baer RPT 预取器**与 **Berkeley Roofline 算力—带宽天花板模型**。
3. **非侵入式内核动态观测与无桌面服务器调试割裂**：在客户机内核植入日志会破坏指令流与缓存状态（Heisenbug 效应）；而在无图形界面的 openEuler 云服务器 SSH 终端中，缺乏原生 ANSI 多窗格终端调试驾驶舱（`TUI`）与类 eBPF 安全字节码探针。
4. **外部交叉工具链门槛高**：原生内嵌支持 **`-O3` RVA23 指令选择的系统级 C 子集优化交叉编译器（SysC）与双遍 ELF64 汇编工具链**，可在浏览器、SSH 终端与离线容器中实现零外部工具链闭环。

### 1.2 与主流模拟器及开源验证架构的全方位横向对比

**SimCore** 定位于打造**旗舰级全栈白盒 RVA23 多核全系统模拟器、优化编译与微架构剖析平台**——在 **9 大零外部依赖纯 Safe Rust Crate** 之上，贯通多核全系统模拟（`SoftTLB + 宏指令融合超循环` 达 **300+ MIPS**）、`SysC -O3` RVA23 编译器、4 发射乱序执行与 TAGE/RPT/MESI/Roofline 剖析、香山/NEMU 风格 `DiffTest` 锁步验证、类 eBPF `SimProbe` 动态探针、时间旅行逆向调试及 Web/TUI/GDB 三模工作台，深度适配 **openEuler 24.03 LTS**。

| 对比维度 | QEMU (`TCG` + Plugin) | Spike (`riscv-isa-sim`) | gem5 (`O3` / `Ruby`) | Ripes | 香山 / NEMU `DiffTest` | **SimCore（本项目 9-Crate 旗舰平台）** |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **核心定位** | 动态二进制翻译虚拟化 | RISC-V 官方功能参考模型 | 离散事件微架构科研模拟 | 单核用户态流水线 GUI | 乱序核 RTL 锁步验证框架 | **编译 × 体系结构 × OS 全栈教学与系统剖析平台** |
| **实现与安全依赖** | C（百万行级，依赖 GLib） | C++（依赖外部构建链） | C++/Python 庞大混合构建 | C++（重度依赖 Qt6） | Chisel/C++ 跨语言动态库 | **纯 Safe Rust 2021（9 大 Crate 100% 零第三方依赖）** |
| **RVA23 与特权硬件** | 支持 RVA23 / PMP / RTC | 标准扩展参考实现 | 逐步跟进 RVA23（极慢） | **仅 RV32/64IM 用户态** | 昆明湖面向 RVA23 | **RV64IMAC + `Zba/Zbb/Zicond` + `Sstc` + 16 项 PMP + RTC** |
| **多核与虚存内省** | 多核 + Sv39（黑盒 TCG） | 多核 + Sv39（无图形透视） | 多核 + Sv39（配置繁重） | **单核、无 MMU 页表** | RTL 页表遍历 | **1..8 核 SMP + SimSBI + Sv39 CoW/按需分页透视 + 309+ MIPS 快路径** |
| **内置编译工具链** | 无（需外部 GCC/LLVM） | 无（需外部 GCC/LLVM） | 无（需外部交叉工具链） | 仅基础用户态汇编器 | 无内置编译器 | **内置 `SysC -O0..-O3` RVA23 优化交叉编译器 + 双遍汇编 + ELF64** |
| **流水线与乱序核** | 无原生流水线时序模型 | 无流水线时序模型 | O3CPU（全系统极慢） | 单发射五级（无乱序） | 依赖重型 RTL 波形 | **5 级顺序 / 2 发射超标量 / 4 发射乱序 (`ROB/PRF/LSQ`) 三向同台对比** |
| **预测、预取与 Roofline** | 无预测/预取/Roofline | 仅基础缓存命中计数 | LTAGE / Stride（无内建 SVG） | 仅静态/2-bit 简单预测 | RTL TAGE-SC + SMS | **Seznec TAGE `[4,12,32,96]` + RPT 预取 + SMP MESI + Berkeley Roofline SVG** |
| **锁步验证与动态探针** | C 插件需编译 `.so`，无锁步 | 常作被动参考端 | Python Probe 耦合深 | 无系统探针与锁步验证 | **原生逐指令 `DiffTest`** | **内置 `DiffTest` 等价证书 + 类 eBPF 静态验证探针虚拟机 `SimProbe`** |
| **逆向调试与多端交互** | 录制重放繁琐，无原生 Web | 纯命令行调试 | 无时间旅行与内置火焰图 | 桌面 GUI（无 SSH TUI） | GB 级波形转储 | **4KB 脏页时间旅行 + SVG 火焰图/Perfetto/Kanata + Web / SSH `TUI` / GDB** |
| **openEuler 深度适配** | 多库构建复杂 | 需手动编译适配 | 编译耗时数十分钟以上 | 服务器端缺图形栈难部署 | 工具链庞杂 | **原生 `--offline` 秒级构建 + RPM Spec + 容器 + `simcore tui` + `perf` 协同** |

---

## 二、核心设计理念：编译技术 × 计算机体系结构 × 操作系统原理 三维贯通

SimCore 构建了从高级系统语言 `-O3` RVA23 编译优化，到乱序超标量微架构与宏指令融合快路径，再到多核操作系统写时复制虚存与非侵入式观测的**全栈三维闭环架构**：

```mermaid
flowchart TB
    subgraph COMP["第一维：编译技术与指令融合加速 (simcore-compiler + simcore-asm + simcore-core)"]
        C1["SysC 系统语言前端与 TAC IR 优化器 (-O0..-O2 常量折叠/强度削减/DCE/窥孔活性分析)"]
        C2["SysC -O3 RVA23 后端: 局部 CSE + Zba 移位寻址 (sh1/2/3add) + Zicond 无分支条件选择 (czero.*)"]
        C3["双遍 RVA23 汇编器 (34 条 Zba/Zbb/Zicond + Sstc CSR) 与带符号表双向 ELF64 工具链"]
        C4["宏指令融合超循环 (Macro-Op Fused Superloop) + 耦合 SoftTLB (uITLB/uDTLB) 300+ MIPS 快路径"]
    end

    subgraph ARCH["第二维：计算机体系结构与前沿微架构 (simcore-isa + simcore-hw + simcore-pipeline + simcore-frontier)"]
        A1["RV64IMAC + Zba/Zbb/Zicond + Sstc + 16 项硬件 PMP + Goldfish RTC / VirtIO-Blk / CLINT / PLIC"]
        A2["5 级顺序 vs 2 发射超标量 vs 4 发射乱序 (ROB=64 / PRF=96 重命名 / LSQ=16 存储到加载转发)"]
        A3["Seznec TAGE L=[4,12,32,96] 分支预测 + Chen & Baer RPT 步长预取 + 1..8 核 SMP MESI 一致性"]
        A4["Berkeley 分层对数 Roofline SVG 天花板模型 + 香山/NEMU DiffTest 锁步验证 + Kanata v0004"]
    end

    subgraph OS["第三维：操作系统原理与多模态观测 (simcore-core + simcore-trace + simcore-cli + labs)"]
        O1["1..8 核 SMP 调度、SimSBI 固件、Sstc 零陷入时钟与 Sv39 按需分页 / 写时复制 (CoW) 缺页恢复"]
        O2["类 eBPF 静态安全校验动态内核探针 (SimProbe) + 4KB 脏页增量时间旅行逆向调试"]
        O3["原生交互式 SVG 火焰图、Perfetto 时序导出与确定性硬件故障注入韧性评测"]
        O4["十阶递进式实验套件 (Labs 1-10) + 离线 Web 驾驶舱 / openEuler SSH TUI / GDB RSP 三模工作台"]
    end

    COMP -->|"输出无分支/融合友好 RVA23 机器码"| ARCH
    ARCH -->|"反馈 IPC/MPKI/STLF/Roofline 算术强度与 DiffTest 证明"| OS
    OS -->|"驱动真实微内核分页/多核负载与非侵入探针验证"| COMP
```

---

## 三、系统总体架构与九大模块划分

### 3.1 九大 Crate 模块分层架构图

SimCore 由 **9 个零第三方外部依赖的纯 Safe Rust Crate**、**离线自包含 Web 驾驶舱 (`web/`)**、**十阶贯通式教学实验 (`labs/lab1..lab10`)** 及 **openEuler 打包评测工程 (`packaging/openeuler/`)** 构成严格有向无环图（DAG）：

```mermaid
flowchart TD
    subgraph CLIENTS["三模交互终端与外部可视化生态层"]
        WEB["SimCore Studio Web 驾驶舱 (web/index.html + style.css + app.js)"]
        TUI["openEuler 终端多窗格驾驶舱 (simcore tui ANSI Cockpit)"]
        GDB["标准 GDB 客户端 (gdb-multiarch / VS Code RSP)"]
        EXT["火焰图 & Roofline SVG / Perfetto UI / Konata / openEuler perf"]
    end

    subgraph SERVICE["统一门户与多协议服务层 (crates/simcore-cli)"]
        CLI["simcore CLI (run / cc / asm / disasm / tui / serve / gdb / lab / bench)"]
        HTTP["零依赖 HTTP/1.1 RESTful API 服务 (/api/* 含 roofline.svg & flamegraph.svg)"]
        RSP["GDB Remote Serial Protocol 调试桩 (:1234 含 $bs/$bc 逆向调试)"]
    end

    subgraph ENGINE_TOOLCHAIN["RVA23 多核超循环引擎与优化编译链层"]
        CORE["多核全系统核心引擎 (crates/simcore-core)\n1..8 Hart SMP | SimSBI | Sstc & 16-PMP | Sv39 SoftTLB | 宏指令融合 DecodeCache"]
        COMP_CRATE["SysC RVA23 优化交叉编译器 (crates/simcore-compiler)\nLexer/Parser/Sema | TAC IR | -O0..-O2 + -O3 (CSE/Zba/Zbb/Zicond) | RV64 Codegen"]
        ASM["双遍 RVA23 汇编器与 ELF64 工具链 (crates/simcore-asm)\n伪指令展开 | Zba/Zbb/Zicond & Sstc CSR | ELF64 符号表生成与解析"]
    end

    subgraph FRONTIER_TRACE_PIPE["乱序微架构仿真、前沿研究子系统与时间旅行层"]
        FRONT["前沿微架构与非侵入观测 (crates/simcore-frontier)\nSeznec TAGE | Chen & Baer RPT | Berkeley Roofline SVG | DiffTest | SimProbe | Kanata"]
        PIPE["三级微架构时序与一致性 (crates/simcore-pipeline)\n5级顺序 | 2发射超标量 | 4发射乱序 OoO (ROB/PRF/LSQ STLF) | SMP MESI"]
        TRACE["时间旅行、火焰图与故障注入 (crates/simcore-trace)\n4KB 脏页增量快照回退 | SVG FlameGraph | Chrome/Perfetto JSON | FaultInjector"]
    end

    subgraph BASE["底层硬件外设总线与 RVA23 指令集基座层"]
        HW["系统总线与设备模型 (crates/simcore-hw)\nSystemBus | DRAM | CLINT | PLIC | UART | VirtIO-Blk | Goldfish RTC | PMP | Cache/TLB | DTB"]
        ISA["RISC-V RVA23 架构规范层 (crates/simcore-isa)\nRV64IMAC + Zba(8) + Zbb(24) + Zicond(2) + Zicsr/Priv | RVC 归一化 | 编解码与反汇编"]
    end

    LABS["十阶递进式 OS / 编译优化 / RVA23 微架构实验套件 (labs/lab1..lab10)"]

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
    CLI --> LABS
    CLI --> EXT
    CORE --> HW
    CORE --> ISA
    ASM --> ISA
    HW --> ISA
```

### 3.2 九大核心 Crate 与工程目录职责详表

| 模块路径 | 模块名称 | 核心技术内容与工程职责 | 第三方依赖 |
| :--- | :--- | :--- | :--- |
| `crates/simcore-isa` | RVA23 指令集与特权规范层 | 完整定义 RV64IMAC + **`Zba`（8 条地址生成）+ `Zbb`（24 条基础位操作）+ `Zicond`（2 条无分支条件清零）** + Zicsr/Zifencei/Priv `Instr` AST、16 位 RVC 透明展开解码器、`encode_u32` 与反汇编器 | **0（纯 `std`）** |
| `crates/simcore-hw` | 硬件外设总线、RTC 与 PMP | 实现 QEMU-`virt` 多核兼容 `SystemBus`、`Dram`、`Uart16550`、`Clint`、`Plic`、`VirtioBlk`、**`GoldfishRtc`（`0x0010_1000`, IRQ 11）**、**16 项硬件 `PmpUnit`（`OFF/TOR/NA4/NAPOT`）**、L1/L2/TLB 剖析器及 FDT `.dtb` 生成器 | **0（纯 `std`）** |
| `crates/simcore-pipeline` | 顺序/超标量/乱序微架构与 MESI | 实现 **5 级顺序**、**2 发射超标量**与 **4 发射乱序核 `OooCoreSim`（`ROB=64`、`PRF=96` 寄存器重命名消除 WAR/WAW、`IQ=32`、`LSQ=16` 存储到加载转发 STLF）** 三向对比，以及 5 类预测器与 SMP MESI 伪共享分析 | **0（纯 `std`）** |
| `crates/simcore-compiler` | SysC `-O3` RVA23 交叉编译器 | 面向裸机与 OS 的系统语言编译器：在 `-O0/-O1/-O2` 基础上新增 **`-O3` RVA23 优化后端**（基本块局部 `CSE`、`Zba` 变址寻址 `sh1/2/3add`、`Zicond` 安全无分支三元选择 `czero.*` 及 `Zbb` 位操作内建原语） | **0（纯 `std`）** |
| `crates/simcore-asm` | 双遍 RVA23 汇编与 ELF64 链 | 支持全量 RV64IMAC + 34 条 `Zba/Zbb/Zicond` 助记符、`stimecmp`/`menvcfg` 特权 CSR、任意 64 位 `li` 展开、`%hi/%lo/%pcrel` 重定位及带符号表的双向 `ELF64` 构建解析 | **0（纯 `std`）** |
| `crates/simcore-trace` | 时间旅行、火焰图与故障注入 | 基于 4KB 稀疏脏页快照实现 **740x+ 内存压缩**与毫秒级逆向回退（`step_back` / `reverse_to_last_trap`）；纯 Rust 渲染交互式 **SVG 火焰图**、导出 **Chrome/Perfetto JSON** 并驱动确定性硬件故障注入 | **0（纯 `std`）** |
| `crates/simcore-frontier` | 前沿微架构、Roofline 与探针 | 实现 **Seznec TAGE `[4,12,32,96]`**、**Chen & Baer 四状态 RPT 预取器**、**Berkeley 分层对数 Roofline `<svg>` 分析器**、**香山风格 `DiffTest` 引擎**、类 eBPF **`SimProbe` 虚拟机**及 **`Kanata v0004` 导出器** | **0（纯 `std`）** |
| `crates/simcore-core` | 多核超循环引擎、Sstc 与 SoftTLB | 驱动 `1..8` 核 SMP、`SimSBI`、**`Sstc` 监管态直通定时器**、**16 项 PMP 强制隔离**、Sv39 三级页表遍历及 **耦合 `SoftTLB (uITLB/uDTLB)` + 宏指令融合超循环（`309.5+ MIPS`）** | **0（纯 `std`）** |
| `crates/simcore-cli` | CLI、TUI、Web 后端与 GDB 桩 | 提供统一 `simcore` 二进制：涵盖 `run`/`cc`/`asm`/`disasm`/`lab`/`bench`、**openEuler 无头终端驾驶舱 `simcore tui`**、HTTP Studio 服务与支持逆向执行的 GDB RSP 调试桩 | **0（纯 `std`）** |
| `web/` | SimCore Studio 旗舰版工作台 | 零外部 CDN 浏览器驾驶舱：集成时间旅行控制、多核切换、`SysC -O0..-O3` 编译 IR 对比、Sv39 计算器、**顺序/双发射/4发射乱序 + TAGE/RPT/MESI/DiffTest 面板**及**火焰图 + Roofline 双 SVG 同屏视图** | **0（零外部 CDN）** |
| `labs/` | 十阶贯通式 OS / 编译 / 架构实验 | 从裸机串口一路递进至 SimOS 抢占多任务、VirtIO 块驱动、双核 SMP 自旋锁、SysC 诊断 Shell、**RVA23/Sstc 零陷入定时器（Lab 9）**及 **Sv39 按需分页与写时复制 CoW（Lab 10）** | 自包含可编译运行 |

### 3.3 全系统物理内存映射规范（QEMU `virt` 完整兼容布局）

| 物理起始地址 | 物理结束地址 | 大小 | 设备模块 | 中断与特权属性 | 功能说明 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `0x0000_1000` | `0x0000_1FFF` | 4 KiB | Boot ROM / FDT | `a0 = hartid`, `a1 = dtb_pa` | 复位引导序列与自动生成的大端序 FDT v17 (`.dtb`, `0xd00dfeed`) |
| `0x0010_0000` | `0x0010_0FFF` | 4 KiB | **SiFive Finisher** | — | 标准测试退出器（`0x5555` PASS / `0x3333` FAIL 退出码） |
| `0x0010_1000` | `0x0010_1FFF` | 4 KiB | **Goldfish RTC** | PLIC `IRQ 11` | 标准实时时钟（`TIME_LOW/HIGH` 原子锁存纳秒墙钟与 `ALARM` 闹钟中断） |
| `0x0200_0000` | `0x0200_FFFF` | 64 KiB | **CLINT** | 8 核独立 `MSIP` / `MTIP` | 核内中断器：多核软件中断 IPI 与机器态定时器（联动 `Sstc` `stimecmp`） |
| `0x0C00_0000` | `0x0CFF_FFFF` | 4 MiB | **PLIC** | 16 个 M/S 态中断上下文 | 平台级中断控制器：汇聚 UART (`10`)、VirtIO (`1`)、RTC (`11`) 外部中断 |
| `0x1000_0000` | `0x1000_00FF` | 256 B | **UART0 (16550A)** | PLIC `IRQ 10` | 标准异步串口控制器，无缝桥接 CLI、TUI 与 Web 交互终端 |
| `0x1000_1000` | `0x1000_1FFF` | 4 KiB | **VIRTIO0 (Blk)** | PLIC `IRQ 1` | VirtIO-MMIO v2 块设备，支持 Split Virtqueue 描述符链 DMA 读写 |
| `0x8000_0000` | `0x80FF_FFFF+` | 默认 16 MiB（可配） | **DRAM** | 受 16-PMP / SoftTLB / Cache / 脏页快照保护 | 主物理内存（默认内核加载入口 `0x8000_0000`） |

---

## 四、核心技术与八大标志性创新点

1. **100% 零外部依赖纯 Safe Rust 九模块工程**：全仓严格启用 `#![forbid(unsafe_code)]`，第三方运行时依赖为 **0**，天然适配 openEuler `rpmbuild --offline` 断网构建沙箱，彻底杜绝内存安全漏洞与供应链风险。
2. **耦合 `SoftTLB (uITLB/uDTLB)` + 宏指令融合超循环（`309.5+ MIPS`）**：在完整保留 Sv39 页权限、`PMP` 物理保护、PTE `A/D` 位更新与微架构缓存计数精确性的前提下，缓存热页转换并在 `DecodeCache` 构建期融合高频相邻指令对（`LiConst`、`AuipcAddi`、`ShiftLeftAdd`、`AddiBranchZero`），实现 **13.7x+** 全系统加速且通过 100% `DiffTest` 逐指令锁步验证。
3. **全面支持 RISC-V RVA22/RVA23 标准扩展与硬件安全隔离**：完整落地 34 条 `Zba`/`Zbb`/`Zicond` 指令、监管态零陷入硬件定时器扩展 **`Sstc`（`stimecmp` + `menvcfg.STCE`）** 以及支持 `OFF`/`TOR`/`NA4`/`NAPOT` 与 `L` 锁定位的 **16 项硬件 PMP 单元**。
4. **自研 `SysC -O3` RVA23 优化交叉编译器**：在三地址码层引入局部公共子表达式消除（`CSE`）、条件分支安全无分支化（If-Conversion 生成 `czero.eqz` + `czero.nez`）及变址寻址强度削减（生成 `sh1add`/`sh2add`/`sh3add`），让编译原理优化与现代 ISA 演进同屏可见。
5. **三代微架构同台竞技（5 级顺序 vs 2 发射超标量 vs 4 发射乱序 `OoO`）**：`OooCoreSim` 完整建模 64 项重排序缓冲（`ROB`）、96 个物理寄存器重命名（`RAT/PRF` 消除假相关）、32 项动态唤醒发射队列（`IQ`）与支持 1 周期存储到加载转发（`STLF`）的 16 项加载存储队列（`LSQ`）。
6. **国际顶会级预测/预取与 Berkeley Roofline 天花板分析**：集成 **Seznec TAGE `[4,12,32,96]`**、**Chen & Baer 四状态 RPT 步长预取器**、**多核 SMP MESI 伪共享检测**及纯 Rust 原生渲染的**双对数坐标 Berkeley Roofline `<svg>` 图谱**，自动诊断负载属于算力受限或 L1/L2/DRAM 带宽受限。
7. **香山风格 `DiffTest` 黄金锁步验证 + 类 eBPF `SimProbe` 非侵入探针**：逐退休指令比对快路径与未缓存黄金参考模型的完整架构状态帧；`SimProbe` 通过静态无环与栈深度验证保障宿主绝对安全，实现零客户机扰动的内核追踪与延迟直方图统计。
8. **4KB 稀疏时间旅行调试 + Web / openEuler TUI / GDB 三模驾驶舱**：以 **743x 内存压缩率**支持毫秒级逆向回退至崩溃现场，同时提供浏览器离线 Studio、SSH 服务器原生 ANSI 多窗格 `simcore tui` 及支持 `$bs`/`$bc` 的 GDB RSP 调试桩。

---

## 五、十阶贯通式教学实验体系设计（OS × 体系结构 × 编译原理）

SimCore 配套打造了覆盖本科操作系统、计算机体系结构与编译原理全部核心与高阶主题的**十阶递进式实验套件（`labs/lab1..lab10`）**，全数通过 `simcore lab --verify-all --difftest` 自动化评测与逐指令黄金锁步验证：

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
    subgraph S3["编译、RVA23 与高阶虚存篇 (Labs 7-10)"]
        L6 --> L7["Lab 7: 分支相关性与缓存局部性"]
        L7 --> L8["Lab 8: SysC 优化编译内核 Shell"]
        L8 --> L9["Lab 9: RVA23 位操作/Zicond 与 Sstc 定时器"]
        L9 --> L10["Lab 10: Sv39 按需分页与写时复制 CoW"]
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

---

## 六、openEuler 开源操作系统深度适配方案

1. **原生跨架构零依赖离线构建**：完整适配 openEuler 22.03 / 24.03 LTS 的 **`x86_64`** 与 **鲲鹏 `aarch64` / `riscv64`** 架构，仅需 `dnf install rust cargo gcc` 即可通过 `cargo build --workspace --release --offline` 在无网沙箱中秒级编译。
2. **SSH 云服务器原生终端驾驶舱（`simcore tui`）**：针对高校广泛部署的无桌面 openEuler 实验云主机，内置零依赖 ANSI 多窗格终端调试器，支持通过普通 SSH 会话交互式单步、时间旅行倒退（`b` / `trap`）、切换多核 Hart 与检视 Sv39 页表。
3. **标准 RPM Spec 打包与安全容器化（`packaging/openeuler/`）**：提供遵循 `MulanPSL-2.0` 与 EulerMaker 离线自检规范的 `simcore.spec`、基于 `openeuler/openeuler:24.03-lts` 的多阶段 `Dockerfile.openeuler` 以及自动化基准脚本 `install_openeuler.sh` / `run_benchmarks.py`。
4. **openEuler Linux `perf` 宿主—客户机双层协同剖析**：将宿主机内核 `perf stat` 硬件计数器与客户机 SoftTLB/宏指令融合吞吐、4 发射乱序 IPC、火焰图及 Roofline 图谱联合对照分析。

---

## 七、分阶段开发实施路线与 Git 规范化演进历史

| 阶段 | 里程碑名称 | 核心交付内容 | 验证门禁结果 |
| :--- | :--- | :--- | :--- |
| **Stage 1** | 需求分析、总体大纲与合规基建 | `.gitignore`、`OUTLINE.md`、`LICENSE`、`LICENSE-DOCS`、`packaging/openeuler/*`、`docs/process/01-*.md` | 零隐私文件校验、双开源协议完备 |
| **Stage 2–4** | ISA 基座、QEMU-virt 外设与 Web 原型 | `simcore-isa`、`simcore-hw`、`web/` 初版工作台、`docs/process/02-*.md` | 零警告、零外部依赖、离线隔离验证 |
| **Stage 5–7** | 流水线、时间旅行与前沿微架构子系统 | `simcore-pipeline`、`simcore-trace`、`simcore-frontier`、`docs/frontier-research.md`、`docs/process/03-*.md` | TAGE/RPT/MESI/DiffTest/SimProbe/Kanata 全绿 |
| **Stage 8–12** | SysC 编译器、汇编链、多核 SoftTLB 与 CLI/文档集成 | `simcore-compiler`、`simcore-asm`、`simcore-core`（`309.5 MIPS` SoftTLB）、`simcore-cli`、`labs/lab1..8`、`docs/*` | 8/8 实验 DiffTest 零偏差、回环 HTTP/GDB 全绿 |
| **Stage 13–16** | Wave 4 RVA23、4-Wide OoO、Roofline、CoW 实验与 TUI 终极收官 | `Zba/Zbb/Zicond/Sstc`、Goldfish RTC & 16-PMP、4 发射乱序核、`SysC -O3`、Roofline SVG、宏指令融合、`Labs 9-10`、`simcore tui` 与全套文档同步 | **10/10 实验 100% DiffTest 锁步通过**、全仓 250+ 测试零警告全绿 |

---

## 八、华东区域赛评分标准逐项对标矩阵

| 评分维度 | 官方权重 | 核心评审关注点 | SimCore 旗舰级技术实现与核心得分点 | 仓库核心交付物路径 |
| :--- | :---: | :--- | :--- | :--- |
| **1. 代码实现**<br>（工具实现与实验设计） | **30%** | 系统规模、跨学科深度、现代架构演进与工程测试质量 | 纯 Safe Rust 零依赖构建 **9 大 Crate**：涵盖 RVA23（`Zba/Zbb/Zicond/Sstc`）+ 16-PMP 多核引擎（`309.5+ MIPS` 宏融合超循环）、`SysC -O3` RVA23 编译器、4 发射乱序核（`ROB/PRF/LSQ`）、TAGE/RPT/MESI/Roofline、DiffTest、SimProbe、4KB 时间旅行、火焰图及 Web/TUI/GDB 三模交互，配套 **250+ 项单元与端到端测试** | `crates/simcore-*/`<br>`web/`<br>`labs/lab1..lab10/` |
| **2. 设计文档**<br>（设计方案与实验指导） | **30%** | 架构深度、数学与状态机推导、同类对比及十阶实验指导质量 | 提供总体大纲、系统详细设计书、前沿体系结构研究报告、实测性能与同类工具横向对比报告、openEuler 适配指南、现场答辩手册及十阶完整实验指导书 | `OUTLINE.md`、`README.md`<br>`docs/{design,frontier-research,teaching-guide,comparison-and-benchmarks,openeuler-adaptation,demo-guide}.md` |
| **3. 有助于操作系统教学** | **10%** | 化解黑盒痛点、直观透视高阶 OS 机制与课程全覆盖 | 直观透视 **Sv39 按需分页与 CoW 写时复制**、**Sstc 零陷入时钟**、双核自旋锁 MESI 交互、`-O0..-O3` 编译优化及顺序/超标量/乱序 IPC 演进，配套一键自动评测 | `web/`、`simcore tui`<br>`labs/lab1..lab10/`<br>`docs/teaching-guide.md` |
| **4. 软件工程规范**<br>（文档撰写与代码注释） | **10%** | 模块解耦、`#![forbid(unsafe_code)]`、文档注释、过程记录与开源合规 | 严格的 9-Crate 无环架构；全仓 `cargo doc -D warnings` 零警告；完整多阶段过程记录（含真实边界缺陷排查纪实）；代码 `MulanPSL-2.0` + 文档 `CC-BY-SA 4.0` 合规声明 | `LICENSE`、`LICENSE-DOCS`<br>`docs/process/01..*`<br>`packaging/openeuler/*` |
| **5. 现场演示 + 答辩** | **20%** | 视觉表现力、多模态稳定演示与秒级量化验证冲击力 | 现场同屏展示 Web Studio（SysC `-O3` 编译、CoW 缺页追踪、时间旅行倒退、火焰图 + Roofline 双 SVG）、SSH `simcore tui` 多窗格调试，以及 `simcore lab --verify-all --difftest` 十阶实验秒级通关 | `simcore serve`<br>`simcore tui`<br>`simcore lab --verify-all --difftest`<br>`simcore bench` |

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
- **提交合规核查要点**：确保包含完整源码与构建环境文件、设计文档与十阶实验指导、阶段性过程资料（`docs/process/`）、`README.md` 演示视频链接、`LICENSE` 与 `LICENSE-DOCS` 双开源协议，且全量提交历史严格通过隐私脱敏审查。
