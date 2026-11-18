# SimCore：面向操作系统教学与系统剖析的 RISC-V 全系统模拟器总体大纲

> **赛事名称**：2026 全国大学生计算机系统能力大赛 · 操作系统设计赛（华东区域赛）  
> **参赛赛道**：操作系统应用开发赛道 — 方向 1（基于 openEuler 等开源操作系统开发系统模拟器工具）  
> **参赛高校**：复旦大学  
> **队伍名称**：`SimCore` ｜ **队伍编号**：`T2026102469913154`  
> **开源许可**：源代码遵循 `MulanPSL-2.0 / Apache-2.0`（见 `LICENSE`），全部文档遵循 `CC-BY-SA 4.0`（见 `LICENSE-DOCS`）

---

## 一、赛题分析与项目定位

### 1.1 赛题背景与核心诉求对标

《2026 全国大学生计算机系统能力大赛操作系统设计赛华东区域赛技术方案》第一条第 6 款第 (1) 项明确指出：

> **OS 应用开发赛道方向（1）**：基于开源操作系统（如 openEuler 等）开发系统工具，包括但不限于：系统性能测试工具、系统功能测试工具、系统漏洞分析工具、系统软件调试工具、**系统模拟器工具**、系统移植工具等。鼓励各参赛队综合运用各种知识（包括但不局限于**编译技术、操作系统、计算机体系结构**等），展示面向特定需求的系统工具开发能力。

在高校操作系统课程（如基于 RISC-V 的内核实验教学）与底层系统研发实践中，现有的模拟器工具链普遍存在显著的**“黑盒化与教学断层”**痛点：

1. **开启分页与特权级切换时的“黑盒静默崩溃”**：学生在编写 `satp` 页表切换、M/S/U 特权级委托或 Trap 上下文恢复代码时，一旦某个页表项（PTE）权限位或虚拟地址映射稍有偏差，在传统模拟器中往往表现为无提示死循环或连环异常，缺乏直观的虚拟地址位域拆解与页表树实时透视手段。
2. **微架构性能代价不可见**：传统功能级模拟器将每次内存访问均视为恒定开销，`SFENCE.VMA` 刷新 TLB、进程切换引发的 Cache 冷启动缺失等操作系统核心机制停留在纸面概念，无法被定量观测与实验对比。
3. **交叉工具链与环境配置门槛高**：初学者往往在宿主机配置 `riscv64-unknown-elf-gcc`、QEMU、GDB 多端口转发及 openEuler 依赖环境上耗费大量精力，缺乏开箱即用的“在线汇编—全系统执行—可视化内省—硬件级调试”一体化工作台。

### 1.2 与主流同类系统模拟器的定位对比

**SimCore** 精准定位于填补“工业级黑盒全系统模拟器（QEMU）”与“用户态流水线教学模拟器（Ripes）”之间的空白——打造一款**原生适配 openEuler、纯 Rust 零外部依赖、完整支持 RV64IMAC + M/S/U 特权级 + Sv39 虚拟内存 + 标准外设总线，并深度集成微架构剖析与浏览器可视化内省能力的操作系统教学与系统剖析全系统模拟器**。

| 对比维度 | QEMU (`qemu-system-riscv64`) | Spike (`riscv-isa-sim`) | Ripes | **SimCore（本项目）** |
| :--- | :--- | :--- | :--- | :--- |
| **核心定位** | 工业级高性能全系统虚拟化/DBT | RISC-V 官方指令集黄金参考模型 | 用户态五级流水线图形教学工具 | **面向 OS 内核教学与微架构剖析的全系统白盒模拟器** |
| **实现语言与依赖** | C（超百万行，依赖 GLib/Pixman 等） | C++（依赖宿主机构建脚本与 DTC） | C++（重度依赖 Qt GUI 框架） | **纯 Rust 2021（100% 零第三方外部 crate 依赖）** |
| **特权架构支持** | M / HS / VS / U 全特权级 | M / S / U 全特权级 | **仅用户态伪系统调用**（无特权级） | **完整 M / S / U 三态特权级 + 中断/异常委托** |
| **虚拟内存 MMU** | Sv39 / Sv48 / Sv57（TCG 隐藏细节） | Sv39 / Sv48（纯命令行日志） | **不支持硬件页表与 MMU** | **硬件级 Sv39 三级页表遍历 + 实时页表可视化计算器** |
| **系统外设与中断** | 完整 `virt` 平台外设 | 最小 CLINT / HTIF | 简单内存映射 LED / 开关 | **QEMU-`virt` 兼容：CLINT + PLIC + 16550A UART + VirtIO-Blk + DTB** |
| **内置编译工具链** | 无（需外部交叉编译器） | 无（需外部交叉编译器） | 内置 RV32/64 用户态汇编器 | **内置支持特权指令与伪指令的双遍 RV64 汇编器 + ELF64 加载器** |
| **微架构性能剖析** | 需插件扩展，非面向教学设计 | 基础简单 Cache 统计 | 基础单核 Cache 视图 | **可配置 L1-I/L1-D/L2 LRU Cache + ASID-TLB + 特权级周期分布** |
| **OS 语义可视化** | 无原生 Web 内省界面 | 无图形界面 | 仅寄存器与流水线级可视化 | **零外部 CDN Web 驾驶舱（反汇编断点/Sv39/Trap时间轴/串口终端）** |
| **openEuler 适配** | 需复杂多库依赖编译 | 需手动编译适配 | Qt6 图形栈在服务器版部署繁琐 | **原生离线编译 (`--offline`) + 标准 RPM Spec + 容器 + `perf` 协同** |

---

## 二、核心设计理念：编译技术 × 计算机体系结构 × 操作系统原理 三维融合

紧扣华东区域赛技术方案“综合运用编译技术、操作系统、计算机体系结构知识”的设计导向，SimCore 在架构顶层确立了**“三维知识闭环融合”**的工程设计范式：

```mermaid
flowchart TB
    subgraph COMP["第一维：编译技术 (Compilation Technology)"]
        C1["词法/语法分析与宏伪指令展开 (simcore-asm)"]
        C2["双遍符号解析与 PC 相对重定位"]
        C3["ELF64 二进制段加载与符号表提取"]
        C4["基本块译码缓存 (Basic-Block Decode Cache)"]
    end

    subgraph ARCH["第二维：计算机体系结构 (Computer Architecture)"]
        A1["RV64IMAC 变长指令集 (32-bit + 16-bit RVC)"]
        A2["M/S/U 特权级 CSR 与精确异常模型"]
        A3["QEMU-virt 物理总线 (CLINT / PLIC / UART / VirtIO)"]
        A4["L1-I / L1-D / L2 Cache 与 ASID-TLB 剖析器"]
    end

    subgraph OS["第三维：操作系统原理 (Operating System Principles)"]
        O1["Sv39 三级页表硬件遍历与页权限保护"]
        O2["时钟抢占、外部中断路由与系统调用分发"]
        O3["非侵入式 OS 内省 (页表还原 / Trap 追踪)"]
        O4["五阶递进式微内核实验套件 (SimOS Labs 1-5)"]
    end

    COMP -->|"生成机器码 / 加速取指译码"| ARCH
    ARCH -->|"提供硬件抽象 / 暴露微架构计数器"| OS
    OS -->|"驱动编译器伪指令需求 / 验证体系结构一致性"| COMP
```

1. **编译技术赋能快速实验与高速执行**：
   - 在前端输入侧，`simcore-asm` 实现完整的词法扫描、操作数语法校验、RISC-V 标准伪指令（`li`、`la`、`mv`、`call`、`ret`、`j`、`beqz`、`csrr`、`csrw` 等）自动展开与双遍符号地址回填，使学生无需安装庞大的交叉工具链即可直接编写并加载特权级内核代码；同时内置标准 `ELF64` 解析器以无缝承载 `rustc` 或 `riscv64-unknown-elf-gcc` 编译产物。
   - 在后端执行侧，`simcore-core` 引入编译器动态优化思想，构建**基本块译码缓存（Basic-Block Decode Cache）**：将热点物理地址处的变长指令流（16 位 RVC 与 32 位标准指令混合）预译码为紧凑的强类型中间表示块，并在遇到分支跳转、Trap、`FENCE.I` 或 `SFENCE.VMA` 时执行精确失效控制，在保持 100% 单步可观测性的前提下大幅提升全系统运行吞吐率。
2. **体系结构筑牢全系统确定性底座**：
   - 严格遵循 RISC-V Unprivileged Spec 与 Privileged Spec v1.12，精确建模 32 个 64 位通用寄存器、完备 M/S 特权级 CSR 寄存器组、原子指令（LR/SC 保留集与 AMO 算术逻辑原子操作）及 16 位 RVC 压缩指令扩展。
   - 完整复刻工业界通用的 QEMU `virt` 物理内存布局与 Flattened Device Tree（FDT v17，`0xd00dfeed` 魔数）自动生成机制，使同一份教学内核既可在 SimCore 上透明白盒调试，也可无缝迁移至 QEMU 验证。
3. **操作系统原理贯穿内省剖析与实验闭环**：
   - 将抽象的操作系统内核行为转化为可实时检视的数据结构：无副作用总线窥探器（`peek_bytes`）支持随时遍历物理页帧还原完整 Sv39 页表映射拓扑，记录每一次异常陷入（`Exception`）与异步中断（`Interrupt`）的触发周期、原因码、`epc`、`tval` 与目标特权级，配合五阶递进实验形成“理论推导—代码编写—硬件可视化验证—微架构性能调优”的完整教学闭环。

---

## 三、系统总体架构与模块划分

### 3.1 模块分层架构图

SimCore 采用高内聚、低耦合的多 Crate 模块化工作空间架构，依赖关系构成严格的有向无环图（DAG），所有核心库均保持**零第三方外部依赖**：

```mermaid
flowchart TD
    subgraph UI_CLIENT["交互与调试终端层"]
        WEB["Web 可视化教学驾驶舱 (web/index.html + style.css + app.js)"]
        GDB["标准 GDB 客户端 (gdb-multiarch / riscv64-elf-gdb)"]
        TERM["命令行终端与 openEuler perf 评测脚本"]
    end

    subgraph SERVICE["服务与接口编排层 (crates/simcore-cli)"]
        CLI["CLI 命令分发器 (run / asm / disasm / serve / gdb / grade / bench)"]
        HTTP["内置零依赖多线程/单线程 HTTP JSON 服务 (/api/*)"]
        RSP["GDB Remote Serial Protocol (RSP) 调试桩 (:1234)"]
    end

    subgraph ENGINE["全系统引擎与工具链层"]
        CORE["全系统核心引擎 (crates/simcore-core)\nHart 状态机 | Sv39 MMU | Trap 委托 | 基本块译码缓存 | OS 语义内省"]
        ASM["汇编与二进制加载器 (crates/simcore-asm)\n词法/语法分析 | 伪指令展开 | 双遍重定位 | ELF64 解析"]
    end

    subgraph FOUNDATION["底层指令集与硬件外设层"]
        HW["系统总线与微架构外设 (crates/simcore-hw)\nSystemBus | DRAM | CLINT | PLIC | UART16550 | VirtIO-Blk | Cache/TLB | FDT"]
        ISA["RISC-V 架构定义层 (crates/simcore-isa)\nRV64IMAC+Zicsr+Priv | RVC 解码 | 32-bit 编码 | 反汇编 | CSR/Trap 规范"]
    end

    LABS["五阶递进式操作系统教学实验套件 (labs/lab1..lab5)"]

    WEB <-->|"HTTP REST JSON"| HTTP
    GDB <-->|"TCP RSP Packet"| RSP
    TERM --> CLI
    CLI --> HTTP
    CLI --> RSP
    CLI --> CORE
    CLI --> ASM
    CLI --> LABS
    HTTP --> CORE
    HTTP --> ASM
    RSP --> CORE
    CORE --> HW
    CORE --> ISA
    ASM --> ISA
    HW --> ISA
```

### 3.2 子模块职责与工程边界说明

| 模块路径 | 模块名称 | 核心职责说明 | 外部依赖 |
| :--- | :--- | :--- | :--- |
| `crates/simcore-isa` | 指令集定义与编解码层 | 定义 `PrivMode`、`Trap`/`Exception`/`Interrupt`（中断置位 bit 63）、CSR 常量与掩码、RV64IMAC+Zicsr+System 强类型 `Instr` AST、16 位 RVC 压缩指令透明扩展解码器、32 位指令编码器 `encode_u32` 与可读反汇编器 `disassemble` | **0（纯 `std`）** |
| `crates/simcore-hw` | 硬件总线与微架构剖析层 | 实现 QEMU-`virt` 兼容 `SystemBus`、`Dram`、`Uart16550`、`Clint`、`Plic`、`VirtioBlk`（支持 Virtqueue 描述符链扇区读写）、大端序 FDT `.dtb` 生成器，以及 L1-I/L1-D/L2 组相联 LRU Cache 与 Sv39 TLB 性能剖析器 | **0（纯 `std`）** |
| `crates/simcore-asm` | 双遍汇编器与 ELF64 工具链 | 支持 `.text`/`.data`/`.globl`/`.align`/`.byte`/`.word`/`.dword`/`.asciz`/`.space` 伪操作、丰富 RISC-V 伪指令展开、标签前后向引用解析，以及标准 `ELF64`（`EM_RISCV = 243`）程序头 `PT_LOAD` 段加载器 | **0（纯 `std`）** |
| `crates/simcore-core` | 处理器核、MMU 与内省引擎 | 实现 `Cpu`/`Machine` 执行循环、M/S/U 特权级状态转换与中断仲裁、硬件级 `Sv39` 三级页表遍历器、基本块译码缓存（Decode Cache）、断点管理、Trap 历史追踪器与页表映射全景扫描器 | **0（纯 `std`）** |
| `crates/simcore-cli` | 统一命令行、Web 后端与 GDB 桩 | 提供 `simcore` 单一二进制入口：命令行批处理运行、汇编/反汇编工具、内置 HTTP/1.1 RESTful API 服务（服务 `web/` 前端）、GDB RSP 远程调试服务器、五阶实验自动评测器（`grade`）与性能基准测试（`bench`） | **0（纯 `std`）** |
| `web/` | 可视化教学与系统剖析工作台 | 纯原生 HTML5/CSS3/ES6 构建的响应式调试驾驶舱（零外部 CDN 依赖，支持离线演示模式）：包含反汇编断点视图、在线汇编编辑器、Sv39 虚存位域计算器与页表表项透视、物理内存 Hex 检视器、Trap 时间轴、寄存器高亮面板、16550A 交互终端与 Cache/TLB/特权级统计图 | **0（零外部 CDN）** |
| `labs/` | 五阶操作系统教学微内核实验 | 从裸机 UART 输出到特权级时钟中断、Sv39 虚拟内存分页、多任务系统调用调度器（SimOS）、VirtIO 块设备驱动的完整可运行实验源码与实验指导 | 自包含可汇编运行 |
| `packaging/openeuler/` | openEuler 生态适配与打包 | 提供 openEuler 24.03 LTS 多阶段 `Dockerfile.openeuler`、符合 OBS/EulerMaker 规范的 `simcore.spec` RPM 打包清单，以及集成 `perf` 协同剖析的一键安装评测脚本 `install_openeuler.sh` | openEuler 原生源 |

### 3.3 全系统物理内存映射规范（QEMU `virt` 兼容布局）

为保证教学实验代码与真实开源 RISC-V OS 生态（如 rCore、xv6-riscv、Linux 早期引导）高度兼容，SimCore 严格采用标准 `virt` 平台物理地址空间布局：

| 物理起始地址 | 物理结束地址 | 大小 | 设备模块 | 中断连接 | 功能说明 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `0x0000_1000` | `0x0000_1FFF` | 4 KiB | Boot ROM / FDT | — | 复位引导跳转桩及自动生成的 Flattened Device Tree (`.dtb`) 存放区 |
| `0x0200_0000` | `0x0200_FFFF` | 64 KiB | **CLINT** | Харт `MSIP` / `MTIP` | 核内中断器：`msip` (`+0x0000`)、`mtimecmp` (`+0x4000`)、`mtime` (`+0xBFF8`) |
| `0x0C00_0000` | `0x0CFF_FFFF` | 4 MiB | **PLIC** | Hart `MEIP` / `SEIP` | 平台级中断控制器：支持 IRQ 1..31 优先级、使能位、阈值及 Context 0(M)/1(S) Claim/Complete |
| `0x1000_0000` | `0x1000_00FF` | 256 B | **UART0 (16550A)** | PLIC `IRQ 10` | 标准字节寻址异步收发器（RBR/THR/IER/IIR/LCR/LSR），连接 CLI 与 Web 交互终端 |
| `0x1000_1000` | `0x1000_1FFF` | 4 KiB | **VIRTIO0 (Blk)** | PLIC `IRQ 1` | VirtIO-MMIO v2 块设备（Magic `0x74726976`, DeviceID `2`），支持 Virtqueue DMA 扇区读写 |
| `0x8000_0000` | `0x80FF_FFFF+` | 默认 16 MiB（可配） | **DRAM** | — | 主物理内存（内核复位入口 `0x8000_0000`，受多级 Cache 性能剖析器监控） |

---

## 四、关键技术与创新点

### 4.1 零外部依赖纯 Rust 实现（Zero-Dependency Engineering）

全仓库所有 Rust Crate 的 `[dependencies]` 均严格为空（仅使用标准库 `std::net`、`std::sync`、`std::collections` 等基础原语），从二进制位级手写完成了 RV64IMAC 编解码器、ELF64 解析器、FDT 二进制构建器、VirtIO 环处理机、HTTP/1.1 服务端、JSON 序列化器与 GDB RSP 协议栈。这一设计带来三大优势：
1. **代码 100% 自主可控与可审计**：每一行系统逻辑均清晰透明，天然契合教学阅读与赛事原创性审查要求；
2. **极速编译与高安全性**：借助 Rust 所有权与强类型代数数据类型（`enum Instr`、`enum Trap`）在编译期杜绝内存越界与未定义行为，全工作空间冷编译仅需数秒；
3. **完美契合 openEuler 离线打包体系**：在完全断网的 `rpmbuild` / EulerMaker 构建沙箱中可直接通过 `cargo build --release --offline` 一次编译成型，无需维护繁重的第三方 vendor 源码包。

### 4.2 基本块译码缓存（Basic-Block Decode Cache）执行加速

传统教学解释器在每条指令执行时均需重复经历“虚拟地址转换 -> 取半字判断 RVC/32 位指令长度 -> 位域切分 -> 符号扩展 -> 匹配枚举分支”的冗长流水。SimCore 设计了轻量高效的**基本块译码缓存**：
- 以客户机物理页帧与块起始地址为索引，将连续无分支指令序列一次性预译码为定长 `DecodedInstr` 数组块；
- 命中译码缓存时直接按顺序派发指令语义函数，跳过位级解码开销；
- 当客户机执行 `FENCE.I`（自修改代码/JIT 同步）、对已缓存物理页发起 `Store` 写操作或触发系统复位时，自动执行细粒度或全局缓存失效，严格保障体系结构精确性。

### 4.3 Sv39 页表可视化与非侵入式 OS 语义内省

针对操作系统虚拟内存教学的最大难点，SimCore 实现了**双通道虚存机制**：

```mermaid
flowchart LR
    VA["64-bit 虚拟地址 (VA)\nBits [63:39] 符号扩展校验"] --> VPN2["VPN[2] (Bits 38:30)\n根页表索引 (satp.PPN)"]
    VPN2 -->|"读取 L2 PTE"| PTE2{"PTE.V == 1 ?\nR|W|X 叶子判断"}
    PTE2 -->|"非叶子节点"| VPN1["VPN[1] (Bits 29:21)\n二级页表索引"]
    VPN1 -->|"读取 L1 PTE"| PTE1{"PTE.V == 1 ?\nR|W|X 叶子判断"}
    PTE1 -->|"非叶子节点"| VPN0["VPN[0] (Bits 20:12)\n三级页表索引"]
    VPN0 -->|"读取 L0 PTE"| PTE0{"权限检查\nR/W/X/U/SUM/MXR"}
    PTE2 -->|"1 GiB 超级页"| PA["56-bit 物理地址 (PA)\nPPN + Page Offset"]
    PTE1 -->|"2 MiB 超级页"| PA
    PTE0 -->|"4 KiB 标准页"| PA
    PTE0 -->|"检查失败"| PF["精确触发 Instruction/Load/Store\nPage Fault (写入 stval/sepc)"]
```

- **硬件执行通道**：严格遵循 RISC-V Sv39 规范执行三级页表硬件遍历，校验 `[63:39]` 规范地址扩展位、超级页低位 PPN 对齐准则、`U` 态访问隔离、`sstatus.SUM`（S 态访问 U 页许可）与 `sstatus.MXR`（只执行页可读许可），精确区分 `InstructionPageFault (12)`、`LoadPageFault (13)` 与 `StorePageFault (15)`。
- **非侵入式内省通道**：通过无副作用接口扫描 `satp` 指向的根页表及各级子页表，自动合并或展开有效映射区间并通过 `/api/pagetable` 实时推送至前端。学生在 Web 工作台中输入任意 64 位虚拟地址，即可即时看到 `VPN[2] | VPN[1] | VPN[0] | Offset` 位域切分、命中的 PTE 标志位（`D/A/G/U/X/W/R/V`）及最终物理地址。

### 4.4 内置双遍汇编器与 ELF64 原生工具链

`simcore-asm` 提供完整的源码级汇编流水线：
- **第一遍扫描（Pass 1）**：处理词法分词、分段切换（`.text`/`.data`）、对齐填充（`.align`/`.balign`）、数据伪指令分配及复合伪指令长度估算，建立全局符号地址表（Symbol Table）；
- **第二遍生成（Pass 2）**：计算分支偏移（`B-type`、`J-type`）与 `auipc + addi/ld/jalr` 跨段寻址偏移，调用 `simcore-isa::encode_u32` 产出机器码，并对语法错误或立即数越界给出精确到行号的中文/英文诊断信息。

### 4.5 可配置多级 Cache / Sv39 TLB 微架构性能剖析

`simcore-hw` 内置参数化微架构模拟器，默认建模独立指令缓存 `L1-I`、数据缓存 `L1-D`、统一二级缓存 `L2`（组相联真 LRU 替换策略，支持脏行写回统计）以及带 `ASID` 标签的 32 项 `Sv39 TLB`：
- 每次取指、访存及页表遍历均自动更新命中（Hit）、缺失（Miss）、替换驱逐（Eviction）与写回（Writeback）计数；
- 执行 `SFENCE.VMA` 时按寄存器操作数精确执行全局或按 ASID/VPN 的 TLB 刷新，直观呈现地址空间切换中使用 ASID 避免全局刷新的性能收益。

### 4.6 GDB Remote Serial Protocol (RSP) 调试桩与 Web 双模工作台

SimCore 同时照顾“图形化直观教学”与“工业级命令行调试”两类场景：
- **Web 驾驶舱模式（`simcore serve`）**：单文件级零外部 CDN 依赖前端，支持单步执行、连续运行、自动播放调速、寄存器修改闪烁高亮、断点点击切换、在线改写汇编并热加载、串口交互输入；即便在未连接后端时打开 `web/index.html` 亦可平滑降级进入内置样例离线演示模式。
- **GDB 远程调试桩（`simcore gdb`）**：实现标准 GDB RSP 协议核心报文（`?`、`g`/`G`、`p`/`P`、`m`/`M`、`c`、`s`、`Z0`/`z0` 软件/硬件断点管理与校验和应答），无缝对接 `gdb-multiarch` 与 VS Code Native Debug。

---

## 五、五阶递进式操作系统教学实验设计

紧扣“有助于操作系统教学（10%）”的评分准则，SimCore 配套设计了由浅入深、环环相扣的**五阶操作系统微内核实验体系（`labs/`）**，完整覆盖本科操作系统课程四大核心支柱（启动与 I/O、中断与特权级、虚拟内存管理、进程调度与系统调用、持久化块设备驱动）：

```mermaid
flowchart LR
    L1["Lab 1: 裸机启动与 UART 驱动\n(MMIO 轮询与栈初始化)"] --> L2["Lab 2: 特权级切换与时钟中断\n(M->S 降权 / CLINT / Trap 帧)"]
    L2 --> L3["Lab 3: Sv39 三级页表与虚存\n(PTE 构建 / satp / SFENCE.VMA)"]
    L3 --> L4["Lab 4: 多任务调度与系统调用\n(SimOS 微内核 / U态隔离 / ecall)"]
    L4 --> L5["Lab 5: VirtIO 块设备驱动\n(Virtqueue DMA 环 / PLIC 中断)"]
```

| 实验编号与标识 | 实验名称 | 对应 OS 课程核心知识点 | 关键硬件交互与验证目标 |
| :--- | :--- | :--- | :--- |
| **Lab 1**<br>`lab1_hello_uart` | 裸机启动与 NS16550A 串口驱动 | 物理内存布局、栈指针 `sp` 初始化、内存映射 I/O（MMIO）轮询协议 | 访问 `0x1000_0000` 处 16550A `LSR`/`THR` 寄存器，向串口终端稳定输出启动横幅并响应按键回显 |
| **Lab 2**<br>`lab2_timer_trap` | M/S 特权级切换与 CLINT 时钟中断 | RISC-V 特权架构、异常/中断委托（`medeleg`/`mideleg`）、Trap 上下文保存与恢复 | 配置 `mstatus.MPP=S` 执行 `mret` 降权，编程 CLINT `mtimecmp` 触发周期性时钟中断并在 Web Trap 时间轴验证 |
| **Lab 3**<br>`lab3_sv39_paging` | Sv39 三级页表构建与虚拟内存激活 | 多级页表拓扑、页目录与叶子 PTE 权限位、恒等映射与高地址映射、TLB 一致性 | 在 DRAM 中构建三级页表，设置 `satp`（Mode=8 Sv39）并执行 `sfence.vma`，利用 Web 页表视图验证 VA->PA 转换及越权缺页异常捕获 |
| **Lab 4**<br>`lab4_multitask_syscall` | 多任务上下文切换与系统调用（SimOS） | 进程/线程控制块（TCB）、`swtch` 内核栈切换、U/S 特权隔离、`ecall` 系统调用网关 | 运行多个 U 态任务交替执行 `sys_write` / `sys_yield` / `sys_getpid`，观测 M/S/U 周期占比与 TLB/Cache 局部性变化 |
| **Lab 5**<br>`lab5_virtio_blk` | VirtIO-MMIO 块设备与描述符链驱动 | 现代虚拟化标准 I/O、DMA 描述符三环结构（Desc/Avail/Used）、PLIC 外部中断处理 | 完成 `0x1000_1000` VirtIO-Blk 握手初始化，提交三段式描述符链完成磁盘扇区写入与读回校验，并处理 PLIC `IRQ 1` 中断完成应答 |

同时，`simcore grade` 子命令提供**一键自动化教学评测功能**：自动汇编加载 Lab 1 至 Lab 5，校验串口输出断言、CSR 状态不变量、页表映射有效性及磁盘扇区读写一致性，输出结构化成绩单，极大减轻教师助教批改负担。

---

## 六、openEuler 开源操作系统深度适配方案

作为面向“基于 openEuler 等开源操作系统开发系统模拟器工具”方向的作品，SimCore 从代码依赖、软件包工程、容器化部署到内核性能剖析四个层面与 **openEuler 24.03 LTS** 生态深度融合：

### 6.1 openEuler 原生多架构零依赖构建

- 全面适配 openEuler 主力支持的 **`x86_64`** 与 **鲲鹏 `aarch64`**（及 `riscv64`）宿主架构，所有整数运算与字节序读写均显式使用 `to_le_bytes`/`from_le_bytes`（内存/外设）与 `to_be_bytes`（FDT 设备树），彻底杜绝宿主架构字节序与对齐差异。
- 依托零外部依赖架构，在全新安装的 openEuler 24.03 LTS 系统中仅需 `dnf install rust cargo gcc` 即可直接离线编译通过，不依赖任何境外镜像或外部 crates 源。

### 6.2 标准 openEuler RPM 软件包规范（`packaging/openeuler/simcore.spec`）

遵循 openEuler 社区软件包的打包规范（兼容 `rpmbuild` 与 EulerMaker / OBS 构建系统）：
- **许可证合规标注**：`License: MulanPSL-2.0 AND CC-BY-SA-4.0`，与 openEuler 社区首选许可证木兰宽松许可证 v2 保持一致；
- **纯离线沙箱编译与自检**：在 `%build` 与 `%check` 阶段显式启用 `cargo build/test --workspace --release --offline`，构建 RPM 包的同时自动完成全量 ISA、外设与内核回归测试；
- **FHS 标准目录部署**：可执行程序安装至 `/usr/bin/simcore`，Web 静态工作台与五阶教学实验套件安装至 `/usr/share/simcore/{web,labs}`，许可证与文档安装至 `/usr/share/licenses/simcore` 与 `/usr/share/doc/simcore`。

### 6.3 openEuler 24.03 LTS 容器化交付（`packaging/openeuler/Dockerfile.openeuler`）

基于官方 `openeuler/openeuler:24.03-lts` 基础镜像采用两阶段构建（Multi-Stage Build）：
- 构建阶段完成编译优化、单元测试与二进制符号裁剪（`strip`）；
- 运行阶段创建最小权限系统账号 `simcore`，内置 `HEALTHCHECK` 探针监控 `:8080/api/state`，支持高校机房与云实验平台秒级拉起在线实验沙箱。

### 6.4 与 openEuler Linux `perf` 的宿主—客户机双层协同剖析（Host-Guest Co-Profiling）

`packaging/openeuler/install_openeuler.sh perf-bench` 实现了特色鲜明的**双层性能剖析工作流**：
- **宿主机层（openEuler Kernel `perf_events`）**：采集模拟器进程在宿主机 CPU（x86_64 或 Kunpeng ARM64）上的硬件 PMU 指标（宿主机指令数、IPC、宿主 L1/LLC 缺失率、分支预测失误率），量化评估基本块译码缓存（Decode Cache）开启前后对解释器分支预测失误（Branch Miss）的抑制效果；
- **客户机层（SimCore Microarchitectural Profiler）**：同步输出客户机 RISC-V 内核的 `mcycle`/`minstret`、Decode Cache 命中率、模拟 L1-I/L1-D/L2 Cache 命中率与 Sv39 TLB 命中率，使开发者既能剖析客户机 OS 性能，又能用 openEuler 原生性能工具优化模拟器自身引擎。

---

## 七、分阶段开发实施路线与 Git 规范化提交计划

项目严格遵循软件工程迭代规范，划分为五个清晰的可验证阶段，并在 `docs/process/` 下留存全流程工程记录：

| 阶段 | 里程碑名称 | 核心交付内容 | 质量门禁（Verification Gate） |
| :--- | :--- | :--- | :--- |
| **Stage 1** | 需求分析、总体架构与合规基建 | `.gitignore` 隐私防线、`OUTLINE.md`、`LICENSE`（MulanPSL-2.0）、`LICENSE-DOCS`（CC-BY-SA 4.0）、openEuler 打包工程、`docs/process/01-*.md` | Git 暂存区零隐私文件校验、架构接口契约冻结 |
| **Stage 2** | ISA 基座、硬件外设总线与 Web 工作台 | `simcore-isa`（RV64IMAC+Priv 编解码/反汇编）、`simcore-hw`（DRAM/UART/CLINT/PLIC/VirtIO/Cache/DTB）、`web/` 可视化前端 | `cargo test` 零警告全绿、`node --check web/app.js` 零语法错误、零外部 CDN 校验 |
| **Stage 3** | 双遍汇编器、ELF64 与全系统核心引擎 | `simcore-asm`（伪指令与双遍重定位 + ELF64 加载）、`simcore-core`（Hart 执行机、Sv39 MMU、Trap 委托、Decode Cache、页表/Trap 内省） | 全指令集与 Sv39 页表边界异常单测、汇编—反汇编往返一致性测试 |
| **Stage 4** | CLI/HTTP/GDB 服务集成与五阶教学实验 | `simcore-cli`（命令行、`/api/*` REST 后端、GDB RSP 调试桩、自动评测器）、根 `Cargo.toml`、`labs/` 五阶实验套件 | `simcore grade --all` 五阶实验 100% 通过、HTTP API 端到端联调验证 |
| **Stage 5** | 全链路性能基准、技术文档与答辩交付 | 完整设计文档（`docs/architecture.md`、`docs/lab-guide.md`、`docs/openeuler-guide.md`）、阶段性过程文档、`README.md` 与基准对比报告 | 全工作空间零警告构建、文档交叉链接完整性与赛事合规终审 |

**Git 工程规范**：
- 采用语义化提交规范（Conventional Commits）：`docs(...)`、`feat(isa): ...`、`feat(hw): ...`、`feat(asm): ...`、`feat(core): ...`、`feat(cli): ...`、`feat(labs): ...`、`test(...)`；
- 仓库级独立身份配置（仅 `--local`）：`user.name = "SimCore"`，`user.email = "t2026102469913154@eduxiji.net"`；
- 严格执行显式路径暂存策略与 `.gitignore` 红线检查，杜绝任何报名表、压缩包、本地截图或构建临时产物进入版本历史。

---

## 八、华东区域赛评分标准逐项对标矩阵

依据《2026 全国大学生计算机系统能力大赛操作系统设计赛华东区域赛技术方案》第二条第 2 款，“OS 应用开发赛道”总成绩 100 分。SimCore 对各评分维度的逐项支撑设计如下表所示：

| 评分维度 | 官方权重 | 核心评审关注点 | SimCore 对应技术实现与亮点支撑 | 仓库核心交付物路径 |
| :--- | :---: | :--- | :--- | :--- |
| **1. 代码实现**<br>（工具实现与实验设计） | **30%** | 系统完整性、技术深度、三维知识综合运用、代码质量与测试覆盖率 | 纯 Rust 零依赖实现完整 RV64IMAC+Priv+Sv39 全系统模拟器；涵盖双遍汇编器、ELF64 加载、QEMU-`virt` 五大外设与 FDT 生成、基本块译码缓存、L1/L2/TLB 剖析器、GDB RSP 调试桩、HTTP 可视化服务与五阶可运行微内核实验；配备高密度单元与集成测试 | `crates/simcore-isa/`<br>`crates/simcore-hw/`<br>`crates/simcore-asm/`<br>`crates/simcore-core/`<br>`crates/simcore-cli/`<br>`web/`、`labs/` |
| **2. 设计文档**<br>（设计方案与实验指导） | **30%** | 开发思路、模块架构、实现重点与创新点、功能与性能测试及同类项目对比 | 提供总体大纲、系统架构详述、同类模拟器（QEMU/Spike/Ripes）深度横向对比、Decode Cache 与 Cache/TLB 量化评测数据、openEuler 适配指南及完整五阶实验指导书 | `OUTLINE.md`<br>`README.md`<br>`docs/**` |
| **3. 有助于操作系统教学** | **10%** | 对高校 OS 课程教学痛点的解决能力、直观性与实验闭环度 | Web 端 Sv39 虚拟地址位域实时拆解与页表透视、Trap/Syscall 时间轴、寄存器单步高亮、在线免配置汇编热加载，配合覆盖裸机/中断/分页/多任务/块驱动的五阶实验及 `simcore grade` 自动评分器 | `web/`<br>`labs/`<br>`docs/` 实验指导手册 |
| **4. 软件工程规范**<br>（文档撰写与代码注释） | **10%** | 模块解耦度、中英文文档注释（`//!` / `///`）、Git 提交历史、过程性资料与开源合规 | 清晰的 5-Crate 分层架构；核心公开接口全量配备规范文档注释；零编译器警告；完整分阶段过程记录文档；严格遵守代码 `MulanPSL-2.0` + 文档 `CC-BY-SA 4.0` 双协议规范 | `LICENSE`、`LICENSE-DOCS`<br>`docs/process/**`<br>`packaging/openeuler/*`<br>规范化 Git 提交记录 |
| **5. 现场演示 + 答辩** | **20%** | 现场运行稳定性、可视化交互冲击力、命令行自动化评测与问题回答深度 | 一键启动 `simcore serve` 现场演示在线修改汇编、单步追踪 `mret`/`satp`/`ecall`、串口交互运行 SimOS 及 VirtIO 读写；`simcore grade --all` 与 `simcore bench` 秒级展示量化指标；`README.md` 预留标准演示视频入口 | `simcore serve`<br>`simcore grade --all`<br>`simcore bench`<br>`README.md` |

---

## 九、GitLab 仓库命名与提交指引

依据《2026 全国大学生计算机系统能力大赛操作系统设计赛华东区域赛技术方案》第三条第 2 款及第四条第 1 款规定，项目线上提交与仓库元数据配置须严格核对以下事项：

### 9.1 比赛托管平台仓库信息规范

- **官方赛事平台**：`https://os.educg.net`
- **团队 GitLab 远程仓库地址**：
  `https://gitlab.eduxiji.net/T2026102469913154/project3331747-425893.git`
- **GitLab 项目名称修改指引**（进入仓库 `Settings -> General -> Project name` 设置为 `选题方向-自定义名称`）：
  ```text
  系统模拟器工具-SimCore
  ```
- **GitLab 项目描述修改指引**（进入仓库 `Settings -> General -> Project description` 设置为 `高校名称，队伍 ID，队伍名，选题方向和项目名称`）：
  ```text
  复旦大学，T2026102469913154，SimCore，操作系统应用开发-系统模拟器工具，SimCore教学与系统剖析RISC-V全系统模拟器
  ```

### 9.2 最终提交合规自检清单

1. **完整工程文件**：包含全部 Rust 核心源码（`crates/`）、前端工作台（`web/`）、五阶实验源码（`labs/`）、`Cargo.toml` 以及 openEuler 环境构建与 RPM 打包脚本（`packaging/openeuler/`）。
2. **设计文档与实验指导**：包含 `OUTLINE.md`、`README.md` 及 `docs/` 下的架构设计文档、同类对比测试报告与五阶实验指导书。
3. **过程性资料**：包含 `docs/process/` 各阶段过程性工程记录及清晰规范的 Git 分阶段提交历史。
4. **演示视频链接**：在根目录 `README.md` 显著位置给出作品功能演示与答辩讲解视频链接。
5. **开源协议与隐私合规**：根目录包含 `LICENSE`（MulanPSL-2.0 / Apache-2.0）与 `LICENSE-DOCS`（CC-BY-SA 4.0），且仓库全量公开文件严格通过隐私脱敏检查，不含任何报名表或个人敏感信息。
