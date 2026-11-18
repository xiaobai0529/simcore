# SimCore：面向操作系统教学与全栈系统剖析的 RISC-V 多核全系统模拟器总体大纲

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

在当前高校系统能力培养（“编译原理 + 计算机体系结构 + 操作系统”贯通式课程体系）与底层内核研发中，现有模拟器与调试剖析工具存在四大突出痛点：

1. **特权级与分页开启瞬间的“黑盒盲区”**：在传统全系统模拟器中，内核执行 `csrw satp` 开启 Sv39 分页、多核 SMP 唤醒或 `sret`/`mret` 切换特权级时，一旦页表项（PTE）标志位或栈帧布局出错，往往直接陷入连环异常死循环，缺乏非侵入式的页表映射实时透视与**时间旅行逆向回退调试（Time-Travel Debugging）**能力。
2. **微架构行为与多核一致性不可观测**：传统功能级模拟器无法展示指令级流水线冒险（Load-Use Stall / 分支预测冲刷）、超标量双发射配对以及多核 SMP 下的 **MESI 缓存一致性风暴与伪共享（False Sharing）**，导致操作系统课程中的自旋锁优化、`SFENCE.VMA` ASID 刷新策略沦为纸面概念。
3. **内核性能剖析与可靠性测试割裂**：传统模拟环境难以零成本导出内核级调用栈 **SVG 火焰图（FlameGraph）**、**Chrome/Perfetto 时序追踪轨**，且缺乏可控的**硬件故障注入（DRAM 位翻转、虚假中断、磁盘扇区损坏）**手段来验证操作系统的容错韧性。
4. **交叉编译环境沉重**：初学者往往受困于宿主机 `riscv64-unknown-elf-gcc` 工具链配置。若模拟器能原生内嵌一款**支持裸机/OS 内建原语的 C 子集优化交叉编译器（SysC）与双遍汇编器**，即可在任意环境（乃至浏览器端）实现“C/汇编源码 -> IR 优化透视 -> 多核全系统运行 -> 可视化剖析”的零门槛闭环。

### 1.2 与主流同类系统模拟器的全方位对比

**SimCore** 定位于打造**旗舰级全栈白盒 RISC-V 多核全系统模拟器与系统剖析平台**——在零第三方外部依赖的纯 Rust 架构上，将**多核全系统模拟（Multi-Hart SMP + SimSBI + Sv39）**、**优化型系统语言编译器（SysC）**、**周期精确超标量流水线与 MESI 一致性仿真**、**时间旅行逆向调试与火焰图剖析**融为一体，并深度适配 **openEuler 24.03 LTS**。

| 对比维度 | QEMU (`qemu-system-riscv64`) | Spike (`riscv-isa-sim`) | Ripes | **SimCore（本项目旗舰架构）** |
| :--- | :--- | :--- | :--- | :--- |
| **核心定位** | 工业级动态二进制翻译虚拟化 | RISC-V 官方指令集参考模型 | 单核用户态流水线教学 GUI | **面向 OS 教学、编译优化与微架构剖析的多核全系统白盒平台** |
| **实现语言与依赖** | C（百万行级，重度依赖 GLib 等） | C++（依赖外部构建脚本与 DTC） | C++（重度依赖 Qt6 图形栈） | **纯 Rust 2021（8 大 Crate 全栈 100% 零第三方外部依赖）** |
| **多核与特权固件** | M/S/U + 多核 SMP（需外部 OpenSBI） | M/S/U + 多核（命令行黑盒） | **仅单核用户态**（无特权级） | **1..8 核 SMP + 内置 SimSBI 固件（Timer/Console/IPI/HSM）** |
| **虚拟内存 MMU** | Sv39/48/57（TCG 隐藏转换过程） | Sv39/48（无可视化透视） | **不支持 MMU 与硬件页表** | **硬件级 Sv39 三级页表遍历 + 实时 VA 位域拆解与页表可视化** |
| **系统外设与总线** | 完整 `virt` 外设 | 最小 CLINT / HTIF | 简单内存映射 LED | **QEMU-`virt` 兼容：CLINT + PLIC + 16550A UART + VirtIO-Blk + FDT** |
| **内置编译工具链** | 无（强依赖外部 GCC/LLVM） | 无（强依赖外部 GCC/LLVM） | 仅用户态基础汇编器 | **内置 SysC 优化交叉编译器 (`-O0/-O1/-O2`) + 双遍汇编器 + ELF64** |
| **微架构时序与多核缓存** | 无原生流水线/MESI 教学模型 | 仅基础单核 Cache 计数 | 单发射五级流水线（无多核 MESI） | **五级/双发射超标量时序 + 5 种分支预测器 + L1/L2/TLB + 多核 MESI** |
| **逆向调试与剖析容错** | 逆向录制重放配置极其繁琐 | 无火焰图、无逆向回退 | 仅短步回退，无系统级剖析 | **4KB 脏页增量时间旅行逆向调试 + SVG 火焰图/Perfetto + 故障注入** |
| **openEuler 深度适配** | 多库构建复杂 | 手动编译安装 | 服务器环境缺图形库难部署 | **原生 `--offline` 离线构建 + 标准 RPM Spec + 容器 + `perf` 双层剖析** |

---

## 二、核心设计理念：编译技术 × 计算机体系结构 × 操作系统原理 三维贯通

紧扣华东区域赛技术方案对“综合运用编译技术、操作系统、计算机体系结构知识”的高阶要求，SimCore 构建了横向贯通底层软硬件栈的**三维一体协同架构**：

```mermaid
flowchart TB
    subgraph COMP["第一维：编译技术 (simcore-compiler + simcore-asm)"]
        C1["SysC 系统级 C 子集词法/语法/语义类型检查 (指针/结构体/OS内建原语)"]
        C2["三地址中间表示 (TAC IR) 与多级优化器 (-O0/-O1/-O2 常量折叠/强度削减/DCE/窥孔)"]
        C3["双遍 RISC-V 64 汇编器 (伪指令展开/跨段重定位) 与 ELF64 加载器"]
        C4["基本块译码缓存 (Basic-Block Decode Cache) 消除重复取指解码开销"]
    end

    subgraph ARCH["第二维：计算机体系结构 (simcore-isa + simcore-hw + simcore-pipeline)"]
        A1["RV64IMAC (含 16 位 RVC 压缩指令与原子扩展) + M/S/U 特权架构"]
        A2["5 级顺序 / 双发射超标量周期精确流水线 + ASCII 瀑布流可视化"]
        A3["硬件分支预测套件 (AlwaysNT / BTFNT / Bimodal / GShare / Tournament + BTB + RAS)"]
        A4["L1-I/L1-D/L2 组相联 Cache + ASID-TLB + 1..8 核 SMP MESI 侦听一致性与伪共享检测"]
    end

    subgraph OS["第三维：操作系统原理与系统可靠性 (simcore-core + simcore-trace + labs)"]
        O1["多核 SMP 调度、SimSBI 固件服务 (HSM/IPI/Timer) 与 CLINT/PLIC 中断委托"]
        O2["Sv39 三级页表硬件遍历、缺页异常精确报告与 VirtIO-MMIO 描述符链 DMA"]
        O3["4KB 脏页增量快照时间旅行逆向调试 (step_back / reverse_to_last_trap)"]
        O4["内核调用栈 SVG 火焰图、Perfetto 时序导出与硬件故障注入韧性评测"]
    end

    COMP -->|"产出可透视 IR 与 RV64 机器码"| ARCH
    ARCH -->|"暴露精确周期、流水线停顿与 MESI 事件"| OS
    OS -->|"驱动裸机内建函数设计与系统级压力验证"| COMP
```

1. **编译技术全链路白盒化**：从高级类 C 系统语言 **SysC** 源码出发，完整呈现 AST、优化前后三地址码（`ir_before_opt` vs `ir_after_opt`）、RV64 汇编生成、双遍符号重定位、ELF64 段装载直至运行期基本块译码缓存（Decode Cache）的全生命周期，使学生能够定量观察 `-O2` 编译优化（如强度削减 `x * 8 -> x << 3`、窥孔指令合并）如何直接转化为流水线停顿减少与 IPC 提升。
2. **体系结构微架构级透明仿真**：突破传统全系统模拟器“有特权级无微架构”与教学流水线模拟器“有流水线无操作系统”的对立，将功能模拟主循环与周期精确超标量时序引擎、GShare/Tournament 锦标赛分支预测器及多核 MESI 缓存一致性总线无缝桥接，连多核自旋锁引发的 64B 缓存行乒乓效应（Ping-Pong / False Sharing）都能精准捕获量化。
3. **操作系统可观测性与工程韧性升级**：内置轻量级 **SimSBI** 固件与多核 Hart 状态管理（HSM），提供基于 4KB 脏页写时差分的时间旅行逆向调试器、纯 Rust 原生渲染的交互式 **SVG 火焰图**、兼容 Chrome `about://tracing` 与 **Perfetto** 的 JSON 追踪导出，以及面向 DRAM 位翻转与磁盘损坏的故障注入框架，达到科研与竞赛级系统剖析工具水准。

---

## 三、系统总体架构与八大模块划分

### 3.1 八大 Crate 模块分层架构图

SimCore 工作空间由 **8 个职责正交的纯标准库 Rust Crate**、**零外部 CDN 前端工作台 (`web/`)**、**八阶递进式实验套件 (`labs/`)** 与 **openEuler 打包工程 (`packaging/openeuler/`)** 组成，模块依赖关系构成严格无环图（DAG）：

```mermaid
flowchart TD
    subgraph FRONTEND["交互、可视化与外部生态接入层"]
        WEB["Web 全栈系统剖析驾驶舱 (web/index.html + style.css + app.js)"]
        GDB["GDB 远程调试客户端 (gdb-multiarch / VS Code)"]
        PERF["Perfetto UI / 浏览器 SVG 火焰图 / openEuler Linux perf"]
    end

    subgraph ENTRY["统一门户与协议服务层 (crates/simcore-cli)"]
        CLI["simcore CLI 入口 (run / compile / asm / disasm / serve / gdb / trace / grade / bench)"]
        HTTP["零依赖 HTTP/1.1 RESTful API 服务 (/api/*)"]
        RSP["GDB Remote Serial Protocol 调试桩 (:1234)"]
    end

    subgraph CORE_LAYER["多核全系统引擎与高阶工具链层"]
        CORE["多核全系统核心引擎 (crates/simcore-core)\n1..8 Hart SMP | SimSBI 固件 | Sv39 MMU | Trap 委托 | 基本块译码缓存 | OS 语义内省"]
        COMP_CRATE["SysC 优化交叉编译器 (crates/simcore-compiler)\nLexer/Parser/Sema | TAC IR | O0/O1/O2 优化器 | OS Intrinsics | RV64 Codegen"]
        ASM["双遍汇编器与加载器 (crates/simcore-asm)\n伪指令展开 | 双遍重定位 | ELF64 解析"]
    end

    subgraph MICROARCH_TRACE["微架构时序仿真与时间旅行剖析层"]
        PIPE["超标量流水线与一致性引擎 (crates/simcore-pipeline)\n5级/双发射时序 | Bimodal/GShare/Tournament+BTB+RAS | ASCII 瀑布图 | 多核 MESI"]
        TRACE["时间旅行、火焰图与故障注入 (crates/simcore-trace)\n4KB 脏页增量快照回退 | SVG FlameGraph | Chrome/Perfetto JSON | FaultInjector"]
    end

    subgraph BASE_LAYER["底层硬件外设总线与指令集基座层"]
        HW["系统总线与设备模型 (crates/simcore-hw)\nSystemBus | DRAM | CLINT | PLIC | UART16550 | VirtIO-Blk | L1/L2/TLB | FDT(.dtb)"]
        ISA["RISC-V 架构规范层 (crates/simcore-isa)\nRV64IMAC+Zicsr+Zifencei+Priv | 16位 RVC 解码 | 32位编码 | 反汇编 | CSR/Trap"]
    end

    LABS["八阶递进式 OS / 编译 / 体系结构实验套件 (labs/lab1..lab8)"]

    WEB <-->|"REST JSON"| HTTP
    GDB <-->|"TCP RSP"| RSP
    CLI --> HTTP
    CLI --> RSP
    CLI --> CORE
    CLI --> COMP_CRATE
    CLI --> ASM
    CLI --> LABS
    CLI --> PERF
    CORE --> HW
    CORE --> ISA
    CORE --> PIPE
    CORE --> TRACE
    ASM --> ISA
    HW --> ISA
```

### 3.2 八大核心 Crate 与工程目录职责详表

| 模块路径 | 模块名称 | 核心技术内容与职责边界 | 第三方依赖 |
| :--- | :--- | :--- | :--- |
| `crates/simcore-isa` | 指令集与特权规范基座 | 完整定义 RV64IMAC + Zicsr + Zifencei + M/S/U 特权级 `Instr` AST、`PrivMode`、`Trap`（异步中断精确置位 bit 63）、全量标准 CSR/PMP 地址与掩码、16 位 RVC 压缩指令透明扩展解码器、`encode_u32` 编码器及符号友好反汇编器 | **0（纯 `std`）** |
| `crates/simcore-hw` | 硬件总线、外设与设备树 | 实现 QEMU-`virt` 地址空间 `SystemBus`、`Dram`、标准 `Uart16550`、多核兼容 `Clint`、`Plic`、`VirtioBlk`（Virtqueue 描述符链 DMA 扇区读写）、L1-I/L1-D/L2 LRU Cache + 32 项 ASID-TLB 剖析器，以及大端序 FDT v17 `.dtb`（`0xd00dfeed`）生成器 | **0（纯 `std`）** |
| `crates/simcore-pipeline` | 周期精确流水线与多核 MESI | 实现经典 5 级顺序与双发射超标量时序仿真器（建模 RAW/Load-Use/乘除多周期/结构与控制冒险，输出 ASCII 流水线瀑布图）、5 种硬件分支预测器（含 BTB 与 16 项 RAS）以及 1..8 核 SMP MESI 侦听一致性与伪共享（Ping-Pong）分析器 | **0（纯 `std`）** |
| `crates/simcore-compiler` | SysC 优化型交叉编译器 | 实现面向裸机与 OS 开发的 C 语言子集编译器：支持指针、数组、`struct`、完整算术逻辑表达式及 `mmio_*`/`csr_*`/`ecall`/`asm` 原语；包含三地址码 `TAC IR` 与 `-O0/-O1/-O2` 多遍优化（常量折叠传播、代数化简与强度削减、死代码消除、RV64 窥孔优化） | **0（纯 `std`）** |
| `crates/simcore-asm` | 双遍汇编器与 ELF64 加载器 | 支持 `.text`/`.data`/`.globl`/`.align`/`.quad`/`.word`/`.byte`/`.asciz` 等伪操作、标准 RISC-V 伪指令自动展开、前后向符号重定位解析，以及原生 `ELF64`（`EM_RISCV = 243`）程序段加载与符号提取 | **0（纯 `std`）** |
| `crates/simcore-trace` | 时间旅行、火焰图与故障注入 | 基于 4KB 脏页差分快照实现 O(1) 检查点恢复与确定性重放（支持逆向单步 `step_back` 与逆向跳至异常点）；内置影子调用栈剖析器，纯 Rust 直出交互式 **SVG 火焰图**与 **Chrome/Perfetto JSON**；提供周期/单次硬件故障注入与韧性审计引擎 | **0（纯 `std`）** |
| `crates/simcore-core` | 多核 SMP 全系统引擎与 SimSBI | 驱动 `1..8` 个 RISC-V Hart 协同执行，内置 **SimSBI** 机器态固件（Legacy + Base/TIME/IPI/RFENCE/HSM 多核启停扩展）、硬件级 Sv39 三级页表遍历器、基本块译码缓存（Decode Cache）及无副作用页表/Trap/特权级内省接口 | **0（纯 `std`）** |
| `crates/simcore-cli` | CLI、Web 后端、GDB 桩与评测 | 聚合命令行工具链、零依赖 HTTP JSON API 服务器、GDB RSP 远程硬件调试桩、八阶教学实验自动化评分器（`grade`）以及面向 openEuler `perf` 的性能基准套件（`bench`） | **0（纯 `std`）** |
| `web/` | 可视化全系统剖析工作台 | 零外部 CDN 原生前端（支持离线演示降级模式）：集成反汇编断点调试、在线汇编/SysC 编译加载、Sv39 虚拟地址位域计算与页表透视、内存 Hex 视图、Trap 时间轴、寄存器闪烁高亮、16550A 交互串口终端与微架构命中率面板 | **0（零外部 CDN）** |
| `labs/` | 八阶跨学科贯通式教学实验 | 覆盖裸机驱动、特权中断、Sv39 虚存、多任务微内核、VirtIO 块驱动、SysC 内核编译优化、超标量分支预测/MESI 一致性、多核 SMP 与故障容错逆向调试的八阶完整实验 | 自包含可编译运行 |

### 3.3 全系统物理内存映射规范（QEMU `virt` 兼容多核布局）

| 物理起始地址 | 物理结束地址 | 大小 | 设备模块 | 中断与多核特性 | 功能说明 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `0x0000_1000` | `0x0000_1FFF` | 4 KiB | Boot ROM / FDT | `a0 = hartid`, `a1 = dtb_pa` | 复位引导序列与自动生成的 Flattened Device Tree (`.dtb`) 存放区 |
| `0x0200_0000` | `0x0200_FFFF` | 64 KiB | **CLINT** | 每核独立 `MSIP` / `MTIP` | 核内中断器：支持多核软件中断 IPI (`msip`) 与独立比较器 `mtimecmp` |
| `0x0C00_0000` | `0x0CFF_FFFF` | 4 MiB | **PLIC** | 每核 `MEIP` / `SEIP` 上下文 | 平台级中断控制器：管理外部中断优先级、阈值与 Claim/Complete 仲裁 |
| `0x1000_0000` | `0x1000_00FF` | 256 B | **UART0 (16550A)** | PLIC `IRQ 10` | 标准异步串口控制器，对接 CLI 标准输入输出与 Web 终端面板 |
| `0x1000_1000` | `0x1000_1FFF` | 4 KiB | **VIRTIO0 (Blk)** | PLIC `IRQ 1` | VirtIO-MMIO v2 块设备，支持标准三环描述符链 DMA 扇区读写 |
| `0x8000_0000` | `0x80FF_FFFF+` | 默认 16 MiB（可配） | **DRAM** | 受 Cache / MESI / 脏页快照监控 | 主物理内存（支持裸机 `0x8000_0000` 入口或 SimSBI 引导 S 态内核） |

---

## 四、核心技术与六大标志性创新点

### 4.1 零外部依赖八模块纯 Rust 架构（100% Zero-Dependency System Engineering）

SimCore 全仓 8 个 Rust Crate 的 `[dependencies]` 均严格为空，完全依托 Rust `std` 标准库自主构建了从 **C 子集优化编译器、双遍汇编器、ELF64 加载器、FDT 二进制生成器、多核 Sv39 模拟引擎、超标量时序与 MESI 仿真器、SVG 火焰图渲染器、4KB 增量时间旅行引擎到 HTTP/1.1 与 GDB RSP 服务器**的全部底层代码。这一架构不仅实现了极致的供应链安全与代码自主可控，更使其在断网隔离的 openEuler RPM 构建环境中具备天然的零配置离线编译优势。

### 4.2 自研 SysC 系统级优化交叉编译器与双遍工具链

为真正体现“编译技术与操作系统深度融合”，`simcore-compiler` 设计并实现了专为裸机与微内核定制的高级系统语言 **SysC**：
- 原生内建 `mmio_read*/write*`、`csr_read/write/set/clear`、`ecall` 与内联 `asm(...)` 原语，无需繁琐的外部链接器脚本即可直接编写串口驱动、页表构建器与系统调用处理函数；
- 内置可观测的**三地址码（TAC IR）多遍优化器**（支持常量折叠与传播、2 的幂乘除强度削减、代数恒等式化简、死临时变量消除与 RV64 立即数窥孔合并），并同步导出 AST 与优化前后 IR 对比报告，使编译器后端优化效果一目了然。

### 4.3 基本块译码缓存（Decode Cache）加速与多核 SMP + SimSBI 架构

- **执行加速**：在 `simcore-core` 中引入基本块译码缓存，将热点物理页内的 16 位 RVC / 32 位 RV64 混合指令流预译码为紧凑中间结构，并在 `FENCE.I`、自修改代码写入或页表变更时执行精确失效，兼顾高吞吐连续运行与单步透明可观测性；
- **多核 SMP 与内置 SimSBI**：支持 `1..8` 个对等 Hart 并发轮转调度，严格实现 `LR.W/D` 与 `SC.W/D` 核间保留集互斥失效语义，并内置无需外部固件镜像的 **SimSBI** 服务层（支持 `sbi_set_timer`、`sbi_send_ipi`、`sbi_hart_start/status`），大幅简化多核教学 OS 引导流程。

### 4.4 周期精确双发射超标量流水线、锦标赛分支预测与 MESI 伪共享剖析

`simcore-pipeline` 为全系统内核提供了精细到周期级的微架构显微镜：
- 支持**单发射 5 级流水线**与**双发射超标量流水线**动态对比，精确统计数据冒险停顿、Load-Use 停顿、结构冲突、访存延迟与控制冲刷代价，并可渲染直观的 **ASCII 指令流水线时空瀑布图**；
- 内置 5 类分支预测器（`AlwaysNotTaken`、`BTFNT`、`Bimodal`、`GShare`、`Tournament` 锦标赛混合预测 + BTB + 16 项返回地址栈 RAS）；
- 内置多核侦听总线 **MESI 缓存一致性模拟器**，自动追踪 `BusRd`/`BusRdX`/`BusUpgr`/Intervention 状态跃迁，并精准识别不同核心频繁写同一 64B 缓存行引发的**伪共享（False Sharing / Ping-Pong）热点**。

### 4.5 4KB 脏页增量时间旅行逆向调试（Time-Travel Reverse Debugging）

针对操作系统并发竞态与页表异常“复现难、定位难”的顽疾，`simcore-trace` 实现了低开销确定性时间旅行引擎：
- 以基线物理内存为参照，仅对发生修改的 **4KiB 脏物理页（Dirty Pages）** 进行增量快照存储（内存压缩率通常达数十倍以上）；
- 通过 `TimeTravelLog::plan_rewind(target_instret)` 计算最近检查点与前向确定性重放步数，实现毫秒级**逆向单步（`step_back`）**、**逆向回退至指定 PC** 以及**一键回退至最近一次 Trap 发生前一拍（`reverse_to_last_trap`）**，让内核崩溃现场瞬间重现。

### 4.6 纯 Rust 原生 SVG 火焰图、Perfetto 时序追踪与硬件故障注入

- **零依赖可视化剖析导出**：通过跟踪每核影子调用栈（Shadow Call Stack）与 Trap 嵌套区间，直接生成无需第三方脚本转换的交互式 **SVG 火焰图（FlameGraph）** 及标准 **Chrome Tracing / Perfetto JSON** 多轨时序文件；
- **硬件故障注入与 OS 韧性评测**：支持按指令退休数触发单次或周期性硬件故障（DRAM 比特翻转 `FlipDramBit`、虚假外部中断 `InjectSpuriousIrq`、VirtIO 磁盘扇区静默损坏 `CorruptVirtioSector`、强制 TLB 抖动与总线延迟），自动生成操作系统容错审计报告。

---

## 五、八阶贯通式教学实验体系设计（OS × 体系结构 × 编译原理）

SimCore 打破传统单一课程实验边界，构建了从裸机汇编一路延伸至多核微内核、C 编译器优化、超标量微架构调优与容错逆向调试的**八阶贯通式教学实验矩阵（`labs/`）**：

```mermaid
flowchart LR
    subgraph STAGE_BASE["基础篇：硬件交互与特权机制"]
        L1["Lab 1: 裸机启动与 UART 驱动"] --> L2["Lab 2: 特权级切换与 CLINT 时钟中断"]
        L2 --> L3["Lab 3: Sv39 三级页表与虚存激活"]
    end
    subgraph STAGE_KERNEL["内核篇：多任务与存储驱动"]
        L3 --> L4["Lab 4: 多任务切换与系统调用 (SimOS)"]
        L4 --> L5["Lab 5: VirtIO-MMIO 块设备驱动"]
    end
    subgraph STAGE_ADV["高阶篇：编译优化、多核微架构与容错剖析"]
        L5 --> L6["Lab 6: SysC 高级语言内核与编译优化"]
        L6 --> L7["Lab 7: 超标量流水线、分支预测与 MESI"]
        L7 --> L8["Lab 8: 多核 SMP 调度、故障注入与时间旅行"]
    end
```

| 实验编号与标识 | 实验名称 | 贯通知识域 | 实验核心内容与自动评测（`simcore grade`）检验点 |
| :--- | :--- | :--- | :--- |
| **Lab 1**<br>`lab1_hello_uart` | 裸机启动与 NS16550A 串口驱动 | 体系结构 / I/O | 初始化栈指针 `sp`，轮询 `0x1000_0000` LSR/THR 寄存器输出启动横幅并处理串口输入回显 |
| **Lab 2**<br>`lab2_timer_trap` | M/S 特权级切换与 CLINT 时钟中断 | 体系结构 / OS | 配置 `medeleg`/`mideleg` 与 Trap 上下文帧，`mret` 降权进入 S 态，响应周期性时钟中断 |
| **Lab 3**<br>`lab3_sv39_paging` | Sv39 三级页表构建与虚拟内存激活 | 体系结构 / OS | 构建三级页表映射内核代码段与外设 MMIO，写入 `satp` 并执行 `sfence.vma`，验证缺页异常捕获 |
| **Lab 4**<br>`lab4_multitask_syscall` | 分时多任务上下文切换与系统调用 | 操作系统核心 | 实现任务控制块（TCB）、内核栈切换、U/S 态隔离与 `ecall` 系统调用网关，运行多任务协作/抢占调度 |
| **Lab 5**<br>`lab5_virtio_blk` | VirtIO-MMIO v2 块设备驱动 | 操作系统 / 存储 | 完成 VirtIO 状态机握手，组织三段式 Virtqueue 描述符链执行磁盘扇区 DMA 读写与 PLIC 中断应答 |
| **Lab 6**<br>`lab6_sysc_c_kernel` | 基于 SysC 编译器的 C 微内核与优化实验 | **编译技术 × OS** | 使用 SysC 语言及 `mmio_*`/`csr_*` 原语编写内核组件，定量对比 `-O0` 与 `-O2` 的生成指令数与执行周期 |
| **Lab 7**<br>`lab7_pipeline_branch_mesi` | 流水线冒险、分支预测与多核 MESI 伪共享 | **体系结构 × OS** | 对比顺序/双发射与 GShare/Tournament 分支预测准确率；通过缓存行填充消除多核计数器 MESI 伪共享乒乓 |
| **Lab 8**<br>`lab8_smp_fault_timetravel` | 多核 SMP 核间协同、故障容错与逆向调试 | **多核 OS × 可靠性** | 利用 SimSBI HSM/IPI 启动从核并基于 `amoswap`/`lr.d/sc.d` 实现自旋锁，结合故障注入与时间旅行回退定位异常 |

---

## 六、openEuler 开源操作系统深度适配方案

围绕“基于 openEuler 等开源操作系统开发系统模拟器工具”的赛题主旨，SimCore 提供了面向 **openEuler 24.03 LTS** 的全套生产级工程适配：

1. **openEuler 原生跨架构零依赖编译**：
   - 同时支持 openEuler **`x86_64`** 与 **鲲鹏 `aarch64` / `riscv64`** 原生架构，严格区分宿主字节序与客户机小端序（及 FDT 大端序）；
   - 全栈零第三方依赖确保在全新 openEuler 环境中仅需 `dnf install rust cargo gcc` 即可通过 `cargo build --workspace --release --offline` 离线构建成功。
2. **符合 EulerMaker / OBS 规范的 RPM 打包体系（`packaging/openeuler/simcore.spec`）**：
   - 采用 openEuler 生态推荐的 `MulanPSL-2.0` 许可证声明；
   - `%build` 与 `%check` 全程启用 `--offline` 离线构建并自动执行 8 大 Crate 回归测试；
   - 按 FHS 标准将可执行程序安装至 `/usr/bin/simcore`，将 `web/` 与 `labs/` 资源部署至 `/usr/share/simcore`。
3. **openEuler 24.03 LTS 安全容器化交付（`packaging/openeuler/Dockerfile.openeuler`）**：
   - 基于 `openeuler/openeuler:24.03-lts` 两阶段构建轻量运行时镜像，运行于最小权限非特权用户 `simcore`，支持高校云实训平台一键部署 Web 教学驾驶舱与 GDB 远程调试服务。
4. **openEuler Linux `perf` 宿主—客户机双层协同剖析（`install_openeuler.sh perf-bench`）**：
   - 联动 openEuler 内核 `perf stat` 采集宿主机硬件 PMU 计数器（宿主 IPC、LLC 缺失、分支预测失误），并与 SimCore 导出的客户机超标量 IPC、Decode Cache 命中率、多核 MESI 事件及 SVG 火焰图形成跨层对照分析。

---

## 七、分阶段开发实施路线与 Git 规范化提交计划

| 阶段 | 里程碑名称 | 核心交付内容 | 质量门禁（Verification Gate） |
| :--- | :--- | :--- | :--- |
| **Stage 1** | 需求分析、总体架构与合规基建 | `.gitignore` 隐私防线、`OUTLINE.md`、`LICENSE`、`LICENSE-DOCS`、`packaging/openeuler/*`、`docs/process/01-*.md` | 暂存区零隐私文件核验、8-Crate 架构契约冻结、推送远端主干 |
| **Stage 2** | 基础硬件底座与高阶子系统并行研发 | `simcore-isa`、`simcore-hw`、`simcore-pipeline`、`simcore-compiler`、`simcore-trace`、`web/` 前端工作台 | 各 Crate 独立 `cargo test` 零警告全绿、`node --check web/app.js` 零错误 |
| **Stage 3** | 双遍汇编器、ELF64 与多核 SMP 核心引擎 | `simcore-asm`、`simcore-core`（1..8 Hart SMP + SimSBI + Sv39 MMU + Decode Cache + 内省引擎） | 多核原子操作、Sv39 缺页边界、汇编—反汇编往返一致性测试全绿 |
| **Stage 4** | 全栈 CLI/HTTP/GDB 集成与八阶教学实验 | 根 `Cargo.toml`、`simcore-cli`（含 `/api/*`、GDB RSP、火焰图/逆向调试命令、自动评测器）、`labs/` 八阶实验 | `simcore grade --all` 八阶实验全部通过、Web 与 CLI 端到端联调 |
| **Stage 5** | 性能基准评测、完整设计文档与答辩交付 | `README.md`、`docs/` 架构手册与实验指导书、分阶段过程文档、openEuler 性能对比报告 | 全工作空间零警告构建、文档链接完整性检查与赛事合规终审 |

---

## 八、华东区域赛评分标准逐项对标矩阵

| 评分维度 | 官方权重 | 核心评审关注点 | SimCore 旗舰级技术实现与得分亮点 | 仓库核心交付物路径 |
| :--- | :---: | :--- | :--- | :--- |
| **1. 代码实现**<br>（工具实现与实验设计） | **30%** | 系统规模、技术含金量、跨学科融合度与测试完备性 | 纯 Rust 零依赖构建 **8 大核心 Crate**：涵盖多核 RV64IMAC+Sv39+SimSBI 引擎、SysC 优化编译器、双遍汇编器+ELF64、5 级/双发射流水线+分支预测+MESI、4KB 增量时间旅行调试、SVG 火焰图/Perfetto 导出、硬件故障注入、GDB RSP 及 HTTP 服务，配套百余项自动化测试 | `crates/simcore-*/`<br>`web/`<br>`labs/` |
| **2. 设计文档**<br>（设计方案与实验指导） | **30%** | 架构深度、创新点提炼、与 QEMU/Spike/Ripes 对比及实验指导质量 | 提供详尽总体大纲、系统架构设计文档、编译优化与微架构量化评测报告、同类项目深度横向对比及八阶完整实验指导书 | `OUTLINE.md`<br>`README.md`<br>`docs/**` |
| **3. 有助于操作系统教学** | **10%** | 对教学痛点的化解效果、可视化直观性与课程覆盖广度 | 零配置浏览器在线编写汇编/SysC、Sv39 虚存位域实时计算与页表透视、逆向单步回退崩溃现场、流水线瀑布图与火焰图直观教学，配合覆盖“OS + 编译 + 体系结构”的八阶实验与 `simcore grade` 自动评分器 | `web/`<br>`labs/`（Labs 1–8）<br>实验指导手册 |
| **4. 软件工程规范**<br>（文档撰写与代码注释） | **10%** | 模块解耦、代码文档注释（`//!`/`///`）、Git 历史、过程资料与协议合规 | 严格的 8-Crate 无环分层；公开 API 全量中英文文档注释；零编译警告；完整阶段性过程记录；严格遵守代码 `MulanPSL-2.0` + 文档 `CC-BY-SA 4.0` 开源规范 | `LICENSE`、`LICENSE-DOCS`<br>`docs/process/**`<br>`packaging/openeuler/*` |
| **5. 现场演示 + 答辩** | **20%** | 交互视觉表现力、系统稳定性与实时剖析演示冲击力 | 现场一键启动 Web 驾驶舱演示页表可视化、串口交互运行 SimOS、实时生成内核 SVG 火焰图、逆向时间旅行定位故障注入异常，以及 `simcore grade --all` 八阶实验秒级通关 | `simcore serve`<br>`simcore grade --all`<br>`simcore bench` |

---

## 九、GitLab 仓库命名与提交指引

依据《2026 全国大学生计算机系统能力大赛操作系统设计赛华东区域赛技术方案》第三条第 2 款及第四条第 1 款规定，项目线上托管与仓库设置指引如下：

### 9.1 GitLab 仓库元数据配置规范

- **官方赛事网站**：`https://os.educg.net`
- **团队 GitLab 远程仓库地址**：
  `https://gitlab.eduxiji.net/T2026102469913154/project3331747-425893.git`
- **GitLab 项目名称建议修改为**（`Settings -> General -> Project name`）：
  ```text
  系统模拟器工具-SimCore
  ```
- **GitLab 项目描述建议修改为**（`Settings -> General -> Project description`）：
  ```text
  复旦大学，T2026102469913154，SimCore，操作系统应用开发-系统模拟器工具，SimCore教学与系统剖析RISC-V全系统模拟器
  ```

### 9.2 提交物完整性核查清单

1. **完整工程源码与编译环境**：包含 `crates/` 八大核心模块、`web/` 可视化工作台、`labs/` 八阶实验、`Cargo.toml` 及 `packaging/openeuler/` 构建打包脚本。
2. **设计文档与实验指导**：包含 `OUTLINE.md`、`README.md` 及 `docs/` 下的架构方案、测试对比分析与八阶实验指导手册。
3. **过程性开发资料**：包含 `docs/process/` 分阶段工程记录及清晰的 Git 演进提交历史。
4. **演示视频入口**：在根目录 `README.md` 显著位置附作品演示视频链接。
5. **开源许可与隐私安全**：根目录配备 `LICENSE`（MulanPSL-2.0 / Apache-2.0）与 `LICENSE-DOCS`（CC-BY-SA 4.0），且全仓公开历史不含任何个人敏感信息。
