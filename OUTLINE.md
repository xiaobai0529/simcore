# SimCore：面向操作系统教学与全栈微架构剖析的 RISC-V 多核全系统模拟器总体大纲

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

在高校系统能力贯通式培养（“编译原理 + 计算机体系结构 + 操作系统”）与底层内核工程研发中，传统模拟与剖析工具面临四大核心挑战：

1. **仿真快路径优化与指令级正确性的验证盲区**：全系统模拟器引入基本块译码缓存（Decode Cache）与快路径后，极易在特权级切换、CSR 副作用或跨页异常边界产生隐蔽语义偏差；同时学生在编写 Sv39 页表切换与多核唤醒代码时，缺乏实时页表映射透视与**时间旅行逆向回退（Time-Travel Debugging）**机制。
2. **前沿微架构算法在系统教学与剖析中的缺位**：现有教学工具多停留在静态或 2-bit 饱和计数预测，缺乏国际顶会级 **Seznec TAGE 几何历史分支预测器**、**Chen & Baer RPT 硬件步长预取器（含量化缓存污染率）**、**超标量双发射流水线瀑布流**与多核 **SMP MESI 缓存一致性伪共享分析**。
3. **非侵入式内核动态观测与容错压测能力割裂**：在客户机 OS 内插入 `printk` 会改变指令流与缓存状态（Heisenbug 效应），传统模拟器缺乏无需修改客户机二进制的 **类 eBPF 安全字节码动态探针（SimProbe）**、零依赖 **SVG 火焰图 / Perfetto / Konata (`Kanata v0004`) 轨迹导出**及可控**硬件故障注入**。
4. **外部交叉工具链配置沉重**：初学者受困于宿主机 `riscv64-unknown-elf-gcc` 构建环境。原生内嵌**支持裸机/OS 原语的 C 子集优化交叉编译器（SysC）与双遍汇编器**，可实现浏览器与命令行一体化的零配置全栈闭环。

### 1.2 与主流模拟器及开源验证架构的全方位横向对比

**SimCore** 定位于打造**科研与竞赛旗舰级全栈白盒 RISC-V 多核全系统模拟器与非侵入式剖析平台**——在 **9 大纯标准库零外部依赖 Rust Crate** 之上，贯通多核全系统模拟、SysC 优化编译器、超标量微架构与前沿预测/预取器、香山/NEMU 风格 `DiffTest` 锁步验证、类 eBPF 动态探针及时间旅行逆向调试，并原生适配 **openEuler 24.03 LTS**（详细学术综述与推导见 `docs/frontier-research.md`）。

| 对比维度 | QEMU (`TCG` + Plugin) | Spike (`riscv-isa-sim`) | gem5 (`O3` / `Ruby`) | Ripes | 香山 / NEMU `DiffTest` | **SimCore（本项目 9-Crate 旗舰平台）** |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **核心定位** | 动态二进制翻译虚拟化 | RISC-V 官方功能参考模型 | 离散事件微架构科研模拟 | 单核用户态流水线 GUI | 乱序核 RTL 锁步验证框架 | **编译 × 体系结构 × OS 全栈教学与系统剖析平台** |
| **实现与依赖** | C（百万行级，依赖 GLib） | C++（依赖外部构建链） | C++/Python 混合庞大构建 | C++（重度依赖 Qt6） | Chisel/C++ 跨语言动态库 | **纯 Safe Rust 2021（9 大 Crate 100% 零第三方依赖）** |
| **多核与固件** | 多核 SMP（需外部固件） | 多核（纯命令行黑盒） | 多核（全系统启动极慢） | **仅单核用户态** | 面向 RTL 验证负载 | **1..8 核 SMP + 内置 SimSBI（Timer/IPI/RFENCE/HSM/SRST）** |
| **虚存 MMU** | Sv39/48/57（黑盒转换） | Sv39/48（无图形内省） | Sv39/48（配置繁琐） | **无硬件页表与 MMU** | RTL 页表遍历 | **硬件级 Sv39 三级页表遍历 + 实时 VA 位域拆解可视化** |
| **内置编译链** | 无（需外部 GCC/LLVM） | 无（需外部 GCC/LLVM） | 无（需外部交叉工具链） | 仅基础用户态汇编器 | 无内置编译器 | **内置 SysC 优化交叉编译器 (`-O0/-O1/-O2`) + 双遍汇编 + ELF64** |
| **分支与预取** | 无微架构预测/预取模型 | 无预测器与硬件预取 | LTAGE / Stride（笨重） | 仅静态/2-bit 简单预测 | RTL TAGE-SC + SMS 预取 | **5 类经典预测器 + Seznec TAGE `[4,12,32,96]` + Chen & Baer RPT 预取** |
| **流水线与一致性** | 无原生时序与 MESI 模型 | 仅基础单核 Cache 计数 | O3PipeView + Ruby MESI | 单发射五级（无多核） | 依赖重型波形查看器 | **5 级/双发射超标量时序 + 多核 SMP MESI + 原生 `Kanata v0004` 导出** |
| **锁步验证与探针** | C 插件需编译 `.so`，无锁步 | 常作被动参考端 | Python Probe 耦合深 | 无系统探针与锁步验证 | **原生逐指令 `DiffTest`** | **内置 `DiffTest` 等价性证书 + 类 eBPF 安全字节码探针 `SimProbe`** |
| **逆向与剖析容错** | 录制重放配置繁重 | 无火焰图、无逆向回退 | 无时间旅行与内置火焰图 | 仅短步回退，无系统剖析 | GB 级波形转储 | **4KB 脏页增量时间旅行逆向调试 + SVG 火焰图/Perfetto + 故障注入** |
| **openEuler 适配** | 多库构建复杂 | 需手动编译适配 | 编译耗时数十分钟以上 | 服务器端缺图形栈难部署 | 工具链庞杂 | **原生 `--offline` 秒级构建 + 标准 RPM Spec + 容器 + `perf` 协同** |

---

## 二、核心设计理念：编译技术 × 计算机体系结构 × 操作系统原理 三维贯通

SimCore 构建了从高级系统语言编译优化到微架构前沿预测预取、再到多核操作系统非侵入式可观测性的**全栈三维闭环架构**：

```mermaid
flowchart TB
    subgraph COMP["第一维：编译技术与二进制工具链 (simcore-compiler + simcore-asm)"]
        C1["SysC 系统级 C 子集前端 (指针缩放/自然对齐结构体/裸机 MMIO 与 CSR 原语)"]
        C2["三地址码 (TAC IR) 与多级优化器 (-O0/-O1/-O2 常量折叠传播/强度削减/DCE/窥孔活性分析)"]
        C3["双遍 RV64IMAC 汇编器 (宏伪指令展开/%hi/%lo/%pcrel 重定位) 与双向 ELF64 生成解析"]
        C4["基本块译码缓存 (Basic-Block Decode Cache) 与 FENCE.I / 写代码页精确一致性维护"]
    end

    subgraph ARCH["第二维：计算机体系结构与前沿微架构 (simcore-isa + simcore-hw + simcore-pipeline + simcore-frontier)"]
        A1["RV64IMAC (16 位 RVC 透明归一化 + A 原子扩展) + M/S/U 特权规范 + QEMU-virt 外设总线"]
        A2["5 级顺序 / 双发射超标量时序流水线 + SMP 多核 MESI 侦听一致性与伪共享检测"]
        A3["Seznec TAGE 几何历史分支预测器 L=[4,12,32,96] + Chen & Baer 四状态 RPT 步长预取器"]
        A4["香山/NEMU 风格 DiffTest 逐退休指令锁步黄金比对 + Konata (Kanata v0004) 轨迹导出"]
    end

    subgraph OS["第三维：操作系统原理与非侵入式观测 (simcore-core + simcore-trace + simcore-frontier + labs)"]
        O1["1..8 核 SMP 协同调度、内置 SimSBI 固件 (HSM/IPI/Timer/SRST) 与 Sv39 三级页表遍历"]
        O2["类 eBPF 静态验证字节码内核探针虚拟机 (SimProbe: CounterMap + Log2 延迟直方图)"]
        O3["4KB 脏页增量快照时间旅行逆向调试 (step_back / reverse_to_last_trap)"]
        O4["纯 Rust 原生交互式 SVG 火焰图、Perfetto 多轨时序导出与硬件故障注入韧性评测"]
    end

    COMP -->|"生成可对照 IR 与带符号表 ELF64"| ARCH
    ARCH -->|"提供周期/MPKI/预取覆盖率/DiffTest 证明"| OS
    OS -->|"驱动系统级负载验证与非侵入动态插桩"| COMP
```

---

## 三、系统总体架构与九大模块划分

### 3.1 九大 Crate 模块分层架构图

SimCore 由 **9 个零第三方外部依赖的纯 Safe Rust Crate**、**离线自包含 Web 驾驶舱 (`web/`)**、**八阶贯通式教学实验 (`labs/`)** 及 **openEuler 打包工程 (`packaging/openeuler/`)** 构成严格有向无环图（DAG）：

```mermaid
flowchart TD
    subgraph CLIENTS["可视化驾驶舱与外部标准工具接入层"]
        WEB["Web 全栈系统剖析工作台 (web/index.html + style.css + app.js)"]
        GDB["标准 GDB 客户端 (gdb-multiarch / VS Code)"]
        EXT["Konata 流水线查看器 / Perfetto UI / SVG 火焰图 / openEuler perf"]
    end

    subgraph SERVICE["统一命令门户与协议网关层 (crates/simcore-cli)"]
        CLI["simcore CLI (run / compile / asm / disasm / serve / gdb / difftest / probe / grade / bench)"]
        HTTP["零依赖 HTTP/1.1 RESTful API 服务 (/api/*)"]
        RSP["GDB Remote Serial Protocol 调试桩 (:1234)"]
    end

    subgraph ENGINE_TOOLCHAIN["多核全系统引擎与自研编译工具链层"]
        CORE["多核全系统核心引擎 (crates/simcore-core)\n1..8 Hart SMP | SimSBI | Sv39 MMU | Decode Cache | 快路径与黄金路径"]
        COMP_CRATE["SysC 优化交叉编译器 (crates/simcore-compiler)\nLexer/Parser/Sema | TAC IR | O0/O1/O2 优化与窥孔活性检查 | RV64 Codegen"]
        ASM["双遍汇编器与 ELF64 工具链 (crates/simcore-asm)\n伪指令展开 | %hi/%lo/%pcrel 重定位 | ELF64 构建与符号表解析"]
    end

    subgraph FRONTIER_TRACE_PIPE["微架构仿真、前沿研究子系统与时间旅行层"]
        FRONT["前沿微架构与非侵入探针 (crates/simcore-frontier)\nSeznec TAGE | Chen & Baer RPT 预取 | DiffTest 引擎 | SimProbe VM | Kanata v0004"]
        PIPE["超标量流水线与多核一致性 (crates/simcore-pipeline)\n5级/双发射时序 | Bimodal/GShare/Tournament+BTB+RAS | SMP MESI"]
        TRACE["时间旅行、火焰图与故障注入 (crates/simcore-trace)\n4KB 脏页增量快照回退 | SVG FlameGraph | Chrome/Perfetto JSON | FaultInjector"]
    end

    subgraph BASE["底层硬件外设总线与指令集基座层"]
        HW["系统总线与设备模型 (crates/simcore-hw)\nSystemBus | DRAM | CLINT | PLIC | UART16550 | VirtIO-Blk | L1/L2/TLB | FDT(.dtb)"]
        ISA["RISC-V 架构规范层 (crates/simcore-isa)\nRV64IMAC+Zicsr+Zifencei+Priv | 16位 RVC 归一化 | 32位编码 | 反汇编 | CSR/Trap"]
    end

    LABS["八阶递进式 OS / 体系结构 / 编译优化实验套件 (labs/lab1..lab8)"]

    WEB <-->|"REST JSON"| HTTP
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
| `crates/simcore-isa` | 指令集与特权规范基座 | 定义 RV64IMAC + Zicsr + Zifencei + M/S/U 特权级 `Instr` AST、`PrivMode`、`Trap`（中断置位 bit 63）、全量 CSR/PMP 掩码、16 位 RVC 压缩指令透明展开解码器、`encode_u32` 编码器与反汇编器 | **0（纯 `std`）** |
| `crates/simcore-hw` | 硬件总线、外设与设备树 | 实现 QEMU-`virt` 多核兼容 `SystemBus`、`Dram`、`Uart16550`、`Clint`（8 核定时器/IPI）、`Plic`（16 上下文）、`VirtioBlk`（Virtqueue 描述符链 DMA 扇区读写）、L1/L2/ASID-TLB 剖析器及大端序 FDT v17 `.dtb` 生成器 | **0（纯 `std`）** |
| `crates/simcore-pipeline` | 超标量流水线与多核 MESI | 实现经典 5 级顺序与双发射超标量周期精确时序仿真器（建模 RAW/Load-Use/乘除/结构与控制冲刷，渲染 ASCII 瀑布图）、5 种分支预测器（含 BTB 与 16 项 RAS）及 1..8 核 SMP MESI 侦听一致性与伪共享检测器 | **0（纯 `std`）** |
| `crates/simcore-compiler` | SysC 优化型交叉编译器 | 面向裸机与 OS 开发的 C 子集编译器：支持指针缩放、结构体、全局数组及 `mmio_*`/`csr_*`/`ecall`/`asm` 原语；含 `TAC IR` 与 `-O0/-O1/-O2` 多遍优化（常量折叠传播、强度削减、DCE、带前向活性检查的 RV64 窥孔优化） | **0（纯 `std`）** |
| `crates/simcore-asm` | 双遍汇编器与 ELF64 工具链 | 支持全套段伪操作、任意 64 位立即数 `li` 与 `la`/`call` 伪指令展开、`%hi`/`%lo`/`%pcrel` 重定位，内置双向 `ELF64`（含 `.symtab`/`.strtab` 符号表生成与外部 GCC/Rust ELF 解析） | **0（纯 `std`）** |
| `crates/simcore-trace` | 时间旅行、火焰图与故障注入 | 基于 4KB 脏页增量快照实现 O(1) 检查点恢复与确定性重放（`step_back` / `reverse_to_last_trap`）；纯 Rust 渲染交互式 **SVG 火焰图**与 **Chrome/Perfetto JSON**；提供周期/单次硬件故障注入与恢复审计引擎 | **0（纯 `std`）** |
| `crates/simcore-frontier` | 前沿微架构与非侵入式观测 | 实现 **Seznec TAGE `[4,12,32,96]` 预测器**、**Chen & Baer 四状态 RPT 步长预取器**、**香山/NEMU 风格 `DiffTest` 锁步验证引擎**、类 eBPF 静态验证字节码内核探针虚拟机 **`SimProbe`** 及 **`Kanata v0004` Konata 导出/解析器** | **0（纯 `std`）** |
| `crates/simcore-core` | 多核 SMP 全系统引擎与 SimSBI | 驱动 `1..8` 个 RISC-V Hart 轮转协同执行，内置 **SimSBI** 机器态固件（Legacy + Base/TIME/IPI/RFENCE/HSM/SRST）、硬件级 Sv39 三级页表遍历器、基本块译码缓存及无副作用页表/Trap 内省器 | **0（纯 `std`）** |
| `crates/simcore-cli` | CLI、Web 后端、GDB 桩与评测 | 提供单一 `simcore` 可执行入口：集成命令行批处理、HTTP JSON API 服务、GDB RSP 远程调试桩、DiffTest 与微架构基准评测（`bench`）及八阶教学实验自动评分器（`grade`） | **0（纯 `std`）** |
| `web/` | SimCore Studio 可视化驾驶舱 | 零外部 CDN 原生工作台：覆盖时间旅行倒退控制、多核 Hart 切换、在线汇编与 **SysC 编译 IR 对比**、Sv39 虚存计算器、**流水线瀑布流 & TAGE/RPT/MESI/DiffTest 前沿仪表盘**、内嵌 SVG 火焰图预览与一键轨迹下载 | **0（零外部 CDN）** |
| `labs/` | 八阶跨学科贯通式教学实验 | 从裸机 UART、时钟中断、Sv39 分页、SimOS 抢占多任务、VirtIO 块驱动、多核 SMP 原子自旋锁、分支与缓存局部性微架构剖析，直至 SysC 高级语言诊断内核的八阶完整可评测实验 | 自包含可编译运行 |

### 3.3 全系统物理内存映射规范（QEMU `virt` 多核兼容布局）

| 物理起始地址 | 物理结束地址 | 大小 | 设备模块 | 中断与多核特性 | 功能说明 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `0x0000_1000` | `0x0000_1FFF` | 4 KiB | Boot ROM / FDT | `a0 = hartid`, `a1 = dtb_pa` | 复位引导序列与自动生成的大端序 FDT (`.dtb`, `0xd00dfeed`) 存放区 |
| `0x0200_0000` | `0x0200_FFFF` | 64 KiB | **CLINT** | 8 核独立 `MSIP` / `MTIP` | 核内中断器：管理多核核间软件中断 IPI (`msip`) 与定时器比较 `mtimecmp` |
| `0x0C00_0000` | `0x0CFF_FFFF` | 4 MiB | **PLIC** | 16 个 M/S 态中断上下文 | 平台级中断控制器：支持 IRQ 1..31 优先级、阈值过滤及 Claim/Complete |
| `0x1000_0000` | `0x1000_00FF` | 256 B | **UART0 (16550A)** | PLIC `IRQ 10` | 标准字节寻址异步串口，对接 CLI 终端与 Web 交互控制台 |
| `0x1000_1000` | `0x1000_1FFF` | 4 KiB | **VIRTIO0 (Blk)** | PLIC `IRQ 1` | VirtIO-MMIO v2 块设备，支持三段式 Virtqueue 描述符链 DMA 扇区读写 |
| `0x8000_0000` | `0x80FF_FFFF+` | 默认 16 MiB（可配） | **DRAM** | 受 Cache / RPT / MESI / 脏页快照监控 | 主物理内存（默认内核加载基址 `0x8000_0000`） |

---

## 四、核心技术与七大标志性创新点

### 4.1 100% 零外部依赖纯 Safe Rust 九模块架构

全仓 9 个 Rust Crate 均严格启用 `#![forbid(unsafe_code)]` 且 `[dependencies]` 第三方库数量为 **0**。从编译器词法/IR 优化器、ELF64 与 FDT 二进制打包、多核 Sv39 执行核、TAGE/RPT/MESI 微架构模型、类 eBPF 字节码校验虚拟机、SVG 火焰图生成器到 HTTP/1.1 与 GDB RSP 协议栈全部自主手写实现，兼顾内存安全、教学可读性与 openEuler 断网沙箱一键离线构建。

### 4.2 自研 SysC 优化交叉编译器与双遍 ELF64 工具链

`simcore-compiler` 与 `simcore-asm` 构成自给自足的裸机编译流水线：
- **SysC 语言与优化器**：支持多级指针缩放、结构体自然对齐与 `mmio_*`/`csr_*`/`ecall`/`asm` 系统内建原语；内置 `TAC IR` 多遍优化（常量折叠传播、2 的幂乘除强度削减、死代码消除及带寄存器前向活性验证的 RV64 窥孔优化），并通过锁步执行测试严格证明 `-O0 == -O1 == -O2` 语义等价；
- **双向 ELF64 符号闭环**：双遍汇编器直接产出带 `.symtab`/`.strtab` 符号表的标准 `ELF64` 镜像，使后续 `ExecutionProfiler` 火焰图与 `SimProbe` 符号挂载无需外部 `nm`/`objdump` 即可自动解析函数名。

### 4.3 多核 SMP + 内置 SimSBI 固件 + 基本块译码缓存与 `DiffTest` 黄金锁步验证

- **多核 SMP 与 SimSBI**：支持 `1..8` 个 Hart 协同运行，内置 **SimSBI** 固件完整覆盖 Legacy 控制台及标准 Base / TIME / IPI / RFENCE / HSM（`hart_start`/`stop`/`status`）/ SRST 扩展，支撑多核自旋锁与核间中断实验；
- **快路径与 `DiffTest` 闭环验证**：引入基本块译码缓存（Decode Cache）加速连续执行，同时借鉴**香山处理器与南大 NEMU 的 `DiffTest` 架构**，在 `simcore-frontier` 中提供逐退休指令比对 `ArchStateFrame`（32 个 GPR + 核心特权 CSR + PC + 特权级）的锁步差分引擎与 `EquivalenceCertificate` 形式化等价性证明报告，确保快路径优化零语义偏差。

### 4.4 国际顶会级微架构建模：Seznec TAGE 预测器、Chen & Baer RPT 预取器与多核 MESI

突破传统教学模拟器的微架构深度上限：
- **Seznec TAGE 分支预测器**：实现基础 Bimodal 表 `T0` 叠加 4 组几何历史长度标记表 `L = [4, 12, 32, 96]`（循环移位折叠全局历史哈希 CSR、最长匹配 Provider 与次长 AltPred 仲裁、3-bit 预测计数与 2-bit `u` 有用位周期老化），实时对比 TAGE 与 Bimodal 的 **MPKI（每千条指令误预测数）**；
- **Chen & Baer 四状态 RPT 步长预取器**：按访存指令 PC 维护 `Init -> Transient -> Steady / NoPred` 四状态转移，支持可配置预取度（Degree）与紧邻行回退策略，精确统计**预取准确率、缺失覆盖率与缓存污染率（Pollution Rate）**；
- **超标量时序与多核 MESI 侦听一致性**：支持单发射 5 级与双发射超标量对比、导出兼容东京大学 **Konata** 可视化器的 `Kanata v0004` 标准流水线轨迹，并实时捕获多核写同一 64B 缓存行的 **MESI 伪共享乒乓事件**。

### 4.5 类 eBPF 安全字节码动态内核探针虚拟机（`SimProbe`）

为解决内核观测的侵入性难题，`simcore-frontier` 创新设计了运行于模拟器宿主侧的 **`SimProbe` 非侵入式探针虚拟机**：
- 支持在任意 `PC`、内核符号入口、Trap 陷入、系统调用或 TLB 缺失事件上动态挂载探针程序，对客户机指令流与缓存状态实现**零扰动（Zero Guest Overhead）**；
- 内置加载期**静态字节码校验器（`verify_bytecode`）**，严格验证无后向跳转（有界步数终止保证）与操作数栈深度上界，安全驱动键值聚合表 `CounterMap` 与 64 桶 `Log2LatencyHistogram` 延迟分布直方图。

### 4.6 4KB 脏页增量时间旅行逆向调试与原生 SVG 火焰图 / 故障注入

`simcore-trace` 将现代系统级排障利器引入教学与竞赛环境：
- **4KB 脏页写时差分快照**：仅记录相对基线发生修改的 4KiB 物理页帧，结合 `plan_rewind` O(1) 检查点恢复与确定性前向重放，支持毫秒级**逆向单步**与**一键回退至上次异常触发点**；
- **全栈剖析与韧性压测**：零外部脚本直出交互式 **SVG 火焰图**与 **Chrome/Perfetto JSON** 追踪文件，并配套支持 DRAM 比特翻转、VirtIO 扇区损坏、虚假中断等确定性硬件故障注入。

---

## 五、八阶贯通式教学实验体系设计（OS × 体系结构 × 编译原理）

紧扣“有助于操作系统教学（10%）”指标，SimCore 构建了从裸机汇编、虚拟内存、多任务微内核、块驱动，延伸至多核 SMP 同步、分支/缓存局部性微架构剖析与高级语言 SysC 优化编译的**八阶贯通式教学实验套件（`labs/`）**：

```mermaid
flowchart LR
    subgraph P1["第一阶梯：裸机驱动与特权虚存"]
        L1["Lab 1: 裸机启动与 UART"] --> L2["Lab 2: 时钟中断与异常委托"]
        L2 --> L3["Lab 3: Sv39 三级页表与高半核跳转"]
    end
    subgraph P2["第二阶梯：微内核调度与存储 I/O"]
        L3 --> L4["Lab 4: SimOS 多任务抢占与系统调用"]
        L4 --> L5["Lab 5: VirtIO-MMIO 块设备 DMA 读写"]
    end
    subgraph P3["第三阶梯：多核同步、微架构与编译优化"]
        L5 --> L6["Lab 6: 双核 SMP 唤醒与原子自旋锁"]
        L6 --> L7["Lab 7: 分支相关性与缓存局部性剖析"]
        L7 --> L8["Lab 8: SysC 优化编译内核诊断 Shell"]
    end
```

| 实验目录与标识 | 实验名称 | 贯通知识域 | 实验核心机制与 `simcore grade` 自动评测通过准则 |
| :--- | :--- | :--- | :--- |
| **`lab1_hello_uart`** | 裸机启动与 NS16550A 串口驱动 | 体系结构 / MMIO | 初始化栈指针，轮询 `0x1000_0000` LSR/THR 寄存器输出 `[PASS] Lab1: Hello UART16550A from SimCore!` 并经 SimSBI SRST 关机 |
| **`lab2_trap_timer`** | M/S 特权级委托与 CLINT 时钟中断 | 特权架构 / 中断 | 配置 `medeleg`/`mideleg`，编程 `mtimecmp` 完成 3 次周期时钟中断与 S 态 `ecall` 往返，输出 `[PASS] Lab2` 验证标志 |
| **`lab3_sv39_paging`** | Sv39 三级页表构建与高地址虚存映射 | 体系结构 / 虚存 | 构建三级页表建立恒等映射、UART 映射及高半核别名 `0xFFFF_FFC0_8000_0000`，写 `satp` + `sfence.vma` 并跨高地址跳转 |
| **`lab4_preempt_sched`** | SimOS 多任务调度器与系统调用 | 操作系统核心 | 维护 3 个并发任务上下文帧（`ra`/`sp`/`s0..s11`/`sepc`），通过 `sys_write`/`sys_yield`/`sys_exit` 完成多任务交替调度 |
| **`lab5_virtio_blk`** | VirtIO-MMIO 块设备描述符链驱动 | 操作系统 / 存储 | 配置三段式 Split Virtqueue 将魔数数据块写入第 0 扇区再读回独立内存缓冲区，逐字节校验和比对通过 |
| **`lab6_smp_spinlock`** | 双核 SMP 唤醒与原子自旋锁同步 | **多核 OS × 一致性** | 主核调用 SimSBI HSM `sbi_hart_start` 唤醒从核，双核基于 RV64A 原子指令并发累加共享计数器各 100 次，验证精确和为 `200` 及 MESI 状态跃迁 |
| **`lab7_branch_locality`** | 分支可预测性与缓存步长局部性剖析 | **前沿微架构剖析** | 运行规律分支 vs 伪随机分支及行优先 vs 跨缓存行（Stride-64）数组遍历，定量对比 TAGE vs Bimodal MPKI、RPT 预取收益与 L1-D 命中率 |
| **`lab8_sysc_shell`** | 基于 SysC 编译器的高级语言诊断内核 | **编译技术 × OS** | 使用 SysC 语言结构体、指针、数组及 `csr_read`/`mmio_write8` 编写嵌入式内核诊断与校验 Shell，对比 `-O0/-O1/-O2` IR 消减率与运行周期 |

---

## 六、openEuler 开源操作系统深度适配方案

SimCore 从编译依赖、软件包规范、安全容器到内核性能子系统四个维度与 **openEuler 24.03 LTS** 深度融合：

1. **openEuler 原生多架构零依赖离线构建**：同时兼容 openEuler 主力架构 **`x86_64`** 与 **鲲鹏 `aarch64` / `riscv64`**；依托 9 大 Crate 零第三方外部依赖特性，在断网隔离的 openEuler 环境中仅凭系统源 `dnf install rust cargo gcc` 即可通过 `cargo build --workspace --release --offline` 秒级编译。
2. **标准 openEuler RPM 打包规范（`packaging/openeuler/simcore.spec`）**：采用木兰宽松许可证 v2（`MulanPSL-2.0`），在 `%build` 与 `%check` 中全程启用 `--offline` 构建并自动运行全量单元与集成测试，将可执行文件与 `web/`、`labs/` 标准化安装至 `/usr/bin/simcore` 与 `/usr/share/simcore`。
3. **openEuler 24.03 LTS 容器化交付（`packaging/openeuler/Dockerfile.openeuler`）**：基于官方 `openeuler/openeuler:24.03-lts` 两阶段构建最小化运行镜像，配置非特权 `simcore` 账户与 HTTP 健康探针，一键暴露 `:8080` Web 工作台与 `:1234` GDB 调试服务。
4. **openEuler Linux `perf` 宿主—客户机双层协同剖析（`install_openeuler.sh perf-bench`）**：联合采集宿主机 Linux `perf stat` 硬件 PMU 指标与 SimCore 内部 Decode Cache、TAGE MPKI、RPT 预取覆盖率及客户机火焰图，实现从宿主硬件到客户机内核的全栈性能透视。

---

## 七、分阶段开发实施路线与 Git 规范化提交计划

| 阶段 | 里程碑名称 | 核心交付内容 | 质量门禁（Verification Gate） |
| :--- | :--- | :--- | :--- |
| **Stage 1** | 需求分析、总体大纲与合规基建 | `.gitignore` 隐私防线、`OUTLINE.md`、`LICENSE`、`LICENSE-DOCS`、`packaging/openeuler/*`、`docs/process/01-*.md` | 暂存区零隐私文件校验、双开源协议合规 |
| **Stage 2–4** | ISA 基座、QEMU-virt 外设与 Web 原型 | `simcore-isa`（31 项测试）、`simcore-hw`（28 项测试）、`web/` 工作台、`docs/process/02-*.md` | 零警告、零外部依赖、`node --check` 与离线隔离验证 |
| **Stage 5–7** | 超标量流水线、时间旅行与前沿微架构研究 | `simcore-pipeline`（29 项测试）、`simcore-trace`（26 项测试）、`simcore-frontier`（30 项测试）、`docs/frontier-research.md`、`docs/process/03-*.md` | TAGE/RPT/MESI/DiffTest/SimProbe/Kanata/SVG 火焰图全量单测通过 |
| **Stage 8–9** | SysC 编译器、双遍汇编器、多核引擎与八阶实验 | `simcore-compiler`（38+ 项锁步测试）、`simcore-asm`、`simcore-core`（多核 SMP + SimSBI + Sv39）、`labs/lab1..lab8`、升级版 `web/` | `-O0/-O1/-O2` 锁步等价、多核原子与 Sv39 测试全绿 |
| **Stage 10** | 统一 CLI/HTTP/GDB 集成、文档终审与基准报告 | 根 `Cargo.toml`、`simcore-cli`、完整架构文档与八阶实验指导手册、`README.md` 与基准评测报告 | `cargo test --workspace` 全绿、`simcore grade --all` 八阶实验 100% 通关 |

---

## 八、华东区域赛评分标准逐项对标矩阵

| 评分维度 | 官方权重 | 核心评审关注点 | SimCore 旗舰级技术实现与得分亮点 | 仓库核心交付物路径 |
| :--- | :---: | :--- | :--- | :--- |
| **1. 代码实现**<br>（工具实现与实验设计） | **30%** | 系统工程体量、跨学科创新深度、算法含金量与测试覆盖率 | 纯 Safe Rust 零依赖实现 **9 大核心 Crate**：涵盖多核 RV64IMAC+Sv39+SimSBI 引擎、SysC 优化编译器、双遍汇编器+ELF64、双发射流水线+MESI、Seznec TAGE+Chen&Baer RPT、香山风格 DiffTest、类 eBPF SimProbe 探针、4KB 时间旅行调试、SVG 火焰图/Perfetto/Kanata 导出及 GDB/HTTP 服务，逾 **200+ 项自动化测试**保驾护航 | `crates/simcore-*/`<br>`web/`<br>`labs/lab1..lab8/` |
| **2. 设计文档**<br>（设计方案与实验指导） | **30%** | 架构论证深度、前沿算法数学推导、同类模拟器横向对比与实验手册完备度 | 提供总体大纲、前沿微架构与非侵入观测研究报告（`docs/frontier-research.md`）、系统架构详述、量化对比实验数据及八阶实验指导手册 | `OUTLINE.md`<br>`docs/frontier-research.md`<br>`docs/**`、`README.md` |
| **3. 有助于操作系统教学** | **10%** | 对教学痛点的解决力度、白盒可视化体验与跨课程实验闭环 | 浏览器在线编写汇编与 SysC 并对比优化前后 IR、Sv39 虚存位域实时拆解、一键时间旅行倒退定位内核崩溃、流水线瀑布流与 TAGE/MESI 直观实验，配套 `simcore grade` 一键自动评分 | `web/`<br>`labs/lab1..lab8/`<br>实验指导书 |
| **4. 软件工程规范**<br>（文档撰写与代码注释） | **10%** | 模块边界清晰度、`#![forbid(unsafe_code)]`、中英文文档注释、Git 历史与开源合规 | 9-Crate 严格 DAG 分层；公开接口配备详尽文档注释且 `cargo doc -D warnings` 零警告；完整多阶段过程文档；代码 `MulanPSL-2.0` + 文档 `CC-BY-SA 4.0` 合规声明 | `LICENSE`、`LICENSE-DOCS`<br>`docs/process/01..*`<br>`packaging/openeuler/*` |
| **5. 现场演示 + 答辩** | **20%** | 现场交互视觉冲击力、前沿指标实时呈现与自动化验证流畅度 | 现场通过 SimCore Studio 演示 SysC 在线编译加载、Sv39 页表透视、时间旅行逆向回退、内嵌 SVG 火焰图与 DiffTest 等价性徽标，配合命令行秒级跑通八阶实验评测 | `simcore serve`<br>`simcore grade --all`<br>`simcore bench` |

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
- **提交合规核查要点**：确保包含完整源码与构建环境文件、设计文档与八阶实验指导、阶段性过程资料（`docs/process/`）、`README.md` 演示视频链接、`LICENSE` 与 `LICENSE-DOCS` 双开源协议，且全量提交历史严格通过隐私脱敏审查。
