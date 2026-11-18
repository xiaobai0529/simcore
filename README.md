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
- [二、系统总体架构（9 Crates + Studio + 8 Labs）](#二系统总体架构9-crates--studio--8-labs)
- [三、核心技术创新亮点（编译 × 体系结构 × OS 三维融合）](#三核心技术创新亮点编译--体系结构--os-三维融合)
- [四、演示视频与在线展示](#演示视频)
- [五、快速上手指南（openEuler / Linux / Windows）](#五快速上手指南openeuler--linux--windows)
- [六、八阶递进式实验体系总览](#六八阶递进式实验体系总览)
- [七、仓库目录结构与全套文档索引](#七仓库目录结构与全套文档索引)

---

## 一、项目背景与核心定位

在高校计算机系统能力贯通式培养（**编译原理 × 计算机体系结构 × 操作系统**）以及底层内核工程实践中，现有模拟与调试基础设施长期存在显著断层：**QEMU** 采用动态二进制翻译（TCG）高速运行客户机内核，但屏蔽了微架构流水线、缓存一致性与硬件页表遍历过程，宛如“性能黑盒”；**Ripes** 提供直观的五级流水线可视化，却仅支持单核用户态教学，缺乏 M/S/U 特权级、Sv39 虚拟内存、外设中断与多核 SMP 能力；**gem5** 与硬件 RTL 验证环境构建沉重、配置繁琐，难以在课堂实验与敏捷内核排障中实现秒级反馈。同时，传统内核观测依赖侵入式 `printk` 插桩，极易引发改变时序与缓存行为的 Heisenbug 效应。

为系统性破解上述痛点，复旦大学 `SimCore` 团队基于 **openEuler 24.03 LTS** 原生研发了 **SimCore**——一套 **100% 纯安全 Rust（`#![forbid(unsafe_code)]`）、零第三方外部依赖** 的多核 RISC-V 全系统白盒模拟器、优化交叉编译链与非侵入式全栈剖析平台。平台在单一可执行二进制中完整贯通了 **SysC 多遍优化编译器**、**RV64IMAC + Sv39 + SimSBI 多核全系统引擎**、**超标量流水线与 TAGE/RPT/MESI 前沿微架构模型**、**香山/NEMU 风格 `DiffTest` 黄金锁步验证**、**4KB 脏页增量时间旅行逆向调试**、**类 eBPF 安全字节码动态探针 `SimProbe`** 以及 **零外部 CDN 浏览器可视化工作台 `SimCore Studio`**。

| 评估维度 | QEMU (`TCG`) | Spike (`riscv-isa-sim`) | gem5 (`O3` / `Ruby`) | Ripes | **SimCore（本项目）** |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **工程实现与依赖** | C（百万行，依赖 GLib） | C++（依赖外部工具链） | C++/Python 混合巨型工程 | C++（重度依赖 Qt6） | **纯 Safe Rust 2021（9 大 Crate 零第三方依赖）** |
| **多核全系统与固件** | 多核 SMP（需外部固件） | 多核（命令行黑盒） | 多核（启动极其缓慢） | 仅单核用户态 | **1..8 核 SMP + 内置零开销 `SimSBI` 固件** |
| **虚存 MMU 内省** | Sv39/48（黑盒转换） | Sv39/48（无图形透视） | Sv39/48（配置繁杂） | 无特权级与硬件 MMU | **硬件级 Sv39 三级 PTW + 无副作用页表合并透视** |
| **内置编译工具链** | 无（需外部 GCC/LLVM） | 无（需外部 GCC/LLVM） | 无（需外部交叉工具链） | 仅基础用户态汇编 | **自研 `SysC` 优化编译器 (`-O0/-O1/-O2`) + 双遍汇编 + ELF64** |
| **前沿微架构剖析** | 无流水线与预测/预取模型 | 仅基础单核缓存计数 | LTAGE/Stride（构建重） | 仅单发射 + 简单预测 | **5 级/双发射流水线 + Seznec `TAGE` + Chen&Baer `RPT` + `MESI`** |
| **锁步验证与动态探针** | 无内置锁步；插件需编译 `.so` | 常作被动参考端 | Python Probe 耦合深 | 无锁步验证与系统探针 | **香山风格 `DiffTest` 证书 + 类 eBPF 安全探针 `SimProbe`** |
| **逆向调试与轨迹导出** | 录制重放配置复杂 | 无逆向调试与火焰图 | 无时间旅行与原生火焰图 | 仅短步回退，无系统剖析 | **4KB 脏页 `Time-Travel` + `GDB RSP` 逆向 + SVG 火焰图/Perfetto/Konata** |
| **openEuler 原生适配** | 多库依赖构建复杂 | 需手动交叉配置 | 编译耗时长达数十分钟 | 服务端缺图形栈难部署 | **`--offline` 秒级离线构建 + 标准 RPM Spec + 容器 + `perf` 协同** |

---

## 二、系统总体架构（9 Crates + Studio + 8 Labs）

SimCore 采用严格有向无环图（DAG）分层架构，由 **9 个纯标准库 Rust Crate**、**离线自包含 Web 驾驶舱 `SimCore Studio` (`web/`)**、**八阶递进式跨学科实验套件 (`labs/lab1..lab8`)** 及 **openEuler 生产级打包套件 (`packaging/openeuler/`)** 组成：

```mermaid
flowchart TB
    subgraph STUDIO_TOOLS["交互式工作台与标准生态工具接入层"]
        WEB["SimCore Studio 浏览器工作台 (web/index.html + style.css + app.js)"]
        GDB["GDB 远程调试客户端 (gdb-multiarch / VS Code Native Debug)"]
        VIZ["标准剖析生态 (内嵌 SVG FlameGraph / Perfetto UI / Konata v0004 / openEuler perf)"]
    end

    subgraph GATEWAY["统一命令门户与协同仿真会话层 (crates/simcore-cli)"]
        CLI["simcore 统一入口 (run / cc / asm / disasm / lab / bench / gdb / serve)"]
        REST["纯标准库 HTTP/1.1 服务 (17 个 /api/* JSON 与导出端点)"]
        RSP["GDB Remote Serial Protocol 服务端 (:1234 正向与 bs/bc 逆向调试)"]
    end

    subgraph COMPILER_ASM["自研系统编译与二进制工具链层"]
        SYSC["simcore-compiler (SysC C子集前端 / TAC IR / -O0..-O2 多遍优化与活性窥孔)"]
        ASM["simcore-asm (双遍 RV64IMAC 汇编器 / 宏展开与重定位 / 双向 ELF64 符号构建解析)"]
    end

    subgraph CORE_EXEC["多核全系统执行引擎层 (crates/simcore-core)"]
        SMP["1..8 Hart SMP 轮转调度 | M/S/U 特权级 | SimSBI 固件 (HSM/IPI/TIME/RFENCE/SRST)"]
        MMU_DC["Sv39 三级硬件 PTW 与无副作用页表内省 | SMP 安全 Basic-Block DecodeCache"]
    end

    subgraph MICROARCH_OBS["前沿微架构仿真与非侵入式时间旅行剖析层"]
        PIPE["simcore-pipeline (5级单发射/双发射超标量时序 | 5类预测+BTB+RAS | SMP MESI 侦听与伪共享)"]
        FRONT["simcore-frontier (Seznec TAGE 预测器 | Chen&Baer RPT 预取 | DiffTest 锁步引擎 | SimProbe VM | Kanata)"]
        TRACE["simcore-trace (4KB 脏页增量 Time-Travel 逆向回退 | SVG 火焰图 | Perfetto JSON | 硬件故障注入)"]
    end

    subgraph HW_ISA["硬件外设总线与指令集规范基座层"]
        HW["simcore-hw (SystemBus | DRAM | CLINT | PLIC | UART16550A | VirtIO-Blk v2 | L1/L2/TLB | FDT .dtb)"]
        ISA["simcore-isa (RV64IMAC+Zicsr+Zifencei+Priv | 16位 RVC 透明归一化 | 预移位立即数编码与反汇编)"]
    end

    LABS["八阶递进式实验套件 (labs/lab1_hello_uart .. lab8_sysc_shell)"]

    WEB <-->|"REST JSON / SVG"| REST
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
    SMP --> MMU_DC
    MMU_DC --> HW
    SMP --> ISA
    ASM --> ISA
    HW --> ISA
```

### 九大核心 Rust Crate 工程职责矩阵

| 序号 | Crate 名称与路径 | 核心技术实现 | 外部依赖 | 安全约束 |
| :---: | :--- | :--- | :---: | :---: |
| 1 | [`crates/simcore-isa`](crates/simcore-isa) | RV64IMAC + Zicsr + Zifencei + M/S/U 特权指令 AST、16 位 RVC 压缩指令透明展开、32 位编码器、反汇编器、全量 CSR/PMP 掩码与 Trap 编码 | `0` | `#![forbid(unsafe_code)]` |
| 2 | [`crates/simcore-hw`](crates/simcore-hw) | QEMU `virt` 兼容物理总线、`Dram`、`Clint`（8 核定时器/IPI）、`Plic`（16 上下文）、`Uart16550`、`VirtioBlk`（Split Virtqueue DMA）、L1/L2/ASID-TLB 剖析器、大端序 FDT v17 `.dtb` 生成器 | `0` | `#![forbid(unsafe_code)]` |
| 3 | [`crates/simcore-asm`](crates/simcore-asm) | 双遍 RV64IMAC 汇编器（支持 `.text/.rodata/.data/.bss`、任意 64 位 `li`、`%hi/%lo/%pcrel` 重定位、局部数字标号 `1b/1f`）、双向 `ELF64` 构建与解析器、内置汇编实验目录 | `0` | `#![forbid(unsafe_code)]` |
| 4 | [`crates/simcore-compiler`](crates/simcore-compiler) | 自研 `SysC` 系统级 C 子集编译器：词法/递归下降语法/静态类型检查（指针步长缩放、自然对齐结构体）、系统原语（`mmio_*`/`csr_*`/`ecall`/`asm`）、三地址码 `TAC IR` 与 `-O0/-O1/-O2` 多遍不动点优化及带前向活性验证的 RV64 窥孔优化器 | `0` | `#![forbid(unsafe_code)]` |
| 5 | [`crates/simcore-core`](crates/simcore-core) | `1..8` 核 SMP 全系统虚拟机、内置 `SimSBI` v0.2/v1.0 固件、`Sv39` 三级硬件页表遍历（支持 1GiB/2MiB/4KiB 页与原子 A/D 位）与无副作用虚存内省器、带 `block_start_paddr` 与双纪元一致性保护的 `DecodeCache`、`SiFive Finisher` 硬件退场 | `0` | `#![forbid(unsafe_code)]` |
| 6 | [`crates/simcore-pipeline`](crates/simcore-pipeline) | 5 级顺序（`issue_width=1`）与双发射超标量（`issue_width=2`）周期精确流水线、RAW/Load-Use/乘除/控制冲刷建模、5 类经典分支预测器 + BTB + 16 项 RAS、`1..8` 核 SMP MESI 侦听一致性与 64B 伪共享热点检测 | `0` | `#![forbid(unsafe_code)]` |
| 7 | [`crates/simcore-trace`](crates/simcore-trace) | 基于 4KB 稀疏脏页写时差分的 `TimeTravelLog`（`step_back` / `reverse_to_pc` / `reverse_to_last_trap`）、每核影子调用栈 `ExecutionProfiler`、纯 Rust 暖色调交互式 `SVG FlameGraph`、`Chrome/Perfetto JSON` 导出器、确定性硬件 `FaultInjector` | `0` | `#![forbid(unsafe_code)]` |
| 8 | [`crates/simcore-frontier`](crates/simcore-frontier) | Seznec `TAGE` 几何历史预测器（`L=[4,12,32,96]` 循环移位折叠哈希）、Chen & Baer 四状态 `RPT` 步长预取器（含影子缓存污染率量化）、香山/NEMU 风格逐退休指令 `DiffTestEngine`、类 eBPF 静态验证探针虚拟机 `SimProbeVm`、`Kanata v0004` 轨迹导出与解析器 | `0` | `#![forbid(unsafe_code)]` |
| 9 | [`crates/simcore-cli`](crates/simcore-cli) | 全栈协同仿真会话引擎（`Session`）、命令行工具链（`run/cc/asm/disasm/lab/bench/gdb/serve`）、17 端点零依赖 HTTP JSON 工作台服务、支持逆向单步/逆向继续的 `GDB RSP` 调试服务器 | `0` | `#![forbid(unsafe_code)]` |

---

## 三、核心技术创新亮点（编译 × 体系结构 × OS 三维融合）

### 1. 编译技术维：自研 `SysC` 多遍优化交叉编译器与双向 `ELF64` 闭环
- **面向裸机与内核的高级系统语言 `SysC`**：原生支持有符号/无符号整数、多级指针步长自动缩放、自然对齐 `struct`、全局初始化数组，以及 `mmio_read/write{8,16,32,64}`、`csr_{read,write,set,clear}`、`ecall`、`asm(...)` 内建系统原语，彻底免除复杂的宿主机交叉 GCC 环境配置。
- **可透视多级优化流水线（`-O0 / -O1 / -O2`）**：前端下降生成结构化三地址码（TAC IR），在 `-O2` 下执行最多 24 轮不动点迭代（支配单定义常量/拷贝传播、地址偏移折叠、2 的幂乘除取模强度削减、常量分支折叠、死代码与空栈槽消除）及带 `t6` 暂存寄存器前向活性分析的 RV64 汇编窥孔优化；配合 `simcore-asm` 直接产出含 `.symtab`/`.strtab` 的标准 `ELF64` 可执行镜像。

### 2. 计算机体系结构维：超标量流水线、顶会级 `TAGE`/`RPT` 算法与多核 `MESI`
- **5 级顺序与双发射超标量周期级对比**：精确建模旁路转发（Forwarding）、Load-Use 1 周期停顿、多周期乘除结构冒险与分支误预测冲刷，实时生成 ASCII/Web 流水线瀑布图并原生导出兼容东京大学 **Konata** 可视化器的 **`Kanata\t0004`** 标准轨迹。
- **国际顶会级预测与预取器**：内置 André Seznec **TAGE** 分支预测器（Bimodal 基表 $T_0$ + 4 组几何历史长度表 $L=[4,12,32,96]$，采用 $O(1)$ 循环移位折叠哈希、最长匹配 Provider / 次长 `altpred` 仲裁与 2-bit 有用度平缓老化）与 Tien-Fu Chen & Jean-Loup Baer **四状态 RPT 步长预取器**（利用影子纯按需缓存严格量化预取准确率、缺失覆盖率与 **缓存污染率**）。
- **多核 SMP MESI 侦听一致性剖析**：跟踪 `1..8` 核私有 L1 数据缓存在 `BusRd / BusRdX / BusUpgr` 事务下的 `M/E/S/I` 跃迁、跨核干预（Intervention）及同一 64B 缓存行多核写争用引发的**伪共享（False Sharing）与乒乓失效热点**。

### 3. 操作系统原理与系统剖析维：`SMP + SimSBI + Sv39`、`Time-Travel`、`DiffTest` 与 `SimProbe`
- **多核全系统与无副作用 `Sv39` 页表透视**：完整实现 `1..8` 核轮转调度、内置 `SimSBI`（支持 `HSM` 多核唤醒、`IPI` 核间中断、`TIME` 定时器、`RFENCE` 远程刷新与 `SRST` 关机）以及 `Sv39` 三级硬件页表遍历（支持 1GiB/2MiB/4KiB 页与 `SUM`/`MXR`/`MPRV` 权限检查）。独创无副作用 `inspect_sv39_page_table` 引擎，在不改动 PTE `A/D` 位与 TLB 计数的前提下自动合并连续虚拟地址区间并在 Web 端实时拆解 `VPN[2]/VPN[1]/VPN[0]/Offset`。
- **4KB 稀疏脏页写时差分 `Time-Travel` 逆向调试**：仅保存相对基线发生修改的 4KiB 物理页帧，内存占用较全量 DRAM 拷贝压缩数十倍；支持 Web 驾驶舱一键 `⏪ 倒退1步`、`⏪ 倒退10步`、`⏪ 回退至上次Trap` 以及标准 GDB 客户端 `reverse-stepi` (`bs`) / `reverse-continue` (`bc`)。
- **香山/NEMU 风格 `DiffTest` 黄金锁步验证**：将启用 `DecodeCache` 快路径的被测机（DUT）与无缓存黄金参考解释器（REF）置于逐退休指令锁步监督之下，比对全量 32 个 GPR、PC、特权级与核心特权 CSR（`mstatus`/`sstatus`/`satp`/`mepc`/`sepc`/`mcause`/`scause`），捕捉哪怕单比特偏差并签发 `100% Lockstep Equivalence` 证明证书。
- **类 eBPF 非侵入式安全字节码动态探针 `SimProbe`**：在模拟器宿主侧挂载于 `OnPc`、`OnSymbol`、`OnTrap`、`OnSyscall`、`OnTlbMiss` 事件，加载期静态校验无后向跳转与操作数栈深度上界（数学保证有界停机），零客户机开销生成 `CounterMap` 频次表与 `bpftrace` 风格 64 桶 $2^k$ 对数延迟直方图。

---

## 演示视频

依据《2026 全国大学生计算机系统能力大赛操作系统设计赛华东区域赛技术方案》第 3.2.1 节要求，本赛队提供完整实机录制的系统功能与教学实验演示视频：

| 资源项 | 访问链接与说明 |
| :--- | :--- |
| **赛事官方仓库主页与发行附件** | [https://gitlab.eduxiji.net/T2026102469913154/project3331747-425893](https://gitlab.eduxiji.net/T2026102469913154/project3331747-425893)（赛事平台提交包同步附带高清 MP4 演示视频） |
| **演示视频直达链接（GitLab 仓库归档与评测入口）** | [SimCore 全栈系统模拟器实机演示视频（赛事平台与仓库 Release 视频入口）](https://gitlab.eduxiji.net/T2026102469913154/project3331747-425893/-/releases) |
| **现场复现与逐帧演示脚本** | 详见 [`docs/demo-guide.md`](docs/demo-guide.md)（含全部实机命令、浏览器交互动线与预期输出） |

### 演示视频章节时间轴概览

| 章节序号 | 时间区间 | 演示主题 | 核心展示看点 |
| :---: | :---: | :--- | :--- |
| **第 1 章** | `00:00 - 01:30` | 赛题痛点与 9-Crate 全栈架构总览 | 展示纯 Safe Rust 零第三方依赖工程结构、`#![forbid(unsafe_code)]` 审计与三维贯通设计 |
| **第 2 章** | `01:30 - 03:30` | openEuler 24.03 LTS 离线构建与八阶实验 `DiffTest` 通关 | 演示 `--offline` 编译测试、`simcore lab --verify-all --difftest` 八阶实验全绿锁步认证与 `simcore bench` 量化评测 |
| **第 3 章** | `03:30 - 05:30` | `SimCore Studio` 与 `SysC` `-O0` vs `-O2` 编译优化透视 | 在浏览器实时切换 `-O0` 与 `-O2` 编译 `Lab 8` 诊断内核，并排对比 TAC IR 消减率、RV64 汇编与运行周期 |
| **第 4 章** | `05:30 - 07:15` | `Sv39` 三级页表构建与高半核虚址跳转可视化 | 运行 `Lab 3`，实时观察 `satp` 激活前后 `0xFFFF_FFC0_8000_0000` 高半核映射区间合并与 VA 位域拆解 |
| **第 5 章** | `07:15 - 09:00` | 4KB 脏页 `Time-Travel` 时间旅行逆向排障与 `GDB RSP` | 在 `Lab 4` 抢占式多任务微内核中触发异常，演示一键 `⏪ 回退至上次Trap` 恢复精确 PC/CSR/DRAM 现场及 GDB `reverse-stepi` |
| **第 6 章** | `09:00 - 10:45` | 超标量流水线、`TAGE`/`RPT` 与双核 `SMP MESI` 剖析 | 结合 `Lab 6` 双核自旋锁与 `Lab 7` 局部性负载，展示双发射瀑布图、TAGE vs Bimodal MPKI、RPT 污染率与 MESI 乒乓失效 |
| **第 7 章** | `10:45 - 12:00` | 原生 `SVG 火焰图`、`Perfetto`、`Konata` 与 openEuler `perf` 协同 | 浏览器内嵌交互缩放 SVG 火焰图，一键导出 Perfetto / `Kanata v0004` 轨迹，并联合宿主机 `perf stat` 完成双层性能剖析 |

---

## 五、快速上手指南（openEuler / Linux / Windows）

SimCore 全仓 **零外部第三方 Crate 依赖**，仅需系统具备 Rust 标准工具链（`rustc >= 1.70`、`cargo`）即可在无外网环境下直接编译运行。

### 1. 在 openEuler 22.03 / 24.03 LTS 上一键构建与安装

```bash
# 1) 安装 openEuler 官方源原生 Rust 工具链与 perf 剖析工具
./packaging/openeuler/install_openeuler.sh deps

# 2) 零外部依赖编译 Release 二进制并执行全工作空间 9 大 Crate 自动化测试
./packaging/openeuler/install_openeuler.sh build

# 3) （可选）构建标准 openEuler RPM 软件包或运行 Linux perf 宿主—客户机双层协同剖析
./packaging/openeuler/install_openeuler.sh rpm
./packaging/openeuler/install_openeuler.sh perf-bench
```

### 2. 跨平台通用构建与核心 CLI 命令速览（Linux / macOS / Windows PowerShell）

```bash
# 编译全工作空间 Release 可执行程序
cargo build --workspace --release

# 1) 一键运行全部 8 个跨学科实验，并开启香山风格 DiffTest 逐指令黄金锁步等价验证
./target/release/simcore lab --verify-all --difftest

# 2) 启动 SimCore Studio 浏览器全栈可视化工作台（默认监听 http://127.0.0.1:8080，零外部 CDN）
./target/release/simcore serve --addr 127.0.0.1:8080 --lab lab3_sv39_paging

# 3) 使用自研 SysC 编译器编译 Lab 8 高级语言内核，导出优化前后 TAC IR、RV64 汇编与 ELF64 镜像
./target/release/simcore cc labs/lab8_sysc_shell/kernel.sc -O2 -o lab8.elf --emit-ir --emit-asm

# 4) 使用内置双遍汇编器汇编内核源码并反汇编检视 ELF64 符号与机器码
./target/release/simcore asm labs/lab4_preempt_sched/kernel.S -o lab4.elf
./target/release/simcore disasm lab4.elf

# 5) 多核 SMP 运行实验并导出交互式 SVG 火焰图、Perfetto 时序 JSON 与 Konata (Kanata v0004) 流水线轨迹
./target/release/simcore run labs/lab6_smp_spinlock/kernel.S --harts 2 --difftest \
    --flamegraph lab6_flame.svg --perfetto lab6_trace.json --kanata lab6_pipe.kanata

# 6) 启动支持时间旅行逆向调试 (bs / bc) 的 GDB Remote Serial Protocol 服务器
./target/release/simcore gdb lab4_preempt_sched --port 1234

# 7) 运行全套微架构与系统性能基准评测（DecodeCache 加速比 / TAGE MPKI / SysC 优化率 / RPT / MESI / 快照压缩比）
./target/release/simcore bench --markdown bench_summary.md --json bench_summary.json
```

---

## 六、八阶递进式实验体系总览

围绕“有助于操作系统教学（10%）”目标，SimCore 设计了从底层 MMIO 裸机驱动一路贯通至多核 SMP 同步、微架构性能剖析与高级语言优化编译的八阶自包含实验（详细实验原理、步骤与评分细则见 [`docs/teaching-guide.md`](docs/teaching-guide.md)）：

| 阶次 | 实验标识 (`labs/*`) | 实验名称 | 核心融合知识域 | 核心机制与自动化通关判定（`simcore lab --verify-all`） |
| :---: | :--- | :--- | :--- | :--- |
| **Lab 1** | [`lab1_hello_uart`](labs/lab1_hello_uart) | 裸机启动与 NS16550A 串口驱动 | 体系结构 / 设备驱动 | 0x80000000 复位建栈，轮询 `0x1000_0000` LSR/THR 输出通关横幅并经 `SimSBI SRST` 正常关机 |
| **Lab 2** | [`lab2_trap_timer`](labs/lab2_trap_timer) | M/S 特权级委托与 CLINT 时钟中断 | 特权架构 / 中断机制 | 配置 `medeleg`/`mideleg` 与 `mscratch`，编程 `CLINT mtimecmp` 完成 3 次周期中断与跨特权级 `ecall` |
| **Lab 3** | [`lab3_sv39_paging`](labs/lab3_sv39_paging) | Sv39 三级页表构建与高半核虚存激活 | 虚拟内存 / MMU | 构建三级 4KB 页表同时建立恒等映射与 `0xFFFF_FFC0_8000_0000` 高半核别名，激活 `satp(MODE=8)` 并跨高地址取指 |
| **Lab 4** | [`lab4_preempt_sched`](labs/lab4_preempt_sched) | SimOS 多任务进程调度器与系统调用 | 操作系统内核 / 调度 | 维护 3 个并发 U 态任务 PCB（136B）与 TrapFrame（272B），实现 `sys_write`/`sys_yield`/`sys_exit` 与抢占轮转 |
| **Lab 5** | [`lab5_virtio_blk`](labs/lab5_virtio_blk) | VirtIO-MMIO v2 块设备驱动与描述符链 DMA | 存储子系统 / VirtIO | 完成状态机握手，配置 Split Virtqueue 三段式描述符链扇区写入与读回，逐字节校验和 100% 匹配 |
| **Lab 6** | [`lab6_smp_spinlock`](labs/lab6_smp_spinlock) | 双核 SMP 协同唤醒与 RV64A 原子自旋锁 | 多核 OS × 一致性 | 主核通过 `SimSBI HSM` 唤醒从核，双核竞争 `amoswap.w.aq/rl` 自旋锁与 `amoadd.d` 各累加 100 次，验证精确和 `= 200` |
| **Lab 7** | [`lab7_branch_locality`](labs/lab7_branch_locality) | 分支可预测性与缓存步长局部性微架构剖析 | 前沿微架构 / 性能剖析 | 对比规律分支 vs Galois LFSR 伪随机分支、Stride-8B vs Stride-64B 访存下的 `TAGE` MPKI、`RPT` 预取与 L1-D 命中率 |
| **Lab 8** | [`lab8_sysc_shell`](labs/lab8_sysc_shell) | SysC 优化编译器内核诊断终端与编译剖析 | 编译技术 × OS 内核 | 用高级语言 `SysC` 结构体、指针缩放、`csr_read` 与 `mmio_*` 编写诊断内核，对比 `-O0/-O1/-O2` TAC IR 精简收益 |

---

## 七、仓库目录结构与全套文档索引

### 1. 工程目录拓扑

```text
simcore/
├── Cargo.toml                           # 9-Crate 统一 Cargo Workspace 清单（零外部依赖）
├── OUTLINE.md                           # 赛题分析、三维贯通理念与总体设计大纲
├── README.md                            # 项目主页、架构总览、演示视频入口与快速上手指南
├── LICENSE                              # 源代码开源许可证 (MulanPSL-2.0 / Apache-2.0)
├── LICENSE-DOCS                         # 文档开源许可证 (CC-BY-SA 4.0)
├── crates/
│   ├── simcore-isa/                     # [Crate 1] RV64IMAC+RVC+Priv 指令集编解码、反汇编与 CSR/Trap 规范
│   ├── simcore-hw/                      # [Crate 2] QEMU-virt 系统总线、DRAM、CLINT、PLIC、UART、VirtIO、Cache/TLB、DTB
│   ├── simcore-asm/                     # [Crate 3] 双遍 RV64IMAC 汇编器、伪指令展开、重定位与双向 ELF64 工具链
│   ├── simcore-compiler/                # [Crate 4] SysC 系统级 C 子集编译器、TAC IR 多遍优化器与活性窥孔代码生成
│   ├── simcore-core/                    # [Crate 5] 1..8 核 SMP 执行引擎、SimSBI 固件、Sv39 MMU 内省与 DecodeCache
│   ├── simcore-pipeline/                # [Crate 6] 5 级/双发射流水线、5 类分支预测器+BTB+RAS、多核 SMP MESI 一致性
│   ├── simcore-trace/                   # [Crate 7] 4KB 脏页增量 Time-Travel 逆向调试、SVG 火焰图、Perfetto、故障注入
│   ├── simcore-frontier/                # [Crate 8] Seznec TAGE、Chen&Baer RPT、香山风格 DiffTest、SimProbe VM、Kanata
│   └── simcore-cli/                     # [Crate 9] 协同仿真 Session、CLI 子命令、17 端点 HTTP 服务与 GDB RSP 调试桩
├── web/                                 # 零外部 CDN 离线自包含 SimCore Studio 全栈可视化驾驶舱
│   ├── index.html                       # 多面板响应式工作台 DOM 结构
│   ├── style.css                        # 现代暗色工程主题与流水线/页表/MESI 视觉样式
│   └── app.js                           # 在线汇编/SysC 对比、Sv39 计算器、时间旅行、前沿仪表盘与离线回退引擎
├── labs/                                # 八阶递进式跨学科教学实验套件（均含源码、lab.toml 与独立实验说明）
│   ├── lab1_hello_uart/                 # Lab 1: 裸机启动与 NS16550A 串口轮询驱动
│   ├── lab2_trap_timer/                 # Lab 2: M/S 特权级委托与 CLINT 时钟中断
│   ├── lab3_sv39_paging/                # Lab 3: Sv39 三级页表构建与高半核虚拟地址跳转
│   ├── lab4_preempt_sched/              # Lab 4: SimOS 多任务抢占式调度器与系统调用
│   ├── lab5_virtio_blk/                 # Lab 5: VirtIO-MMIO v2 块设备驱动与三段式描述符链 DMA
│   ├── lab6_smp_spinlock/               # Lab 6: 双核 SMP 唤醒与 RV64A 原子自旋锁同步
│   ├── lab7_branch_locality/            # Lab 7: 分支相关性与缓存局部性微架构剖析
│   └── lab8_sysc_shell/                 # Lab 8: 基于 SysC 优化编译器的高级语言内核诊断终端
├── packaging/openeuler/                 # openEuler 22.03/24.03 LTS 深度适配与交付套件
│   ├── simcore.spec                     # 标准 openEuler RPM 离线构建规范文件
│   ├── Dockerfile.openeuler             # 基于 openeuler:24.03-lts 的多阶段最小化安全容器镜像
│   ├── install_openeuler.sh             # 依赖安装、离线编译、RPM 打包与 Linux perf 协同剖析脚本
│   └── run_benchmarks.py                # 跨平台自动化回归验证与基准评测汇总脚本
└── docs/                                # 完整架构设计、前沿理论、实验指导、openEuler 适配与开发过程文档库
    ├── design.md                        # 系统总体架构与九大核心模块详细设计说明书
    ├── frontier-research.md             # 前沿微架构算法 (TAGE/RPT/DiffTest/SimProbe/Kanata) 学术研究报告
    ├── teaching-guide.md                # 八阶操作系统与计算机系统贯通式实验教学指导书
    ├── comparison-and-benchmarks.md     # 横向对比分析与可复现微架构/性能基准评测报告
    ├── openeuler-adaptation.md          # openEuler 24.03 LTS 原生构建、RPM/容器部署与 perf 协同剖析手册
    ├── demo-guide.md                    # 区域赛现场演示、视频录制脚本与评委深度问答指南
    └── process/                         # 分阶段软件工程研发日志与质量验证记录
```

### 2. 核心技术文档导航矩阵

| 文档路径 | 文档定位与核心内容 | 对应评审维度 |
| :--- | :--- | :---: |
| [`OUTLINE.md`](OUTLINE.md) | 赛题需求拆解、三维融合设计理念、九大模块边界与评分标准对标大纲 | 总体方案（30%） |
| [`docs/design.md`](docs/design.md) | **核心系统详细设计文档**：物理内存映射、RV64IMAC+RVC 不变量、SimSBI、Sv39 内省、SMP 安全 DecodeCache、超标量冒险方程、TAGE/RPT 状态机、SysC 优化遍、4KB 时间旅行、DiffTest、SimProbe 校验器及 HTTP/GDB 协议 | 设计文档（30%） |
| [`docs/frontier-research.md`](docs/frontier-research.md) | **前沿微架构与非侵入式观测专题报告**：RVA23 演进、Seznec TAGE 折叠哈希数学推导、Chen & Baer RPT 污染率定义、香山 DiffTest 范式与 eBPF/Kanata 理论引证 | 创新深度（30%） |
| [`docs/teaching-guide.md`](docs/teaching-guide.md) | **八阶实验教学指导手册**：传统实验痛点对比、Lab 1–Lab 8 逐实验原理剖析、软硬件交互点、`SimCore Studio` 白盒观测步骤与自动化评分标准 | 操作系统教学（10%） |
| [`docs/comparison-and-benchmarks.md`](docs/comparison-and-benchmarks.md) | 同类工具深度对比与 DecodeCache 吞吐率、TAGE MPKI、SysC `-O0/-O1/-O2` 消减率、RPT/MESI 及快照压缩比实测数据 | 代码与设计（60%） |
| [`docs/openeuler-adaptation.md`](docs/openeuler-adaptation.md) | **openEuler 24.03 LTS 深度适配指南**：离线零依赖编译、EulerMaker/OBS 标准 RPM 规范、多阶段安全容器、宿主机 `perf` 与客户机火焰图双层联合剖析及高校云实验室部署方案 | 开源生态适配 |
| [`docs/demo-guide.md`](docs/demo-guide.md) | **现场演示与答辩全流程手册**：12 分钟高能演示脚本、六大核心高光时刻分步指令及 10 道高频评委深度技术问答 | 现场演示+答辩（20%） |
| [`docs/process/`](docs/process/) | 阶段化需求分析、架构演进、真实缺陷拦截记录（如 SMP `DecodeCache` 槽位别名与 `SysC` `t6` 窥孔活性修复）及工程规范审计 | 软件工程规范（10%） |
